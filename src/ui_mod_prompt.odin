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
		mod_prompt_ui.selected = 0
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
	#partial switch e.type {
	case .KEY_DOWN:
		if cmd {
			app.key_taken = true
			if e.key_code == .Q do return false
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
				app.redraw = true
				return true
			}
			if e.key_code == .DOWN {
				app.key_taken = true
				mod_prompt_ui.selected = (mod_prompt_ui.selected + 1) % len(state.mod_prompt.items)
				app.redraw = true
				return true
			}
		}
		if state.mod_prompt.kind == .Input {
			#partial switch e.key_code {
			case .BACKSPACE:
				app.key_taken = true
				tf_backspace(&mod_prompt_ui.field)
				app.redraw = true
				return true
			case .DELETE:
				app.key_taken = true
				tf_delete(&mod_prompt_ui.field)
				app.redraw = true
				return true
			case .LEFT:
				app.key_taken = true
				tf_move(&mod_prompt_ui.field, -1, (e.modifiers & sapp.MODIFIER_SHIFT) != 0)
				app.redraw = true
				return true
			case .RIGHT:
				app.key_taken = true
				tf_move(&mod_prompt_ui.field, 1, (e.modifiers & sapp.MODIFIER_SHIFT) != 0)
				app.redraw = true
				return true
			}
		} else {
			app.key_taken = true
		}
		return true
	case .CHAR:
		if state.mod_prompt.kind == .Input && e.char_code >= 0x20 {
			rb, n := utf8.encode_rune(rune(e.char_code))
			tf_insert(&mod_prompt_ui.field, string(rb[:n]))
			app.redraw = true
		}
		return true
	case .MOUSE_DOWN:
		if e.mouse_button == .LEFT {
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
	case .KEY_UP, .MOUSE_UP, .MOUSE_MOVE, .MOUSE_SCROLL, .CLIPBOARD_PASTED:
		return true
	}
	return false
}

mod_prompt_layout :: proc(w, h: f32) {
	if !mod_prompt_open() do return
	mod_prompt_sync()
	th := theme()
	card_w := min(px(460), w - px(32))
	if clay.UI(clay.ID("mod_prompt_scrim"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(h)}, padding = {0, 0, pu(PALETTE_TOP), 0}, childAlignment = {x = .Center}},
		backgroundColor = cc(th.scrim),
		floating = {attachTo = .Root, zIndex = 95},
	}) {
		if clay.UI(clay.ID("mod_prompt_overlay"))({
			layout = {
				sizing = {clay.SizingFixed(card_w), clay.SizingFit()},
				padding = clay.PaddingAll(pu(SP_3)),
				childGap = pu(SP_2),
				layoutDirection = .TopToBottom,
			},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD + SP_1)),
			border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			hdr := fmt.tprintf("[mod:%s] %s", state.mod_prompt.mod_id, state.mod_prompt.prompt)
			clay.TextDynamic(clip(hdr, card_w - px(24), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			if state.mod_prompt.kind == .Input {
				if clay.UI(clay.ID("mod_prompt_input"))({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(32))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
					backgroundColor = cc(th.bg_field),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
					border = {color = cc(th.accent), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
				}) {
					ph := state.mod_prompt.placeholder != "" ? state.mod_prompt.placeholder : "Type a response…"
					field_text(clay.ID("mod_prompt_field"), &mod_prompt_ui.field, ph)
				}
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					spacer()
					if clay.UI(clay.ID("mod_prompt_cancel"))({
						layout = {padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
						backgroundColor = cc(th.bg_field),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						clay.Text("Cancel (Esc)", txt(th.text_muted, FONT_UI_SMALL))
					}
					if clay.UI(clay.ID("mod_prompt_ok"))({
						layout = {padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
						backgroundColor = cc(th.accent),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						clay.Text("OK (Enter)", txt(th.bg_field, FONT_UI_SMALL))
					}
				}
			} else {
				for item, i in state.mod_prompt.items {
					sel := i == mod_prompt_ui.selected
					if clay.UI(clay.ID("mod_prompt_item", u32(i)))({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
						backgroundColor = cc(sel ? th.accent : th.bg_field),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						clay.TextDynamic(clip(item, card_w - px(32), FONT_UI_SMALL), txt(sel ? th.bg_field : th.text, FONT_UI_SMALL))
					}
				}
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2)}}) {
					spacer()
					if clay.UI(clay.ID("mod_prompt_cancel"))({
						layout = {padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
						backgroundColor = cc(th.bg_field),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						clay.Text("Cancel (Esc)", txt(th.text_muted, FONT_UI_SMALL))
					}
				}
			}
		}
	}
}
