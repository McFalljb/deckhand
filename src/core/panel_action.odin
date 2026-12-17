package core

// Structured panel rows and panel.action dispatch (docs/PROTOCOL.md §5).
//
// Third-party pi extensions can publish panel rows, so every optional structured
// field is validated and sanitized in core on receipt. A row whose structured
// fields fail validation degrades to its plain `text` instead of failing the
// whole panel.
//
// `panel.action` is the user's here or in a paired browser (never a hub's).
// Claude/Antigravity opens transcripts locally. On pi, only an action id the
// target row itself declared (or "default" when clickable) is forwarded to the
// tab's bridge. A reply's `focus_tab_id` is honored only for a file-viewing tab
// opened or re-used by `show_file` during that exact in-flight request in the
// same session.

import "base:runtime"
import "core:fmt"
import "core:math"
import "core:strings"
import "core:unicode/utf8"

Panel_Action :: struct {
	tab_id:  u64,
	panel:   string `cmd:"log=cut:64,full"`,
	row:     string `cmd:"log=cut:64,full"`,
	action:  string `cmd:"omit,log=cut:32,full"`,
	confirm: string `cmd:"omit,red=token"`,
	text:    string `cmd:"omit,red=len"`,
}

@(private = "file")
Panel_Action_Pending :: struct {
	request_id: u64,
	tab_id:     u64,
	session_id: u64,
	web:        bool,
	shown_tabs: [dynamic]u64,
}

@(private = "file")
panel_actions_pending: [dynamic]Panel_Action_Pending

// Bridge send hook (swapped by unit tests).
panel_action_bridge_send := socket_bridge_send_raw

PANEL_ACTIONS_IN_FLIGHT_MAX :: 32

panel_row_id_ok :: proc(id: string) -> bool {
	if len(id) == 0 || len(id) > PANEL_ROW_ID_MAX do return false
	for i in 0 ..< len(id) {
		c := id[i]
		ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.' || c == ':'
		if !ok do return false
	}
	return true
}

panel_action_id_ok :: proc(id: string) -> bool {
	if len(id) == 0 || len(id) > PANEL_ACTION_ID_MAX do return false
	for i in 0 ..< len(id) {
		c := id[i]
		ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_'
		if !ok do return false
	}
	return true
}

// Sanitizes a structured panel text field using the same control/bidi/invisible
// filter as action_items.odin, collapsing all line breaks to spaces and cutting
// to max_bytes on a UTF-8 boundary. Rejects invalid UTF-8.
@(private = "file")
panel_clean_text :: proc(s: string, max_bytes: int, allocator := context.allocator) -> (clean: string, ok: bool) {
	if !utf8.valid_string(s) do return "", false
	ml := action_item_multiline(s, max(max_bytes * 4, max_bytes), context.temp_allocator)
	one := strings.trim_space(one_line(ml, context.temp_allocator))
	return strings.clone(cut_utf8(one, max_bytes), allocator), true
}

// A several-line detail (a row's task or output): the action items' body filter (line breaks
// kept, controls and hidden characters out), at most max_lines lines and max_bytes, the first ones
// or, for an output (tail), the last ones. Rejects invalid UTF-8.
panel_clean_block :: proc(s: string, max_bytes, max_lines: int, tail: bool, allocator := context.allocator) -> (clean: string, ok: bool) {
	if !utf8.valid_string(s) do return "", false
	src := s
	// bound the work: never filter more than twice what can be kept
	if len(src) > max_bytes * 2 {
		if tail {
			start := len(src) - max_bytes * 2
			for start < len(src) && src[start] & 0xC0 == 0x80 do start += 1
			src = src[start:]
		} else do src = cut_utf8(src, max_bytes * 2)
	}
	ml := strings.trim_right_space(action_item_multiline(src, len(src) + 1, context.temp_allocator))
	if !tail do ml = strings.trim_left(ml, "\n")
	lines := strings.split(ml, "\n", context.temp_allocator)
	if len(lines) > max_lines do lines = tail ? lines[len(lines) - max_lines:] : lines[:max_lines]
	out := strings.join(lines, "\n", context.temp_allocator)
	if len(out) > max_bytes {
		if tail {
			start := len(out) - max_bytes
			for start < len(out) && out[start] & 0xC0 == 0x80 do start += 1
			out = out[start:]
		} else do out = cut_utf8(out, max_bytes)
	}
	return strings.clone(out, allocator), true
}

// A row's task or output with its secrets masked (redact_secrets), once, as it arrives: get_state
// gives rows to every caller that reads state (Atlas, job runs, mods, hubs), not only the views.
// A producer sends the same text every second; the last PANEL_REDACT_KEEP results are kept, by text.
PANEL_REDACT_KEEP :: 256
@(private = "file")
panel_redacted: map[string]string

@(private = "file")
panel_redact :: proc(s: string) -> string {
	if s == "" do return ""
	if out, ok := panel_redacted[s]; ok do return out
	heap := runtime.heap_allocator()
	if len(panel_redacted) >= PANEL_REDACT_KEEP {
		for k, v in panel_redacted {delete(k, heap); delete(v, heap)}
		clear(&panel_redacted)
	}
	if panel_redacted == nil do panel_redacted = make(map[string]string, PANEL_REDACT_KEEP, heap)
	out := strings.clone(redact_secrets(s), heap)
	panel_redacted[strings.clone(s, heap)] = out
	return out
}

// Validates and sanitizes one Panel_Row for storage in State.
// Any invalid structured field degrades the row to its plain `text` only.
panel_row_sanitize :: proc(raw: Panel_Row) -> Panel_Row {
	plain := Panel_Row {
		text = strings.clone(cut_utf8(one_line(raw.text, context.temp_allocator), PANEL_TEXT_MAX)),
		tone = raw.tone,
		head = raw.head,
	}
	has_struct := raw.id != "" || raw.copy_id != "" || raw.title != "" || raw.subtitle != "" || raw.badge != "" || len(raw.chips) > 0 || raw.started_ms != 0 || raw.ended_ms != 0 || raw.clickable || len(raw.actions) > 0 || raw.progress != 0 || raw.progress_tone != .Normal || raw.cost_text != "" || raw.indent != 0 || raw.collapsed || raw.group_id != "" || raw.worktree_cwd != "" || panel_row_has_details(raw)
	if !has_struct do return plain

	// Validate everything onto temp_allocator first; any failure returns plain with zero cleanup.
	if raw.id != "" && !panel_row_id_ok(raw.id) do return plain
	if (raw.clickable || len(raw.actions) > 0) && raw.id == "" do return plain
	if raw.started_ms < 0 || raw.ended_ms < 0 do return plain
	if raw.started_ms > 0 && raw.ended_ms > 0 && raw.ended_ms < raw.started_ms do return plain
	if len(raw.chips) > PANEL_CHIPS_MAX || len(raw.actions) > PANEL_ACTIONS_MAX do return plain
	if math.is_nan(raw.progress) || math.is_inf(raw.progress) || raw.progress < 0 || raw.progress > 1 do return plain
	if raw.indent < 0 || raw.indent > PANEL_INDENT_MAX do return plain
	if raw.group_id != "" && !panel_row_id_ok(raw.group_id) do return plain

	copy_id, title, sub, badge, cost_text, wt_cwd: string
	if raw.copy_id != "" {
		ok: bool
		copy_id, ok = panel_clean_text(raw.copy_id, PANEL_COPY_ID_MAX, context.temp_allocator)
		if !ok do return plain
	}
	if raw.title != "" {
		ok: bool
		title, ok = panel_clean_text(raw.title, PANEL_TITLE_MAX, context.temp_allocator)
		if !ok do return plain
	}
	if raw.subtitle != "" {
		ok: bool
		sub, ok = panel_clean_text(raw.subtitle, PANEL_SUBTITLE_MAX, context.temp_allocator)
		if !ok do return plain
	}
	if raw.badge != "" {
		ok: bool
		badge, ok = panel_clean_text(raw.badge, PANEL_BADGE_MAX, context.temp_allocator)
		if !ok do return plain
	}
	if raw.cost_text != "" {
		ok: bool
		cost_text, ok = panel_clean_text(raw.cost_text, PANEL_COST_MAX, context.temp_allocator)
		if !ok do return plain
	}
	if raw.worktree_cwd != "" {
		ok: bool
		wt_cwd, ok = panel_clean_text(raw.worktree_cwd, PANEL_WORKTREE_CWD_MAX, context.temp_allocator)
		if !ok || wt_cwd == "" || !strings.has_prefix(wt_cwd, "/") do return plain
	}

	task, output, cwd, thinking: string
	if raw.task != "" {
		ok: bool
		task, ok = panel_clean_block(raw.task, PANEL_TASK_MAX, PANEL_TASK_LINES, false, context.temp_allocator)
		if !ok do return plain
		task = cut_utf8(panel_redact(task), PANEL_TASK_MAX)
	}
	if raw.output != "" {
		ok: bool
		output, ok = panel_clean_block(raw.output, PANEL_OUTPUT_MAX, PANEL_OUTPUT_LINES, true, context.temp_allocator)
		if !ok do return plain
		output = cut_utf8(panel_redact(output), PANEL_OUTPUT_MAX)
	}
	if raw.cwd != "" {
		ok: bool
		cwd, ok = panel_clean_text(raw.cwd, PANEL_WORKTREE_CWD_MAX, context.temp_allocator)
		if !ok || !strings.has_prefix(cwd, "/") do return plain
	}
	if raw.thinking != "" {
		ok: bool
		thinking, ok = panel_clean_text(raw.thinking, PANEL_CHIP_MAX, context.temp_allocator)
		if !ok do return plain
	}
	if raw.tokens_in < 0 || raw.tokens_out < 0 || raw.tokens_cache < 0 || raw.context_tokens < 0 || raw.context_limit < 0 do return plain
	if len(raw.skills) > PANEL_SKILLS_MAX do return plain
	tmp_skills := make([]string, len(raw.skills), context.temp_allocator)
	for k, i in raw.skills {
		lbl, ok := panel_clean_text(k, PANEL_CHIP_MAX, context.temp_allocator)
		if !ok || lbl == "" do return plain
		tmp_skills[i] = lbl
	}

	tmp_chips := make([]Panel_Chip, len(raw.chips), context.temp_allocator)
	for c, i in raw.chips {
		lbl, ok := panel_clean_text(c.label, PANEL_CHIP_MAX, context.temp_allocator)
		if !ok || lbl == "" do return plain
		tmp_chips[i] = {label = lbl, tone = c.tone}
	}

	tmp_acts := make([]Panel_Row_Action, len(raw.actions), context.temp_allocator)
	seen := make(map[string]bool, len(raw.actions), context.temp_allocator)
	for a, i in raw.actions {
		if !panel_action_id_ok(a.id) || a.id == "default" || seen[a.id] do return plain
		lbl, ok := panel_clean_text(a.label, PANEL_ACTION_LABEL_MAX, context.temp_allocator)
		if !ok || lbl == "" do return plain
		pr := ""
		if a.prompt != "" {
			ok_p: bool
			pr, ok_p = panel_clean_text(a.prompt, PANEL_ACTION_PROMPT_MAX, context.temp_allocator)
			if !ok_p do return plain
		}
		seen[a.id] = true
		tmp_acts[i] = {id = a.id, label = lbl, tone = a.tone, confirm = a.confirm, prompt = pr}
	}

	out := plain
	if raw.id != "" do out.id = strings.clone(raw.id)
	if copy_id != "" do out.copy_id = strings.clone(copy_id)
	if title != "" do out.title = strings.clone(title)
	if sub != "" do out.subtitle = strings.clone(sub)
	if badge != "" do out.badge = strings.clone(badge)
	if cost_text != "" do out.cost_text = strings.clone(cost_text)
	if raw.group_id != "" do out.group_id = strings.clone(raw.group_id)
	if wt_cwd != "" do out.worktree_cwd = strings.clone(wt_cwd)
	if task != "" do out.task = strings.clone(task)
	if output != "" do out.output = strings.clone(output)
	if cwd != "" do out.cwd = strings.clone(cwd)
	if thinking != "" do out.thinking = strings.clone(thinking)
	if len(tmp_skills) > 0 {
		out.skills = make([]string, len(tmp_skills))
		for k, i in tmp_skills do out.skills[i] = strings.clone(k)
	}
	out.exit_code = raw.exit_code
	out.tokens_in, out.tokens_out, out.tokens_cache = raw.tokens_in, raw.tokens_out, raw.tokens_cache
	out.context_tokens, out.context_limit = raw.context_tokens, raw.context_limit
	if len(tmp_chips) > 0 {
		out.chips = make([]Panel_Chip, len(tmp_chips))
		for c, i in tmp_chips do out.chips[i] = {label = strings.clone(c.label), tone = c.tone}
	}
	if len(tmp_acts) > 0 {
		out.actions = make([]Panel_Row_Action, len(tmp_acts))
		for a, i in tmp_acts {
			out.actions[i] = {
				id      = strings.clone(a.id),
				label   = strings.clone(a.label),
				tone    = a.tone,
				confirm = a.confirm,
				prompt  = a.prompt != "" ? strings.clone(a.prompt) : "",
			}
		}
	}
	out.started_ms = raw.started_ms
	out.ended_ms = raw.ended_ms
	out.clickable = raw.clickable
	out.progress = raw.progress
	out.progress_tone = raw.progress_tone
	out.indent = raw.indent
	out.collapsed = raw.collapsed
	return out
}

// Any of the dialog's details (task, output, cwd, exit code, skills, tokens, context, thinking).
@(private = "file")
panel_row_has_details :: proc(r: Panel_Row) -> bool {
	return r.task != "" || r.output != "" || r.cwd != "" || r.exit_code != nil || len(r.skills) > 0 || r.tokens_in != 0 || r.tokens_out != 0 || r.tokens_cache != 0 || r.context_tokens != 0 || r.context_limit != 0 || r.thinking != ""
}

@(private = "file")
panel_row_is_plain_struct :: proc(r: Panel_Row) -> bool {
	return !panel_row_has_details(r) && r.copy_id == "" && r.title == "" && r.subtitle == "" && r.badge == "" && len(r.chips) == 0 && r.started_ms == 0 && r.ended_ms == 0 && len(r.actions) == 0 && r.progress == 0 && r.progress_tone == .Normal && r.cost_text == "" && r.indent == 0 && !r.collapsed && r.group_id == "" && r.worktree_cwd == ""
}

@(private = "file")
panel_row_strip_struct :: proc(r: ^Panel_Row) {
	delete(r.id)
	delete(r.copy_id)
	delete(r.title)
	delete(r.subtitle)
	delete(r.badge)
	delete(r.cost_text)
	delete(r.group_id)
	delete(r.worktree_cwd)
	delete(r.task)
	delete(r.output)
	delete(r.cwd)
	delete(r.thinking)
	for k in r.skills do delete(k)
	delete(r.skills)
	r.task, r.output, r.cwd, r.thinking, r.skills = "", "", "", "", nil
	r.exit_code = nil
	r.tokens_in, r.tokens_out, r.tokens_cache, r.context_tokens, r.context_limit = 0, 0, 0, 0, 0
	for ch in r.chips do delete(ch.label)
	delete(r.chips)
	for a in r.actions {
		delete(a.id)
		delete(a.label)
		delete(a.prompt)
	}
	delete(r.actions)
	r.id, r.copy_id, r.title, r.subtitle, r.badge, r.cost_text, r.group_id, r.worktree_cwd = "", "", "", "", "", "", "", ""
	r.chips = nil
	r.actions = nil
	r.started_ms, r.ended_ms = 0, 0
	r.clickable = false
	r.progress = 0
	r.progress_tone = .Normal
	r.indent = 0
	r.collapsed = false
}

// Sanitizes a panel's rows in order, enforcing the consecutive-entry rule:
// consecutive rows sharing an id form one entry whose first row is the head;
// immediately following rows with the same id must be plain (no card fields,
// no actions) and take the head's `clickable`. A continuation carrying card
// fields or actions, or any non-adjacent duplicate id, degrades to plain text.
panel_rows_sanitize :: proc(raw_rows: []Panel_Row, out: ^[dynamic]Panel_Row) {
	seen := make(map[string]bool, len(raw_rows), context.temp_allocator)
	run_id := ""
	run_clickable := false
	for raw in raw_rows {
		row := panel_row_sanitize(raw)
		if row.id == "" {
			run_id = ""
			run_clickable = false
			append(out, row)
			continue
		}
		if row.id == run_id {
			if !panel_row_is_plain_struct(row) {
				panel_row_strip_struct(&row)
				run_id = ""
				run_clickable = false
			} else {
				row.clickable = run_clickable
			}
			append(out, row)
			continue
		}
		if seen[row.id] {
			panel_row_strip_struct(&row)
			run_id = ""
			run_clickable = false
			append(out, row)
			continue
		}
		key := strings.clone(row.id, context.temp_allocator)
		seen[key] = true
		run_id = key
		run_clickable = row.clickable
		append(out, row)
	}
}

// Recognises a plain muted "+N more" tail row so capping never drops or replaces
// an existing hidden-row count.
panel_more_count :: proc(r: Panel_Row) -> (count: int, ok: bool) {
	if r.head || r.tone != .Muted || r.id != "" || r.clickable || !panel_row_is_plain_struct(r) do return 0, false
	if !strings.has_prefix(r.text, "+") || !strings.has_suffix(r.text, " more") do return 0, false
	mid := r.text[1 : len(r.text) - len(" more")]
	if len(mid) == 0 || len(mid) > 9 do return 0, false
	n := 0
	for i in 0 ..< len(mid) {
		c := mid[i]
		if c < '0' || c > '9' do return 0, false
		n = n * 10 + int(c - '0')
	}
	return n, n > 0
}

// Removes ONLY parked Panel_Action confirmations and in-flight requests for tab_id.
// Never drops unrelated confirmations (Close_Tab, Pi_Reload, etc.).
panel_action_clear_tab :: proc(tab_id: u64) {
	if tab_id == 0 do return
	dropped := false
	for i := len(state.pending_confirmations) - 1; i >= 0; i -= 1 {
		if pc, is := state.pending_confirmations[i].command.(Panel_Action); is && pc.tab_id == tab_id {
			pending_confirmation_remove(i)
			dropped = true
		}
	}
	if dropped do window_state_changed()
	for i := len(panel_actions_pending) - 1; i >= 0; i -= 1 {
		if panel_actions_pending[i].tab_id != tab_id do continue
		delete(panel_actions_pending[i].shown_tabs)
		ordered_remove(&panel_actions_pending, i)
	}
}

// Clears parked Panel_Action confirmations for (tab_id, panel_id) whose row is no
// longer present after Panel_Set or Panel_Remove. Leaves confirmations for rows
// that still exist untouched.
panel_action_prune_panel :: proc(tab_id: u64, panel_id: string, rows: []Panel_Row) {
	if tab_id == 0 do return
	for i := len(state.pending_confirmations) - 1; i >= 0; i -= 1 {
		pc, is := state.pending_confirmations[i].command.(Panel_Action)
		if !is || pc.tab_id != tab_id || pc.panel != panel_id do continue
		found := false
		for r in rows {
			if r.id == pc.row {
				found = true
				break
			}
		}
		if !found do pending_confirmation_remove(i)
	}
}

// Called by show_file_apply when a pi tab's bridge opens or re-uses a file tab.
// Records the tab id only for in-flight panel.action requests belonging to that
// exact tab and session.
panel_action_record_show_file :: proc(caller_tab_id, session_id, shown_tab_id: u64) {
	if caller_tab_id == 0 || session_id == 0 || shown_tab_id == 0 do return
	for &p in panel_actions_pending {
		if p.tab_id != caller_tab_id || p.session_id != session_id do continue
		exists := false
		for id in p.shown_tabs do if id == shown_tab_id {
			exists = true
			break
		}
		if !exists do append(&p.shown_tabs, shown_tab_id)
	}
}

// Handles Bridge_Done for an in-flight panel.action. Focuses `focus_tab_id`
// ONLY if it was opened/re-used by `show_file` during this exact request, is in
// the same session, the user is still viewing that session, and it is a
// file-viewing tab (Markdown or Editor).
panel_action_bridge_done :: proc(c: Bridge_Done, result: ^Result) -> bool {
	idx := -1
	for p, i in panel_actions_pending {
		if p.request_id == c.request_id {
			idx = i
			break
		}
	}
	if idx < 0 do return false
	p := panel_actions_pending[idx]
	ordered_remove(&panel_actions_pending, idx)
	defer delete(p.shown_tabs)
	if p.web do result.error = uv_red(result.error, false) // bridge errors may name host files

	if !c.ok || c.focus_tab_id == 0 do return false
	viewing := state.current_session == p.session_id
	if !viewing do return false
	allowed := false
	for id in p.shown_tabs do if id == c.focus_tab_id {
		allowed = true
		break
	}
	if !allowed do return false
	sess, tab, _ := find_tab(c.focus_tab_id)
	if sess == nil || tab == nil || sess.id != p.session_id do return false
	#partial switch k in tab.kind {
	case Markdown_Tab:
	case Editor_Tab:
		if k.view != .File do return false
	case:
		return false
	}
	session_show_tab(sess, tab.id)
	reveal_tab_set(sess, ide_tab(sess, tab.kind), {kind = .Panel})
	window_state_changed()
	return true
}

@(private = "file")
panel_find_confirm :: proc(token: string, c: Panel_Action) -> int {
	if token == "" do return -1
	for p, i in state.pending_confirmations {
		if p.token != token do continue
		if pc, is := p.command.(Panel_Action); is && pc.tab_id == c.tab_id && pc.panel == c.panel && pc.row == c.row && pc.action == c.action do return i
	}
	return -1
}

@(private = "file")
panel_drop_confirm :: proc(token: string, c: Panel_Action) -> bool {
	idx := panel_find_confirm(token, c)
	if idx < 0 do return false
	pending_confirmation_remove(idx)
	window_state_changed()
	return true
}

@(private = "file")
panel_drop_target_confirms :: proc(c: Panel_Action) -> bool {
	dropped := false
	for i := len(state.pending_confirmations) - 1; i >= 0; i -= 1 {
		if pc, is := state.pending_confirmations[i].command.(Panel_Action); is && pc.tab_id == c.tab_id && pc.panel == c.panel && pc.row == c.row && pc.action == c.action {
			pending_confirmation_remove(i)
			dropped = true
		}
	}
	return dropped
}

@(private = "file")
panel_strip_quotes :: proc(s: string, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	for r in s {
		if r == '"' || r == '“' || r == '”' do continue
		strings.write_rune(&b, r)
	}
	return strings.trim_space(strings.to_string(b))
}

@(private = "file")
panel_confirm_what :: proc(sess: ^Open_Session, p: ^Panel, r: ^Panel_Row, act_label: string) -> string {
	row_raw := r.title != "" ? r.title : (r.text != "" ? r.text : r.id)
	row_lbl, ok_r := panel_clean_text(panel_strip_quotes(row_raw), 64, context.temp_allocator)
	if !ok_r || row_lbl == "" do row_lbl = r.id
	clean_act, ok_a := panel_clean_text(panel_strip_quotes(act_label), PANEL_ACTION_LABEL_MAX, context.temp_allocator)
	if !ok_a || clean_act == "" do clean_act = "action"
	panel_raw := p.title != "" ? p.title : p.id
	clean_panel, ok_p := panel_clean_text(panel_strip_quotes(panel_raw), 48, context.temp_allocator)
	if !ok_p || clean_panel == "" do clean_panel = p.id
	return fmt.tprintf("Run “%s” on “%s” (%s, %s)?", clean_act, row_lbl, clean_panel, session_where(sess))
}

panel_action_apply :: proc(c: Panel_Action, caller: Caller, request_id: u64) -> (Result, bool) {
	action := c.action == "" ? "default" : c.action
	norm := Panel_Action{tab_id = c.tab_id, panel = c.panel, row = c.row, action = action, confirm = c.confirm, text = c.text}

	if c.text != "" {
		if !utf8.valid_string(c.text) || len(c.text) > PANEL_ACTION_TEXT_MAX || strings.index_byte(c.text, 0) >= 0 {
			ch := panel_drop_confirm(c.confirm, norm)
			return fail("invalid panel action text"), ch
		}
	}

	sess, tab := pi_tab(c.tab_id)
	if sess == nil || tab == nil {
		// Claude / Antigravity tabs handle clicks on their own core-built Subagents panel directly.
		if cs, ct_tab, _ := claude_tab_of(c.tab_id); cs != nil && ct_tab != nil && c.panel == "subagents" {
			return claude_panel_action_apply(cs, ct_tab, norm, caller)
		}
		ch := panel_drop_confirm(c.confirm, norm)
		return fail("no such pi tab"), ch
	}
	if tab.status != .Running {
		ch := panel_drop_confirm(c.confirm, norm)
		return fail("the tab's process has exited"), ch
	}
	if !panel_row_id_ok(c.row) {
		ch := panel_drop_confirm(c.confirm, norm)
		return fail("invalid panel row id"), ch
	}

	panel_id := one_line(c.panel, context.temp_allocator)
	if r, bad := check_panel_id(panel_id); bad {
		ch := panel_drop_confirm(c.confirm, norm)
		return r, ch
	}
	norm.panel = panel_id

	if action != "default" && !panel_action_id_ok(action) {
		ch := panel_drop_confirm(c.confirm, norm)
		return fail("invalid panel action id"), ch
	}

	p_ptr: ^Panel
	for &p in tab.panels {
		if p.id == panel_id {
			p_ptr = &p
			break
		}
	}
	if p_ptr == nil {
		if panel_drop_confirm(c.confirm, norm) do return fail("That row changed; nothing was sent."), true
		return fail("no such panel"), false
	}

	r_ptr: ^Panel_Row
	for &r in p_ptr.rows {
		if r.id == c.row {
			r_ptr = &r
			break
		}
	}
	if r_ptr == nil {
		if panel_drop_confirm(c.confirm, norm) do return fail("That row changed; nothing was sent."), true
		return fail("no such panel row"), false
	}

	needs_confirm := false
	needs_text := false
	act_label := ""
	if action == "default" {
		if !r_ptr.clickable {
			if panel_drop_confirm(c.confirm, norm) do return fail("That row changed; nothing was sent."), true
			return fail("panel row is not clickable"), false
		}
	} else {
		found := false
		for a in r_ptr.actions {
			if a.id == action {
				found = true
				needs_confirm = a.confirm
				needs_text = a.prompt != ""
				act_label = a.label
				break
			}
		}
		if !found {
			if panel_drop_confirm(c.confirm, norm) do return fail("That row changed; nothing was sent."), true
			return fail("unknown panel action"), false
		}
		if needs_text && strings.trim_space(c.text) == "" {
			if panel_drop_confirm(c.confirm, norm) do return fail("That row changed; nothing was sent."), true
			return fail("text is required for this panel action"), false
		}
	}

	confirm_ch := false
	// Fresh click while an older bar for this row+action is up: replace it with a
	// fresh bar/token (or drop the stale bar if confirm is no longer required).
	if c.confirm == "" && panel_drop_target_confirms(norm) do confirm_ch = true

	if needs_confirm || c.confirm != "" {
		what := panel_confirm_what(sess, p_ptr, r_ptr, act_label)
		if caller_from_web(caller) do what = uv_red(what, false)
		confirm_key := fmt.tprintf("%t:%s", needs_confirm, act_label)
		if c.confirm != "" {
			if idx := panel_find_confirm(c.confirm, norm); idx >= 0 {
				if !needs_confirm || state.pending_confirmations[idx].key != confirm_key {
					pending_confirmation_remove(idx)
					window_state_changed()
					return fail("That row changed; nothing was sent."), true
				}
			}
		}
		r, proceed, ch := confirm_gate(norm, .Panel_Action, caller, c.confirm, what, force_ask = true)
		if !proceed {
			if r.error == "needs_confirmation" && r.confirm_id != 0 {
				for &pc in state.pending_confirmations {
					if pc.id == r.confirm_id {
						if pc.key != "" do delete(pc.key, runtime.heap_allocator())
						pc.key = strings.clone(confirm_key, runtime.heap_allocator())
						break
					}
				}
			}
			return r, ch || confirm_ch
		}
		confirm_ch = confirm_ch || ch
	}

	in_flight := 0
	for p in panel_actions_pending {
		if p.tab_id == tab.id do in_flight += 1
	}
	if in_flight >= PANEL_ACTIONS_IN_FLIGHT_MAX {
		return fail("too many panel actions in flight for this tab"), confirm_ch
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `"panel.action","panel":`)
	json_quote(&b, p_ptr.id)
	strings.write_string(&b, `,"row":`)
	json_quote(&b, r_ptr.id)
	strings.write_string(&b, `,"action":`)
	json_quote(&b, action)
	if c.text != "" {
		strings.write_string(&b, `,"text":`)
		json_quote(&b, c.text)
	}

	if !panel_action_bridge_send(tab.id, request_id, strings.to_string(b)) {
		return fail("no bridge connected for this tab"), confirm_ch
	}
	if request_id != 0 {
		heap := runtime.heap_allocator()
		if panel_actions_pending.allocator.procedure == nil do panel_actions_pending = make([dynamic]Panel_Action_Pending, 0, 4, heap)
		append(&panel_actions_pending, Panel_Action_Pending{
			request_id = request_id,
			tab_id     = tab.id,
			session_id = sess.id,
			web        = caller_from_web(caller),
			shown_tabs = make([dynamic]u64, 0, 2, heap),
		})
	}
	return {ok = true, pending = true}, confirm_ch
}
