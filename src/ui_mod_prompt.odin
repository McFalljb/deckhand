package main

// Bounded modal prompt overlay for `mod_ui_prompt` (deck.ui.input / deck.ui.pick).
// Reads `state.mod_prompt` and submits `core.Mod_UI_Prompt_Reply` on Enter/click or Esc.

import "core:fmt"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

Mod_Prompt_UI :: struct {
	last_req: u64,
	field:    Text_Field,
	selected: int,
}

mod_prompt_ui: Mod_Prompt_UI

mod_prompt_open :: proc() -> bool {
	return state.mod_prompt.kind != .None && state.mod_prompt.request_id != 0
}

@(private = "file")
mod_prompt_sync :: proc() {
	if !mod_prompt_open() do return
	if mod_prompt_ui.last_req != state.mod_prompt.request_id {
		mod_prompt_ui.last_req = state.mod_prompt.request_id
		tf_set(&mod_prompt_ui.field, "")
		mod_prompt_ui.field.scroll_x = 0
		mod_prompt_ui.selected = 0
		scroll_reset(clay.ID("mod_prompt_list"))
		if menu.open do menu_close()
		tip_dismiss()
		set_hover(nil, false)
	}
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
	alt := e.modifiers & sapp.MODIFIER_ALT != 0
	#partial switch e.type {
	case .KEY_DOWN:
		if cmd {
			app.key_taken = true
			if e.key_code == .Q do return false
			if state.mod_prompt.kind == .Input {
				f := &mod_prompt_ui.field
				#partial switch e.key_code {
				case .A:
					tf_select_all(f)
					app.redraw = true
				case .C:
					if s := tf_selected_text(f); s != "" do clipboard_set(s)
				case .X:
					if s := tf_selected_text(f); s != "" {
						clipboard_set(s)
						tf_backspace(f)
						app.redraw = true
					}
				case .V:
					// Sokol delivers .CLIPBOARD_PASTED immediately after ⌘V on macOS.
				case .LEFT, .UP:
					tf_home(f, shift)
					app.redraw = true
				case .RIGHT, .DOWN:
					tf_end(f, shift)
					app.redraw = true
				case .BACKSPACE:
					tf_delete_to_start(f)
					app.redraw = true
				}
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
			if state.mod_prompt.kind == .Input {
				mod_prompt_submit(true, tf_text(&mod_prompt_ui.field))
			} else if len(state.mod_prompt.items) > 0 {
				idx := clamp(mod_prompt_ui.selected, 0, len(state.mod_prompt.items) - 1)
				mod_prompt_submit(true, state.mod_prompt.items[idx])
			}
			return true
		}
		if state.mod_prompt.kind == .Pick && len(state.mod_prompt.items) > 0 {
			if e.key_code == .UP {
				app.key_taken = true
				mod_prompt_ui.selected = (mod_prompt_ui.selected + len(state.mod_prompt.items) - 1) % len(state.mod_prompt.items)
				scroll_keep_visible(clay.ID("mod_prompt_list"), clay.ID("mod_prompt_item", u32(mod_prompt_ui.selected)))
				app.redraw = true
				return true
			}
			if e.key_code == .DOWN || e.key_code == .TAB {
				app.key_taken = true
				mod_prompt_ui.selected = (mod_prompt_ui.selected + 1) % len(state.mod_prompt.items)
				scroll_keep_visible(clay.ID("mod_prompt_list"), clay.ID("mod_prompt_item", u32(mod_prompt_ui.selected)))
				app.redraw = true
				return true
			}
		}
		if state.mod_prompt.kind == .Input {
			f := &mod_prompt_ui.field
			#partial switch e.key_code {
			case .BACKSPACE:
				app.key_taken = true
				if alt do tf_delete_word_left(f)
				else do tf_backspace(f)
				app.redraw = true
				return true
			case .DELETE:
				app.key_taken = true
				tf_delete(f)
				app.redraw = true
				return true
			case .LEFT:
				app.key_taken = true
				if alt do tf_word_left(f, shift)
				else do tf_move(f, -1, shift)
				app.redraw = true
				return true
			case .RIGHT:
				app.key_taken = true
				if alt do tf_word_right(f, shift)
				else do tf_move(f, 1, shift)
				app.redraw = true
				return true
			case .HOME:
				app.key_taken = true
				tf_home(f, shift)
				app.redraw = true
				return true
			case .END:
				app.key_taken = true
				tf_end(f, shift)
				app.redraw = true
				return true
			}
		} else {
			app.key_taken = true
		}
		return true
	case .CHAR:
		if state.mod_prompt.kind == .Input && !cmd && e.char_code >= 0x20 && e.char_code != 0x7f {
			rb, n := utf8.encode_rune(rune(e.char_code))
			tf_insert(&mod_prompt_ui.field, string(rb[:n]))
			app.redraw = true
		}
		return true
	case .CLIPBOARD_PASTED:
		if state.mod_prompt.kind == .Input {
			tf_insert(&mod_prompt_ui.field, clipboard_text())
			app.redraw = true
		}
		return true
	case .MOUSE_SCROLL:
		if state.mod_prompt.kind == .Pick {
			chrome_scroll_event(e)
			app.redraw = true
		}
		return true
	case .MOUSE_DOWN:
		if e.mouse_button == .LEFT {
			clay.SetPointerState({e.mouse_x, e.mouse_y}, false)
			if clay.PointerOver(clay.ID("mod_prompt_cancel")) {
				mod_prompt_submit(false)
				return true
			}
			if state.mod_prompt.kind == .Input && clay.PointerOver(clay.ID("mod_prompt_ok")) {
				mod_prompt_submit(true, tf_text(&mod_prompt_ui.field))
				return true
			}
			if state.mod_prompt.kind == .Pick {
				for item, i in state.mod_prompt.items {
					if clay.PointerOver(clay.ID("mod_prompt_item", u32(i))) {
						mod_prompt_submit(true, item)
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

mod_prompt_layout :: proc(w, h: f32) {
	if !mod_prompt_open() do return
	mod_prompt_sync()
	th := theme()
	card_w := min(px(460), max(w - px(32), px(240)))
	max_card_h := max(h - px(PALETTE_TOP + SP_4), px(160))
	if clay.UI(clay.ID("mod_prompt_scrim"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(h)}, padding = {0, 0, pu(PALETTE_TOP), pu(SP_4)}, childAlignment = {x = .Center}},
		backgroundColor = cc(th.scrim),
		floating = {attachTo = .Root, zIndex = Z_MODAL_PROMPT},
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
				list_max_h := min(px(320), max(max_card_h - px(110), px(80)))
				row_w := max(inner_w - px(FILES_SCROLL_THUMB + 2), px(80))
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit({max = list_max_h})}, childGap = pu(2)}}) {
					if clay.UI(clay.ID("mod_prompt_list"))({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit({max = list_max_h})}, layoutDirection = .TopToBottom, childGap = pu(SP_1)},
						clip   = {vertical = true, childOffset = clay.GetScrollOffset()},
					}) {
						for item, i in state.mod_prompt.items {
							sel := i == mod_prompt_ui.selected
							if clay.UI(clay.ID("mod_prompt_item", u32(i)))({
								layout          = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(MENU_ROW_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
								backgroundColor = cc(sel ? th.accent : th.bg_field),
								cornerRadius    = clay.CornerRadiusAll(px(RADIUS_SM)),
							}) {
								clay.TextDynamic(clip(item, max(row_w - px(2 * SP_2), px(40)), FONT_UI_SMALL), txt_single(sel ? th.text_on_accent : th.text, FONT_UI_SMALL))
							}
						}
					}
					scroll_thumb_clay(clay.ID("mod_prompt_list"), list_max_h)
				}
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2)}}) {
					spacer()
					ui_button(clay.ID("mod_prompt_cancel"), "Cancel (Esc)", .Secondary, small = true)
				}
			}
		}
	}
}
