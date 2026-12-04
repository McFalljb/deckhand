package core

// Structured panel rows and panel.action dispatch (docs/PROTOCOL.md §5).
//
// Third-party pi extensions can publish panel rows, so every optional structured
// field is validated and sanitized in core on receipt. A row whose structured
// fields fail validation degrades to its plain `text` instead of failing the
// whole panel.
//
// `panel.action` is local-user only (who = .User_Here): refused for hub, web,
// mod, control, script, bridge/panel, and non-pi tabs. Only an action id the
// target row itself declared (or "default" when clickable) is forwarded to the
// tab's bridge. A reply's `focus_tab_id` is honored only for a file-viewing tab
// opened or re-used by `show_file` during that exact in-flight request in the
// same session.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:unicode/utf8"

Panel_Action :: struct {
	tab_id:  u64,
	panel:   string `cmd:"log=cut:64,full"`,
	row:     string `cmd:"log=cut:64,full"`,
	action:  string `cmd:"omit,log=cut:32,full"`,
	confirm: string `cmd:"omit,red=token"`,
}

@(private = "file")
Panel_Action_Pending :: struct {
	request_id: u64,
	tab_id:     u64,
	session_id: u64,
	shown_tabs: [dynamic]u64,
}

@(private = "file")
panel_actions_pending: [dynamic]Panel_Action_Pending

// Bridge send hook (swapped by unit tests).
panel_action_bridge_send := socket_bridge_send_raw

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

// Validates and sanitizes one Panel_Row for storage in State.
// Any invalid structured field degrades the row to its plain `text` only.
panel_row_sanitize :: proc(raw: Panel_Row) -> Panel_Row {
	plain := Panel_Row {
		text = strings.clone(cut_utf8(one_line(raw.text, context.temp_allocator), PANEL_TEXT_MAX)),
		tone = raw.tone,
		head = raw.head,
	}
	has_struct := raw.id != "" || raw.subtitle != "" || raw.badge != "" || len(raw.chips) > 0 || raw.started_ms != 0 || raw.ended_ms != 0 || raw.clickable || len(raw.actions) > 0
	if !has_struct do return plain

	// Validate everything onto temp_allocator first; any failure returns plain with zero cleanup.
	if raw.id != "" && !panel_row_id_ok(raw.id) do return plain
	if (raw.clickable || len(raw.actions) > 0) && raw.id == "" do return plain
	if raw.started_ms < 0 || raw.ended_ms < 0 do return plain
	if raw.started_ms > 0 && raw.ended_ms > 0 && raw.ended_ms < raw.started_ms do return plain
	if len(raw.chips) > PANEL_CHIPS_MAX || len(raw.actions) > PANEL_ACTIONS_MAX do return plain

	sub, badge: string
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
		seen[a.id] = true
		tmp_acts[i] = {id = a.id, label = lbl, tone = a.tone, confirm = a.confirm}
	}

	out := plain
	if raw.id != "" do out.id = strings.clone(raw.id)
	if sub != "" do out.subtitle = strings.clone(sub)
	if badge != "" do out.badge = strings.clone(badge)
	if len(tmp_chips) > 0 {
		out.chips = make([]Panel_Chip, len(tmp_chips))
		for c, i in tmp_chips do out.chips[i] = {label = strings.clone(c.label), tone = c.tone}
	}
	if len(tmp_acts) > 0 {
		out.actions = make([]Panel_Row_Action, len(tmp_acts))
		for a, i in tmp_acts do out.actions[i] = {id = strings.clone(a.id), label = strings.clone(a.label), tone = a.tone, confirm = a.confirm}
	}
	out.started_ms = raw.started_ms
	out.ended_ms = raw.ended_ms
	out.clickable = raw.clickable
	return out
}

panel_action_clear_tab :: proc(tab_id: u64) {
	if tab_id == 0 do return
	for i := len(panel_actions_pending) - 1; i >= 0; i -= 1 {
		if panel_actions_pending[i].tab_id != tab_id do continue
		delete(panel_actions_pending[i].shown_tabs)
		ordered_remove(&panel_actions_pending, i)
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
// the same session, and is a file-viewing tab (Markdown or Editor).
panel_action_bridge_done :: proc(c: Bridge_Done) -> bool {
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

	if !c.ok || c.focus_tab_id == 0 do return false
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
	focus_session(sess.id, {kind = .UI})
	window_state_changed()
	return true
}

panel_action_apply :: proc(c: Panel_Action, caller: Caller, request_id: u64) -> (Result, bool) {
	sess, tab := pi_tab(c.tab_id)
	if sess == nil || tab == nil do return fail("no such pi tab"), false
	if tab.status != .Running do return fail("the tab's process has exited"), false
	if !panel_row_id_ok(c.row) do return fail("invalid panel row id"), false

	panel_id := one_line(c.panel, context.temp_allocator)
	if r, bad := check_panel_id(panel_id); bad do return r, false

	action := c.action == "" ? "default" : c.action
	if action != "default" && !panel_action_id_ok(action) do return fail("invalid panel action id"), false

	p_ptr: ^Panel
	for &p in tab.panels {
		if p.id == panel_id {
			p_ptr = &p
			break
		}
	}
	if p_ptr == nil do return fail("no such panel"), false

	r_ptr: ^Panel_Row
	for &r in p_ptr.rows {
		if r.id == c.row {
			r_ptr = &r
			break
		}
	}
	if r_ptr == nil do return fail("no such panel row"), false

	needs_confirm := false
	act_label := ""
	if action == "default" {
		if !r_ptr.clickable do return fail("panel row is not clickable"), false
	} else {
		found := false
		for a in r_ptr.actions {
			if a.id == action {
				found = true
				needs_confirm = a.confirm
				act_label = a.label
				break
			}
		}
		if !found do return fail("unknown panel action"), false
	}

	if needs_confirm {
		row_lbl := cut_utf8(strings.trim_space(one_line(r_ptr.text, context.temp_allocator)), 64)
		if row_lbl == "" do row_lbl = r_ptr.id
		clean_act := cut_utf8(strings.trim_space(one_line(act_label, context.temp_allocator)), PANEL_ACTION_LABEL_MAX)
		what := fmt.tprintf("%s on %q?", clean_act, row_lbl)
		r, proceed, ch := confirm_gate(c, .Tab_Close, caller, c.confirm, what, force_ask = true)
		if !proceed do return r, ch
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `"panel.action","panel":`)
	json_quote(&b, p_ptr.id)
	strings.write_string(&b, `,"row":`)
	json_quote(&b, r_ptr.id)
	strings.write_string(&b, `,"action":`)
	json_quote(&b, action)

	if !panel_action_bridge_send(tab.id, request_id, strings.to_string(b)) {
		return fail("no bridge connected for this tab"), false
	}
	if request_id != 0 {
		heap := runtime.heap_allocator()
		if panel_actions_pending.allocator.procedure == nil do panel_actions_pending = make([dynamic]Panel_Action_Pending, 0, 4, heap)
		append(&panel_actions_pending, Panel_Action_Pending{
			request_id = request_id,
			tab_id     = tab.id,
			session_id = sess.id,
			shown_tabs = make([dynamic]u64, 0, 2, heap),
		})
	}
	return {ok = true, pending = true}, false
}
