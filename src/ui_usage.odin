package main

// The USAGE section at the bottom of the right sidebar (docs/GUIDE.md "Usage"): each coding-agent
// account's plan limits as its agent reports them (core/usage.odin). Unfolded: a row per account,
// its name and the read's age, then one bar per limit window (5h, wk) with its percent and reset
// time. Folded: one line per account, its fullest window. A bar is amber from 80% and red from 95%
// or a limit hit; the percent is always written, so colour is never the only signal. A read over
// an hour old fades; a window whose reset passed says "reset at 15:40, no new data". The hover
// has the plan, every window, credits, the source and the account's home. A Claude Code row may
// end with a quiet line saying why a running tab sends no live numbers ("managed status line").
//
// The rows come from core.usage_rows, so a full Usage page (a later step) draws the same.

import "core:fmt"
import clay "../build/clay-odin"
import "core"

USAGE_BAR_W :: 64 // logical px at most; narrower in a narrow column
USAGE_BAR_MIN_W :: 28
USAGE_BAR_H :: 6
USAGE_LINE_H :: 20 // a bar's line
USAGE_LABEL_W :: 22 // "5h", "wk"
USAGE_STALE_ALPHA :: 0.5 // a read over an hour old

USAGE_MAX_FRAC :: 0.35 // of the right sidebar's height, so Action items, subagents and todos keep room

// The tab whose open Action items the user looked past: a click on the USAGE header unfolded it
// there just for now (0 = none). Its own: another tab with open items still folds USAGE, and
// Settings, the Deck or a tab without items leave it be; it ends the first layout that tab has none
// open (usage_peek_check, viewed or not), so a later item there folds USAGE again.
// Never the user's own fold (state.sidebar.folded[.Usage], saved), which the peek does not change.
usage_peek_tab: u64

// Each layout (ui_layout): the peek ends once its tab has no open Action items (or is gone),
// whichever tab is on screen.
usage_peek_check :: proc() {
	if usage_peek_tab == 0 do return
	for s in state.open_sessions do for t in s.tabs do if t.id == usage_peek_tab && core.tab_open_action_items_count(t) > 0 do return
	usage_peek_tab = 0 // none open there (or the tab is gone)
}

// USAGE is folded: by the user, or on its own while the right sidebar's tab has open Action items
// (unless the user peeked on that tab).
usage_folded :: proc() -> bool {
	pt := core.right_panels_tab(core.cur_view())
	if pt == nil || core.tab_open_action_items_count(pt^) == 0 do return state.sidebar.folded[.Usage]
	return pt.id != usage_peek_tab
}

// A click on the USAGE header: while the tab's open Action items fold it, unfold it there just for
// now, or fold it again (the saved fold stays as it is); otherwise the user's own fold.
usage_fold_click :: proc() {
	pt := core.right_panels_tab(core.cur_view())
	if pt == nil || core.tab_open_action_items_count(pt^) == 0 {
		ui_do(core.Set_Sidebar_Folded{section = .Usage, folded = !state.sidebar.folded[.Usage]})
		return
	}
	usage_peek_tab = usage_folded() ? pt.id : 0
	app.redraw = true
}

// The USAGE section was drawn unfolded in the last layout (client_facts' usage_visible: the core
// reads usage only then). ui_layout clears it; usage_section sets it.
usage_section_shown: bool

// What client_facts sends as usage_visible: the Usage page is open, or the section was drawn
// unfolded in the last layout with the right sidebar still open.
usage_visible_now :: proc() -> bool {
	if usage_page_shown() do return true
	if !usage_section_shown do return false
	// and still so now: a layout made before a change (closing the right column) while
	// frames were stopped must not say so for a frame
	if !right_column_shown() || usage_folded() do return false
	head := clay.GetElementData(clay.ID("navhead", u32(core.Sidebar_Fold.Usage)))
	col := clay.GetElementData(clay.ID("right"))
	if !head.found || !col.found do return false
	h, r := head.boundingBox, col.boundingBox
	return h.y < r.y + r.height && h.y + h.height > r.y
}

// The section, pinned to the bottom of the right sidebar (nothing while no account has usage to
// show). Hugs its rows up to USAGE_MAX_FRAC of the sidebar's height, then scrolls so the panels
// above stay usable.
usage_section :: proc(text_w_max, win_h: f32) {
	if len(state.usage) == 0 do return
	th := theme()
	rows := core.usage_rows(state.usage, core.usage_now())
	folded := usage_folded()
	usage_section_shown = !folded
	col_h := win_h - px(TAB_STRIP_H) // the last layout's height once there is one (bars above it)
	if d := clay.GetElementData(clay.ID("right")); d.found && d.boundingBox.height > 0 do col_h = d.boundingBox.height
	max_list_h := max(col_h * USAGE_MAX_FRAC - px(HEADER_H + 2 * SP_2 + core.BORDER_W), px(USAGE_LINE_H))
	gap(SP_2)
	if clay.UI(clay.ID("usage_box"))({
		layout = {
			sizing = {clay.SizingGrow(), clay.SizingFit()},
			layoutDirection = .TopToBottom,
			padding = {0, 0, pu(SP_2), 0},
		},
		border = {color = cc(th.border), width = {top = pu(core.BORDER_W)}},
	}) {
		usage_header(len(rows))
		if clay.UI(clay.ID("usage_list"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit({max = max_list_h})}, layoutDirection = .TopToBottom},
			clip = {vertical = true, childOffset = clay.GetScrollOffset()},
		}) {
			for r, i in rows {
				if folded do usage_line(r, i, text_w_max)
				else do usage_row_full(r, i, text_w_max)
			}
		}
	}
}

@(private = "file")
usage_header :: proc(n: int) {
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(HEADER_H))}, childAlignment = {y = .Center}}}) {
		label_id := clay.ID("navhead", u32(core.Sidebar_Fold.Usage))
		hit := Hit(Hit_Fold(core.Sidebar_Fold.Usage))
		_, em := overlay(label_id, false, ui_hover == hit)
		folded := usage_folded()
		if clay.UI(label_id)({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(HEADER_H))}, padding = {pu(PAD_ROW), pu(SP_1), 0, 0}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			col := mix(th.text_muted, th.text_secondary, em)
			clay.Text("USAGE", txt(col, FONT_UI_SMALL | WEIGHT_HEADER))
			a := fade(label_id, 7, folded || ui_hover == hit ? 1 : 0, DUR_HOVER)
			icon(folded ? .Chevron_Right : .Chevron_Down, with_alpha(col, a), ICON_SIZE_SM - 2)
		}
		open_id := clay.ID("usage_open")
		_, oem := overlay(open_id, false, ui_hover == Hit(Hit_Usage_Open{}))
		if clay.UI(open_id)({layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(HEADER_H))}, padding = {pu(SP_1), pu(PAD_ROW), 0, 0}, childAlignment = {y = .Center}}}) {
			clay.Text("Details", txt(mix(th.text_muted, th.text, oem), FONT_UI_SMALL))
		}
	}
}

// A bar's colour by its level.
usage_level_col :: proc(l: core.Usage_Level) -> core.Rgba {
	th := theme()
	switch l {
	case .Warn: return th.waiting
	case .Full: return th.error
	case .Normal:
	}
	return th.accent
}

// The text colour of a percent: the bar's for a warning or a full one, else the body's.
usage_pct_col :: proc(l: core.Usage_Level) -> core.Rgba {
	return l == .Normal ? theme().text_secondary : usage_level_col(l)
}

// The folded section's line: "Work   5h 82% · 4m ago".
@(private = "file")
usage_line :: proc(r: core.Usage_Row, i: int, text_w_max: f32) {
	th := theme()
	id := clay.ID("usagerow", u32(i))
	bg, _ := overlay(id, false, ui_hover == Hit(Hit_Usage_Row(i)))
	k: f32 = r.stale ? USAGE_STALE_ALPHA : 1
	if clay.UI(id)(row_cfg(bg)) {
		line := r.line
		lw := text_w(line, FONT_UI_SMALL)
		title_room := max(text_w_max - lw - px(GAP_INLINE), px(40))
		title_shown := clip(r.title, title_room)
		line_room := max(text_w_max - text_w(title_shown) - px(GAP_INLINE), px(20))
		if lw > line_room do line = clip(line, line_room, FONT_UI_SMALL)
		clay.TextDynamic(title_shown, txt_single(with_alpha(th.text, k)))
		spacer()
		col := th.text_muted
		if r.fullest >= 0 do col = usage_pct_col(r.bars[r.fullest].level)
		clay.TextDynamic(line, txt_single(with_alpha(col, k), FONT_UI_SMALL))
	}
}

// The unfolded row: the account's name and age, then each window's bar (or what it says instead).
@(private = "file")
usage_row_full :: proc(r: core.Usage_Row, i: int, text_w_max: f32) {
	th := theme()
	id := clay.ID("usagerow", u32(i))
	bg, _ := overlay(id, false, ui_hover == Hit(Hit_Usage_Row(i)))
	k: f32 = r.stale ? USAGE_STALE_ALPHA : 1
	if clay.UI(id)({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(PAD_ROW), pu(PAD_ROW), pu(SP_1), pu(SP_1)}, layoutDirection = .TopToBottom},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
	}) {
		// the name, and how old the numbers are
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(USAGE_LINE_H))}, childGap = pu(GAP_INLINE), childAlignment = {y = .Center}}}) {
			age := r.reading ? "reading…" : r.age
			aw := age != "" ? text_w(age, FONT_UI_SMALL) + px(GAP_INLINE) : 0
			clay.TextDynamic(clip(r.title, max(text_w_max - aw, px(20))), txt(with_alpha(th.text, k)))
			spacer()
			if age != "" do clay.TextDynamic(age, txt_single(with_alpha(th.text_muted, k), FONT_UI_SMALL))
		}
		if r.note != "" { // in place of bars, or with them ("limit reached")
			col := len(r.bars) > 0 ? th.error : th.text_muted
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(USAGE_LINE_H))}, childAlignment = {y = .Center}}}) {
				clay.TextDynamic(clip(r.note, text_w_max), txt(with_alpha(col, k), FONT_UI_SMALL))
			}
		}
		for b in r.bars do usage_bar_line(b, text_w_max, k)
		// why a running tab of it sends no live numbers (a Claude account: "managed status line" …)
		if r.aside != "" {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(USAGE_LINE_H))}, childAlignment = {y = .Center}}}) {
				clay.TextDynamic(clip(r.aside, text_w_max, FONT_UI_SMALL), txt(with_alpha(th.text_muted, k), FONT_UI_SMALL))
			}
		}
	}
}

// One window: "5h [████░░░░] 42%  resets 15:40". A narrow column drops the reset time first,
// then narrows the bar; the percent always shows.
@(private = "file")
usage_bar_line :: proc(b: core.Usage_Bar, text_w_max: f32, k: f32) {
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(USAGE_LINE_H))}, childGap = pu(GAP_INLINE), childAlignment = {y = .Center}}}) {
		label_w := max(px(USAGE_LABEL_W), text_w(b.label, FONT_UI_SMALL))
		if clay.UI()({layout = {sizing = {clay.SizingFixed(label_w), clay.SizingFit()}}}) {
			clay.TextDynamic(b.label, txt_single(with_alpha(th.text_muted, k), FONT_UI_SMALL))
		}
		if b.passed {
			clay.TextDynamic(clip(b.note, max(text_w_max - label_w - px(GAP_INLINE), px(20)), FONT_UI_SMALL), txt(with_alpha(th.text_muted, k), FONT_UI_SMALL))
			return
		}
		pct := b.percent >= 0 ? fmt.tprintf("%d%%", b.percent) : "?"
		pw := text_w("100%", FONT_UI_SMALL)
		room := text_w_max - label_w - pw - 2 * px(GAP_INLINE)
		reset := b.reset
		rw := reset != "" ? text_w(reset, FONT_UI_SMALL) + px(GAP_INLINE) : 0
		bar_w := min(px(USAGE_BAR_W), room - rw)
		if bar_w < px(USAGE_BAR_MIN_W) {
			reset, rw = "", 0
			bar_w = min(px(USAGE_BAR_W), room)
		}
		if bar_w >= px(USAGE_BAR_MIN_W) / 2 {
			if clay.UI()({
				layout = {sizing = {clay.SizingFixed(bar_w), clay.SizingFixed(px(USAGE_BAR_H))}},
				backgroundColor = cc(with_alpha(th.border, k)),
				cornerRadius = clay.CornerRadiusAll(px(USAGE_BAR_H / 2)),
			}) {
				fill := b.percent > 0 ? bar_w * f32(min(b.percent, 100)) / 100 : 0
				if fill > 0 {
					if clay.UI()({
						layout = {sizing = {clay.SizingFixed(max(fill, px(USAGE_BAR_H))), clay.SizingGrow()}},
						backgroundColor = cc(with_alpha(usage_level_col(b.level), k)),
						cornerRadius = clay.CornerRadiusAll(px(USAGE_BAR_H / 2)),
					}) {}
				}
			}
		}
		if clay.UI()({layout = {sizing = {clay.SizingFixed(pw), clay.SizingFit()}, childAlignment = {x = .Right}}}) {
			clay.TextDynamic(pct, txt_single(with_alpha(usage_pct_col(b.level), k), FONT_UI_SMALL))
		}
		if reset != "" do clay.TextDynamic(reset, txt_single(with_alpha(th.text_muted, k), FONT_UI_SMALL))
	}
}

// The hover of a usage row (ui_toolbar.odin hit_tip).
usage_row_tip :: proc(i: int) -> string {
	if i < 0 || i >= len(state.usage) do return ""
	return core.usage_tip(state.usage[i], core.usage_now())
}

// Which usage row or header control is under the pointer (ui.odin right column hits).
usage_hit :: proc() -> Hit {
	if clay.PointerOver(clay.ID("usage_open")) do return Hit_Usage_Open{}
	if clay.PointerOver(clay.ID("navhead", u32(core.Sidebar_Fold.Usage))) do return Hit_Fold(.Usage)
	for _, i in state.usage do if clay.PointerOver(clay.ID("usagerow", u32(i))) do return Hit_Usage_Row(i)
	return nil
}
