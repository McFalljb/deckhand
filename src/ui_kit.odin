package main

// Shared native UI primitives (window-only; never imported by src/core):
//   - Per-frame layout-time hit/tip registry (ui_hits, ui_hit_reset, ui_hit_reg, ui_hit_lookup, ui_tip_lookup)
//   - Explicit single-line and wrapped text helpers (txt_single, txt_wrap, wrap_long_tokens)
//   - Unified buttons, badges, cards, section headers, and error lines
//   - Greedy horizontal flow-wrap rows (ui_flow_rows, ui_flow_row)
//   - Shared overflow-safe banner bar (ui_banner) with `…` secondary overflow menu
//   - Centered wrapped empty/status placeholder (ui_placeholder)
//   - Horizontally clipped, caret-scrolling single-line text input (ui_text_input)

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"

// ---- per-frame hit / tooltip / overflow registry ----

UI_Hit_Entry :: struct {
	id:       clay.ElementId,
	hit:      Hit,
	tip:      string,
	tip_keys: string,
	pane_id:  u64, // 0 = global/window, >0 = checked inside hit_pane()
}

// One action collapsed into a bar's `…` overflow menu.
UI_Overflow_Item :: struct {
	label:    string,
	hit:      Hit,
	disabled: bool,
	pane_id:  u64,
}

Hit_Overflow :: distinct u32 // banner/bar `…` overflow button (keyed by bar ElementId.id)

Menu_Overflow :: struct {
	key: u32,
}

ui_hits: [dynamic]UI_Hit_Entry
ui_hscroll_clips: [dynamic]u32

@(private = "file")
ui_hit_strings: [dynamic]string

@(private = "file")
ui_overflow_menus: map[u32][dynamic]UI_Overflow_Item

// Clears the per-frame hit, tooltip, and overflow tables at the start of ui_layout().
ui_hit_reset :: proc() {
	heap := runtime.heap_allocator()
	if ui_hits.allocator.procedure == nil do ui_hits = make([dynamic]UI_Hit_Entry, 0, 128, heap)
	if ui_hscroll_clips.allocator.procedure == nil do ui_hscroll_clips = make([dynamic]u32, 0, 16, heap)
	if ui_hit_strings.allocator.procedure == nil do ui_hit_strings = make([dynamic]string, 0, 128, heap)
	clear(&ui_hits)
	clear(&ui_hscroll_clips)
	for s in ui_hit_strings do delete(s, heap)
	clear(&ui_hit_strings)
	for _, &items in ui_overflow_menus do clear(&items)
}

ui_hscroll_clip_reg :: proc(id: clay.ElementId) {
	if id.id != 0 do append(&ui_hscroll_clips, id.id)
}

ui_is_hscroll_clip :: proc(id: u32) -> bool {
	if id == 0 do return false
	for x in ui_hscroll_clips do if x == id do return true
	return false
}

@(private = "file")
ui_hit_intern :: proc(s: string) -> string {
	if s == "" do return ""
	c := strings.clone(s, runtime.heap_allocator())
	append(&ui_hit_strings, c)
	return c
}

// Registers a Clay element's Hit and optional tooltip for the current layout frame.
ui_hit_reg :: proc(id: clay.ElementId, hit: Hit, tip := "", tip_keys := "", pane_id: u64 = 0) {
	if hit == nil do return
	if ui_hits.allocator.procedure == nil do ui_hit_reset()
	append(&ui_hits, UI_Hit_Entry{
		id       = id,
		hit      = hit,
		tip      = ui_hit_intern(tip),
		tip_keys = ui_hit_intern(tip_keys),
		pane_id  = pane_id,
	})
}

// Looks up the top-most registered element under the current pointer.
ui_hit_lookup :: proc() -> Hit {
	fp := hit_pane()
	fp_id: u64 = fp != nil ? fp.id : 0
	for i := len(ui_hits) - 1; i >= 0; i -= 1 {
		e := ui_hits[i]
		if e.pane_id != 0 {
			if fp == nil || e.pane_id != fp_id do continue
			if pane_inside(fp, e.id, app.pointer.x, app.pointer.y) do return e.hit
		} else {
			if clay.PointerOver(e.id) do return e.hit
		}
	}
	return nil
}

// Looks up a tooltip registered via ui_hit_reg for `h`.
ui_tip_lookup :: proc(h: Hit) -> (label, keys: string, ok: bool) {
	if h == nil do return "", "", false
	for i := len(ui_hits) - 1; i >= 0; i -= 1 {
		e := ui_hits[i]
		if e.hit == h && e.tip != "" do return e.tip, e.tip_keys, true
	}
	return "", "", false
}

// Registers items for an overflow `…` menu keyed by `menu_key` (cleared every layout).
ui_overflow_reg :: proc(menu_key: u32, items: []UI_Overflow_Item) {
	heap := runtime.heap_allocator()
	if ui_overflow_menus == nil do ui_overflow_menus = make(map[u32][dynamic]UI_Overflow_Item, 8, heap)
	list := ui_overflow_menus[menu_key]
	if list.allocator.procedure == nil do list = make([dynamic]UI_Overflow_Item, 0, len(items), heap)
	clear(&list)
	for it in items {
		append(&list, UI_Overflow_Item{
			label    = ui_hit_intern(it.label),
			hit      = it.hit,
			disabled = it.disabled,
			pane_id  = it.pane_id,
		})
	}
	ui_overflow_menus[menu_key] = list
}

ui_overflow_get :: proc(menu_key: u32) -> []UI_Overflow_Item {
	if list, ok := ui_overflow_menus[menu_key]; ok do return list[:]
	return nil
}

// ---- explicit text helpers & token wrapping ----

// Single-line text config (wrapMode = .None). Pair with clip() or a horizontal-clip leaf box.
txt_single :: proc(col: core.Rgba, weight: u16 = WEIGHT_REGULAR) -> clay.TextElementConfig {
	return {textColor = cc(col), fontId = weight, wrapMode = .None}
}

// Multi-line wrapping text config. Default `.Newlines` pairs with wrap_clip(); use `.Words` with wrap_long_tokens().
txt_wrap :: proc(col: core.Rgba, weight: u16 = WEIGHT_REGULAR, mode: clay.TextWrapMode = .Newlines, align: clay.TextAlignment = .Left) -> clay.TextElementConfig {
	return {textColor = cc(col), fontId = weight, wrapMode = mode, textAlignment = align}
}

// Inserts line breaks into unbroken tokens (long paths, URLs, slugs, hashes) wider than `max_w`
// so Clay's `.Words` wrapping keeps text inside its card/column instead of overflowing horizontally.
wrap_long_tokens :: proc(s: string, max_w: f32, font_id: u16 = FONT_UI) -> string {
	if s == "" || max_w <= px(32) do return s
	limit := max(max_w - px(8), px(32))
	if text_w(s, font_id) <= limit do return s
	b := strings.builder_make(0, len(s) + 16, context.temp_allocator)
	i := 0
	for i < len(s) {
		if s[i] == ' ' || s[i] == '\n' || s[i] == '\t' {
			strings.write_byte(&b, s[i])
			i += 1
			continue
		}
		start := i
		for i < len(s) && s[i] != ' ' && s[i] != '\n' && s[i] != '\t' do i += 1
		word := s[start:i]
		if text_w(word, font_id) <= limit {
			strings.write_string(&b, word)
			continue
		}
		rem := word
		for len(rem) > 0 {
			if text_w(rem, font_id) <= limit {
				strings.write_string(&b, rem)
				break
			}
			lo, hi := 0, len(rem)
			best := 0
			for lo <= hi {
				mid := (lo + hi) / 2
				for mid > 0 && mid < len(rem) && (rem[mid] & 0xc0) == 0x80 do mid -= 1
				if mid == 0 {
					_, sz := utf8.decode_rune_in_string(rem)
					best = max(1, sz)
					break
				}
				if text_w(rem[:mid], font_id) <= limit {
					best = mid
					lo = mid + 1
				} else {
					hi = mid - 1
				}
			}
			if best <= 0 {
				_, sz := utf8.decode_rune_in_string(rem)
				best = max(1, sz)
			}
			strings.write_string(&b, rem[:best])
			rem = rem[best:]
			if len(rem) > 0 do strings.write_byte(&b, '\n')
		}
	}
	return strings.to_string(b)
}

// ---- buttons, badges, cards, section headers, errors ----

UI_Button_Variant :: enum u8 {
	Primary,
	Secondary,
	Ghost,
	Danger,
	Chip,
}

ui_button_font :: proc(variant: UI_Button_Variant, small: bool) -> u16 {
	if small || variant == .Chip {
		return variant == .Primary ? (FONT_UI_SMALL | WEIGHT_BOLD) : FONT_UI_SMALL
	}
	return variant == .Primary ? WEIGHT_BOLD : WEIGHT_REGULAR
}

ui_button_pad_x :: proc(variant: UI_Button_Variant, small: bool) -> f32 {
	if variant == .Chip do return CHIP_PAD
	if small do return SP_2
	return SP_3
}

ui_button_h :: proc(variant: UI_Button_Variant, small: bool) -> f32 {
	if variant == .Chip do return small ? CHIP_SMALL_H : CHIP_H
	if small do return SEGMENT_H
	return BUTTON_H
}

ui_button_w :: proc(label: string, variant: UI_Button_Variant = .Secondary, small := false, keys := "") -> f32 {
	font := ui_button_font(variant, small)
	pad_x := ui_button_pad_x(variant, small)
	w := text_w(label, font) + px(2 * pad_x)
	if keys != "" do w += px(SP_2) + text_w(keys, FONT_UI_SMALL)
	return w
}

ui_button :: proc(
	id: clay.ElementId,
	label: string,
	variant: UI_Button_Variant = .Secondary,
	hovered := false,
	selected := false,
	disabled := false,
	small := false,
	keys := "",
	hit: Hit = nil,
	tip := "",
	tip_keys := "",
	pane_id: u64 = 0,
	fixed_w: f32 = 0,
	max_w: f32 = 0,
) {
	th := theme()
	font := ui_button_font(variant, small)
	pad_x := ui_button_pad_x(variant, small)
	h_px := px(ui_button_h(variant, small))
	radius := variant == .Chip ? h_px * 0.5 : px(small ? RADIUS_SM : RADIUS_MD)
	h := disabled ? f32(0) : fade(id, 0, hovered ? 1 : 0, DUR_HOVER)

	bg: clay.Color
	fg := th.text
	border_col: core.Rgba
	has_border := false

	switch variant {
	case .Primary:
		bg = cc(mix(th.accent, th.text, h * TINT_PRIMARY_HOVER))
		fg = th.text_on_accent
		if disabled {
			bg = cc(with_alpha(th.accent, DISABLED_ALPHA))
			fg = with_alpha(th.text_on_accent, 0.8)
		}
	case .Secondary:
		bg = cc(mix(th.bg_elevated, th.text, TINT_BUTTON + h * (TINT_BUTTON_HOVER - TINT_BUTTON)))
		fg = disabled ? with_alpha(th.text_muted, DISABLED_ALPHA) : th.text
	case .Ghost:
		bg = h > 0.01 ? cc(with_alpha(th.text, h * TINT_BUTTON_HOVER)) : {}
		fg = disabled ? with_alpha(th.text_muted, DISABLED_ALPHA) : mix(th.text_secondary, th.text, h)
	case .Danger:
		alpha := disabled ? f32(0.08) : (0.14 + h * 0.12)
		bg = cc(with_alpha(th.error, alpha))
		fg = disabled ? with_alpha(th.error, DISABLED_ALPHA) : th.error
		border_col = with_alpha(th.error, disabled ? 0.25 : 0.45)
		has_border = true
	case .Chip:
		if selected {
			bg = cc(mix(th.accent, th.text, h * TINT_PRIMARY_HOVER))
			fg = th.text_on_accent
		} else {
			bg = cc(mix(th.bg_elevated, th.text, TINT_BUTTON + h * (TINT_BUTTON_HOVER - TINT_BUTTON)))
			fg = disabled ? with_alpha(th.text_muted, DISABLED_ALPHA) : mix(th.text_secondary, th.text, h)
			border_col = th.border
			has_border = true
		}
	}

	shown := label
	if max_w > 0 {
		room := max(max_w - px(2 * pad_x) - (keys != "" ? px(SP_2) + text_w(keys, FONT_UI_SMALL) : 0), text_w("…", font))
		shown = clip(label, room, font)
	}
	w := fixed_w > 0 ? fixed_w : ui_button_w(shown, variant, small, keys)
	if max_w > 0 && fixed_w == 0 do w = min(w, max_w)

	if hit != nil && !disabled do ui_hit_reg(id, hit, tip, tip_keys, pane_id)

	decl := clay.ElementDeclaration{
		layout = {
			sizing         = {clay.SizingFixed(w), clay.SizingFixed(h_px)},
			padding        = {pu(pad_x), pu(pad_x), 0, 0},
			childAlignment = {x = .Center, y = .Center},
		},
		backgroundColor = bg,
		cornerRadius    = clay.CornerRadiusAll(radius),
		clip            = {horizontal = true},
	}
	if has_border {
		decl.border = {color = cc(border_col), width = clay.BorderOutside(pu(core.BORDER_W))}
	}
	if clay.UI(id)(decl) {
		clay.TextDynamic(shown, txt_single(fg, font))
		if keys != "" {
			if clay.UI()({layout = {sizing = {clay.SizingFixed(px(SP_2)), clay.SizingFit()}}}) {}
			clay.TextDynamic(keys, txt_single(with_alpha(fg, KEYS_ALPHA), FONT_UI_SMALL))
		}
	}
}

ui_badge_w :: proc(label: string, max_w: f32 = 0, bold := false) -> f32 {
	font: u16 = bold ? (FONT_UI_SMALL | WEIGHT_BOLD) : FONT_UI_SMALL
	w := text_w(label, font) + px(2 * (SP_1 + 2))
	return max_w > 0 ? min(w, max_w) : w
}

ui_badge :: proc(label: string, col: core.Rgba, max_w: f32 = 0, bg_alpha: f32 = 0.16, bold := false, bordered := false) {
	if label == "" do return
	font: u16 = bold ? (FONT_UI_SMALL | WEIGHT_BOLD) : FONT_UI_SMALL
	pad_x := f32(SP_1 + 2)
	shown := label
	if max_w > 0 {
		room := max(max_w - px(2 * pad_x), text_w("…", font))
		shown = clip(label, room, font)
	}
	w := text_w(shown, font) + px(2 * pad_x)
	decl := clay.ElementDeclaration{
		layout = {
			sizing         = {clay.SizingFixed(w), clay.SizingFixed(px(18))},
			padding        = {pu(pad_x), pu(pad_x), 0, 0},
			childAlignment = {x = .Center, y = .Center},
		},
		backgroundColor = cc(with_alpha(col, bg_alpha)),
		cornerRadius    = clay.CornerRadiusAll(px(RADIUS_SM)),
		clip            = {horizontal = true},
	}
	if bordered {
		decl.border = {color = cc(with_alpha(col, 0.45)), width = clay.BorderOutside(pu(core.BORDER_W))}
	}
	if clay.UI()(decl) {
		clay.TextDynamic(shown, txt_single(col, font))
	}
}

ui_card_cfg :: proc(pad: f32 = SP_3, gap_v: f32 = SP_2, bg: core.Rgba = {}, width: f32 = 0, border_col: core.Rgba = {}) -> clay.ElementDeclaration {
	th := theme()
	fill := bg != {} ? bg : th.bg_panel
	bcol := border_col != {} ? border_col : th.border
	return {
		layout = {
			sizing          = {width > 0 ? clay.SizingFixed(width) : clay.SizingGrow(), clay.SizingFit()},
			layoutDirection = .TopToBottom,
			padding         = clay.PaddingAll(pu(pad)),
			childGap        = pu(gap_v),
		},
		backgroundColor = cc(fill),
		cornerRadius    = clay.CornerRadiusAll(px(RADIUS_MD)),
		border          = {color = cc(bcol), width = clay.BorderOutside(pu(core.BORDER_W))},
	}
}

// Convenience wrapper returning a Clay card scope for `if ui_card(id, ...) { ... }`.
// Uses Clay's open/close pattern via clay.UI(id)(ui_card_cfg(...)) in callers or ui_card_cfg directly.
ui_card :: proc(id: clay.ElementId, pad: f32 = SP_3, gap_v: f32 = SP_2, bg: core.Rgba = {}, width: f32 = 0, border_col: core.Rgba = {}) -> clay.ElementDeclaration {
	_ = id
	return ui_card_cfg(pad, gap_v, bg, width, border_col)
}

ui_section_header :: proc(title: string, width: f32, right_meta := "", count: int = -1) {
	th := theme()
	left_s := count >= 0 ? fmt.tprintf("%s (%d)", title, count) : title
	if clay.UI()({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit({min = px(HEADER_H - SP_1)})}, childGap = pu(SP_2), childAlignment = {y = .Center}},
	}) {
		if right_meta != "" {
			rw := min(text_w(right_meta, FONT_UI_SMALL), width * 0.45)
			lw := max(f32(0), width - rw - px(SP_2))
			clay.TextDynamic(clip(left_s, lw, FONT_UI_SMALL | WEIGHT_HEADER), txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
			spacer()
			clay.TextDynamic(clip(right_meta, rw, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		} else {
			clay.TextDynamic(clip(left_s, max(width, px(24)), FONT_UI_SMALL | WEIGHT_HEADER), txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
		}
	}
}

ui_err_line :: proc(msg: string, width: f32, max_lines := 3) {
	if msg == "" do return
	th := theme()
	wrapped, _ := wrap_clip(msg, max(width, px(40)), max_lines, FONT_UI_SMALL)
	if wrapped == "" do return
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
		clay.TextDynamic(wrapped, txt_wrap(th.error, FONT_UI_SMALL))
	}
}

// ---- greedy horizontal flow-wrap rows ----

// Computes greedy horizontal wrap ranges [start, end) for items with pixel widths `widths`
// inside `max_w` pixels with `gap_x` pixels between items. Always places >= 1 item per row.
ui_flow_rows :: proc(widths: []f32, max_w: f32, gap_x: f32) -> [][2]int {
	if len(widths) == 0 do return nil
	rows := make([dynamic][2]int, 0, 4, context.temp_allocator)
	start := 0
	x: f32 = 0
	for w, i in widths {
		need := i > start ? gap_x + w : w
		if i > start && x + need > max_w + 0.5 {
			append(&rows, [2]int{start, i})
			start = i
			x = w
		} else {
			x += need
		}
	}
	append(&rows, [2]int{start, len(widths)})
	return rows[:]
}

UI_Flow_Item :: struct {
	id:        clay.ElementId,
	label:     string,
	variant:   UI_Button_Variant,
	hovered:   bool,
	selected:  bool,
	disabled:  bool,
	small:     bool,
	hit:       Hit,
	tip:       string,
	badge_col: core.Rgba, // non-zero: render as ui_badge instead of ui_button
	fixed_w:   f32,
}

// Lays out homogeneous or mixed button/badge items across as many horizontal rows as needed
// to stay strictly within `max_w` (framebuffer px).
ui_flow_row :: proc(items: []UI_Flow_Item, max_w: f32, gap_x: f32 = SP_1, gap_y: f32 = SP_1, prefix := "", prefix_font: u16 = FONT_UI_SMALL) {
	if len(items) == 0 && prefix == "" do return
	th := theme()
	gx := px(gap_x)
	limit := max(max_w, px(60))
	n := len(items) + (prefix != "" ? 1 : 0)
	widths := make([]f32, n, context.temp_allocator)
	off := 0
	if prefix != "" {
		widths[0] = min(text_w(prefix, prefix_font), limit)
		off = 1
	}
	for it, i in items {
		w: f32
		if it.fixed_w > 0 {
			w = min(it.fixed_w, limit)
		} else if it.badge_col != {} {
			w = ui_badge_w(it.label, limit)
		} else {
			w = min(ui_button_w(it.label, it.variant, it.small), limit)
		}
		widths[off + i] = w
	}
	ranges := ui_flow_rows(widths, limit, gx)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(gap_y)}}) {
		for r in ranges {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(gap_x), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					if prefix != "" && idx == 0 {
						clay.TextDynamic(clip(prefix, limit, prefix_font), txt_single(th.text_muted, prefix_font))
						continue
					}
					it := items[idx - off]
					if it.badge_col != {} {
						ui_badge(it.label, it.badge_col, max_w = limit)
					} else {
						ui_button(
							id       = it.id,
							label    = it.label,
							variant  = it.variant,
							hovered  = it.hovered,
							selected = it.selected,
							disabled = it.disabled,
							small    = it.small,
							hit      = it.hit,
							tip      = it.tip,
							fixed_w  = it.fixed_w,
							max_w    = limit,
						)
					}
				}
			}
		}
	}
}

// ---- shared overflow-safe banner ----

UI_Banner_Action :: struct {
	id:          clay.ElementId,
	label:       string,
	short_label: string, // optional compact label used when tight before collapsing
	hit:         Hit,
	tip:         string,
	primary:     bool,
	disabled:    bool,
}

UI_Banner_Cfg :: struct {
	id:          clay.ElementId,
	dot_col:     core.Rgba,
	has_dot:     bool,
	badge:       string,
	badge_col:   core.Rgba,
	badge_max_w: f32, // logical px, default 120
	msg:         string,
	msg_col:     core.Rgba,
	msg_id:      clay.ElementId, // optional id for text wrapper (e.g. cm_message)
	bg_col:      core.Rgba,
	border_col:  core.Rgba,
	font:        u16,
	max_lines:   int, // default 2
	min_h:       f32, // logical px, default BAR_H
	width:       f32, // framebuffer px (centre_width() or pane_width())
	use_bar_w:   bool, // true for pane-scoped bars (uses bar_w() instead of SizingGrow())
	pane_id:     u64, // >0 for pane-scoped bars
	bar_hit:     Hit, // optional whole-bar click hit (e.g. mod hint bars)
	actions:     []UI_Banner_Action,
}

// Shared banner bar modelled on confirm_bar:
// - Wrapped text in a SizingGrow() box via wrap_clip(..., max_lines) with NO px(80) floor.
// - Fixed-width buttons that never shrink below their labels.
// - When tight, applies short_label variants, then collapses secondary buttons into a `…` overflow menu.
ui_banner :: proc(cfg: UI_Banner_Cfg) {
	th := theme()
	max_lines := cfg.max_lines > 0 ? cfg.max_lines : 2
	min_h := cfg.min_h > 0 ? cfg.min_h : BAR_H
	font := cfg.font
	msg_col := cfg.msg_col != {} ? cfg.msg_col : th.text
	bg_col := cfg.bg_col != {} ? cfg.bg_col : th.bg_elevated
	border_col := cfg.border_col != {} ? cfg.border_col : th.border
	badge_max := px(cfg.badge_max_w > 0 ? cfg.badge_max_w : 120)
	bar_total_w := max(cfg.width, px(120))
	pad_x := px(TERM_PAD)
	gap_x := px(SP_2)

	// Measure left-side fixed chrome (dot, badge).
	fixed_left := 2 * pad_x
	if cfg.has_dot do fixed_left += px(DOT) + gap_x
	badge_shown := ""
	if cfg.badge != "" {
		badge_shown = clip(cfg.badge, badge_max, FONT_UI_SMALL)
		fixed_left += text_w(badge_shown, FONT_UI_SMALL) + gap_x
	}

	// Determine which actions stay inline vs collapse into `…`.
	n_act := len(cfg.actions)
	labels := make([]string, n_act, context.temp_allocator)
	widths := make([]f32, n_act, context.temp_allocator)
	visible := make([]bool, n_act, context.temp_allocator)
	for a, i in cfg.actions {
		labels[i] = a.label
		widths[i] = ui_button_w(labels[i], a.primary ? .Primary : .Secondary)
		visible[i] = true
	}

	min_text_room := min(px(120), max(bar_total_w * 0.28, px(64)))
	calc_btns_w :: proc(vis: []bool, ws: []f32, gap_x: f32, has_more: bool, more_w: f32) -> f32 {
		tot: f32 = 0
		if has_more do tot += more_w + gap_x
		for v, i in vis {
			if v do tot += ws[i] + gap_x
		}
		return tot
	}
	more_w := ui_button_w("…", .Secondary)

	// Step 1: try short_label if full labels leave less than min_text_room.
	if n_act > 0 && fixed_left + calc_btns_w(visible, widths, gap_x, false, more_w) + min_text_room > bar_total_w {
		for a, i in cfg.actions {
			if a.short_label != "" {
				labels[i] = a.short_label
				widths[i] = ui_button_w(labels[i], a.primary ? .Primary : .Secondary)
			}
		}
	}

	// Step 2: collapse secondary actions into `…` one by one until text has room.
	has_overflow := false
	if n_act > 0 && fixed_left + calc_btns_w(visible, widths, gap_x, false, more_w) + min_text_room > bar_total_w {
		for i := 0; i < n_act; i += 1 {
			if cfg.actions[i].primary do continue
			visible[i] = false
			has_overflow = true
			if fixed_left + calc_btns_w(visible, widths, gap_x, has_overflow, more_w) + min_text_room <= bar_total_w {
				break
			}
		}
	}

	// Step 3: if a single primary button is STILL too wide for the bar, cap its width safely.
	btns_w := calc_btns_w(visible, widths, gap_x, has_overflow, more_w)
	avail_for_btns := max(bar_total_w - fixed_left - px(48), px(64))
	if btns_w > avail_for_btns {
		// Find total visible count and cap oversized buttons.
		for a, i in cfg.actions {
			if !visible[i] do continue
			if widths[i] > avail_for_btns - (has_overflow ? more_w + gap_x : 0) {
				cap_w := max(avail_for_btns - (has_overflow ? more_w + gap_x : 0) - gap_x, px(56))
				font_btn := ui_button_font(a.primary ? .Primary : .Secondary, false)
				labels[i] = clip(labels[i], max(cap_w - px(2 * SP_3), text_w("…", font_btn)), font_btn)
				widths[i] = ui_button_w(labels[i], a.primary ? .Primary : .Secondary)
			}
		}
		btns_w = calc_btns_w(visible, widths, gap_x, has_overflow, more_w)
	}

	// Register overflow menu items if any secondary buttons collapsed.
	if has_overflow {
		ov_items := make([dynamic]UI_Overflow_Item, 0, n_act, context.temp_allocator)
		for a, i in cfg.actions {
			if visible[i] do continue
			append(&ov_items, UI_Overflow_Item{
				label    = a.label,
				hit      = a.hit,
				disabled = a.disabled,
				pane_id  = cfg.pane_id,
			})
		}
		ui_overflow_reg(cfg.id.id, ov_items[:])
	}

	// Wrap message into exact remaining width (no px(80) floor!).
	text_room := max(f32(0), bar_total_w - fixed_left - btns_w)
	wrapped, n_lines := wrap_clip(cfg.msg, text_room, max_lines, font)
	kind, _ := font_id_split(font)
	bar_h := max(px(min_h), f32(max(n_lines, 1)) * text_line_height(kind) + px(2 * SP_2))
	sizing_w := cfg.use_bar_w ? bar_w() : clay.SizingGrow()

	if cfg.bar_hit != nil do ui_hit_reg(cfg.id, cfg.bar_hit, pane_id = cfg.pane_id)

	if clay.UI(cfg.id)({
		clip = {horizontal = true},
		layout = {
			sizing         = {sizing_w, clay.SizingFixed(bar_h)},
			padding        = {pu(TERM_PAD), pu(TERM_PAD), 0, 0},
			childGap       = pu(SP_2),
			childAlignment = {y = .Center},
		},
		backgroundColor = cc(bg_col),
		border          = {color = cc(border_col), width = {bottom = pu(core.BORDER_W)}},
	}) {
		if cfg.has_dot do dot(cfg.dot_col)
		if badge_shown != "" {
			bcol := cfg.badge_col != {} ? cfg.badge_col : th.accent
			clay.TextDynamic(badge_shown, txt_single(bcol, FONT_UI_SMALL))
		}
		if cfg.msg_id.id != 0 {
			if clay.UI(cfg.msg_id)({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
				if wrapped != "" do clay.TextDynamic(wrapped, txt_wrap(msg_col, font))
			}
		} else {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
				if wrapped != "" do clay.TextDynamic(wrapped, txt_wrap(msg_col, font))
			}
		}
		if has_overflow {
			ov_id := clay.ID("banner_ov", cfg.id.id)
			ov_hit := Hit(Hit_Overflow(cfg.id.id))
			ui_button(
				id      = ov_id,
				label   = "…",
				variant = .Secondary,
				hovered = ui_hover == ov_hit,
				hit     = ov_hit,
				tip     = "More actions",
				pane_id = cfg.pane_id,
				fixed_w = more_w,
			)
		}
		for a, i in cfg.actions {
			if !visible[i] do continue
			ui_button(
				id       = a.id,
				label    = labels[i],
				variant  = a.primary ? .Primary : .Secondary,
				hovered  = a.hit != nil && ui_hover == a.hit,
				disabled = a.disabled,
				hit      = a.hit,
				tip      = a.tip,
				pane_id  = cfg.pane_id,
				fixed_w  = widths[i],
			)
		}
	}
}

// ---- centered wrapped empty / status placeholder ----

ui_placeholder :: proc(title, body: string, width: f32, max_lines := 4) {
	th := theme()
	room := max(width - px(2 * SP_6), px(40))
	if title != "" {
		t_wrap, _ := wrap_clip(title, room, 2, WEIGHT_REGULAR)
		if clay.UI()({layout = {sizing = {clay.SizingFit({max = room}), clay.SizingFit()}, childAlignment = {x = .Center}}}) {
			clay.TextDynamic(t_wrap, txt_wrap(th.text_secondary, WEIGHT_REGULAR, .Newlines, .Center))
		}
	}
	if body != "" {
		b_wrap, _ := wrap_clip(body, room, max_lines, WEIGHT_REGULAR)
		if clay.UI()({layout = {sizing = {clay.SizingFit({max = room}), clay.SizingFit()}, childAlignment = {x = .Center}}}) {
			clay.TextDynamic(b_wrap, txt_wrap(th.text_muted, WEIGHT_REGULAR, .Newlines, .Center))
		}
	}
}

// ---- clipped, caret-scrolling single-line text input ----

// Updates `f.scroll_x` so the caret stays inside a viewport `inner_w` px wide.
ui_text_input_sync_scroll :: proc(f: ^Text_Field, inner_w: f32, focused: bool, weight: u16 = WEIGHT_REGULAR) {
	if !focused || inner_w <= px(8) {
		f.scroll_x = 0
		return
	}
	shown, mlo, mhi := tf_display(f, ime.marked)
	caret_off := ime.marked != "" ? mlo + clamp(ime.caret, 0, mhi - mlo) : clamp(f.cursor, 0, len(shown))
	caret_x := text_w(shown[:caret_off], weight)
	total_w := text_w(shown, weight)
	margin := px(CARET_W + 4)
	if caret_x - f.scroll_x > inner_w - margin {
		f.scroll_x = caret_x - (inner_w - margin)
	}
	if caret_x - f.scroll_x < 0 {
		f.scroll_x = max(f32(0), caret_x - px(SP_2))
	}
	max_scroll := max(f32(0), total_w - inner_w + margin)
	f.scroll_x = clamp(f.scroll_x, 0, max_scroll)
}

UI_Text_Input_Cfg :: struct {
	box_id:      clay.ElementId,
	text_id:     clay.ElementId,
	field:       ^Text_Field,
	placeholder: string,
	focused:     bool,
	width:       f32, // 0 = SizingGrow()
	height:      f32, // logical px, default FIELD_H
	pad_l:       f32, // logical px, default SP_2
	pad_r:       f32, // logical px, default SP_2
	radius:      f32, // logical px, default RADIUS_MD
	bg:          core.Rgba,
	border_col:  core.Rgba,
	err:         bool,
	weight:      u16,
	lead_icon:   core.Icon,
	show_clear:  bool,
	clear_id:    clay.ElementId,
	clear_hit:   Hit,
}

// Clipped single-line text input with caret-following horizontal scroll.
// Caret and selection rects are intersected with `box_id` in ui_draw_field_cursor().
ui_text_input :: proc(cfg: UI_Text_Input_Cfg) {
	th := theme()
	h := cfg.height > 0 ? cfg.height : FIELD_H
	pad_l := cfg.pad_l > 0 ? cfg.pad_l : SP_2
	pad_r := cfg.pad_r > 0 ? cfg.pad_r : SP_2
	radius := cfg.radius > 0 ? cfg.radius : RADIUS_MD
	bg := cfg.bg != {} ? cfg.bg : th.bg_field
	bcol := cfg.border_col
	if bcol == {} {
		if cfg.err do bcol = th.error
		else if cfg.focused do bcol = th.accent
		else do bcol = th.border
	}
	border_w := f32(cfg.focused || cfg.err ? FOCUS_RING_W : core.BORDER_W)
	weight := cfg.weight

	// Estimate viewport width for scroll tracking and placeholder clipping.
	est_box_w := cfg.width
	if est_box_w <= 0 {
		if d := clay.GetElementData(cfg.box_id); d.found && d.boundingBox.width > 0 {
			est_box_w = d.boundingBox.width
		} else {
			est_box_w = px(200)
		}
	}
	extra_w: f32 = 0
	if cfg.lead_icon != .None do extra_w += px(ICON_SIZE_SM + SP_1)
	if cfg.show_clear do extra_w += px(ROW_BUTTON + SP_1)
	inner_w := max(est_box_w - px(pad_l + pad_r) - extra_w, px(24))

	ui_text_input_sync_scroll(cfg.field, inner_w, cfg.focused, weight)

	sizing_w := cfg.width > 0 ? clay.SizingFixed(cfg.width) : clay.SizingGrow()
	if clay.UI(cfg.box_id)({
		layout = {
			sizing         = {sizing_w, clay.SizingFixed(px(h))},
			padding        = {pu(pad_l), pu(pad_r), 0, 0},
			childGap       = pu(SP_1),
			childAlignment = {y = .Center},
		},
		backgroundColor = cc(bg),
		cornerRadius    = clay.CornerRadiusAll(px(radius)),
		border          = {color = cc(bcol), width = clay.BorderOutside(pu(border_w))},
	}) {
		if cfg.lead_icon != .None do icon(cfg.lead_icon, th.text_muted, ICON_SIZE_SM)
		// Single-line leaf clip container with horizontal scroll offset.
		clip_id := clay.ID("ui_in_clip", cfg.text_id.id)
		ui_hscroll_clip_reg(clip_id)
		if clay.UI(clip_id)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childAlignment = {y = .Center}},
			clip   = {horizontal = true, childOffset = {-cfg.field.scroll_x, 0}},
		}) {
			shown, _, _ := tf_display(cfg.field, cfg.focused ? ime.marked : "")
			if clay.UI(cfg.text_id)({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
				if shown == "" && cfg.placeholder != "" {
					clay.TextDynamic(clip(cfg.placeholder, inner_w, weight), txt_single(th.text_muted, weight))
				} else {
					clay.TextDynamic(shown, txt_single(th.text, weight))
				}
			}
		}
		if cfg.show_clear {
			chov := cfg.clear_hit != nil && ui_hover == cfg.clear_hit
			cbg, _ := overlay(cfg.clear_id, false, chov)
			if cfg.clear_hit != nil do ui_hit_reg(cfg.clear_id, cfg.clear_hit, tip = "Clear")
			if clay.UI(cfg.clear_id)({
				layout = {sizing = {clay.SizingFixed(px(ROW_BUTTON)), clay.SizingFixed(px(ROW_BUTTON))}, childAlignment = {x = .Center, y = .Center}},
				backgroundColor = cbg,
				cornerRadius    = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				icon(.Close, chov ? th.text : th.text_muted, ICON_SIZE_SM)
			}
		}
	}
}

// Inline clipped single-line text viewport (for fields that already draw their own outer border/chrome).
ui_text_input_inner :: proc(text_id: clay.ElementId, f: ^Text_Field, placeholder: string, focused: bool, inner_w: f32, weight: u16 = WEIGHT_REGULAR) {
	th := theme()
	w := max(inner_w, px(24))
	ui_text_input_sync_scroll(f, w, focused, weight)
	clip_id := clay.ID("ui_in_clip", text_id.id)
	ui_hscroll_clip_reg(clip_id)
	if clay.UI(clip_id)({
		layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childAlignment = {y = .Center}},
		clip   = {horizontal = true, childOffset = {-f.scroll_x, 0}},
	}) {
		shown, _, _ := tf_display(f, focused ? ime.marked : "")
		if clay.UI(text_id)({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
			if shown == "" && placeholder != "" {
				clay.TextDynamic(clip(placeholder, w, weight), txt_single(th.text_muted, weight))
			} else {
				clay.TextDynamic(shown, txt_single(th.text, weight))
			}
		}
	}
}
