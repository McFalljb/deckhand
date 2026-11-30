package main

// Native macOS rendering for mod UI surfaces (#191 item 10):
// - Session-scoped / global mod panels (table, markdown, buttons) in the right sidebar,
//   each visibly framed and attributed to `mod: <mod_id>`.
// - Session-scoped / global mod hint bars above the workspace, attributed to `[mod:<mod_id>]`.
// - Color resolver for validated #RRGGBB / semantic mod style tokens.

import "core:fmt"
import "core:hash"
import "core:strconv"
import "core:strings"
import clay "../build/clay-odin"
import "core"

Hit_Mod_Panel_Btn :: struct {
	mod_id:     string,
	panel_id:   string,
	action_id:  string,
	session_id: u64,
}

Hit_Mod_Bar :: struct {
	mod_id:     string,
	bar_id:     string,
	action_id:  string,
	session_id: u64,
}

@(private = "file")
mod_id_hash :: proc(parts: ..string, sid: u64 = 0, idx: u32 = 0) -> u32 {
	h: u32 = 2166136261
	for s in parts {
		h = hash.fnv32a(transmute([]u8)s, h)
		sep := [1]u8{0}
		h = hash.fnv32a(sep[:], h)
	}
	sid_b := transmute([8]u8)sid
	h = hash.fnv32a(sid_b[:], h)
	idx_b := transmute([4]u8)idx
	h = hash.fnv32a(idx_b[:], h)
	return h
}

// Resolves a validated mod color ("#RRGGBB" or "accent"|"waiting"|"error"|"muted") to Rgba.
mod_surface_color :: proc(color: string, fallback: core.Rgba) -> core.Rgba {
	th := theme()
	switch color {
	case "":        return fallback
	case "accent":  return th.accent
	case "waiting": return th.waiting
	case "error":   return th.error
	case "muted":   return th.text_muted
	}
	if len(color) == 7 && color[0] == '#' {
		r, rok := strconv.parse_u64(color[1:3], 16)
		g, gok := strconv.parse_u64(color[3:5], 16)
		b, bok := strconv.parse_u64(color[5:7], 16)
		if rok && gok && bok {
			return core.Rgba{u8(r), u8(g), u8(b), 255}
		}
	}
	return fallback
}

@(private = "file")
mod_tone_color :: proc(tone: string) -> core.Rgba {
	th := theme()
	switch tone {
	case "accent":  return th.accent
	case "waiting": return th.waiting
	case "error":   return th.error
	}
	return th.text_secondary
}

mod_panels_for_session_count :: proc(cs: ^core.Open_Session) -> int {
	n := 0
	for p in state.mod_panels {
		if p.session_id == 0 || (cs != nil && p.session_id == cs.id) do n += 1
	}
	return n
}

// Renders matching mod panels in the right sidebar, visibly framed with `mod: <mod_id>`.
mod_panels_layout :: proc(cs: ^core.Open_Session, width: f32) {
	if len(state.mod_panels) == 0 do return
	th := theme()
	shown := 0
	for &p in state.mod_panels {
		if p.session_id != 0 && (cs == nil || p.session_id != cs.id) do continue
		if shown > 0 do gap(SP_2)
		shown += 1

		card_w := max(width - px(2 * SP_1), px(120))
		if clay.UI(clay.ID("modpanel", mod_id_hash(p.mod_id, p.panel_id, sid = p.session_id)))({
			layout = {
				sizing          = {clay.SizingGrow(), clay.SizingFit()},
				padding         = {pu(SP_2), pu(SP_2), pu(SP_2), pu(SP_2)},
				childGap        = pu(SP_1),
				layoutDirection = .TopToBottom,
			},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius    = clay.CornerRadiusAll(px(RADIUS_MD)),
			border          = {color = cc(with_alpha(th.accent, 0.45)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			inner_room := max(card_w - px(2 * SP_2), px(80))
			// Header: title + visible `mod: <mod_id>` badge
			if clay.UI()({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}},
			}) {
				title := p.title != "" ? p.title : p.panel_id
				badge := fmt.tprintf("mod: %s", p.mod_id)
				badge_w := text_w(badge, FONT_UI_SMALL) + px(SP_2)
				clay.TextDynamic(clip(title, max(inner_room - badge_w, px(40)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
				spacer()
				clay.TextDynamic(badge, txt(th.accent, FONT_UI_SMALL))
			}

			switch p.kind {
			case "table":
				if len(p.columns) > 0 {
					col_w := max(inner_room / f32(len(p.columns)), px(24))
					if clay.UI()({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1)},
					}) {
						for col in p.columns {
							if clay.UI()({layout = {sizing = {clay.SizingFixed(col_w), clay.SizingFit()}}}) {
								clay.TextDynamic(clip(col, col_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
							}
						}
					}
				}
				ncols := len(p.columns)
				for row in p.rows {
					n := ncols > 0 ? ncols : max(len(row), 1)
					col_w := max(inner_room / f32(n), px(24))
					if clay.UI()({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1)},
					}) {
						for cell in row {
							if clay.UI()({layout = {sizing = {clay.SizingFixed(col_w), clay.SizingFit()}}}) {
								clay.TextDynamic(clip(cell, col_w, FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
							}
						}
					}
				}

			case "markdown":
				lines := strings.split_lines(p.markdown, context.temp_allocator)
				for line in lines {
					if line == "" {
						gap(SP_1)
						continue
					}
					clay.TextDynamic(clip(line, inner_room, FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
				}

			case "buttons":
				for btn, bi in p.buttons {
					bid := clay.ID("modpbtn", mod_id_hash(p.mod_id, p.panel_id, btn.action_id, sid = p.session_id, idx = u32(bi)))
					hov := ui_hover == Hit(Hit_Mod_Panel_Btn{mod_id = p.mod_id, panel_id = p.panel_id, action_id = btn.action_id, session_id = p.session_id})
					tcol := mod_tone_color(btn.tone)
					bg := hov ? cc(with_alpha(tcol, 0.22)) : cc(with_alpha(tcol, 0.10))
					if clay.UI(bid)({
						layout = {
							sizing          = {clay.SizingGrow(), clay.SizingFixed(px(26))},
							padding         = {pu(SP_2), pu(SP_2), 0, 0},
							childAlignment  = {y = .Center},
						},
						backgroundColor = bg,
						cornerRadius    = clay.CornerRadiusAll(px(RADIUS_SM)),
						border          = {color = cc(with_alpha(tcol, 0.45)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
					}) {
						clay.TextDynamic(clip(btn.label, inner_room - px(2 * SP_2), FONT_UI_SMALL), txt(tcol, FONT_UI_SMALL))
					}
				}
			}
		}
	}
}

// Renders matching mod hint bars above the workspace body, attributed to `[mod:<mod_id>]`.
mod_bars_layout :: proc(cs: ^core.Open_Session) {
	if len(state.mod_bars) == 0 do return
	th := theme()
	for b in state.mod_bars {
		if b.session_id != 0 && (cs == nil || b.session_id != cs.id) do continue
		tcol := mod_tone_color(b.tone)
		clickable := b.action_id != ""
		hov := clickable && ui_hover == Hit(Hit_Mod_Bar{mod_id = b.mod_id, bar_id = b.bar_id, action_id = b.action_id, session_id = b.session_id})
		bg := hov ? cc(with_alpha(tcol, 0.22)) : cc(with_alpha(tcol, 0.12))
		if clay.UI(clay.ID("modbar", mod_id_hash(b.mod_id, b.bar_id, sid = b.session_id)))({
			layout = {
				sizing         = {clay.SizingGrow(), clay.SizingFixed(px(28))},
				padding        = {pu(SP_3), pu(SP_3), 0, 0},
				childGap       = pu(SP_2),
				childAlignment = {y = .Center},
			},
			backgroundColor = bg,
			border          = {color = cc(with_alpha(tcol, 0.4)), width = {bottom = pu(core.BORDER_W)}},
		}) {
			clay.TextDynamic(fmt.tprintf("[mod:%s]", b.mod_id), txt(tcol, FONT_UI_SMALL))
			clay.TextDynamic(b.text, txt(th.text, FONT_UI_SMALL))
			spacer()
			if clickable {
				clay.TextDynamic("Run", txt(tcol, FONT_UI_SMALL))
			}
		}
	}
}

mod_panels_hit :: proc() -> Hit {
	cs := atlas_page_shown() ? core.home_session() : core.cur_view()
	for p in state.mod_panels {
		if p.session_id != 0 && (cs == nil || p.session_id != cs.id) do continue
		if p.kind != "buttons" do continue
		for btn, bi in p.buttons {
			if clay.PointerOver(clay.ID("modpbtn", mod_id_hash(p.mod_id, p.panel_id, btn.action_id, sid = p.session_id, idx = u32(bi)))) {
				return Hit_Mod_Panel_Btn{mod_id = p.mod_id, panel_id = p.panel_id, action_id = btn.action_id, session_id = p.session_id}
			}
		}
	}
	return nil
}

mod_bars_hit :: proc() -> Hit {
	cs := core.cur_view()
	for b in state.mod_bars {
		if b.session_id != 0 && (cs == nil || b.session_id != cs.id) do continue
		if b.action_id == "" do continue
		if clay.PointerOver(clay.ID("modbar", mod_id_hash(b.mod_id, b.bar_id, sid = b.session_id))) {
			return Hit_Mod_Bar{mod_id = b.mod_id, bar_id = b.bar_id, action_id = b.action_id, session_id = b.session_id}
		}
	}
	return nil
}
