package core

// Atlas v2.2 Feature 1: Pure, additive, hash-pinned skill patch projection engine.
//
// Single source of truth used by:
//   - review_apply_run_proposals (staging validation)
//   - proposal_list              (live Inbox diff preview)
//   - skill_patch_approve        (hash-pinned atomic apply)
//
// Supported operations (strictly additive — no whole-body rewrites or deletions):
//   - "append_step":     auto-numbered N+1 step after the last numbered step (before ## Error Recovery)
//   - "append_recovery": "- ..." bullet appended at the end of ## Error Recovery

import "core:fmt"
import "core:strings"

SKILL_PATCH_TEXT_MAX_BYTES :: 600
SKILL_PATCH_TEXT_MAX_LINES :: 6
SKILL_PATCH_MAX_STEPS :: 40
SKILL_PATCH_DIFF_MAX_LINES :: 12
SKILL_PATCH_DIFF_MAX_BYTES :: 1536

@(private = "file")
skill_patch_is_recovery_heading :: proc(trimmed_line: string) -> bool {
	if !strings.has_prefix(trimmed_line, "#") do return false
	low_h := strings.to_lower(strings.trim_left(trimmed_line, "# \t"), context.temp_allocator)
	return strings.has_prefix(low_h, "error recovery") ||
		strings.has_prefix(low_h, "troubleshooting") ||
		strings.has_prefix(low_h, "error-recovery")
}

@(private = "file")
skill_patch_wrap_for_lint :: proc(body: string) -> string {
	return skill_format_markdown(Skill_Meta{
		name        = "skill-patch-check",
		description = "Skill patch lint delta check",
		version     = 1,
		created_by  = "agent",
		status      = "active",
	}, body, context.temp_allocator)
}

// Refuses if `next_body` introduces ANY lint issue that `base_body` did not already have
// (multiset comparison so pre-existing hand-written skill warnings do not block unrelated edits,
// while any newly introduced issue is blocked).
@(private = "package")
skill_patch_check_lint_delta :: proc(base_body, next_body: string) -> string {
	base_issues, _ := skill_lint_markdown(skill_patch_wrap_for_lint(base_body), context.temp_allocator)
	next_issues, next_ok := skill_lint_markdown(skill_patch_wrap_for_lint(next_body), context.temp_allocator)
	if next_ok do return ""

	base_counts := make(map[string]int, len(base_issues), context.temp_allocator)
	for iss in base_issues {
		base_counts[iss] = base_counts[iss] + 1
	}

	next_counts := make(map[string]int, len(next_issues), context.temp_allocator)
	new_issues := make([dynamic]string, 0, len(next_issues), context.temp_allocator)
	for iss in next_issues {
		next_counts[iss] = next_counts[iss] + 1
		if next_counts[iss] > base_counts[iss] {
			append(&new_issues, iss)
		}
	}
	if len(new_issues) > 0 {
		return fmt.tprintf("skill patch introduces lint issue: %s", strings.join(new_issues[:], "; ", context.temp_allocator))
	}
	return ""
}

// Pure additive skill patch projection engine.
// Returns projected `next_body` and capped `diff_lines` (up to 2 context lines + `+` added lines,
// capped at 12 lines / 1.5 KB), allocated with `allocator`. `err` is static or temp-allocated.
skill_patch_project :: proc(
	base_body, op, text: string,
	allocator := context.temp_allocator,
) -> (next_body: string, diff_lines: []string, err: string) {
	op_clean := strings.trim_space(op)
	if op_clean != "append_step" && op_clean != "append_recovery" {
		return "", nil, "unsupported skill patch op (must be append_step or append_recovery)"
	}

	norm_text, _ := strings.replace_all(text, "\r\n", "\n", context.temp_allocator)
	trimmed_text := strings.trim_space(norm_text)
	if trimmed_text == "" {
		return "", nil, "skill patch text must be non-empty"
	}
	if len(trimmed_text) > SKILL_PATCH_TEXT_MAX_BYTES {
		return "", nil, fmt.tprintf("skill patch text exceeds %d bytes", SKILL_PATCH_TEXT_MAX_BYTES)
	}

	raw_patch_lines := strings.split(trimmed_text, "\n", context.temp_allocator)
	if len(raw_patch_lines) > SKILL_PATCH_TEXT_MAX_LINES {
		return "", nil, fmt.tprintf("skill patch text exceeds %d lines", SKILL_PATCH_TEXT_MAX_LINES)
	}

	// Write security scan (no secrets, PEM, invisible/bidi/control Unicode, or prompt injection).
	if scan_err := memory_scan_write_text_opts(trimmed_text, SKILL_PATCH_TEXT_MAX_BYTES, allow_tabs = true); scan_err != "" {
		return "", nil, scan_err
	}

	// Refuse code-fence openers on the first line (prepending "N. " or "- " would break fence balance),
	// unbalanced fenced code blocks, or injected markdown headings inside patch text.
	first_trimmed := strings.trim_space(raw_patch_lines[0])
	if strings.has_prefix(first_trimmed, "```") || strings.has_prefix(first_trimmed, "~~~") {
		return "", nil, "skill patch text cannot start with a code fence"
	}

	fence_open :: proc(trimmed: string) -> (ch: u8, run_len: int, ok: bool) {
		if len(trimmed) < 3 do return 0, 0, false
		c := trimmed[0]
		if c != '`' && c != '~' do return 0, 0, false
		n := 0
		for n < len(trimmed) && trimmed[n] == c do n += 1
		if n < 3 do return 0, 0, false
		if c == '`' && strings.index_byte(trimmed[n:], '`') >= 0 do return 0, 0, false
		return c, n, true
	}
	fence_close :: proc(trimmed: string, open_char: u8, open_len: int) -> bool {
		if len(trimmed) < open_len || trimmed[0] != open_char do return false
		n := 0
		for n < len(trimmed) && trimmed[n] == open_char do n += 1
		if n < open_len do return false
		return strings.trim_space(trimmed[n:]) == ""
	}

	patch_in_fence := false
	patch_fence_char: u8 = 0
	patch_fence_len := 0
	for pl in raw_patch_lines {
		pt := strings.trim_space(pl)
		if !patch_in_fence {
			if fc, flen, fok := fence_open(pt); fok {
				patch_in_fence = true
				patch_fence_char = fc
				patch_fence_len = flen
				continue
			}
			if strings.has_prefix(pt, "#") {
				return "", nil, "skill patch text cannot include markdown headings"
			}
		} else {
			if fence_close(pt, patch_fence_char, patch_fence_len) {
				patch_in_fence = false
				patch_fence_char = 0
				patch_fence_len = 0
				continue
			}
		}
	}
	if patch_in_fence {
		return "", nil, "skill patch text has an unclosed code fence"
	}

	norm_base, _ := strings.replace_all(base_body, "\r\n", "\n", context.temp_allocator)
	trimmed_base := strings.trim_space(norm_base)
	if trimmed_base == "" {
		return "", nil, "base skill body is empty"
	}
	base_lines := strings.split(trimmed_base, "\n", context.temp_allocator)

	// Scan base body outside code fences to locate top-level steps (before ## Error Recovery)
	// and the ## Error Recovery section.
	// - Only top-level numbered steps (no leading spaces/tabs before the digit) count toward
	//   step_count and last_step_num; indented sub-lists stay attached to their parent step.
	// - Scans across multiple non-recovery ## sections up to ## Error Recovery (or EOF).
	in_fence := false
	base_fence_char: u8 = 0
	base_fence_len := 0
	recovery_heading_idx := -1
	recovery_end_idx := -1
	in_recovery := false

	step_count := 0
	last_step_num := 0
	last_step_end_idx := -1
	before_recovery := true
	in_step_body := false

	for line, idx in base_lines {
		t := strings.trim_space(line)
		if !in_fence {
			if fc, flen, fok := fence_open(t); fok {
				in_fence = true
				base_fence_char = fc
				base_fence_len = flen
				if before_recovery && in_step_body && step_count > 0 {
					last_step_end_idx = idx
				} else if in_recovery {
					recovery_end_idx = idx
				}
				continue
			}
		} else if fence_close(t, base_fence_char, base_fence_len) {
			in_fence = false
			base_fence_char = 0
			base_fence_len = 0
			if before_recovery && in_step_body && step_count > 0 {
				last_step_end_idx = idx
			} else if in_recovery {
				recovery_end_idx = idx
			}
			continue
		}

		if !in_fence && strings.has_prefix(t, "#") {
			if skill_patch_is_recovery_heading(t) {
				if recovery_heading_idx < 0 {
					recovery_heading_idx = idx
					recovery_end_idx = idx
				}
				in_recovery = true
				before_recovery = false
				in_step_body = false
			} else {
				if in_recovery {
					in_recovery = false
				}
				// A non-recovery heading ends the current step's continuation body,
				// while keeping before_recovery = true so steps in subsequent sections still count.
				in_step_body = false
			}
			continue
		}

		if in_recovery {
			if t != "" || in_fence {
				recovery_end_idx = idx
			}
			continue
		}

		if before_recovery {
			if !in_fence && len(line) > 0 && line[0] >= '0' && line[0] <= '9' {
				if n, _, is_step := skill_line_numbered_step(line); is_step {
					step_count += 1
					last_step_num = n
					last_step_end_idx = idx
					in_step_body = true
					continue
				}
			}
			if in_step_body && step_count > 0 && (t != "" || in_fence) {
				last_step_end_idx = idx
			}
		}
	}

	added_lines := make([dynamic]string, 0, len(raw_patch_lines), context.temp_allocator)
	insert_after := -1

	switch op_clean {
	case "append_step":
		if step_count == 0 || last_step_end_idx < 0 {
			return "", nil, "base skill has no numbered steps to append after"
		}
		if step_count >= SKILL_PATCH_MAX_STEPS {
			return "", nil, fmt.tprintf("skill already has maximum %d steps", SKILL_PATCH_MAX_STEPS)
		}

		first := strings.trim_space(raw_patch_lines[0])
		if _, rest, has_num := skill_line_numbered_step(first); has_num {
			first = rest
		}
		if first == "" {
			return "", nil, "step text must be non-empty"
		}
		if strings.has_prefix(first, "```") || strings.has_prefix(first, "~~~") {
			return "", nil, "skill patch text cannot start with a code fence"
		}

		append(&added_lines, fmt.tprintf("%d. %s", last_step_num + 1, first))
		for k in 1 ..< len(raw_patch_lines) {
			append(&added_lines, strings.trim_right(raw_patch_lines[k], " \t"))
		}

		step_combined := strings.join(added_lines[:], "\n", context.temp_allocator)
		if !skill_step_has_concrete_check(step_combined) {
			return "", nil, "appended step must include a concrete command (backticks/code block) or verifiable check (verify/check/expect/exit 0/assert)"
		}
		insert_after = last_step_end_idx

	case "append_recovery":
		if recovery_heading_idx < 0 || recovery_end_idx < 0 {
			return "", nil, "base skill is missing an ## Error Recovery section"
		}

		first := strings.trim_space(raw_patch_lines[0])
		if strings.has_prefix(first, "- ") || strings.has_prefix(first, "* ") || strings.has_prefix(first, "+ ") {
			first = strings.trim_space(first[2:])
		}
		if first == "" {
			return "", nil, "recovery bullet text must be non-empty"
		}
		if strings.has_prefix(first, "```") || strings.has_prefix(first, "~~~") {
			return "", nil, "skill patch text cannot start with a code fence"
		}

		append(&added_lines, fmt.tprintf("- %s", first))
		for k in 1 ..< len(raw_patch_lines) {
			append(&added_lines, strings.trim_right(raw_patch_lines[k], " \t"))
		}

		for al in added_lines {
			if bad, hit := skill_recovery_is_placeholder(al); hit {
				return "", nil, fmt.tprintf("error recovery contains useless placeholder %q; provide a concrete recovery action", bad)
			}
		}
		insert_after = recovery_end_idx
	}

	// Build projected body by inserting `added_lines` immediately after `insert_after`.
	out_lines := make([dynamic]string, 0, len(base_lines) + len(added_lines), context.temp_allocator)
	for i in 0 ..= insert_after {
		append(&out_lines, base_lines[i])
	}
	for al in added_lines {
		append(&out_lines, al)
	}
	for i in insert_after + 1 ..< len(base_lines) {
		append(&out_lines, base_lines[i])
	}

	next_tmp := strings.join(out_lines[:], "\n", context.temp_allocator)
	if len(next_tmp) > SKILL_BODY_MAX {
		return "", nil, fmt.tprintf("patched skill body exceeds %d bytes", SKILL_BODY_MAX)
	}
	if scan_err := memory_scan_write_text_opts(next_tmp, SKILL_BODY_MAX, allow_tabs = true); scan_err != "" {
		return "", nil, scan_err
	}

	// Enforce lint-delta rule: refuse if patch introduces any new lint issue.
	if lint_err := skill_patch_check_lint_delta(trimmed_base, next_tmp); lint_err != "" {
		return "", nil, lint_err
	}

	// Build capped display diff:
	// 1) Reserve budget for ALL "+ <line>" added lines FIRST so long context lines can never
	//    silently drop added lines.
	// 2) Spend remaining budget on up to 2 preceding context lines prefixed with "  " (two spaces)
	//    so existing "- ..." recovery bullets render as neutral context, never red deletions.
	// 3) Append "… N more lines" if any lines are omitted due to caps.
	plus_lines := make([dynamic]string, 0, len(added_lines), context.temp_allocator)
	plus_bytes := 0
	omitted_plus := 0
	for al in added_lines {
		pl := fmt.tprintf("+ %s", al)
		if len(plus_lines) < SKILL_PATCH_DIFF_MAX_LINES && plus_bytes + len(pl) <= SKILL_PATCH_DIFF_MAX_BYTES {
			append(&plus_lines, pl)
			plus_bytes += len(pl)
		} else {
			omitted_plus += 1
		}
	}

	ctx_start := max(0, insert_after - 1)
	ctx_total := insert_after - ctx_start + 1
	ctx_lines := make([dynamic]string, 0, 2, context.temp_allocator)
	marker_reserve := omitted_plus > 0 ? 1 : 0
	ctx_line_cap := max(0, min(ctx_total, SKILL_PATCH_DIFF_MAX_LINES - len(plus_lines) - marker_reserve))
	ctx_byte_budget := max(0, SKILL_PATCH_DIFF_MAX_BYTES - plus_bytes - (omitted_plus > 0 ? 24 : 0))

	// Prefer the context lines closest to the insertion point (walk backwards from insert_after),
	// truncating individual long context lines if needed, then restore chronological order.
	ctx_rev := make([dynamic]string, 0, ctx_line_cap, context.temp_allocator)
	for i := insert_after; i >= ctx_start && len(ctx_rev) < ctx_line_cap; i -= 1 {
		raw_ctx := fmt.tprintf("  %s", base_lines[i])
		if len(raw_ctx) <= ctx_byte_budget {
			append(&ctx_rev, raw_ctx)
			ctx_byte_budget -= len(raw_ctx)
		} else if ctx_byte_budget >= 16 {
			trunc := fmt.tprintf("%s...", cut_utf8(raw_ctx, ctx_byte_budget - 3))
			append(&ctx_rev, trunc)
			ctx_byte_budget -= len(trunc)
			break
		} else {
			break
		}
	}
	for i := len(ctx_rev) - 1; i >= 0; i -= 1 {
		append(&ctx_lines, ctx_rev[i])
	}

	total_diff := len(ctx_lines) + len(plus_lines) + (omitted_plus > 0 ? 1 : 0)
	diff_dyn := make([dynamic]string, 0, total_diff, allocator)
	for cl in ctx_lines do append(&diff_dyn, strings.clone(cl, allocator))
	for pl in plus_lines do append(&diff_dyn, strings.clone(pl, allocator))
	if omitted_plus > 0 {
		append(&diff_dyn, fmt.aprintf("… %d more lines", omitted_plus, allocator = allocator))
	}
	return strings.clone(next_tmp, allocator), diff_dyn[:], ""
}

// Pure read-only structural invariant check for a successful skill_patch_project result.
// Verifies strict additivity (exact base prefix+suffix preservation, zero deletions/edits),
// bounds, write security, lint-delta cleanliness, and display diff framing.
@(private = "package")
skill_patch_result_check :: proc(base_body, op, next_body: string, diff_lines: []string) -> string {
	op_clean := strings.trim_space(op)
	if op_clean != "append_step" && op_clean != "append_recovery" do return "invalid patch op"
	if next_body == "" || len(next_body) > SKILL_BODY_MAX do return "invalid patched body length"
	if scan_err := memory_scan_write_text_opts(next_body, SKILL_BODY_MAX, allow_tabs = true); scan_err != "" {
		return "patched body failed write security scan"
	}

	norm_base, _ := strings.replace_all(base_body, "\r\n", "\n", context.temp_allocator)
	trimmed_base := strings.trim_space(norm_base)
	if trimmed_base == "" do return "empty base body"
	base_lines := strings.split(trimmed_base, "\n", context.temp_allocator)
	next_lines := strings.split(next_body, "\n", context.temp_allocator)
	added_count := len(next_lines) - len(base_lines)
	if added_count < 1 || added_count > SKILL_PATCH_TEXT_MAX_LINES {
		return "patch line delta out of additive bounds"
	}

	// Strictly additive iff longest common prefix + longest common suffix >= len(base_lines)
	// and at least the first base line precedes the insertion point.
	pref := 0
	for pref < len(base_lines) && base_lines[pref] == next_lines[pref] {
		pref += 1
	}
	if pref == 0 do return "patch modified or preceded first base line"
	suff := 0
	for suff < len(base_lines) && base_lines[len(base_lines) - 1 - suff] == next_lines[len(next_lines) - 1 - suff] {
		suff += 1
	}
	if pref + suff < len(base_lines) do return "patch deleted or modified existing base lines"

	if lint_err := skill_patch_check_lint_delta(trimmed_base, next_body); lint_err != "" {
		return "patched body violates lint-delta rule"
	}

	if len(diff_lines) == 0 || len(diff_lines) > SKILL_PATCH_DIFF_MAX_LINES {
		return "diff line count out of bounds"
	}
	phase := 0 // 0 = context ("  "), 1 = added ("+ "), 2 = truncation marker ("… ")
	ctx_count := 0
	plus_count := 0
	non_marker_bytes := 0
	for dl in diff_lines {
		if strings.has_prefix(dl, "- ") do return "diff line styled as deletion"
		if strings.has_prefix(dl, "  ") {
			if phase > 0 do return "context line after added/marker line"
			ctx_count += 1
			non_marker_bytes += len(dl)
		} else if strings.has_prefix(dl, "+ ") {
			if phase > 1 do return "added line after truncation marker"
			phase = 1
			plus_count += 1
			non_marker_bytes += len(dl)
		} else if strings.has_prefix(dl, "… ") {
			if phase >= 2 do return "duplicate truncation marker"
			phase = 2
		} else {
			return "unexpected diff line prefix"
		}
	}
	if ctx_count > 2 do return "diff has more than 2 context lines"
	if plus_count < 1 do return "diff has no added lines"
	if non_marker_bytes > SKILL_PATCH_DIFF_MAX_BYTES do return "diff exceeds byte budget"
	return ""
}
