package main

// The Settings page's master-detail layout, shared by the authoring sections (Skills, Subagents,
// Policies, Mods): a list and a detail that fill the page's height and scroll on their own, the
// detail's header (title, badges, actions, an inline confirmation) pinned above its scroll, long
// text last in the detail, in its one scroll (sp_long_text), one pane at a time below SP_MD_NARROW,
// the whole capped at SP_MD_MAX_W.
// The page (ui_settings_page.odin) stops scrolling its body for a section that opts in
// (sp_section_is_master_detail), wires Esc, ↑/↓ and ⌘F to the hooks a section gives sp_md_begin,
// and routes the .Md_* hits here (sp_md_click).
//
// Adopting it in a section (sp_section_x :: proc(w: f32)):
//
//	md := sp_md_begin(w, {step = sp_x_step, filter = &sp_x.search, filter_text = clay.ID("sp_x_q_text"), filter_box = clay.ID("sp_x_q_box"), escape = sp_x_escape})
//	if sp_md_row(md) {
//		if sp_md_list(md) {                              // the list pane: filter and chips first (pinned)
//			ui_text_input(...); chips...
//			if sp_md_scroll(.List) {                     // the rows, on their own scroll
//				for it, i in items { ...; if i == sel do sp_md_keep_selected(rid) }  // a click: select, then sp_md_selected()
//			}
//		}
//		if sp_md_detail(md, sel_name) {                  // a new key: the detail back at its top, any confirmation closed
//			sp_md_header(md, sel_name, badges, actions, sp_md_confirm_shown("delete") ? &confirm : nil)
//			if sp_md_scroll(.Detail) { ...; sp_long_text(clay.ID("sp_x_body"), body, md.detail_inner_w) }  // long text last
//		}
//	}
//
// and flip the section's own line in sp_section_is_master_detail. Drawers go inside the detail
// (or its header), not above the row: whatever sits above the row takes height from both panes.
// Buttons: sp_ex_btn everywhere on these pages (primary, warn, active = a chip that is on).
// One vertical scroller per pane: nothing that scrolls on its own goes inside the detail's scroll
// (Clay's wheel picks one of two nested scrollers at random, chrome_scroll.odin).

import "core:strings"
import "core"
import clay "../build/clay-odin"

SP_MD_MAX_W :: 1280 // the whole master-detail (and every wide section), at most
SP_MD_LIST_W :: 320 // the list pane, at most
SP_MD_LIST_MIN :: 220
SP_MD_NARROW :: 640 // a narrower body shows one pane at a time
SP_LONG_TEXT_CHUNK :: 32 // sp_long_text's lines per text element (Clay skips those out of view)

// ---- which sections use it: one line each, so each lane flips only its own ----

sp_section_is_master_detail :: proc(sec: core.Setting_Section) -> bool {
	if sp_md_demo != nil && sec == sp_md_demo_section do return true
	#partial switch sec {
	case .Skills:
		return true // Skills
	case .Subagents:
		return true // Subagents
	case .Policies:
		return true // Policies & Guardrails
	case .Mods:
		return true // Extensions & Mods
	case .Instructions:
		return false // Instructions
	}
	return false
}

// Tests only (settings_md_test.odin): a section using the layout, drawn in place of
// sp_md_demo_section's own; nil otherwise.
sp_md_demo: proc(w: f32)
sp_md_demo_section: core.Setting_Section

// ---- state ----

// Keyboard hooks a section gives sp_md_begin (all optional).
Sp_Md_Keys :: struct {
	step:        proc(d: int), // ↑/↓: select the next (+1) or previous (-1) row of the list
	filter:      ^Text_Field, // ⌘F: the list's filter field gets the keyboard
	filter_text: clay.ElementId,
	filter_box:  clay.ElementId,
	escape:      proc() -> bool, // Esc, after the confirmation: the section's own drawer or editor closes (true: it did)
}

// One layout's widths and panes (sp_md_begin).
Sp_Md :: struct {
	wide:           bool, // list and detail side by side; else one pane at a time, with ← Back
	w:              f32, // the whole row
	list_w:         f32,
	detail_w:       f32,
	list_inner_w:   f32, // room for a row inside the list's scroll (padding and thumb taken off)
	detail_inner_w: f32, // room for content inside the detail's scroll
	show_list:      bool,
	show_detail:    bool,
}

Sp_Md_Badge :: struct {
	text: string,
	col:  core.Rgba,
}

// A button of the pinned header (drawn with sp_ex_btn).
Sp_Md_Action :: struct {
	id:       clay.ElementId,
	label:    string,
	hit:      Hit_Spage_Ex,
	primary:  bool,
	warn:     bool,
	active:   bool,
	disabled: bool,
	tip:      string,
}

// The inline confirmation, drawn in the pinned header under its buttons: the question, then
// [ok_label] [Cancel]. Cancel and Esc close it (sp_md_confirm_close); ok is the section's own hit.
Sp_Md_Confirm :: struct {
	text:       string, // one plain sentence: what happens, and whether it can be undone
	ok_label:   string,
	ok:         Hit_Spage_Ex,
	ok_id:      clay.ElementId, // default: "sp_md_confirm_ok"
	safe:       bool, // not destructive: a primary button instead of a warn one
	busy:       bool, // its command runs: both buttons off, ok reads busy_label
	busy_label: string,
}

Sp_Md_Pane :: enum u8 {
	List,
	Detail,
}

@(private = "file")
Sp_Md_State :: struct {
	section:      core.Setting_Section, // the section the state below belongs to
	shown:        bool, // the last layout drew a master-detail (sp_md_begin)
	md:           Sp_Md, // its widths
	keys:         Sp_Md_Keys, // its hooks
	show_detail:  bool, // narrow: the detail is the pane shown
	detail_key:   string, // the detail's item (heap): another resets its scroll, closes the confirmation
	confirm:      string, // the open confirmation's key (heap; "" = none)
	confirm_busy: bool, // as the last layout drew it
	confirm_carry: bool, // the confirmation outlives the next layout's change of item (a drawer closed to ask it)
	keep:         bool, // the selected row: into view at the next layouts
	size:         [2]f32, // the row's width and the window's height at the last layout: another, keep
	settle:       u8, // layouts to keep at it after a resize (the boxes it reads are a layout old)
	list_y:       [2]f32, // the list's scroll offset at the last layout and at this one
	stepping:     bool, // inside a ↑/↓ step: selecting keeps the list
}

@(private = "file")
sp_md: Sp_Md_State

when ODIN_TEST {
	// The master-detail state as a new process has it: each test starts from it. Its two owned
	// strings (confirm, detail_key) freed as sp_md_confirm_close and sp_md_set_key free them; every
	// section's panes back at their top (Clay keeps a scroll by id, from the last layout).
	sp_md_reset :: proc() {
		sp_md_confirm_close()
		for sec in core.Setting_Section {
			sp_md.section = sec
			scroll_reset(sp_md_scroll_id(.List))
			scroll_reset(sp_md_scroll_id(.Detail))
		}
		delete(sp_md.detail_key)
		sp_md = {}
	}
}

// Clay ids of the panes' scrolls; one list scroll per section, so each keeps its own (chrome_scroll.odin).
sp_md_scroll_id :: proc(pane: Sp_Md_Pane) -> clay.ElementId {
	return clay.ID(pane == .List ? "sp_md_list" : "sp_md_detail", u32(sp_md.section))
}

// Every layout of the page, first: the hooks are the coming layout's; another section starts over.
sp_md_frame_begin :: proc(sec: core.Setting_Section) {
	sp_md.shown = false
	sp_md.keys = {}
	if sec != sp_md.section {
		sp_md.section = sec
		sp_md.show_detail, sp_md.keep = false, false
		sp_md_confirm_close()
		sp_md_set_key("")
	}
}

@(private = "file")
sp_md_set_key :: proc(key: string) {
	if key == sp_md.detail_key do return
	delete(sp_md.detail_key)
	sp_md.detail_key = strings.clone(key)
}

// ---- layout ----

// Widths and panes for a body `w` wide; registers the section's keyboard hooks for this layout.
sp_md_begin :: proc(w: f32, keys: Sp_Md_Keys = {}) -> Sp_Md {
	md := sp_md_layout(w, sp_md.show_detail)
	sp_md.shown, sp_md.md, sp_md.keys = true, md, keys
	// a resize wraps and clips the rows anew: the selected one stays in view
	size := [2]f32{md.w, ui_win_h}
	if size != sp_md.size {
		if sp_md.size != ([2]f32{}) do sp_md.keep, sp_md.settle = true, 2
		sp_md.size = size
	}
	return md
}

sp_md_layout :: proc(w: f32, show_detail: bool) -> Sp_Md {
	md := Sp_Md{w = min(w, px(SP_MD_MAX_W))}
	md.wide = md.w >= px(SP_MD_NARROW)
	if md.wide {
		md.list_w = clamp(md.w * 0.3, px(SP_MD_LIST_MIN), px(SP_MD_LIST_W))
		md.detail_w = md.w - md.list_w - px(SP_3)
		md.show_list, md.show_detail = true, true
	} else {
		md.list_w, md.detail_w = md.w, md.w
		md.show_detail = show_detail
		md.show_list = !show_detail
	}
	thumb := px(FILES_SCROLL_THUMB + 2)
	md.list_inner_w = max(px(60), md.list_w - px(2 * SP_2) - thumb)
	md.detail_inner_w = max(px(80), md.detail_w - px(2 * SP_3) - thumb)
	return md
}

@(private = "file")
sp_md_close_if :: proc(ok: bool) {if ok do clay._CloseElement()}

// The row holding both panes: the page's remaining height (deferred close).
@(deferred_out = sp_md_close_if)
sp_md_row :: proc(md: Sp_Md) -> bool {
	clay._OpenElementWithId(clay.ID("sp_md_row"))
	clay.ConfigureOpenElement({layout = {sizing = {clay.SizingFixed(md.w), clay.SizingGrow()}, childGap = pu(SP_3)}})
	return true
}

@(private = "file")
sp_md_pane_decl :: proc(w: f32, grow: bool, pad: f32) -> clay.ElementDeclaration {
	th := theme()
	return {
		layout = {sizing = {grow ? clay.SizingGrow() : clay.SizingFixed(w), clay.SizingGrow()}, padding = clay.PaddingAll(pu(pad)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_sidebar),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}
}

// The list pane, when shown (narrow: until a row is picked). Its filter and chips go first and
// stay put; the rows go in sp_md_scroll(.List). Deferred close.
@(deferred_out = sp_md_close_if)
sp_md_list :: proc(md: Sp_Md) -> bool {
	if !md.show_list do return false
	clay._OpenElementWithId(clay.ID("sp_md_listpane"))
	clay.ConfigureOpenElement(sp_md_pane_decl(md.list_w, !md.wide, SP_2))
	return true
}

// The detail pane, when shown, for the item `key` (its name or id; "" = none): a new key puts the
// detail back at its top and closes an open confirmation. sp_md_header, then sp_md_scroll(.Detail).
@(deferred_out = sp_md_close_if)
sp_md_detail :: proc(md: Sp_Md, key: string) -> bool {
	if key != sp_md.detail_key {
		if sp_md.detail_key != "" {
			scroll_reset(sp_md_scroll_id(.Detail))
			if !sp_md.confirm_carry do sp_md_confirm_close()
		}
		sp_md_set_key(key)
	}
	sp_md.confirm_carry = false
	if !md.show_detail do return false
	clay._OpenElementWithId(clay.ID("sp_md_detailpane"))
	clay.ConfigureOpenElement(sp_md_pane_decl(md.detail_w, true, SP_3))
	return true
}

// A pane's own scroll: the rest of the pane's height, with a thumb; hits scrolled out of it are
// ignored. Deferred close.
@(deferred_in = sp_md_scroll_end)
sp_md_scroll :: proc(pane: Sp_Md_Pane, child_gap: f32 = SP_1) -> bool {
	id := sp_md_scroll_id(pane)
	clay._OpenElement()
	clay.ConfigureOpenElement({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childGap = pu(2)}})
	clay._OpenElementWithId(id)
	clay.ConfigureOpenElement({
		layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childGap = pu(child_gap), layoutDirection = .TopToBottom},
		clip = {vertical = true, childOffset = clay.GetScrollOffset()},
	})
	ui_hit_clip_begin(id)
	if pane == .List do sp_md.list_y = {sp_md.list_y[1], clay.GetScrollOffset().y}
	return true
}

@(private = "file")
sp_md_scroll_end :: proc(pane: Sp_Md_Pane, _: f32) {
	ui_hit_clip_end()
	clay._CloseElement()
	// the thumb's track is the last layout's height: clipped, so it never holds the pane taller
	clay._OpenElement()
	clay.ConfigureOpenElement({layout = {sizing = {clay.SizingFit(), clay.SizingGrow()}}, clip = {vertical = true}})
	scroll_thumb_clay(sp_md_scroll_id(pane))
	clay._CloseElement()
	clay._CloseElement()
}

// The detail's header, pinned above its scroll: ← Back (narrow), the title and badges, the
// actions on the right (under the title when they do not fit beside it), and the confirmation.
sp_md_header :: proc(md: Sp_Md, title: string, badges: []Sp_Md_Badge = nil, actions: []Sp_Md_Action = nil, confirm: ^Sp_Md_Confirm = nil, subtitle := "") {
	th := theme()
	inner := max(px(80), md.detail_w - px(2 * SP_3))
	gap_x := px(SP_2)
	back_w := md.wide ? 0 : sp_ex_btn_w("← Back") + gap_x
	title_min := min(text_w(title, WEIGHT_HEADER), px(120)) + gap_x
	// the badges that fit beside Back and the title's first letters, in order (the rest are left out)
	badges := badges
	badges_w: f32 = 0
	for b, i in badges {
		if b.text == "" do continue
		bw := min(text_w(b.text, FONT_UI_SMALL) + px(2 * (SP_1 + 2)), px(160)) + gap_x
		if back_w + title_min + badges_w + bw > inner {
			badges = badges[:i]
			break
		}
		badges_w += bw
	}
	acts_w: f32 = 0
	for a in actions do acts_w += sp_ex_btn_w(a.label) + gap_x
	one_row := back_w + min(text_w(title, WEIGHT_HEADER), px(160)) + badges_w + acts_w <= inner
	if clay.UI(clay.ID("sp_md_head"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {0, 0, 0, pu(SP_2)}, childGap = pu(SP_2), layoutDirection = .TopToBottom},
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			if !md.wide do sp_ex_btn(clay.ID("sp_md_back"), "← Back", {kind = .Md_Back}, tip = "Back to the list (Esc)")
			room := inner - back_w - badges_w - (one_row ? acts_w : 0)
			clay.TextDynamic(clip(title, max(px(60), room), WEIGHT_HEADER), txt_single(th.text, WEIGHT_HEADER))
			for b in badges do ui_badge(b.text, b.col, max_w = px(160))
			if one_row {
				spacer()
				sp_md_actions(actions)
			}
		}
		if !one_row && len(actions) > 0 {
			ws := make([]f32, len(actions), context.temp_allocator)
			for a, i in actions do ws[i] = sp_ex_btn_w(a.label)
			for r in ui_flow_rows(ws, inner, gap_x) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					sp_md_actions(actions[r[0]:r[1]])
				}
			}
		}
		if subtitle != "" {
			lines, _ := wrap_clip(subtitle, inner, 2, FONT_UI_SMALL)
			clay.TextDynamic(lines, txt_wrap(th.text_muted, FONT_UI_SMALL))
		}
		sp_md.confirm_busy = false
		if confirm != nil do sp_md_confirm_row(confirm^, inner)
	}
}

@(private = "file")
sp_md_actions :: proc(actions: []Sp_Md_Action) {
	for a in actions do sp_ex_btn(a.id, a.label, a.hit, primary = a.primary, warn = a.warn, active = a.active, disabled = a.disabled, tip = a.tip)
}

@(private = "file")
sp_md_confirm_row :: proc(c: Sp_Md_Confirm, inner: f32) {
	th := theme()
	sp_md.confirm_busy = c.busy
	col := c.safe ? th.accent : th.error
	if clay.UI(clay.ID("sp_md_confirm"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(with_alpha(col, 0.10)),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(with_alpha(col, 0.6)), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		lines, _ := wrap_clip(c.text, inner - px(2 * SP_2), 4)
		clay.TextDynamic(lines, txt_wrap(th.text))
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			ok_id := c.ok_id.id != 0 ? c.ok_id : clay.ID("sp_md_confirm_ok")
			label := c.busy && c.busy_label != "" ? c.busy_label : c.ok_label
			sp_ex_btn(ok_id, label, c.ok, primary = c.safe, warn = !c.safe, disabled = c.busy)
			sp_ex_btn(clay.ID("sp_md_confirm_no"), "Cancel", {kind = .Md_Confirm_Cancel}, disabled = c.busy, tip = "Esc")
		}
	}
}

// Long text (a skill's body, a raw file, a preview, a diff) in a framed well as tall as its text,
// in the detail's scroll: all of it, never cut, and no scroller of its own (put it last in the
// detail, so what follows it is not under 400 lines). Drawn in chunks of SP_LONG_TEXT_CHUNK lines.
sp_long_text :: proc(id: clay.ElementId, text: string, w: f32, mono := true) {
	th := theme()
	font: u16 = mono ? FONT_MONO : FONT_UI_SMALL
	lines := sp_wrap_lines(text, max(px(40), w - px(2 * SP_2)), font)
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_field),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		for i := 0; i < len(lines); i += SP_LONG_TEXT_CHUNK {
			clay.TextDynamic(strings.join(lines[i:min(i + SP_LONG_TEXT_CHUNK, len(lines))], "\n", context.temp_allocator), txt_wrap(th.text_secondary, font))
		}
	}
}

// `text`'s lines, each broken to fit `w` (at a space when one fits, else between characters),
// its indentation kept (temp allocator).
sp_wrap_lines :: proc(text: string, w: f32, font: u16) -> []string {
	kind, bold := font_id_split(font)
	out := make([dynamic]string, 0, 64, context.temp_allocator)
	src := strings.trim_right(text, "\n")
	for line in strings.split_lines_iterator(&src) {
		rest := strings.trim_right(line, "\r")
		for rest != "" && text_w(rest, font) > w {
			fit := text_fit(rest, w, kind, bold, font_id_italic(font), font_id_semibold(font))
			cut := fit > 0 ? strings.last_index_byte(rest[:min(fit + 1, len(rest))], ' ') : -1
			if cut <= 0 do cut = max(fit, 1)
			for cut < len(rest) && rest[cut] & 0xC0 == 0x80 do cut += 1 // not inside a character
			append(&out, rest[:cut])
			rest = strings.trim_left(rest[cut:], " ")
		}
		append(&out, rest)
	}
	return out[:]
}

// ---- selection, confirmation, keys ----

// The selected row, while the layout draws it (inside sp_md_scroll(.List)): into view in the list
// once the selection moved (sp_md_selected, ↑/↓, ← Back) or the window was resized. Its box is the last layout's, at that
// layout's scroll offset: moved by what the scroll did since.
sp_md_keep_selected :: proc(row_id: clay.ElementId) {
	if !sp_md.keep do return
	app.redraw = true
	d := clay.GetElementData(row_id)
	if !d.found || d.boundingBox.height <= 0 || !clay.GetScrollContainerData(sp_md_scroll_id(.List)).found do return
	r := d.boundingBox
	r.y += sp_md.list_y[1] - sp_md.list_y[0]
	moved := scroll_keep_rect_visible(sp_md_scroll_id(.List), r, px(SP_1))
	if sp_md.settle > 0 do sp_md.settle -= 1
	else if !moved do sp_md.keep = false
}

// A section calls it when the user picks a row (a click, ↑/↓): the row is kept in view, and in a
// narrow window a click shows the detail (↑/↓ stay in the list).
sp_md_selected :: proc() {
	sp_md.keep = true
	if !sp_md.stepping do sp_md.show_detail = true
	app.redraw = true
}

// Narrow: the detail shows (a question it asks, such as "Discard your changes?", is seen).
sp_md_show_detail :: proc() {
	sp_md.show_detail = true
	app.redraw = true
}

// A search result in another section: the section's state starts over now, not at the next
// layout, and the item picked shows (narrow: its detail) and is kept in view in the list.
sp_md_jump :: proc(sec: core.Setting_Section) {
	sp_md_frame_begin(sec)
	sp_md_selected()
}

// Narrow: the pane shown (true: the detail).
sp_md_showing_detail :: proc() -> bool {return sp_md.show_detail}

sp_md_back :: proc() {
	sp_md.show_detail = false
	sp_md.keep = true
	sp_md_confirm_close()
	app.redraw = true
}

// carry: it stays when the next layout's detail shows another item (+ New closed to ask it).
sp_md_confirm_open :: proc(key: string, carry := false) {
	delete(sp_md.confirm)
	sp_md.confirm = strings.clone(key)
	sp_md.confirm_busy = false
	sp_md.confirm_carry = carry
	app.redraw = true
}

sp_md_confirm_shown :: proc(key: string) -> bool {return sp_md.confirm != "" && sp_md.confirm == key}

sp_md_confirm_any :: proc() -> bool {return sp_md.confirm != ""}

sp_md_confirm_close :: proc() {
	if sp_md.confirm == "" do return
	delete(sp_md.confirm)
	sp_md.confirm = ""
	sp_md.confirm_busy = false
	app.redraw = true
}

sp_md_click :: proc(h: Hit_Spage_Ex) -> bool {
	#partial switch h.kind {
	case .Md_Back:
		sp_md_back()
	case .Md_Confirm_Cancel:
		sp_md_confirm_close()
	case:
		return false
	}
	return true
}

// Esc while the section shows: the confirmation, then a drawer (the section's own, or an Atlas
// drawer the section draws), then the narrow detail (back to the list). False: nothing to close.
sp_md_escape :: proc(sec: core.Setting_Section) -> bool {
	if sp_md.confirm != "" {
		if !sp_md.confirm_busy do sp_md_confirm_close()
		return true
	}
	if sp_md.shown && sp_md.keys.escape != nil && sp_md.keys.escape() do return true
	if sp_md_drawer_escape(sec) do return true
	if sp_md.shown && !sp_md.md.wide && sp_md.show_detail {
		sp_md_back()
		return true
	}
	return false
}

// The Atlas drawers Settings draws (Skills: adopt, adopt all, remove; Instructions: adopt), as
// Esc closes them in Atlas: not while their command runs.
@(private = "file")
sp_md_drawer_escape :: proc(sec: core.Setting_Section) -> bool {
	if atlas_page.drawer == nil do return false
	#partial switch d in atlas_page.drawer {
	case Atlas_Drawer_Skill_Adopt:
		if sec != .Skills do return false
		if atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Confirm do return true
		if atlas_page.skill_adopt_op == .Single_Preview do atlas_skill_adopt_op_clear(abandon = true)
	case Atlas_Drawer_Skills_Adopt_All:
		if sec != .Skills do return false
		if atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Bulk_Confirm do return true
		if atlas_page.skill_adopt_op == .Bulk_Preview do atlas_skill_adopt_op_clear(abandon = true)
	case Atlas_Drawer_Skill_Remove:
		if sec != .Skills do return false
	case Atlas_Drawer_Inst_Adopt:
		if sec != .Instructions do return false
		if atlas_page.inst_adopt_async.active && atlas_page.inst_adopt_op == .Confirm do return true
		if atlas_page.inst_adopt_op == .Preview do atlas_inst_adopt_op_clear(abandon = true)
	case:
		return false
	}
	atlas_drawer_clear()
	app.redraw = true
	return true
}

// ↑/↓ with the list's hook (and no other field than the list's filter taking the keys).
sp_md_step :: proc(d: int) -> bool {
	if !sp_md.shown || sp_md.keys.step == nil do return false
	if sp_md.show_detail && !sp_md.md.wide do return false
	sp_md.stepping = true
	sp_md.keys.step(d)
	sp_md.stepping = false
	app.redraw = true
	return true
}

sp_md_filter_has_keys :: proc() -> bool {
	return sp_md.shown && sp_md.keys.filter != nil && spage.active_field == sp_md.keys.filter
}

// ⌘F: the list's filter (narrow: the list comes back first).
sp_md_focus_filter :: proc() -> bool {
	if !sp_md.shown || sp_md.keys.filter == nil do return false
	if !sp_md.md.wide && sp_md.show_detail do sp_md_back()
	sp_focus_field(sp_md.keys.filter, sp_md.keys.filter_text, sp_md.keys.filter_box)
	return true
}

// ---- the Settings button (one for every authoring page) ----

// A layout-registered button: secondary by default; primary (the one thing to do), warn
// (destructive), active (a chip or toggle that is on), disabled (with a reason in tip).
sp_ex_btn :: proc(id: clay.ElementId, label: string, hit: Hit_Spage_Ex, primary := false, warn := false, active := false, disabled := false, tip := "", max_w: f32 = 0) {
	th := theme()
	if !disabled do ui_hit_reg(id, hit, tip = tip)
	hov := !disabled && ui_hover == Hit(hit)
	h := disabled ? f32(0) : fade(id, 0, hov ? 1 : 0, DUR_HOVER)
	bg: clay.Color
	fg: core.Rgba
	if disabled {
		bg = cc(mix(th.bg_elevated, th.text, TINT_BUTTON * 0.5))
		fg = with_alpha(th.text_muted, DISABLED_ALPHA + 0.2)
	} else if primary {
		bg = cc(mix(th.accent, th.text, h * TINT_PRIMARY_HOVER))
		fg = th.text_on_accent
	} else if warn {
		bg = cc(mix(th.bg_elevated, th.error, 0.20 + 0.14 * h))
		fg = th.error
	} else if active {
		bg = cc(mix(th.bg_sidebar, th.accent, 0.24 + 0.12 * h))
		fg = th.text
	} else {
		bg = cc(mix(th.bg_elevated, th.text, TINT_BUTTON + h * (TINT_BUTTON_HOVER - TINT_BUTTON)))
		fg = th.text_secondary
	}
	bcol: core.Rgba
	if active do bcol = with_alpha(th.accent, 0.65)
	else if warn do bcol = with_alpha(th.error, 0.55)
	clip_lim := max_w > 0 ? max_w : max(px(80), spage.body_w * 0.45)
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(SEGMENT_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = bcol.a > 0 ? clay.BorderElementConfig{color = cc(bcol), width = clay.BorderOutside(pu(core.BORDER_W))} : clay.BorderElementConfig{},
	}) {
		clay.TextDynamic(clip(label, clip_lim, FONT_UI_SMALL), txt_single(fg, FONT_UI_SMALL))
	}
}

sp_ex_btn_w :: proc(label: string) -> f32 {
	return text_w(label, FONT_UI_SMALL) + px(2 * SP_2 + 2)
}

// Whether a press at (x, y) is on the Settings page's focused field where it shows. Its box is
// Clay's, which ignores clipping: a field in a pane or the page body that scrolls (a skill's body
// editor as tall as its text) reaches past the pane's top and bottom, over the pinned header and
// its buttons. A press there is the header's, not the field's.
sp_field_press_inside :: proc(box_id: clay.ElementId, x, y: f32) -> bool {
	if !field_inside(box_id, x, y) do return false
	fb := clay.GetElementData(box_id).boundingBox
	for cid in ([3]clay.ElementId{sp_md_scroll_id(.Detail), sp_md_scroll_id(.List), clay.ID("spbody")}) {
		c := clay.GetElementData(cid)
		if !c.found do continue
		cb := c.boundingBox
		holds := fb.x >= cb.x - 1 && fb.x + fb.width <= cb.x + cb.width + 1 && fb.y < cb.y + cb.height && fb.y + fb.height > cb.y
		if holds do return inside(cid, x, y)
	}
	return true
}
