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

Hit_Panel_Prompt :: enum {
	Field,
	Send,
	Cancel,
}

@(private = "file")
Panel_Action_Err :: struct {
	msg: string,
}

@(private = "file")
Panel_Prompt :: struct {
	open:        bool,
	tab_id:      u64,
	panel_id:    string,
	row_id:      string,
	action_id:   string,
	label:       string,
	placeholder: string,
	field:       Text_Field,
}

@(private = "file")
Panel_UI_State :: struct {
	timer_sec:    i64,
	pending_reqs: [dynamic]u64,
	err_toasts:   [dynamic]Panel_Action_Err,
	prompt:       Panel_Prompt,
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
	return r.title != "" || r.subtitle != "" || r.badge != "" || len(r.chips) > 0 || r.started_ms > 0 || r.progress > 0 || r.cost_text != ""
}

panel_prompt_is_open :: proc() -> bool {
	return panel_ui.prompt.open
}

panel_prompt_visible :: proc() -> bool {
	p := &panel_ui.prompt
	if !p.open do return false
	if !right_column_shown() do return false
	if deck_shown() || settings_page_shown() || usage_page_shown() || project_search_shown() do return false
	cs := core.cur_view()
	if cs == nil || cs.machine != 0 do return false
	pt := core.right_panels_tab(cs)
	if pt == nil || pt.id != p.tab_id do return false
	for &panel in pt.panels {
		if panel.id != p.panel_id do continue
		if !panel_has_body(panel) || core.panel_collapsed(panel.id) do return false
		_, rows := panel_parts(panel)
		for r in rows {
			if r.id != "" && r.id == p.row_id {
				for a in r.actions {
					if a.id == p.action_id && a.prompt != "" do return true
				}
				return false
			}
		}
		return false
	}
	return false
}

panel_prompt_sync :: proc() -> bool {
	if panel_ui.prompt.open && !panel_prompt_visible() {
		panel_prompt_close()
		return true
	}
	if !panel_ui.prompt.open && state.focus_widget == "panel_prompt" {
		ui_do(core.Set_Focus{""})
		return true
	}
	return false
}

panel_prompt_open :: proc(tab_id: u64, panel_id, row_id, action_id, label, placeholder: string) {
	panel_prompt_close(clear_focus = false)
	heap := runtime.heap_allocator()
	p := &panel_ui.prompt
	p.open = true
	p.tab_id = tab_id
	p.panel_id = strings.clone(panel_id, heap)
	p.row_id = strings.clone(row_id, heap)
	p.action_id = strings.clone(action_id, heap)
	p.label = strings.clone(label != "" ? label : action_id, heap)
	p.placeholder = strings.clone(placeholder != "" ? placeholder : "Enter message…", heap)
	tf_set(&p.field, "")
	ui_do(core.Set_Focus{"panel_prompt"})
	app.redraw = true
}

panel_prompt_close :: proc(clear_focus := true) {
	p := &panel_ui.prompt
	if !p.open do return
	heap := runtime.heap_allocator()
	delete(p.panel_id, heap)
	delete(p.row_id, heap)
	delete(p.action_id, heap)
	delete(p.label, heap)
	delete(p.placeholder, heap)
	tf_set(&p.field, "")
	p.open = false
	p.tab_id = 0
	p.panel_id, p.row_id, p.action_id, p.label, p.placeholder = "", "", "", "", ""
	if clear_focus && (state.focus_widget == "panel_prompt" || state.focus_widget == "") do ui_do(core.Set_Focus{""})
	app.redraw = true
}

panel_prompt_submit :: proc() {
	p := &panel_ui.prompt
	if !p.open do return
	if !panel_prompt_visible() {
		panel_prompt_close()
		return
	}
	msg := strings.trim_space(tf_text(&p.field))
	if msg == "" {
		toast_show("Enter a message first", true)
		return
	}
	cmd := core.Panel_Action{
		tab_id = p.tab_id,
		panel  = strings.clone(p.panel_id, context.temp_allocator),
		row    = strings.clone(p.row_id, context.temp_allocator),
		action = strings.clone(p.action_id, context.temp_allocator),
		text   = strings.clone(msg, context.temp_allocator),
	}
	panel_prompt_close()
	panel_action_run(cmd)
}

panel_prompt_click :: proc(h: Hit_Panel_Prompt) {
	switch h {
	case .Field:  ui_do(core.Set_Focus{"panel_prompt"})
	case .Send:   panel_prompt_submit()
	case .Cancel: panel_prompt_close()
	}
}

@(private = "file")
panel_prompt_draw :: proc(width: f32) {
	th := theme()
	p := &panel_ui.prompt
	if !p.open do return
	gap(SP_1)
	bw := pu(core.BORDER_W)
	inner_w := max(width - px(2 * SP_2) - f32(2 * bw), px(64))
	if clay.UI(clay.ID("panel_prompt_box"))({
		layout = {
			sizing          = {clay.SizingGrow(), clay.SizingFit()},
			padding         = {pu(SP_2), pu(SP_2), pu(SP_2), pu(SP_2)},
			childGap        = pu(SP_1),
			layoutDirection = .TopToBottom,
		},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius    = clay.CornerRadiusAll(px(RADIUS_SM)),
		border          = {color = cc(th.accent), width = {bw, bw, bw, bw, 0}},
	}) {
		// Title line
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childAlignment = {y = .Center}}}) {
			clay.TextDynamic(clip(p.label, inner_w, WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
		}
		// Single-line input box (clipped with caret-following horizontal scroll)
		ui_text_input({
			box_id      = clay.ID("panel_prompt_field"),
			text_id     = clay.ID("panel_prompt_text"),
			field       = &p.field,
			placeholder = p.placeholder,
			focused     = state.focus_widget == "panel_prompt",
			width       = inner_w,
			height      = FIELD_H,
			radius      = RADIUS_SM,
		})
		// Action buttons (Cancel + Send)
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			spacer()
			c_bg, _ := overlay(clay.ID("panel_prompt_cancel"), false, ui_hover == Hit(Hit_Panel_Prompt.Cancel))
			if clay.UI(clay.ID("panel_prompt_cancel"))({
				layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
				backgroundColor = c_bg,
				cornerRadius    = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				clay.TextDynamic("Cancel", txt(th.text_secondary, FONT_UI_SMALL))
			}
			s_hov := ui_hover == Hit(Hit_Panel_Prompt.Send)
			s_bg := s_hov ? mix(th.accent, th.text_on_accent, 0.12) : th.accent
			if clay.UI(clay.ID("panel_prompt_send"))({
				layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
				backgroundColor = cc(s_bg),
				cornerRadius    = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				clay.TextDynamic("Send", txt(th.text_on_accent, FONT_UI_SMALL))
			}
		}
	}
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
	kind, bold := font_id_split(font_id)
	best := text_fit(s, max_w, kind, bold, font_id_italic(font_id), font_id_semibold(font_id))
	for best > 0 && best < len(s) && (s[best] & 0xc0) == 0x80 do best -= 1
	// Guard against kerning/rounding differences between the full shaped run and the standalone prefix.
	for best > 0 && text_w(s[:best], font_id) > max_w {
		best -= 1
		for best > 0 && (s[best] & 0xc0) == 0x80 do best -= 1
	}
	if best <= 0 {
		_, sz := utf8.decode_rune_in_string(s)
		best = max(1, sz)
	}
	sp := strings.last_index_byte(s[:min(best + 1, len(s))], ' ')
	rest: string
	if sp > 0 {
		if cand := strings.trim_right(s[:sp], " "); cand != "" {
			line1, rest = cand, strings.trim_left(s[sp + 1:], " ")
		} else {
			line1, rest = s[:best], strings.trim_left(s[best:], " ")
		}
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
	indent_px := f32(clamp(r.indent, 0, core.PANEL_INDENT_MAX)) * px(12)
	pad_l := pu(SP_2) + u16(indent_px)
	eff_room := max(room - indent_px, px(24))
	cfg := clay.ElementDeclaration {
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(PANEL_ROW_H))}, padding = {pad_l, pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
	}
	draw_text :: proc(text: string, room: f32, weight: u16, col: core.Rgba) {
		clay.TextDynamic(clip(text, room, weight), txt(col, weight))
	}
	if !has_id {
		if clay.UI()(cfg) do draw_text(r.text, eff_room, weight, col)
		return
	}
	rbg, _ := overlay(rid, false, interactive && hov)
	cfg.backgroundColor = interactive ? rbg : clay.Color{}
	cfg.cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM))
	if clay.UI(rid)(cfg) do draw_text(r.text, eff_room, weight, col)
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
	prompt_here := panel_ui.prompt.open && panel_ui.prompt.tab_id == tab_id && panel_ui.prompt.panel_id == p.id
	prompt_drawn := false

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
			if prompt_here && r.id != "" && r.id == panel_ui.prompt.row_id {
				panel_prompt_draw(width)
				prompt_drawn = true
			}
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
		indent_lvl := clamp(r.indent, 0, core.PANEL_INDENT_MAX)
		indent_px := f32(indent_lvl) * px(12)
		bcol := accent_left ? tone_color(r.tone) : (indent_lvl > 0 ? mix(th.border, th.text_muted, 0.35) : th.border)
		bw := pu(core.BORDER_W)
		lw := (accent_left || indent_lvl > 0) ? pu(core.BORDER_W * 2) : bw
		card_w := max(width - indent_px, px(64))
		inner_w := max(card_w - px(2 * SP_2) - f32(lw + bw), px(48))

		draw_card_body :: proc(r: core.Panel_Row, rid: clay.ElementId, card_bg, bcol: core.Rgba, lw, bw: u16, inner_w: f32, now_ms: i64) {
			th := theme()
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
				// Header: optional group chevron + title + optional cost_text + optional elapsed + optional badge.
				elapsed := panel_elapsed_text(r.started_ms, r.ended_ms, now_ms)
				elapsed_w := elapsed != "" ? text_w(elapsed, FONT_UI_SMALL) : 0
				cost_txt := r.cost_text
				cost_w := cost_txt != "" ? text_w(cost_txt, FONT_UI_SMALL) : 0

				// Drop cost_text gracefully only on ultra-narrow columns if it would crush title + badge.
				if cost_txt != "" && inner_w - cost_w - elapsed_w - px(4 * SP_2) < px(56) {
					cost_txt = ""
					cost_w = 0
				}

				right_n := (cost_txt != "" ? 1 : 0) + (elapsed != "" ? 1 : 0) + (r.badge != "" ? 1 : 0)
				gaps := right_n > 0 ? px(f32(right_n + 1) * SP_2) : f32(0)
				badge_room := max(min(inner_w * 0.42, inner_w - px(32) - cost_w - elapsed_w - gaps), px(20))
				badge_txt := r.badge != "" ? clip(r.badge, badge_room, FONT_UI_SMALL) : ""
				badge_w := badge_txt != "" ? text_w(badge_txt, FONT_UI_SMALL) : 0
				title_room := max(inner_w - cost_w - elapsed_w - badge_w - gaps, px(24))
				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}},
				}) {
					title_col := (r.tone == .Warning || r.tone == .Error || r.tone == .Accent || r.tone == .Success) ? tone_color(r.tone) : th.text
					base_hdr := r.title != "" ? r.title : r.text
					hdr := (r.group_id != "" && r.indent == 0) ? fmt.tprintf("%s %s", r.collapsed ? "▸" : "▾", base_hdr) : base_hdr
					clay.TextDynamic(clip(hdr, title_room, WEIGHT_BOLD), txt(title_col, WEIGHT_BOLD))
					if right_n > 0 do spacer()
					if cost_txt != "" do clay.TextDynamic(cost_txt, txt_single(th.text_muted, FONT_UI_SMALL))
					if elapsed != "" do clay.TextDynamic(elapsed, txt_single(th.text_muted, FONT_UI_SMALL))
					if badge_txt != "" do clay.TextDynamic(badge_txt, txt_single(tone_color(r.tone), FONT_UI_SMALL))
				}

				// Subtitle: up to 2 wrapped inert lines.
				if r.subtitle != "" {
					l1, l2 := panel_wrap_two_lines(r.subtitle, inner_w, FONT_UI_SMALL)
					if l1 != "" do clay.TextDynamic(l1, txt_single(th.text_secondary, FONT_UI_SMALL))
					if l2 != "" do clay.TextDynamic(l2, txt_single(th.text_secondary, FONT_UI_SMALL))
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
							clay.TextDynamic(lbl, txt_single(ccol, FONT_UI_SMALL))
							used += text_w(lbl, FONT_UI_SMALL)
						}
					}
				}

				// Thin context occupancy bar (2-3px) along the bottom when progress > 0.
				if r.progress > 0 {
					bar_h := px(3)
					fill_ratio := clamp(r.progress, f32(0), f32(1))
					fill_w := max(fill_ratio * inner_w, px(2))
					fill_col := tone_color(r.progress_tone != .Normal ? r.progress_tone : .Dim)
					track_col := mix(th.border, th.bg_elevated, 0.5)
					if clay.UI()({
						layout          = {sizing = {clay.SizingFixed(inner_w), clay.SizingFixed(bar_h)}},
						backgroundColor = cc(track_col),
						cornerRadius    = clay.CornerRadiusAll(px(1.5)),
					}) {
						if clay.UI()({
							layout          = {sizing = {clay.SizingFixed(min(fill_w, inner_w)), clay.SizingFixed(bar_h)}},
							backgroundColor = cc(fill_col),
							cornerRadius    = clay.CornerRadiusAll(px(1.5)),
						}) {}
					}
				}
			}
		}

		if indent_lvl > 0 {
			if clay.UI()({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {u16(indent_px), 0, 0, 0}},
			}) {
				draw_card_body(r, rid, card_bg, bcol, lw, bw, inner_w, now_ms)
			}
		} else {
			draw_card_body(r, rid, card_bg, bcol, lw, bw, inner_w, now_ms)
		}

		if prompt_here && r.id != "" && r.id == panel_ui.prompt.row_id {
			panel_prompt_draw(width)
			prompt_drawn = true
		}

		prev_card = true
		prev_blank = false
		prev_id = r.id
	}
	if prompt_here && !prompt_drawn {
		panel_prompt_close()
	}
}

panel_sidebar_hit :: proc(cs: ^core.Open_Session, pt: ^core.Tab) -> Hit {
	if cs == nil || cs.machine != 0 || pt == nil do return nil
	if panel_ui.prompt.open && panel_ui.prompt.tab_id == pt.id {
		if clay.PointerOver(clay.ID("panel_prompt_send")) do return Hit_Panel_Prompt.Send
		if clay.PointerOver(clay.ID("panel_prompt_cancel")) do return Hit_Panel_Prompt.Cancel
		if clay.PointerOver(clay.ID("panel_prompt_field")) do return Hit_Panel_Prompt.Field
	}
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
	right_cs := core.cur_view()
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
	redraw := panel_prompt_sync()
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
