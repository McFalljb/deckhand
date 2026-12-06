package main

// Structured panel rows and cards in the right sidebar (docs/PROTOCOL.md §5).
//
// Plain rows (without id, subtitle, badge, chips, or timestamps) render with the
// exact original single-line layout. Rows carrying structured fields render as
// compact bordered cards using existing theme tokens. Interactive rows (local Mac
// sessions only) support hover, primary click (panel.action), right-click context
// menu (declared actions + "Copy id"), confirm bar, async failure toasts, and a
// 1 Hz elapsed timer active only while a visible unfolded running card is shown.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:time"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"

Hit_Panel_Row :: struct {
	tab_id:   u64,
	panel_id: string,
	row_id:   string,
}

@(private = "file")
Panel_Action_Err :: struct {
	msg: string,
}

@(private = "file")
Panel_UI_State :: struct {
	timer_sec:    i64,
	pending_reqs: [dynamic]u64,
	err_toasts:   [dynamic]Panel_Action_Err,
}

panel_ui: Panel_UI_State

PANEL_ACTION_WAIT :: 5 * time.Second
PANEL_PENDING_MAX :: 32

// Window-visibility hook for the 1 Hz elapsed timer (swappable in tests).
panel_window_hidden := proc() -> bool {
	return app_is_hidden() || window_minimised() || window_occluded()
}

// Sends a local-user command synchronously across both transports (in-process
// inbox and separate-core socket/pipe) and returns its Result + request_id.
ui_send_user_cmd :: proc(cmd: core.Command, wait: time.Duration) -> (r: core.Result, request_id: u64) {
	if !client.attached {
		reply: core.Reply
		request_id = core.inbox_submit(cmd, {kind = .UI}, &reply)
		core.inbox_drain()
		r = core.result_clone(reply.result, context.temp_allocator)
		core.result_free(reply.result)
		return
	}
	if client.sock != nil do return client_call_wait(cmd, wait)
	client_facts()
	id := client_next_id()
	client_send_raw(core.window_msg_command(cmd, id))
	for core.window_link_pump() {}
	core.inbox_drain()
	request_id = client.pending[id] or_else 0
	return client_take_result(id), request_id
}

panel_row_is_card :: proc(r: core.Panel_Row) -> bool {
	return r.title != "" || r.subtitle != "" || r.badge != "" || len(r.chips) > 0 || r.started_ms > 0
}

panel_row_el_id :: proc(panel_idx, row_idx: int) -> clay.ElementId {
	return clay.ID("panelrow", u32(panel_idx * 256 + row_idx))
}

panel_elapsed_text :: proc(started_ms, ended_ms, now_ms: i64, allocator := context.temp_allocator) -> string {
	if started_ms <= 0 do return ""
	end := ended_ms > 0 ? ended_ms : now_ms
	secs := max(i64(0), (end - started_ms) / 1000)
	if secs < 60 do return fmt.aprintf("%ds", secs, allocator = allocator)
	mins := secs / 60
	rem_s := secs % 60
	if mins < 60 do return fmt.aprintf("%dm%02ds", mins, rem_s, allocator = allocator)
	hrs := mins / 60
	rem_m := mins % 60
	return fmt.aprintf("%dh%02dm", hrs, rem_m, allocator = allocator)
}

panel_wrap_two_lines :: proc(s: string, max_w: f32, font_id: u16 = FONT_UI_SMALL) -> (line1, line2: string) {
	if s == "" || max_w <= px(16) do return "", ""
	if text_w(s, font_id) <= max_w do return s, ""
	lo, hi, best := 0, len(s), 0
	for lo <= hi {
		mid := (lo + hi) / 2
		for mid > 0 && mid < len(s) && (s[mid] & 0xc0) == 0x80 do mid -= 1
		if mid == 0 {
			_, sz := utf8.decode_rune_in_string(s)
			best = max(1, sz)
			break
		}
		if text_w(s[:mid], font_id) <= max_w { best = mid; lo = mid + 1 } else { hi = mid - 1 }
	}
	if best <= 0 { _, sz := utf8.decode_rune_in_string(s); best = max(1, sz) }
	sp := strings.last_index_byte(s[:best], ' ')
	rest: string
	if sp > 0 {
		line1, rest = strings.trim_right(s[:sp], " "), strings.trim_left(s[sp + 1:], " ")
	} else {
		line1, rest = s[:best], strings.trim_left(s[best:], " ")
	}
	if rest == "" do return line1, ""
	return line1, clip(rest, max_w, font_id)
}

@(private = "file")
panel_row_hovered :: proc(local: bool, tab_id: u64, panel_id: string, r: core.Panel_Row) -> bool {
	if !local || !r.clickable || r.id == "" do return false
	h, is := ui_hover.(Hit_Panel_Row)
	return is && h.tab_id == tab_id && h.panel_id == panel_id && h.row_id == r.id
}

@(private = "file")
panel_plain_row_draw :: proc(r: core.Panel_Row, room: f32, rid: clay.ElementId, has_id: bool, interactive: bool, hov: bool) {
	th := theme()
	weight: u16 = r.head ? WEIGHT_BOLD : WEIGHT_REGULAR
	col := r.head ? th.text_secondary : tone_color(r.tone)
	cfg := clay.ElementDeclaration {
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(PANEL_ROW_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
	}
	draw_text :: proc(text: string, room: f32, weight: u16, col: core.Rgba) {
		clay.TextDynamic(clip(text, room, weight), txt(col, weight))
	}
	if !has_id {
		if clay.UI()(cfg) do draw_text(r.text, room, weight, col)
		return
	}
	rbg, _ := overlay(rid, false, interactive && hov)
	cfg.backgroundColor = interactive ? rbg : clay.Color{}
	cfg.cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM))
	if clay.UI(rid)(cfg) do draw_text(r.text, room, weight, col)
}

// Draws one panel section (header + rows/cards). Plain panels with no structured
// fields execute the exact original single-line layout.
panel_section_draw :: proc(cs: ^core.Open_Session, pt: ^core.Tab, p: ^core.Panel, panel_idx: int, width: f32) {
	th := theme()
	title, rows := panel_parts(p^)
	body := panel_has_body(p^)
	folded := body && core.panel_collapsed(p.id)
	right_section_header(clay.ID("panelhead", u32(panel_idx)), p.id, title, width, body, folded)
	if folded || !body do return

	local := cs != nil && cs.machine == 0
	tab_id := pt != nil ? pt.id : 0
	now_ms := time.to_unix_nanoseconds(time.now()) / 1_000_000
	room := width - px(2 * SP_2)
	prev_card := false
	prev_blank := false
	prev_id := ""

	for r, row_idx in rows {
		if r.text == "" && !panel_row_is_card(r) {
			gap(SP_1)
			prev_card = false
			prev_blank = true
			prev_id = ""
			continue
		}
		if !panel_row_is_card(r) {
			same_entry := r.id != "" && r.id == prev_id
			if prev_card && !same_entry do gap(SP_1)
			rid := panel_row_el_id(panel_idx, row_idx)
			panel_plain_row_draw(r, room, rid, r.id != "", local && r.clickable, panel_row_hovered(local, tab_id, p.id, r))
			prev_card = false
			prev_blank = false
			prev_id = r.id
			continue
		}

		// Structured card row.
		if row_idx > 0 && !prev_blank do gap(SP_1)
		rid := panel_row_el_id(panel_idx, row_idx)
		hov := panel_row_hovered(local, tab_id, p.id, r)
		_, em := overlay(rid, false, hov)
		card_bg := (local && r.clickable) ? mix(th.bg_elevated, th.text, 0.05 * em) : th.bg_elevated
		accent_left := r.tone == .Warning || r.tone == .Error
		bcol := accent_left ? tone_color(r.tone) : th.border
		bw := pu(core.BORDER_W)
		lw := accent_left ? pu(core.BORDER_W * 2) : bw
		inner_w := max(width - px(2 * SP_2) - f32(lw + bw), px(48))

		if clay.UI(rid)({
			layout = {
				sizing          = {clay.SizingGrow(), clay.SizingFit()},
				padding         = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)},
				childGap        = pu(SP_1),
				layoutDirection = .TopToBottom,
			},
			backgroundColor = cc(card_bg),
			cornerRadius    = clay.CornerRadiusAll(px(RADIUS_SM)),
			border          = {color = cc(bcol), width = {lw, bw, bw, bw, 0}},
		}) {
			// Header: title + optional elapsed + optional badge (counting the spacer's gap).
			elapsed := panel_elapsed_text(r.started_ms, r.ended_ms, now_ms)
			elapsed_w := elapsed != "" ? text_w(elapsed, FONT_UI_SMALL) : 0
			gaps := f32(0)
			if elapsed != "" && r.badge != "" do gaps = px(3 * SP_2)
			else if elapsed != "" || r.badge != "" do gaps = px(2 * SP_2)
			badge_room := max(min(inner_w * 0.45, inner_w - px(32) - elapsed_w - gaps), px(24))
			badge_txt := r.badge != "" ? clip(r.badge, badge_room, FONT_UI_SMALL) : ""
			badge_w := badge_txt != "" ? text_w(badge_txt, FONT_UI_SMALL) : 0
			title_room := max(inner_w - elapsed_w - badge_w - gaps, px(24))
			if clay.UI()({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}},
			}) {
				title_col := (r.tone == .Warning || r.tone == .Error || r.tone == .Accent || r.tone == .Success) ? tone_color(r.tone) : th.text
				hdr := r.title != "" ? r.title : r.text
				clay.TextDynamic(clip(hdr, title_room, WEIGHT_BOLD), txt(title_col, WEIGHT_BOLD))
				if elapsed != "" || badge_txt != "" do spacer()
				if elapsed != "" do clay.TextDynamic(elapsed, txt(th.text_muted, FONT_UI_SMALL))
				if badge_txt != "" do clay.TextDynamic(badge_txt, txt(tone_color(r.tone), FONT_UI_SMALL))
			}

			// Subtitle: up to 2 wrapped inert lines.
			if r.subtitle != "" {
				l1, l2 := panel_wrap_two_lines(r.subtitle, inner_w, FONT_UI_SMALL)
				if l1 != "" do clay.TextDynamic(l1, txt(th.text_secondary, FONT_UI_SMALL))
				if l2 != "" do clay.TextDynamic(l2, txt(th.text_secondary, FONT_UI_SMALL))
			}

			// Chips: single compact line clipped to inner_w so narrow columns never overflow.
			if len(r.chips) > 0 {
				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}},
				}) {
					used: f32 = 0
					sep_w := text_w("·", FONT_UI_SMALL) + px(2 * SP_1)
					for ch, ci in r.chips {
						need_sep := ci > 0
						rem := inner_w - used - (need_sep ? sep_w : 0)
						if rem < px(24) do break
						if need_sep {
							clay.TextDynamic("·", txt(th.text_muted, FONT_UI_SMALL))
							used += sep_w
						}
						lbl := clip(ch.label, rem, FONT_UI_SMALL)
						ccol := ch.tone != .Normal ? tone_color(ch.tone) : th.text_muted
						clay.TextDynamic(lbl, txt(ccol, FONT_UI_SMALL))
						used += text_w(lbl, FONT_UI_SMALL)
					}
				}
			}
		}
		prev_card = true
		prev_blank = false
		prev_id = r.id
	}
}

panel_sidebar_hit :: proc(cs: ^core.Open_Session, pt: ^core.Tab) -> Hit {
	if cs == nil || cs.machine != 0 || pt == nil do return nil
	for p, pi in pt.panels {
		if !panel_has_body(p) || core.panel_collapsed(p.id) do continue
		_, rows := panel_parts(p)
		for r, ri in rows {
			if r.id == "" do continue
			if clay.PointerOver(panel_row_el_id(pi, ri)) {
				return Hit_Panel_Row{tab_id = pt.id, panel_id = p.id, row_id = r.id}
			}
		}
	}
	return nil
}

panel_find_row :: proc(tab_id: u64, panel_id, row_id: string) -> (^core.Panel, ^core.Panel_Row) {
	_, tab, _ := find_tab(tab_id)
	if tab == nil do return nil, nil
	for &p in tab.panels {
		if p.id != panel_id do continue
		for &r in p.rows {
			if r.id == row_id do return &p, &r
		}
		return &p, nil
	}
	return nil, nil
}

panel_row_tip :: proc(h: Hit_Panel_Row) -> (string, string) {
	_, r := panel_find_row(h.tab_id, h.panel_id, h.row_id)
	if r == nil do return "", ""
	if r.clickable {
		if len(r.actions) > 0 do return "Click to open · right-click for actions", ""
		return "Click to open · right-click to copy id", ""
	}
	if len(r.actions) > 0 do return "Right-click for actions", ""
	return "Right-click to copy id", ""
}

panel_row_click :: proc(h: Hit_Panel_Row) {
	_, r := panel_find_row(h.tab_id, h.panel_id, h.row_id)
	if r == nil || !r.clickable do return
	panel_action_run(core.Panel_Action{tab_id = h.tab_id, panel = h.panel_id, row = h.row_id, action = "default"})
}

panel_action_run :: proc(cmd: core.Panel_Action) {
	r, rid := ui_send_user_cmd(cmd, PANEL_ACTION_WAIT)
	if r.error == "needs_confirmation" {
		app.redraw = true
		return
	}
	if !r.ok {
		why := r.error != "" ? r.error : "panel action failed"
		toast_show(why, true)
		return
	}
	if r.pending && rid != 0 {
		if len(panel_ui.pending_reqs) >= PANEL_PENDING_MAX do ordered_remove(&panel_ui.pending_reqs, 0)
		append(&panel_ui.pending_reqs, rid)
	}
}

// Records async failures from Finished_Event for pending panel.action requests.
panel_action_on_event :: proc(ev: core.Event) {
	f, ok := ev.(core.Finished_Event)
	if !ok || f.request_id == 0 do return
	idx := -1
	for rid, i in panel_ui.pending_reqs {
		if rid == f.request_id {
			idx = i
			break
		}
	}
	if idx < 0 do return
	ordered_remove(&panel_ui.pending_reqs, idx)
	if !f.result.ok {
		msg := f.result.error != "" ? f.result.error : "panel action failed"
		append(&panel_ui.err_toasts, Panel_Action_Err{msg = strings.clone(msg, runtime.heap_allocator())})
	}
}

// True only when the window is visible, the right sidebar is open (not covered
// by Deck view, Settings, or Usage), and an unfolded panel shows a running card
// (started_ms > 0 && ended_ms == 0).
panel_has_live_timer :: proc() -> bool {
	if !right_column_shown() do return false
	if deck_shown() || settings_page_shown() || usage_page_shown() || project_search_shown() do return false
	right_cs := atlas_page_shown() ? core.home_session() : core.cur_view()
	pt := core.right_panels_tab(right_cs)
	if pt == nil do return false
	has_running := false
	for p in pt.panels {
		if !panel_has_body(p) || core.panel_collapsed(p.id) do continue
		_, rows := panel_parts(p)
		for r in rows {
			if r.started_ms > 0 && r.ended_ms == 0 {
				has_running = true
				break
			}
		}
		if has_running do break
	}
	if !has_running do return false
	if panel_window_hidden != nil && panel_window_hidden() do return false
	return true
}

// Called from frame() (main.odin): drains async panel.action error toasts and
// requests at most 1 redraw/sec while a visible unfolded running card exists.
panel_timer_tick :: proc(now_ms: i64 = 0) -> bool {
	redraw := false
	if len(panel_ui.err_toasts) > 0 {
		heap := runtime.heap_allocator()
		for e in panel_ui.err_toasts {
			toast_show(e.msg, true)
			delete(e.msg, heap)
		}
		clear(&panel_ui.err_toasts)
		redraw = true
	}
	if !panel_has_live_timer() {
		panel_ui.timer_sec = 0
		return redraw
	}
	ms := now_ms > 0 ? now_ms : time.to_unix_nanoseconds(time.now()) / 1_000_000
	sec := ms / 1000
	if panel_ui.timer_sec == 0 {
		panel_ui.timer_sec = sec
		return redraw
	}
	if sec != panel_ui.timer_sec {
		panel_ui.timer_sec = sec
		return true
	}
	return redraw
}
