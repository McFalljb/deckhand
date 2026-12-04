package main

// Action items UI: right-sidebar section and centered answer overlay for non-blocking
// questions a pi agent files with the `action_item` tool (core/action_items.odin).
//
// Reuses ui_job_sheet.odin's modal pattern (Focus_Take/Focus_Release "action_item",
// multi-line Text_Field, IME, paste, chrome scroll, theming). Markdown context is parsed
// with md_parse and rendered strictly as inert text data (never opens links, loads images,
// or interprets HTML).

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

Hit_Action_Item :: struct {
	tab_id:  u64,
	item_id: string,
}

Action_Item_Hit_Kind :: enum u8 {
	Scrim,
	Close,
	Option,
	Field,
	Cancel,
	Submit,
}

Hit_Action_Item_UI :: struct {
	what:  Action_Item_Hit_Kind,
	index: int,
}

Action_Item_Focus :: enum u8 {
	Options,
	Field,
	Cancel,
	Submit,
}

Action_Item_Md_Kind :: enum u8 {
	Heading,
	Paragraph,
	Code,
	Quote,
	List_Item,
	Rule,
	Raw_Html,
	Table_Row,
}

Action_Item_Md_Block :: struct {
	kind:   Action_Item_Md_Kind,
	level:  u8,
	indent: int,
	prefix: string,
	text:   string,
}

@(private = "file")
Action_Item_Finished :: struct {
	request_id: u64,
	ok:         bool,
	error:      string,
}

Action_Item_UI :: struct {
	open:        bool,
	tab_id:      u64,
	item_id:     string, // heap
	selected:    [core.ACTION_ITEM_OPTIONS_MAX]bool,
	opt_cursor:  int,
	field:       Text_Field,
	focus:       Action_Item_Focus,
	submitting:  bool,
	calling:     bool,
	pending_req: u64,
	finished:    [dynamic]Action_Item_Finished,
	err:         string, // heap
	caret_shown: string, // temp allocator; "" when field not drawn as focused
	caret_at:    int,
	md_src:      string, // heap copy of last parsed Markdown context
	md_doc:      ^Md_Doc,
}

action_item_ui: Action_Item_UI

ACTION_ITEM_ANSWER_WAIT :: 5 * time.Second
ACTION_ITEM_CARD_MAX_W :: 680

action_item_open :: proc() -> bool {return action_item_ui.open}

@(private = "file")
ai_set_s :: proc(dst: ^string, v: string) {
	delete(dst^, runtime.heap_allocator())
	dst^ = strings.clone(v, runtime.heap_allocator())
}

@(private = "file")
ai_clear_finished :: proc() {
	heap := runtime.heap_allocator()
	for f in action_item_ui.finished do delete(f.error, heap)
	clear(&action_item_ui.finished)
}

@(private = "file")
ai_free_md :: proc() {
	if action_item_ui.md_doc != nil {
		md_free(action_item_ui.md_doc)
		action_item_ui.md_doc = nil
	}
	delete(action_item_ui.md_src, runtime.heap_allocator())
	action_item_ui.md_src = ""
}

// Active right-sidebar tab for the current view (regular session, Chat, or Atlas Control Center).
action_item_active_tab :: proc() -> ^core.Tab {
	cs := atlas_page_shown() ? core.home_session() : core.cur_view()
	return core.right_panels_tab(cs)
}

// Finds the currently open item in state (nil if delivered, withdrawn, or its tab closed).
action_item_current :: proc() -> (^core.Tab, ^core.Action_Item) {
	if !action_item_ui.open do return nil, nil
	_, tab, _ := find_tab(action_item_ui.tab_id)
	if tab == nil do return nil, nil
	for &it in tab.action_items {
		if it.id == action_item_ui.item_id do return tab, &it
	}
	return tab, nil
}

// Ordered indices of a tab's action items: open items first, then answered_pending.
action_item_order :: proc(pt: ^core.Tab, allocator := context.temp_allocator) -> []int {
	if pt == nil || len(pt.action_items) == 0 do return nil
	out := make([dynamic]int, 0, len(pt.action_items), allocator)
	for it, i in pt.action_items do if it.status == .Open do append(&out, i)
	for it, i in pt.action_items do if it.status != .Open do append(&out, i)
	return out[:]
}

// Opens the overlay for (tab_id, item_id). Pre-fills prior selections/text when reopening a queued answer.
action_item_open_for :: proc(tab_id: u64, item_id: string) -> bool {
	_, tab, _ := find_tab(tab_id)
	if tab == nil do return false
	item: ^core.Action_Item
	for &it in tab.action_items {
		if it.id == item_id {
			item = &it
			break
		}
	}
	if item == nil do return false
	if palette_is_open() do ui_do(core.Set_Focus{""})
	if menu.open do menu_close()
	u := &action_item_ui
	u.tab_id = tab_id
	ai_set_s(&u.item_id, item.id)
	u.selected = {}
	u.opt_cursor = 0
	for idx in item.answer_selected {
		if idx >= 0 && idx < len(item.options) && idx < core.ACTION_ITEM_OPTIONS_MAX {
			u.selected[idx] = true
		}
	}
	u.field.multiline = true
	tf_set(&u.field, item.answer_text)
	u.field.anchor = u.field.cursor // caret at end, no selection so typing appends
	u.focus = (item.mode != .Open && len(item.options) > 0) ? .Options : .Field
	u.submitting = false
	u.calling = false
	u.pending_req = 0
	ai_clear_finished()
	ai_set_s(&u.err, "")
	u.caret_shown = ""
	u.caret_at = 0
	was_open := u.open
	u.open = true
	if d := clay.GetScrollContainerData(clay.ID("act_body")); d.found do d.scrollPosition^ = {}
	if !was_open {
		if !client.attached {
			core.inbox_drain()
			client_call(core.Focus_Take{widget = "action_item"}, .Internal)
		} else {
			client_internal(core.Focus_Take{widget = "action_item"})
		}
	}
	app.redraw = true
	return true
}

// Opens the first open action item (or first queued item if none open) on the active right-sidebar tab.
action_item_open_first :: proc() -> bool {
	pt := action_item_active_tab()
	if pt == nil || len(pt.action_items) == 0 do return false
	order := action_item_order(pt)
	if len(order) == 0 do return false
	return action_item_open_for(pt.id, pt.action_items[order[0]].id)
}

// Short detail for the "Answer open action item" palette row.
action_item_palette_detail :: proc() -> string {
	pt := action_item_active_tab()
	if pt == nil || len(pt.action_items) == 0 do return ""
	open_n := core.tab_open_action_items_count(pt^)
	order := action_item_order(pt)
	first := pt.action_items[order[0]]
	if open_n > 0 do return fmt.tprintf("%d open · %s", open_n, first.title)
	return fmt.tprintf("%d queued · %s", len(pt.action_items), first.title)
}

action_item_close :: proc() {
	u := &action_item_ui
	if !u.open do return
	u.open = false
	u.submitting = false
	u.calling = false
	u.pending_req = 0
	u.caret_shown = ""
	u.caret_at = 0
	ai_clear_finished()
	ai_set_s(&u.err, "")
	ai_free_md()
	ime_cancel()
	if !client.attached {
		core.inbox_drain()
		client_call(core.Focus_Release{widget = "action_item"}, .Internal)
	} else {
		client_internal(core.Focus_Release{widget = "action_item"})
	}
	app.redraw = true
}

// Focused multi-line text field only when the overlay is open and focus is on .Field.
action_item_focused_field :: proc() -> (^Text_Field, clay.ElementId, clay.ElementId) {
	if !action_item_ui.open || action_item_ui.focus != .Field do return nil, {}, {}
	return &action_item_ui.field, clay.ID("acttext"), clay.ID("actfield")
}

// Caret rect for IME candidate window placement.
action_item_caret_rect :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> ([4]f32, bool) {
	u := &action_item_ui
	if !u.open || u.focus != .Field || u.caret_shown == "" do return {}, false
	return multiline_caret_rect(cmds, u.caret_shown, u.caret_at)
}

// ---- inert Markdown rendering (strictly data: no clickable links, no images, no HTML) ----

@(private = "file")
ai_inlines_text :: proc(b: ^strings.Builder, node: ^Md_Inline) {
	for cur := node; cur != nil; cur = cur.next {
		switch cur.kind {
		case .Root, .Emph, .Strong, .Strike:
			ai_inlines_text(b, cur.first)
		case .Text:
			strings.write_string(b, cur.text)
		case .Softbreak:
			strings.write_byte(b, ' ')
		case .Linebreak:
			strings.write_byte(b, '\n')
		case .Code:
			strings.write_byte(b, '`')
			strings.write_string(b, cur.text)
			strings.write_byte(b, '`')
		case .Html:
			// Raw inline HTML rendered strictly as literal text, never interpreted.
			strings.write_string(b, cur.text)
		case .Link:
			// Links rendered strictly as inert text, never clickable or followed.
			lb := strings.builder_make(context.temp_allocator)
			ai_inlines_text(&lb, cur.first)
			label := strings.to_string(lb)
			if label != "" {
				strings.write_string(b, label)
				if cur.url != "" && cur.url != label {
					strings.write_string(b, " (")
					strings.write_string(b, cur.url)
					strings.write_byte(b, ')')
				}
			} else if cur.url != "" {
				strings.write_string(b, cur.url)
			}
		case .Image:
			// Images rendered strictly as inert alt text, never fetched or decoded.
			ab := strings.builder_make(context.temp_allocator)
			ai_inlines_text(&ab, cur.first)
			alt := strings.trim_space(strings.to_string(ab))
			if alt != "" {
				strings.write_string(b, "[image: ")
				strings.write_string(b, alt)
				strings.write_byte(b, ']')
			} else {
				strings.write_string(b, "[image]")
			}
		}
	}
}

@(private = "file")
ai_inline_root :: proc(inl: ^Md_Inline, fallback: string, allocator := context.temp_allocator) -> string {
	if inl == nil do return strings.clone(fallback, allocator)
	b := strings.builder_make(allocator)
	ai_inlines_text(&b, inl.first)
	return strings.to_string(b)
}

@(private = "file")
ai_collect_blocks :: proc(out: ^[dynamic]Action_Item_Md_Block, blk: ^Md_Block, indent: int, quote: bool, allocator: runtime.Allocator) {
	if blk == nil do return
	switch blk.kind {
	case .Document:
		for ch in blk.children do ai_collect_blocks(out, ch, indent, quote, allocator)
	case .Block_Quote:
		for ch in blk.children do ai_collect_blocks(out, ch, indent + 1, true, allocator)
	case .List:
		num := blk.start > 0 ? blk.start : 1
		for ch in blk.children {
			if ch.kind != .Item do continue
			prefix := "•"
			if ch.task == 1 do prefix = "☐"
			else if ch.task == 2 do prefix = "☑"
			else if blk.ordered do prefix = fmt.aprintf("%d.", num, allocator = allocator)
			num += 1
			first_para := true
			for sub in ch.children {
				if first_para && sub.kind == .Paragraph {
					first_para = false
					append(out, Action_Item_Md_Block{
						kind   = .List_Item,
						indent = indent,
						prefix = prefix,
						text   = ai_inline_root(sub.inl, sub.text, allocator),
					})
				} else {
					ai_collect_blocks(out, sub, indent + 1, quote, allocator)
				}
			}
			if first_para {
				append(out, Action_Item_Md_Block{kind = .List_Item, indent = indent, prefix = prefix, text = ""})
			}
		}
	case .Item:
		for ch in blk.children do ai_collect_blocks(out, ch, indent, quote, allocator)
	case .Heading:
		append(out, Action_Item_Md_Block{
			kind   = .Heading,
			level  = blk.level,
			indent = indent,
			text   = ai_inline_root(blk.inl, blk.text, allocator),
		})
	case .Paragraph:
		append(out, Action_Item_Md_Block{
			kind   = quote ? .Quote : .Paragraph,
			indent = indent,
			text   = ai_inline_root(blk.inl, blk.text, allocator),
		})
	case .Code_Block:
		append(out, Action_Item_Md_Block{
			kind   = .Code,
			indent = indent,
			text   = strings.trim_right(blk.text, "\n"),
		})
	case .Html_Block:
		append(out, Action_Item_Md_Block{
			kind   = .Raw_Html,
			indent = indent,
			text   = strings.trim_right(blk.text, "\n"),
		})
	case .Thematic_Break:
		append(out, Action_Item_Md_Block{kind = .Rule, indent = indent})
	case .Table:
		for row in blk.children {
			if row.kind != .Table_Row do continue
			rb := strings.builder_make(allocator)
			for cell, ci in row.children {
				if ci > 0 do strings.write_string(&rb, "  |  ")
				strings.write_string(&rb, ai_inline_root(cell.inl, cell.text, context.temp_allocator))
			}
			append(out, Action_Item_Md_Block{
				kind   = .Table_Row,
				level  = row.header ? 1 : 0,
				indent = indent,
				text   = strings.to_string(rb),
			})
		}
	case .Table_Row, .Table_Cell:
	}
}

// Parses Markdown context into inert visual blocks (no link targets, no image loads, no HTML execution).
action_item_markdown_blocks :: proc(md: string, allocator := context.temp_allocator) -> []Action_Item_Md_Block {
	if strings.trim_space(md) == "" do return nil
	doc := md_parse(md)
	defer md_free(doc)
	out := make([dynamic]Action_Item_Md_Block, 0, 8, allocator)
	ai_collect_blocks(&out, doc.root, 0, false, allocator)
	return out[:]
}

@(private = "file")
ai_cached_md_blocks :: proc(md: string) -> []Action_Item_Md_Block {
	if strings.trim_space(md) == "" do return nil
	u := &action_item_ui
	if u.md_doc == nil || u.md_src != md {
		ai_free_md()
		u.md_src = strings.clone(md, runtime.heap_allocator())
		u.md_doc = md_parse(u.md_src)
	}
	out := make([dynamic]Action_Item_Md_Block, 0, 8, context.temp_allocator)
	ai_collect_blocks(&out, u.md_doc.root, 0, false, context.temp_allocator)
	return out[:]
}

// ---- right sidebar section ----

// Draws the Action items section at the top of the right sidebar when pt has items.
// Clips titles with ellipsis and never displays default_plan in sidebar rows.
action_item_section :: proc(pt: ^core.Tab, width: f32) {
	if pt == nil || len(pt.action_items) == 0 do return
	th := theme()
	open_n := core.tab_open_action_items_count(pt^)
	title := open_n > 0 ? fmt.tprintf("Action items · %d", open_n) : fmt.tprintf("Action items · %d queued", len(pt.action_items))
	folded := core.panel_collapsed("action_items")
	hid := clay.ID("acthead")
	bg, em := overlay(hid, false, ui_hover == Hit(Hit_Panel_Head("action_items")))
	chevron := folded ? "▸" : "▾"
	if clay.UI(hid)({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(HEADER_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		col := mix(th.text_muted, th.text_secondary, em)
		room := width - px(3 * SP_2) - text_w(chevron)
		clay.TextDynamic(chevron, txt(col))
		clay.TextDynamic(clip(title, room, WEIGHT_HEADER), txt(col, WEIGHT_HEADER))
	}
	if folded do return
	order := action_item_order(pt)
	for item_idx, row_idx in order {
		it := pt.action_items[item_idx]
		rid := clay.ID("actitem", u32(row_idx))
		hov := false
		if h, is := ui_hover.(Hit_Action_Item); is && h.tab_id == pt.id && h.item_id == it.id do hov = true
		active := action_item_ui.open && action_item_ui.tab_id == pt.id && action_item_ui.item_id == it.id
		rbg, rem := overlay(rid, active, hov)
		queued := it.status == .Answered_Pending
		badge := queued ? "✓" : "●"
		badge_col := queued ? th.done : th.waiting
		suffix := queued ? " · queued" : ""
		badge_w := text_w(badge) + px(SP_2)
		suffix_w := suffix != "" ? text_w(suffix, FONT_UI_SMALL) + px(SP_1) : 0
		room := max(width - px(2 * SP_2) - badge_w - suffix_w, px(36))
		if clay.UI(rid)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(PANEL_ROW_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
			backgroundColor = rbg,
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		}) {
			clay.TextDynamic(badge, txt(badge_col))
			tcol := queued ? mix(th.text_secondary, th.text, rem) : th.text
			clay.TextDynamic(clip(it.title, room), txt(tcol))
			if suffix != "" {
				spacer()
				clay.TextDynamic("queued", txt(th.text_muted, FONT_UI_SMALL))
			}
		}
	}
}

action_item_sidebar_hit :: proc(pt: ^core.Tab) -> Hit {
	if pt == nil || len(pt.action_items) == 0 do return nil
	if clay.PointerOver(clay.ID("acthead")) do return Hit_Panel_Head("action_items")
	if core.panel_collapsed("action_items") do return nil
	order := action_item_order(pt)
	for item_idx, row_idx in order {
		if clay.PointerOver(clay.ID("actitem", u32(row_idx))) {
			return Hit_Action_Item{tab_id = pt.id, item_id = pt.action_items[item_idx].id}
		}
	}
	return nil
}

action_item_row_tip :: proc(h: Hit_Action_Item) -> (string, string) {
	_, tab, _ := find_tab(h.tab_id)
	if tab == nil do return "", ""
	for it in tab.action_items {
		if it.id != h.item_id do continue
		if it.status == .Answered_Pending {
			return fmt.tprintf("%s\nAnswer queued for end of turn — click to edit", it.title), ""
		}
		return fmt.tprintf("%s\nClick to answer", it.title), ""
	}
	return "", ""
}

// ---- overlay layout ----

@(private = "file")
ai_has_options :: proc(it: ^core.Action_Item) -> bool {
	return it != nil && it.mode != .Open && len(it.options) > 0
}

@(private = "file")
ai_has_field :: proc(it: ^core.Action_Item) -> bool {
	return it != nil && (it.mode == .Open || it.allow_free_text)
}

@(private = "file")
ai_focus_ring :: proc(focused: bool) -> clay.BorderElementConfig {
	th := theme()
	if !focused do return {}
	return {color = cc(th.accent), width = clay.BorderOutside(pu(FOCUS_RING_W))}
}

@(private = "file")
ai_draw_md_blocks :: proc(blocks: []Action_Item_Md_Block) {
	th := theme()
	for b in blocks {
		pad_l := pu(f32(b.indent * SP_3))
		switch b.kind {
		case .Heading:
			cfg := txt(th.text, WEIGHT_BOLD)
			cfg.wrapMode = .Words
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pad_l, 0, pu(SP_1), 0}}}) {
				clay.TextDynamic(b.text, cfg)
			}
		case .Paragraph:
			cfg := txt(th.text, FONT_UI)
			cfg.wrapMode = .Words
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pad_l, 0, 0, 0}}}) {
				clay.TextDynamic(b.text, cfg)
			}
		case .Quote:
			cfg := txt(th.text_secondary, FONT_UI)
			cfg.wrapMode = .Words
			if clay.UI()({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
				border = {color = cc(th.border), width = {left = pu(2)}},
			}) {
				clay.TextDynamic(b.text, cfg)
			}
		case .List_Item:
			cfg := txt(th.text, FONT_UI)
			cfg.wrapMode = .Words
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pad_l, 0, 0, 0}, childGap = pu(SP_2)}}) {
				clay.TextDynamic(b.prefix, txt(th.text_muted, FONT_UI))
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
					clay.TextDynamic(b.text, cfg)
				}
			}
		case .Code, .Raw_Html:
			cfg := txt(b.kind == .Raw_Html ? th.text_muted : th.text_secondary, FONT_MONO)
			cfg.wrapMode = .Words
			if clay.UI()({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
				backgroundColor = cc(th.bg_field),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
			}) {
				clay.TextDynamic(b.text, cfg)
			}
		case .Rule:
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(1))}}, backgroundColor = cc(th.border)}) {}
		case .Table_Row:
			cfg := txt(b.level > 0 ? th.text : th.text_secondary, b.level > 0 ? WEIGHT_BOLD : FONT_MONO)
			cfg.wrapMode = .Words
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pad_l, 0, 0, 0}}}) {
				clay.TextDynamic(b.text, cfg)
			}
		}
	}
}

action_item_layout :: proc(w, h: f32) {
	action_item_ui.caret_shown = ""
	if !action_item_open() do return
	th := theme()
	u := &action_item_ui
	_, it := action_item_current()

	box_w := min(px(ACTION_ITEM_CARD_MAX_W), max(w - px(2 * SP_4), px(320)))
	max_h := max(min(h - px(SHEET_TOP / 2 + SP_4), h * 0.85), px(280))

	if clay.UI(clay.ID("act_scrim"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(h)}, padding = {pu(SP_4), pu(SP_4), pu(SHEET_TOP / 2), pu(SP_4)}, childAlignment = {x = .Center, y = .Center}},
		backgroundColor = cc(th.scrim),
		floating = {attachTo = .Root, zIndex = 10},
	}) {
		if clay.UI(clay.ID("act_box"))({
			layout = {
				sizing = {clay.SizingFixed(box_w), clay.SizingFit({min = min(px(280), max_h), max = max_h})},
				layoutDirection = .TopToBottom,
				padding = clay.PaddingAll(pu(SP_3)),
				childGap = pu(SP_2),
			},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD + SP_1)),
			border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
		}) {
			// ---- header ----
			if clay.UI(clay.ID("act_head"))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit({min = px(HEADER_H)})}, childGap = pu(SP_2), childAlignment = {y = .Center}},
			}) {
				title_str := it != nil ? it.title : "Action item unavailable"
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
					tcfg := txt(th.text, WEIGHT_BOLD)
					tcfg.wrapMode = .Words
					clay.TextDynamic(title_str, tcfg)
				}
				if it != nil {
					pill_text := it.status == .Answered_Pending ? "Queued" : "Open"
					pill_col := it.status == .Answered_Pending ? th.done : th.waiting
					if clay.UI()({
						layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_SMALL_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
						cornerRadius = clay.CornerRadiusAll(px(CHIP_SMALL_H / 2)),
						border = {color = cc(pill_col), width = clay.BorderOutside(pu(core.BORDER_W))},
					}) {
						clay.TextDynamic(pill_text, txt(pill_col, FONT_UI_SMALL))
					}
					clay.TextDynamic(it.id, txt(th.text_muted, FONT_UI_SMALL))
				}
				cid := clay.ID("actbtn", u32(Action_Item_Hit_Kind.Close))
				cbg, cem := overlay(cid, false, ui_hover == Hit(Hit_Action_Item_UI{what = .Close}))
				if clay.UI(cid)({
					layout = {sizing = {clay.SizingFixed(px(BUTTON_H)), clay.SizingFixed(px(BUTTON_H))}, childAlignment = {x = .Center, y = .Center}},
					backgroundColor = cbg,
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					clay.TextDynamic("×", txt(mix(th.text_muted, th.text, cem)))
				}
			}

			// ---- scrollable body ----
			if clay.UI(clay.ID("act_body"))({
				layout = {
					sizing = {clay.SizingGrow(), clay.SizingGrow()},
					layoutDirection = .TopToBottom,
					padding = {0, pu(SP_1), pu(SP_1), pu(SP_1)},
					childGap = pu(SP_2),
				},
				clip = {vertical = true, childOffset = clay.GetScrollOffset()},
			}) {
				if it == nil {
					cfg := txt(th.text_secondary, FONT_UI)
					cfg.wrapMode = .Words
					clay.TextDynamic("This action item was delivered, withdrawn, or its tab closed.", cfg)
				} else {
					if blocks := ai_cached_md_blocks(it.body); len(blocks) > 0 {
						if clay.UI(clay.ID("act_context"))({
							layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(SP_2)},
						}) {
							ai_draw_md_blocks(blocks)
						}
					}

					if it.default_plan != "" {
						cfg := txt(th.text_muted, FONT_UI_SMALL)
						cfg.wrapMode = .Words
						if clay.UI(clay.ID("act_plan"))({
							layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
							backgroundColor = cc(th.bg_panel),
							cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
						}) {
							clay.TextDynamic(fmt.tprintf("Default / in the meantime: %s", it.default_plan), cfg)
						}
					}

					if ai_has_options(it) {
						hint := it.mode == .Multi ? "Choose one or more (keys 1–9)" : "Choose one (keys 1–9)"
						clay.TextDynamic(hint, txt(th.text_secondary, FONT_UI_SMALL))
						for opt, i in it.options {
							oid := clay.ID("actopt", u32(i))
							sel := i < core.ACTION_ITEM_OPTIONS_MAX && u.selected[i]
							cur := u.focus == .Options && u.opt_cursor == i
							hov := ui_hover == Hit(Hit_Action_Item_UI{what = .Option, index = i})
							obg, _ := overlay(oid, sel, hov)
							border_col := cur ? th.accent : (sel ? th.accent : mix(th.border, th.text_muted, hov ? 0.5 : 0))
							border_w := f32(cur ? FOCUS_RING_W : core.BORDER_W)
							mark := it.mode == .Multi ? (sel ? "☑" : "☐") : (sel ? "●" : "○")
							if clay.UI(oid)({
								layout = {
									sizing = {clay.SizingGrow(), clay.SizingFit({min = px(ROW_H + SP_1)})},
									padding = {pu(SP_2), pu(SP_2), pu(SP_2), pu(SP_2)},
									childGap = pu(SP_2),
									childAlignment = {y = .Top},
								},
								backgroundColor = obg,
								cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
								border = {color = cc(border_col), width = clay.BorderOutside(pu(border_w))},
							}) {
								clay.TextDynamic(mark, txt(sel ? th.accent : th.text_muted))
								if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(SP_1)}}) {
									lcfg := txt(th.text, sel ? WEIGHT_BOLD : WEIGHT_REGULAR)
									lcfg.wrapMode = .Words
									clay.TextDynamic(opt.label, lcfg)
									if opt.description != "" {
										dcfg := txt(th.text_secondary, FONT_UI_SMALL)
										dcfg.wrapMode = .Words
										clay.TextDynamic(opt.description, dcfg)
									}
								}
								if i < 9 {
									clay.TextDynamic(fmt.tprintf("%d", i + 1), txt(th.text_muted, FONT_UI_SMALL))
								}
							}
						}
					}

					if ai_has_field(it) {
						flabel := it.mode == .Open ? "Your answer" : "Additional note (optional)"
						clay.TextDynamic(flabel, txt(th.text_secondary, FONT_UI_SMALL))
						focused := u.focus == .Field
						hov := ui_hover == Hit(Hit_Action_Item_UI{what = .Field})
						if clay.UI(clay.ID("actfield"))({
							layout = {
								sizing = {clay.SizingGrow(), clay.SizingFit({min = px(4 * SHEET_ROW_H)})},
								padding = {pu(SP_2), pu(SP_2), pu(SP_2), pu(SP_2)},
								childAlignment = {y = .Top},
							},
							backgroundColor = cc(th.bg_field),
							cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
							border = {color = cc(focused ? th.accent : mix(th.border, th.text_muted, hov ? 0.5 : 0)), width = clay.BorderOutside(pu(focused ? FOCUS_RING_W : core.BORDER_W))},
						}) {
							s := tf_text(&u.field)
							if s == "" && !focused {
								hcfg := txt(th.text_muted, FONT_UI_SMALL)
								hcfg.wrapMode = .Words
								clay.TextDynamic(it.mode == .Open ? "Type your answer… (⌘↩ to submit)" : "Add optional context or explanation…", hcfg)
							} else {
								shown := s
								if focused {
									shown = strings.concatenate({s[:u.field.cursor], ime.marked, "▏", s[u.field.cursor:]}, context.temp_allocator)
									u.caret_shown = shown
									u.caret_at = u.field.cursor + clamp(ime.caret, 0, len(ime.marked))
								}
								cfg := txt(th.text, FONT_UI)
								cfg.wrapMode = .Words
								if clay.UI(focused ? clay.ID("acttext") : clay.ID("acttext_idle"))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
									clay.TextDynamic(shown, cfg)
								}
							}
						}
					}
				}
			}

			// ---- fixed footer (always visible) ----
			if clay.UI(clay.ID("act_foot"))({
				layout = {
					sizing = {clay.SizingGrow(), clay.SizingFit({min = px(BUTTON_H + SP_1)})},
					padding = {0, 0, pu(SP_1), 0},
					childGap = pu(SP_2),
					childAlignment = {y = .Center},
				},
				border = {color = cc(th.border), width = {top = pu(core.BORDER_W)}},
			}) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
					foot_err := u.err != "" || it == nil
					foot_msg := u.err != "" ? u.err : (it == nil ? "Item is no longer open" : (u.submitting ? "Sending answer…" : "Delivered when the agent's turn ends (or now if idle)"))
					fcfg := txt(foot_err ? th.error : th.text_muted, FONT_UI_SMALL)
					fcfg.wrapMode = .Words
					clay.TextDynamic(foot_msg, fcfg)
				}
				if clay.UI()({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}, border = ai_focus_ring(u.focus == .Cancel), cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD))}) {
					button(clay.ID("actbtn", u32(Action_Item_Hit_Kind.Cancel)), "Cancel", false, ui_hover == Hit(Hit_Action_Item_UI{what = .Cancel}), "Esc")
				}
				submit_label := (it != nil && it.status == .Answered_Pending) ? "Update answer" : "Submit"
				can_submit := it != nil && !u.submitting
				if can_submit {
					if clay.UI()({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}, border = ai_focus_ring(u.focus == .Submit), cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD))}) {
						button(clay.ID("actbtn", u32(Action_Item_Hit_Kind.Submit)), submit_label, true, ui_hover == Hit(Hit_Action_Item_UI{what = .Submit}), "⌘↩")
					}
				} else {
					if clay.UI(clay.ID("actbtn", u32(Action_Item_Hit_Kind.Submit)))({
						layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(BUTTON_H))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childAlignment = {y = .Center}},
						backgroundColor = cc(with_alpha(th.accent, DISABLED_ALPHA)),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
					}) {
						clay.TextDynamic(submit_label, txt(with_alpha(th.text_on_accent, DISABLED_ALPHA), WEIGHT_BOLD))
					}
				}
			}
		}
	}
}

// ---- hit-testing & tooltips ----

action_item_hit :: proc() -> Hit {
	if !action_item_open() do return nil
	for k in ([]Action_Item_Hit_Kind{.Close, .Cancel, .Submit}) {
		if clay.PointerOver(clay.ID("actbtn", u32(k))) do return Hit_Action_Item_UI{what = k}
	}
	if clay.PointerOver(clay.ID("actfield")) do return Hit_Action_Item_UI{what = .Field}
	_, it := action_item_current()
	if it != nil {
		for i in 0 ..< len(it.options) {
			if clay.PointerOver(clay.ID("actopt", u32(i))) do return Hit_Action_Item_UI{what = .Option, index = i}
		}
	}
	if clay.PointerOver(clay.ID("act_box")) do return nil
	if clay.PointerOver(clay.ID("act_scrim")) do return Hit_Action_Item_UI{what = .Scrim}
	return nil
}

action_item_tip :: proc(h: Hit_Action_Item_UI) -> (string, string) {
	switch h.what {
	case .Close, .Cancel: return "Close without submitting", "Esc"
	case .Submit:         return "Submit answer", "⌘↩"
	case .Option:         return "Select or toggle option", h.index < 9 ? fmt.tprintf("%d", h.index + 1) : ""
	case .Field, .Scrim:  return "", ""
	}
	return "", ""
}

// ---- submission & async completion ----

@(private = "file")
action_item_send_answer :: proc(cmd: core.Action_Item_Answer) -> (r: core.Result, request_id: u64) {
	if !client.attached {
		reply: core.Reply
		request_id = core.inbox_submit(cmd, {kind = .UI}, &reply)
		core.inbox_drain()
		r = core.result_clone(reply.result, context.temp_allocator)
		core.result_free(reply.result)
		return
	}
	if client.sock != nil do return client_call_wait(cmd, ACTION_ITEM_ANSWER_WAIT)
	client_facts()
	id := client_next_id()
	client_send_raw(core.window_msg_command(cmd, id))
	for core.window_link_pump() {}
	core.inbox_drain()
	request_id = client.pending[id] or_else 0
	return client_take_result(id), request_id
}

@(private = "file")
action_item_finish :: proc(ok: bool, err: string) {
	u := &action_item_ui
	u.submitting = false
	u.pending_req = 0
	if !ok {
		ai_set_s(&u.err, err != "" ? err : "could not submit answer")
		app.redraw = true
		return
	}
	tab, _ := action_item_current()
	working := tab != nil && tab.agent == .Working
	action_item_close()
	toast_show(working ? "Answer queued for end of turn" : "Answer sent", false)
}

// Handles Finished_Event for a pending Action_Item_Answer (hooked in main.odin's test_event).
action_item_on_event :: proc(ev: core.Event) {
	f, ok := ev.(core.Finished_Event)
	if !ok do return
	u := &action_item_ui
	if !u.open do return
	if u.submitting && u.pending_req != 0 && f.request_id == u.pending_req {
		action_item_finish(f.result.ok, f.result.error)
		return
	}
	if !u.calling || len(u.finished) >= 16 do return
	heap := runtime.heap_allocator()
	append(&u.finished, Action_Item_Finished{f.request_id, f.result.ok, strings.clone(f.result.error, heap)})
}

action_item_submit :: proc() {
	u := &action_item_ui
	if !u.open || u.submitting do return
	_, it := action_item_current()
	if it == nil {
		ai_set_s(&u.err, "This action item is no longer open")
		app.redraw = true
		return
	}
	sel := make([dynamic]int, 0, len(it.options), context.temp_allocator)
	for i in 0 ..< min(len(it.options), core.ACTION_ITEM_OPTIONS_MAX) {
		if u.selected[i] do append(&sel, i)
	}
	text := ai_has_field(it) ? tf_text(&u.field) : ""
	trimmed := strings.trim_space(text)
	if len(sel) == 0 && trimmed == "" {
		ai_set_s(&u.err, "Choose an option or enter an answer")
		app.redraw = true
		return
	}
	ai_set_s(&u.err, "")
	ai_clear_finished()
	u.calling = true
	r, rid := action_item_send_answer(core.Action_Item_Answer{
		tab_id   = u.tab_id,
		item_id  = u.item_id,
		selected = sel[:],
		text     = text,
	})
	u.calling = false
	if !r.ok {
		ai_clear_finished()
		ai_set_s(&u.err, r.error != "" ? r.error : "could not submit answer")
		app.redraw = true
		return
	}
	if !r.pending || rid == 0 {
		ai_clear_finished()
		action_item_finish(true, "")
		return
	}
	u.submitting = true
	u.pending_req = rid
	// Fast path: Finished_Event may have arrived while action_item_send_answer was pumping.
	for f, i in u.finished {
		if f.request_id == rid {
			ok_f := f.ok
			err_f := strings.clone(f.error, context.temp_allocator)
			ordered_remove(&u.finished, i)
			delete(f.error, runtime.heap_allocator())
			ai_clear_finished()
			action_item_finish(ok_f, err_f)
			return
		}
	}
	ai_clear_finished()
	app.redraw = true
}

// ---- input ----

@(private = "file")
ai_toggle_option :: proc(idx: int) {
	u := &action_item_ui
	_, it := action_item_current()
	if !ai_has_options(it) || idx < 0 || idx >= len(it.options) || idx >= core.ACTION_ITEM_OPTIONS_MAX do return
	u.opt_cursor = idx
	if it.mode == .Single {
		u.selected = {}
		u.selected[idx] = true
	} else {
		u.selected[idx] = !u.selected[idx]
	}
	ai_set_s(&u.err, "")
	app.redraw = true
}

@(private = "file")
ai_tab_order :: proc(it: ^core.Action_Item) -> []Action_Item_Focus {
	out := make([dynamic]Action_Item_Focus, 0, 4, context.temp_allocator)
	if ai_has_options(it) do append(&out, Action_Item_Focus.Options)
	if ai_has_field(it) do append(&out, Action_Item_Focus.Field)
	append(&out, Action_Item_Focus.Cancel)
	if it != nil do append(&out, Action_Item_Focus.Submit)
	return out[:]
}

@(private = "file")
ai_click :: proc(h: Hit_Action_Item_UI) {
	u := &action_item_ui
	switch h.what {
	case .Scrim, .Close, .Cancel:
		action_item_close()
	case .Option:
		u.focus = .Options
		ai_toggle_option(h.index)
	case .Field:
		u.focus = .Field
		u.field.cursor = len(u.field.buf)
		u.field.anchor = u.field.cursor
	case .Submit:
		action_item_submit()
	}
}

@(private = "file")
ai_digit_index :: proc(k: sapp.Keycode) -> int {
	#partial switch k {
	case ._1, .KP_1: return 0
	case ._2, .KP_2: return 1
	case ._3, .KP_3: return 2
	case ._4, .KP_4: return 3
	case ._5, .KP_5: return 4
	case ._6, .KP_6: return 5
	case ._7, .KP_7: return 6
	case ._8, .KP_8: return 7
	case ._9, .KP_9: return 8
	case:            return -1
	}
}

// Modal input while the overlay is open: takes everything except ⌘Q.
action_item_event :: proc(e: ^sapp.Event) -> bool {
	if !action_item_open() do return false
	u := &action_item_ui
	_, it := action_item_current()
	f := &u.field
	cmd := e.modifiers & sapp.MODIFIER_SUPER != 0
	alt := e.modifiers & sapp.MODIFIER_ALT != 0
	ctrl := e.modifiers & sapp.MODIFIER_CTRL != 0
	shift := e.modifiers & sapp.MODIFIER_SHIFT != 0

	#partial switch e.type {
	case .KEY_DOWN:
		app.redraw = true
		if cmd {
			app.key_taken = true
			#partial switch e.key_code {
			case .Q:                return false
			case .ENTER, .KP_ENTER: action_item_submit()
			case .A:                if u.focus == .Field do tf_select_all(f)
			case .C:                if u.focus == .Field do if s := tf_selected_text(f); s != "" && win_os.set_clipboard != nil do win_os.set_clipboard(s)
			case .X:
				if u.focus == .Field {
					if s := tf_selected_text(f); s != "" {
						if win_os.set_clipboard != nil do win_os.set_clipboard(s)
						tf_backspace(f)
					}
				}
			case .LEFT:             if u.focus == .Field do tf_home(f, shift)
			case .RIGHT:            if u.focus == .Field do tf_end(f, shift)
			case .BACKSPACE:        if u.focus == .Field do tf_delete_to_start(f)
			}
			return true
		}

		// Digits 1–9 select/toggle options whenever the text box is NOT focused.
		if u.focus != .Field && !alt && !ctrl && !shift && ai_has_options(it) {
			if di := ai_digit_index(e.key_code); di >= 0 && di < len(it.options) {
				app.key_taken = true
				u.focus = .Options
				ai_toggle_option(di)
				return true
			}
		}

		#partial switch e.key_code {
		case .ESCAPE:
			app.key_taken = true
			action_item_close()
			return true
		case .TAB:
			app.key_taken = true
			order := ai_tab_order(it)
			if len(order) > 0 {
				at := 0
				for x, i in order do if x == u.focus do at = i
				u.focus = order[(at + (shift ? len(order) - 1 : 1)) % len(order)]
				if u.focus == .Field {
					f.cursor = len(f.buf)
					f.anchor = f.cursor
				}
			}
			return true
		}

		if u.focus == .Field {
			#partial switch e.key_code {
			case .ENTER, .KP_ENTER, .BACKSPACE, .DELETE: app.key_taken = true
			}
			#partial switch e.key_code {
			case .ENTER, .KP_ENTER: tf_insert(f, "\n")
			case .BACKSPACE: if alt do tf_delete_word_left(f); else do tf_backspace(f)
			case .DELETE:    tf_delete(f)
			case .LEFT:      if alt do tf_word_left(f, shift); else do tf_move(f, -1, shift)
			case .RIGHT:     if alt do tf_word_right(f, shift); else do tf_move(f, 1, shift)
			case .HOME:      tf_home(f, shift)
			case .END:       tf_end(f, shift)
			case .UP:        tf_line_move(f, -1)
			case .DOWN:      tf_line_move(f, 1)
			}
			return true
		}

		// Non-field keyboard controls: arrow/space/enter on Options or buttons.
		app.key_taken = true
		switch u.focus {
		case .Options:
			if ai_has_options(it) {
				#partial switch e.key_code {
				case .UP:               u.opt_cursor = (u.opt_cursor + len(it.options) - 1) % len(it.options)
				case .DOWN:             u.opt_cursor = (u.opt_cursor + 1) % len(it.options)
				case .SPACE, .ENTER, .KP_ENTER: ai_toggle_option(u.opt_cursor)
				}
			}
		case .Cancel:
			if e.key_code == .ENTER || e.key_code == .KP_ENTER || e.key_code == .SPACE do action_item_close()
		case .Submit:
			if e.key_code == .ENTER || e.key_code == .KP_ENTER || e.key_code == .SPACE do action_item_submit()
		case .Field:
		}
		return true

	case .CHAR:
		if u.focus == .Field && !cmd && e.char_code >= 0x20 && e.char_code != 0x7f {
			if r, ok := utf16_unit(&app_surrogate, e.char_code); ok {
				tf_insert(f, utf8_string(r))
				ai_set_s(&u.err, "")
			}
		}
		app.redraw = true
		return true

	case .CLIPBOARD_PASTED:
		if u.focus == .Field {
			tf_insert(f, clipboard_text())
			ai_set_s(&u.err, "")
		}
		app.redraw = true
		return true

	case .MOUSE_MOVE:
		set_hover(chrome_hit({e.mouse_x, e.mouse_y}), false)
		return true

	case .MOUSE_DOWN:
		if e.mouse_button == .LEFT {
			if h, ok := chrome_hit({e.mouse_x, e.mouse_y}).(Hit_Action_Item_UI); ok do ai_click(h)
		}
		app.redraw = true
		return true

	case .MOUSE_SCROLL:
		chrome_scroll_event(e)
		app.redraw = true
		return true

	case .KEY_UP, .MOUSE_UP:
		return true
	}
	return false
}
