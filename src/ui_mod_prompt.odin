package main

// Bounded modal prompt overlay for `mod_ui_prompt` (deck.ui.input / deck.ui.pick).
// Reads `state.mod_prompt` and submits `core.Mod_UI_Prompt_Reply` on Enter/click or Esc.
// A protected host overlay (ui.odin ui_bridge_host_overlays): the mod asks, the user answers here,
// never in the mod's own UI. Long `.Pick` lists (>= MOD_PROMPT_SEARCH_MIN) show a sticky filter
// (every word of it, case-insensitive) and virtualize rows with core.files_visible.

import "core:fmt"
import "core:strings"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

MOD_PROMPT_ROW_H :: MENU_ROW_H
MOD_PROMPT_SEARCH_MIN :: 8 // a pick list this long gets a filter
MOD_PROMPT_SEARCH_H :: 28

// A pick list's row that matches the filter: its index in the items.
Mod_Prompt_Match :: struct {
	index: int,
}

Mod_Prompt_UI :: struct {
	last_req:  u64,
	field:     Text_Field, // .Input text buffer
	filter:    Text_Field, // .Pick fuzzy search filter (shown when len(items) >= 8)
	selected:  int,        // selected index in filtered list
	scroll:    f32,        // logical px vertical scroll offset for .Pick
	view_h:    f32,        // logical px list viewport height from last layout
	first_vis: int,        // [first_vis, last_vis) drawn in last layout
	last_vis:  int,
}

mod_prompt_ui: Mod_Prompt_UI

mod_prompt_open :: proc() -> bool {
	return state.mod_prompt.kind != .None && state.mod_prompt.request_id != 0
}

mod_prompt_pick_searchable :: proc() -> bool {
	return mod_prompt_open() && state.mod_prompt.kind == .Pick && len(state.mod_prompt.items) >= MOD_PROMPT_SEARCH_MIN
}

mod_prompt_sync :: proc() {
	if !mod_prompt_open() do return
	if mod_prompt_ui.last_req != state.mod_prompt.request_id {
		mod_prompt_ui.last_req = state.mod_prompt.request_id
		tf_set(&mod_prompt_ui.field, "")
		mod_prompt_ui.field.scroll_x = 0
		tf_set(&mod_prompt_ui.filter, "")
		mod_prompt_ui.filter.scroll_x = 0
		mod_prompt_ui.selected = 0
		mod_prompt_ui.scroll = 0
		mod_prompt_ui.view_h = 260
		mod_prompt_ui.first_vis = 0
		mod_prompt_ui.last_vis = 0
	}
}

// The items every word of the filter is in (any case), in their order (temp).
@(private = "file")
mod_prompt_filtered :: proc() -> []Mod_Prompt_Match {
	q := mod_prompt_pick_searchable() ? strings.to_lower(tf_text(&mod_prompt_ui.filter), context.temp_allocator) : ""
	words := strings.fields(q, context.temp_allocator)
	out := make([dynamic]Mod_Prompt_Match, context.temp_allocator)
	outer: for item, i in state.mod_prompt.items {
		low := strings.to_lower(item, context.temp_allocator)
		for w in words do if !strings.contains(low, w) do continue outer
		append(&out, Mod_Prompt_Match{i})
	}
	return out[:]
}

// The weight the focused field's text is drawn in (ui_draw_field_cursor).
mod_prompt_field_weight :: proc() -> u16 {
	return state.mod_prompt.kind == .Pick ? FONT_UI_SMALL : WEIGHT_REGULAR
}

@(private = "file")
mod_prompt_keep_visible :: proc(n: int) {
	if n <= 0 {
		mod_prompt_ui.selected = 0
		mod_prompt_ui.scroll = 0
		return
	}
	mod_prompt_ui.selected = clamp(mod_prompt_ui.selected, 0, n - 1)
	vh := mod_prompt_ui.view_h > 0 ? mod_prompt_ui.view_h : 260
	rh := f32(MOD_PROMPT_ROW_H)
	top := f32(mod_prompt_ui.selected) * rh
	bot := top + rh
	if top < mod_prompt_ui.scroll do mod_prompt_ui.scroll = top
	else if bot > mod_prompt_ui.scroll + vh do mod_prompt_ui.scroll = bot - vh
	_, _, clamped := core.files_visible(n, mod_prompt_ui.scroll, vh, rh)
	mod_prompt_ui.scroll = clamped
}

mod_prompt_submit :: proc(accepted: bool, value := "") {
	if !mod_prompt_open() do return
	ui_do(core.Mod_UI_Prompt_Reply{
		request_id = state.mod_prompt.request_id,
		accepted   = accepted,
		value      = value,
	})
}

mod_prompt_event :: proc(e: ^sapp.Event) -> bool {
	if !mod_prompt_open() do return false
	mod_prompt_sync()
	cmd := e.modifiers & sapp.MODIFIER_SUPER != 0
	shift := e.modifiers & sapp.MODIFIER_SHIFT != 0
	is_input := state.mod_prompt.kind == .Input
	is_pick := state.mod_prompt.kind == .Pick
	pick_search := mod_prompt_pick_searchable()
	active_field: ^Text_Field = is_input ? &mod_prompt_ui.field : (pick_search ? &mod_prompt_ui.filter : nil)

	#partial switch e.type {
	case .KEY_DOWN:
		if cmd {
			app.key_taken = true
			if e.key_code == .Q do return false
			if active_field != nil {
				n := len(active_field.buf)
				#partial switch e.key_code {
				case .UP:   tf_home(active_field, shift)
				case .DOWN: tf_end(active_field, shift)
				case:       _ = tf_edit_key(active_field, e) // ⌘V: .CLIPBOARD_PASTED follows
				}
				if pick_search && (len(active_field.buf) != n || e.key_code == .BACKSPACE) {
					mod_prompt_ui.selected = 0
					mod_prompt_ui.scroll = 0
				}
				app.redraw = true
			}
			return true
		}
		if e.key_code == .ESCAPE {
			app.key_taken = true
			mod_prompt_submit(false)
			return true
		}
		if e.key_code == .ENTER || e.key_code == .KP_ENTER {
			app.key_taken = true
			if is_input {
				mod_prompt_submit(true, tf_text(&mod_prompt_ui.field))
			} else if is_pick {
				ms := mod_prompt_filtered()
				if len(ms) > 0 {
					idx := clamp(mod_prompt_ui.selected, 0, len(ms) - 1)
					mod_prompt_submit(true, state.mod_prompt.items[ms[idx].index])
				}
			}
			return true
		}
		if is_pick {
			ms := mod_prompt_filtered()
			n := len(ms)
			if n > 0 {
				#partial switch e.key_code {
				case .UP:
					app.key_taken = true
					mod_prompt_ui.selected = (mod_prompt_ui.selected + n - 1) % n
					mod_prompt_keep_visible(n)
					app.redraw = true
					return true
				case .DOWN, .TAB:
					app.key_taken = true
					mod_prompt_ui.selected = (mod_prompt_ui.selected + 1) % n
					mod_prompt_keep_visible(n)
					app.redraw = true
					return true
				case .PAGE_UP:
					app.key_taken = true
					page := max(int((mod_prompt_ui.view_h > 0 ? mod_prompt_ui.view_h : 260) / f32(MOD_PROMPT_ROW_H)) - 1, 1)
					mod_prompt_ui.selected = max(0, mod_prompt_ui.selected - page)
					mod_prompt_keep_visible(n)
					app.redraw = true
					return true
				case .PAGE_DOWN:
					app.key_taken = true
					page := max(int((mod_prompt_ui.view_h > 0 ? mod_prompt_ui.view_h : 260) / f32(MOD_PROMPT_ROW_H)) - 1, 1)
					mod_prompt_ui.selected = min(n - 1, mod_prompt_ui.selected + page)
					mod_prompt_keep_visible(n)
					app.redraw = true
					return true
				case .HOME:
					app.key_taken = true
					mod_prompt_ui.selected = 0
					mod_prompt_keep_visible(n)
					app.redraw = true
					return true
				case .END:
					app.key_taken = true
					mod_prompt_ui.selected = n - 1
					mod_prompt_keep_visible(n)
					app.redraw = true
					return true
				}
			}
		}
		if active_field != nil {
			// a pick list's Home and End are its rows' (above)
			if (is_input || (e.key_code != .HOME && e.key_code != .END)) && tf_edit_key(active_field, e) {
				app.key_taken = true
				if pick_search && (e.key_code == .BACKSPACE || e.key_code == .DELETE) {
					mod_prompt_ui.selected = 0
					mod_prompt_ui.scroll = 0
				}
				app.redraw = true
				return true
			}
		} else {
			app.key_taken = true
		}
		return true
	case .CHAR:
		if active_field != nil && !cmd && e.char_code >= 0x20 && e.char_code != 0x7f {
			rb, n := utf8.encode_rune(rune(e.char_code))
			tf_insert(active_field, string(rb[:n]))
			if pick_search {
				mod_prompt_ui.selected = 0
				mod_prompt_ui.scroll = 0
			}
			app.redraw = true
		}
		return true
	case .CLIPBOARD_PASTED:
		if active_field != nil {
			tf_insert(active_field, clipboard_text())
			if pick_search {
				mod_prompt_ui.selected = 0
				mod_prompt_ui.scroll = 0
			}
			app.redraw = true
		}
		return true
	case .MOUSE_SCROLL:
		if is_pick {
			ms := mod_prompt_filtered()
			if len(ms) > 0 {
				delta := -e.scroll_y * MOD_PROMPT_ROW_H
				vh := mod_prompt_ui.view_h > 0 ? mod_prompt_ui.view_h : 260
				_, _, clamped := core.files_visible(len(ms), mod_prompt_ui.scroll + delta, vh, MOD_PROMPT_ROW_H)
				if clamped != mod_prompt_ui.scroll {
					mod_prompt_ui.scroll = clamped
					app.redraw = true
				}
			}
		}
		return true
	case .MOUSE_DOWN:
		if e.mouse_button == .LEFT {
			x, y := e.mouse_x, e.mouse_y
			if inside(clay.ID("mod_prompt_cancel"), x, y) {
				mod_prompt_submit(false)
				return true
			}
			if is_input && inside(clay.ID("mod_prompt_ok"), x, y) {
				mod_prompt_submit(true, tf_text(&mod_prompt_ui.field))
				return true
			}
			if pick_search && tf_text(&mod_prompt_ui.filter) != "" && inside(clay.ID("mod_prompt_filter_clear"), x, y) {
				tf_set(&mod_prompt_ui.filter, "")
				mod_prompt_ui.filter.scroll_x = 0
				mod_prompt_ui.selected = 0
				mod_prompt_ui.scroll = 0
				app.redraw = true
				return true
			}
			if is_pick {
				ms := mod_prompt_filtered()
				lo := clamp(mod_prompt_ui.first_vis, 0, len(ms))
				hi := clamp(mod_prompt_ui.last_vis, lo, len(ms))
				for mi in lo ..< hi {
					if inside(clay.ID("mod_prompt_item", u32(mi)), x, y) {
						mod_prompt_submit(true, state.mod_prompt.items[ms[mi].index])
						return true
					}
				}
			}
		}
		return true
	case .KEY_UP, .MOUSE_UP, .MOUSE_MOVE:
		return true
	}
	return false
}

// The prompt and its scrim in the window below top: the confirmation bar and the quit notice stay
// above it, uncovered and answerable (ui_bridge_host_overlays, main.odin's event).
mod_prompt_layout :: proc(w, h, top: f32) {
	if !mod_prompt_open() do return
	mod_prompt_sync()
	th := theme()
	card_w := min(px(460), max(w - px(32), px(240)))
	max_card_h := max(h - top - px(PALETTE_TOP + SP_4), px(160))
	if clay.UI(clay.ID("mod_prompt_scrim"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(h - top)}, padding = {0, 0, pu(PALETTE_TOP), pu(SP_4)}, childAlignment = {x = .Center}},
		backgroundColor = cc(th.scrim),
		floating = {attachTo = .Root, offset = {0, top}, zIndex = Z_MODAL_PROMPT},
	}) {
		if clay.UI(clay.ID("mod_prompt_overlay"))({
			layout = {
				sizing          = {clay.SizingFixed(card_w), clay.SizingFit({max = max_card_h})},
				padding         = clay.PaddingAll(pu(SP_3)),
				childGap        = pu(SP_2),
				layoutDirection = .TopToBottom,
			},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius    = clay.CornerRadiusAll(px(RADIUS_MD + SP_1)),
			border          = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			inner_w := max(card_w - px(2 * SP_3), px(80))
			hdr := fmt.tprintf("[mod:%s] %s", state.mod_prompt.mod_id, state.mod_prompt.prompt)
			hdr_wrap, _ := wrap_clip(hdr, inner_w, 2, WEIGHT_BOLD)
			clay.TextDynamic(hdr_wrap, txt_wrap(th.text, WEIGHT_BOLD))
			if state.mod_prompt.kind == .Input {
				ph := state.mod_prompt.placeholder != "" ? state.mod_prompt.placeholder : "Type a response…"
				ui_text_input({
					box_id      = clay.ID("mod_prompt_input"),
					text_id     = clay.ID("mod_prompt_field"),
					field       = &mod_prompt_ui.field,
					placeholder = ph,
					focused     = true,
					width       = inner_w,
					height      = 32,
				})
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					spacer()
					ui_button(clay.ID("mod_prompt_cancel"), "Cancel (Esc)", .Secondary, small = true)
					ui_button(clay.ID("mod_prompt_ok"), "OK (Enter)", .Primary, small = true)
				}
			} else {
				searchable := mod_prompt_pick_searchable()
				if searchable {
					ui_text_input({
						box_id      = clay.ID("mod_prompt_filter_box"),
						text_id     = clay.ID("mod_prompt_filter_text"),
						field       = &mod_prompt_ui.filter,
						placeholder = "Filter options…",
						focused     = true,
						width       = inner_w,
						height      = MOD_PROMPT_SEARCH_H,
						radius      = RADIUS_SM,
						bg          = th.bg_field,
						weight      = FONT_UI_SMALL,
						lead_icon   = .Search,
						show_clear  = tf_text(&mod_prompt_ui.filter) != "",
						clear_id    = clay.ID("mod_prompt_filter_clear"),
					})
				}

				ms := mod_prompt_filtered()
				if len(ms) > 0 do mod_prompt_ui.selected = clamp(mod_prompt_ui.selected, 0, len(ms) - 1)
				else do mod_prompt_ui.selected = 0

				dpi := max(app.dpi, f32(1))
				chrome_reserve := searchable ? f32(148) : f32(110)
				max_list_pt := min(f32(320), max(max_card_h / dpi - chrome_reserve, f32(MOD_PROMPT_ROW_H * 2)))
				content_pt := len(ms) > 0 ? f32(len(ms)) * MOD_PROMPT_ROW_H : f32(MOD_PROMPT_ROW_H)
				view_pt := min(content_pt, max_list_pt)
				mod_prompt_ui.view_h = view_pt

				first, last, sc := core.files_visible(len(ms), mod_prompt_ui.scroll, view_pt, MOD_PROMPT_ROW_H)
				mod_prompt_ui.scroll = sc
				mod_prompt_ui.first_vis = first
				mod_prompt_ui.last_vis = last
				offset_pt := sc - f32(first) * MOD_PROMPT_ROW_H
				overflow := content_pt > view_pt + 0.5
				row_w := inner_w
				list_h_px := px(view_pt)

				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(list_h_px)}, childGap = pu(overflow ? 2 : 0)}}) {
					if clay.UI(clay.ID("mod_prompt_list"))({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(list_h_px)}, layoutDirection = .TopToBottom},
						clip   = {vertical = true, childOffset = {0, -px(offset_pt)}},
					}) {
						if len(ms) == 0 {
							if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(MOD_PROMPT_ROW_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}}}) {
								clay.Text("No matching options", txt_single(th.text_muted, FONT_UI_SMALL))
							}
						} else {
							for mi in first ..< last {
								m := ms[mi]
								item := state.mod_prompt.items[m.index]
								sel := mi == mod_prompt_ui.selected
								if clay.UI(clay.ID("mod_prompt_item", u32(mi)))({
									layout          = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(MOD_PROMPT_ROW_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
									backgroundColor = cc(sel ? th.accent : th.bg_field),
									cornerRadius    = clay.CornerRadiusAll(px(RADIUS_SM)),
								}) {
									shown := clip(item, max(row_w - px(2 * SP_2), px(40)), FONT_UI_SMALL)
									clay.TextDynamic(shown, txt_single(sel ? th.text_on_accent : th.text, FONT_UI_SMALL))
								}
							}
						}
					}
				}
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2)}}) {
					spacer()
					ui_button(clay.ID("mod_prompt_cancel"), "Cancel (Esc)", .Secondary, small = true)
				}
			}
		}
	}
}
