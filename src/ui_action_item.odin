package main

// Action items UI: right-sidebar section and centered answer overlay for non-blocking
// questions a pi agent files with the `action_item` tool (core/action_items.odin).
//
// Reuses ui_job_sheet.odin's modal pattern (Focus_Take/Focus_Release "action_item",
// multi-line Text_Field, IME, paste, chrome scroll, theming). Markdown context is parsed
// with md_parse, sanitized again after entity decoding, and rendered strictly as inert text
// data (never opens links, loads images, or interprets HTML).

import "base:runtime"
import "core:fmt"
import "core:hash"
import "core:strings"
import "core:time"
import "core:unicode/utf8"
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

@(private = "file")
Action_Item_Draft :: struct {
	tab_id:        u64,
	item_id:       string, // heap
	item_rev:      u64,
	item_sig:      u64,
	selected:      [core.ACTION_ITEM_OPTIONS_MAX]bool,
	text:          string, // heap
	missing_since: time.Time,
}

Action_Item_UI :: struct {
	open:            bool,
	tab_id:          u64,
	item_id:         string, // heap
	item_rev:        u64,
	item_sig:        u64,
	changed_notice:  bool,
	prev_focus:      string, // heap; widget that held focus before overlay opened
	selected:        [core.ACTION_ITEM_OPTIONS_MAX]bool,
	opt_cursor:      int,
	field:           Text_Field,
	focus:           Action_Item_Focus,
	submitting:      bool,
	calling:         bool,
	pending_req:     u64,
	pending_tab_id:  u64,
	pending_item_id: string, // heap; survives Esc while sending so late failure surfaces
	pending_working: bool,
	done_ready:      bool,
	done_ok:         bool,
	done_err:        string, // heap
	finished:        [dynamic]Action_Item_Finished,
	drafts:          [dynamic]Action_Item_Draft,
	err:             string, // heap
	caret_shown:     string, // temp allocator; "" when field not drawn as focused
	caret_at:        int,
	md_src:          string, // heap copy of last parsed Markdown context
	md_doc:          ^Md_Doc,
	scroll_to_field: bool, // Tab into the field, typing, editing or caret keys, paste or IME input: keep it in view
	scroll_passes:   u8, // layouts since scroll_to_field was set (Clay's geometry is a frame old)
}

action_item_ui: Action_Item_UI

ACTION_ITEMS_FOLD_ID :: "_deckhand_action_items"
ACTION_ITEM_ANSWER_WAIT :: 5 * time.Second
ACTION_ITEM_DRAFT_GRACE :: 15 * time.Second
ACTION_ITEM_CARD_MAX_W :: 680
ACTION_ITEM_COUNT_HINT_AT :: (core.ACTION_ITEM_ANSWER_TEXT_MAX * 3) / 4
ACTION_ITEM_PREV_PENDING_MSG :: "Sending the previous answer..."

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

// Content fingerprint of an item's question (independent of status/answer) so edits or
// id reuse are detected even across a pi restart.
@(private = "file")
ai_item_signature :: proc(it: ^core.Action_Item) -> u64 {
	if it == nil do return 0
	h: u64 = 0xcbf29ce484222325
	feed_s :: proc(h: ^u64, s: string) {
		h^ = hash.fnv64a(transmute([]u8)s, h^)
		sep := [1]u8{0xff}
		h^ = hash.fnv64a(sep[:], h^)
	}
	feed_s(&h, it.title)
	feed_s(&h, it.body)
	mode_b := [2]u8{u8(it.mode), it.allow_free_text ? 1 : 0}
	h = hash.fnv64a(mode_b[:], h)
	feed_s(&h, it.default_plan)
	for o in it.options {
		feed_s(&h, o.label)
		feed_s(&h, o.description)
	}
	return h
}

// ---- per-item in-memory drafts ----

@(private = "file")
ai_draft_find :: proc(tab_id: u64, item_id: string) -> int {
	for d, i in action_item_ui.drafts {
		if d.tab_id == tab_id && d.item_id == item_id do return i
	}
	return -1
}

@(private = "file")
ai_draft_delete :: proc(tab_id: u64, item_id: string) {
	idx := ai_draft_find(tab_id, item_id)
	if idx < 0 do return
	heap := runtime.heap_allocator()
	delete(action_item_ui.drafts[idx].item_id, heap)
	delete(action_item_ui.drafts[idx].text, heap)
	ordered_remove(&action_item_ui.drafts, idx)
}

@(private = "file")
ai_draft_save :: proc(tab_id: u64, item_id: string, rev: u64, sig: u64, selected: [core.ACTION_ITEM_OPTIONS_MAX]bool, text: string) {
	if tab_id == 0 || item_id == "" do return
	heap := runtime.heap_allocator()
	if idx := ai_draft_find(tab_id, item_id); idx >= 0 {
		d := &action_item_ui.drafts[idx]
		d.item_rev = rev
		d.item_sig = sig
		d.selected = selected
		d.missing_since = {}
		ai_set_s(&d.text, text)
		return
	}
	if len(action_item_ui.drafts) >= core.ACTION_ITEMS_MAX * 2 {
		delete(action_item_ui.drafts[0].item_id, heap)
		delete(action_item_ui.drafts[0].text, heap)
		ordered_remove(&action_item_ui.drafts, 0)
	}
	append(&action_item_ui.drafts, Action_Item_Draft{
		tab_id   = tab_id,
		item_id  = strings.clone(item_id, heap),
		item_rev = rev,
		item_sig = sig,
		selected = selected,
		text     = strings.clone(text, heap),
	})
}

// Preserves typed inline-reply text as an in-memory draft on an existing action item so a
// failed/stale macOS notification reply never silently throws away what the user wrote.
// If the action-item overlay is currently open on that same item with an empty field, sync the
// field (with cursor at end and no selection) so closing does not overwrite the draft and typing
// appends; if the user already typed unsent text in the overlay, leave their overlay text alone.
action_item_save_reply_draft :: proc(tab_id: u64, item: ^core.Action_Item, text: string) {
	if tab_id == 0 || item == nil || text == "" do return
	selected: [core.ACTION_ITEM_OPTIONS_MAX]bool
	open_same := action_item_ui.open && action_item_ui.tab_id == tab_id && action_item_ui.item_id == item.id
	if open_same {
		if strings.trim_space(tf_text(&action_item_ui.field)) != "" {
			return
		}
		selected = action_item_ui.selected
	} else if idx := ai_draft_find(tab_id, item.id); idx >= 0 {
		selected = action_item_ui.drafts[idx].selected
	}
	rev := item.rev > 0 ? item.rev : 1
	ai_draft_save(tab_id, item.id, rev, ai_item_signature(item), selected, text)
	if open_same {
		tf_set(&action_item_ui.field, text)
		action_item_ui.field.anchor = action_item_ui.field.cursor
		app.redraw = true
	}
}

// Deletes any in-memory draft for (tab_id, item_id) (e.g. after a successful notification reply).
action_item_delete_draft :: proc(tab_id: u64, item_id: string) {
	ai_draft_delete(tab_id, item_id)
}

// Clears all in-memory action-item drafts (unit test reset).
action_item_clear_drafts :: proc() {
	heap := runtime.heap_allocator()
	for d in action_item_ui.drafts {
		delete(d.item_id, heap)
		delete(d.text, heap)
	}
	clear(&action_item_ui.drafts)
}

// Returns the saved draft text for (tab_id, item_id), if any.
action_item_draft_text :: proc(tab_id: u64, item_id: string) -> string {
	if idx := ai_draft_find(tab_id, item_id); idx >= 0 do return action_item_ui.drafts[idx].text
	return ""
}

ai_drafts_prune :: proc(now: time.Time = {}) {
	ts := now._nsec != 0 ? now : time.now()
	heap := runtime.heap_allocator()
	for i := len(action_item_ui.drafts) - 1; i >= 0; i -= 1 {
		d := &action_item_ui.drafts[i]
		_, tab, _ := find_tab(d.tab_id)
		if tab == nil {
			delete(d.item_id, heap)
			delete(d.text, heap)
			ordered_remove(&action_item_ui.drafts, i)
			continue
		}
		found := false
		for it in tab.action_items {
			if it.id == d.item_id {
				found = true
				break
			}
		}
		if found {
			d.missing_since = {}
			continue
		}
		// Non-empty list without this item means it was explicitly withdrawn or delivered;
		// an empty list may be a brief pi /reload bridge drop, so wait a short grace period.
		prune := len(tab.action_items) > 0
		if !prune {
			if d.missing_since._nsec == 0 {
				d.missing_since = ts
			} else if time.diff(d.missing_since, ts) >= ACTION_ITEM_DRAFT_GRACE {
				prune = true
			}
		}
		if prune {
			delete(d.item_id, heap)
			delete(d.text, heap)
			ordered_remove(&action_item_ui.drafts, i)
		}
	}
}

// Active local session shown by the right sidebar.
// Returns nil for another machine's session (where core refuses local User_Here answers).
action_item_active_session :: proc() -> ^core.Open_Session {
	cs := core.cur_view()
	if cs == nil || cs.machine != 0 do return nil
	return cs
}

// Active answerable right-sidebar tab (local Mac sessions only; matches sidebar & palette).
action_item_active_tab :: proc() -> ^core.Tab {
	cs := action_item_active_session()
	if cs == nil do return nil
	return core.right_panels_tab(cs)
}

// Finds the currently open item in state (nil if delivered, withdrawn, or its tab closed).
action_item_current :: proc() -> (^core.Open_Session, ^core.Tab, ^core.Action_Item) {
	if !action_item_ui.open do return nil, nil, nil
	sess, tab, _ := find_tab(action_item_ui.tab_id)
	if tab == nil do return sess, nil, nil
	for &it in tab.action_items {
		if it.id == action_item_ui.item_id do return sess, tab, &it
	}
	return sess, tab, nil
}

// Detects if the agent updated the currently open item (revision or content changed).
// Clears stale option ticks while keeping the user's typed text and shows a visible notice.
@(private = "file")
ai_sync_item_revision :: proc(it: ^core.Action_Item) -> bool {
	if it == nil || !action_item_ui.open do return false
	u := &action_item_ui
	cur_rev := it.rev > 0 ? it.rev : 1
	cur_sig := ai_item_signature(it)
	if cur_rev == u.item_rev && cur_sig == u.item_sig do return false
	u.item_rev = cur_rev
	u.item_sig = cur_sig
	u.selected = {}
	u.changed_notice = true
	ai_free_md()
	if u.focus == .Options && !ai_has_options(it) {
		u.focus = ai_has_field(it) ? .Field : .Cancel
	}
	if len(it.options) == 0 || u.opt_cursor >= len(it.options) {
		u.opt_cursor = 0
	}
	app.redraw = true
	return true
}

// Ordered indices of a tab's action items: open items first, then answered_pending.
action_item_order :: proc(pt: ^core.Tab, allocator := context.temp_allocator) -> []int {
	if pt == nil || len(pt.action_items) == 0 do return nil
	out := make([dynamic]int, 0, len(pt.action_items), allocator)
	for it, i in pt.action_items do if it.status == .Open do append(&out, i)
	for it, i in pt.action_items do if it.status != .Open do append(&out, i)
	return out[:]
}

// Opens the overlay for (tab_id, item_id). Refuses remote-machine tabs (core rejects User_Here).
// Restores any unsent per-item draft, else pre-fills prior queued answer selections/text.
action_item_open_for :: proc(tab_id: u64, item_id: string) -> bool {
	sess, tab, _ := find_tab(tab_id)
	if sess == nil || sess.machine != 0 || tab == nil do return false
	item: ^core.Action_Item
	for &it in tab.action_items {
		if it.id == item_id {
			item = &it
			break
		}
	}
	if item == nil do return false
	ai_drafts_prune()

	u := &action_item_ui
	was_open := u.open
	// Capture the previous focus widget before closing palette or taking "action_item".
	if !was_open {
		prev := state.focus_widget
		if prev == "action_item" || prev == "palette" do prev = ""
		ai_set_s(&u.prev_focus, prev)
	}
	if palette_is_open() do ui_do(core.Set_Focus{""})
	if menu.open do menu_close()

	cur_rev := item.rev > 0 ? item.rev : 1
	cur_sig := ai_item_signature(item)

	u.tab_id = tab_id
	ai_set_s(&u.item_id, item.id)
	u.item_rev = cur_rev
	u.item_sig = cur_sig
	u.changed_notice = false
	u.selected = {}
	u.opt_cursor = 0
	u.field.multiline = true

	if di := ai_draft_find(tab_id, item.id); di >= 0 {
		d := &u.drafts[di]
		tf_set(&u.field, core.cut_utf8(d.text, core.ACTION_ITEM_ANSWER_TEXT_MAX))
		if d.item_rev == cur_rev && d.item_sig == cur_sig {
			for i in 0 ..< min(len(item.options), core.ACTION_ITEM_OPTIONS_MAX) {
				u.selected[i] = d.selected[i]
			}
		} else {
			// Question changed while closed: keep typed draft text, drop stale option ticks.
			u.changed_notice = true
		}
	} else {
		for idx in item.answer_selected {
			if idx >= 0 && idx < len(item.options) && idx < core.ACTION_ITEM_OPTIONS_MAX {
				u.selected[idx] = true
			}
		}
		tf_set(&u.field, core.cut_utf8(item.answer_text, core.ACTION_ITEM_ANSWER_TEXT_MAX))
	}
	u.field.anchor = u.field.cursor // caret at end, no selection so typing appends
	u.focus = (item.mode != .Open && len(item.options) > 0) ? .Options : .Field
	u.submitting = u.pending_req != 0 && u.pending_tab_id == tab_id && u.pending_item_id == item.id
	u.calling = false
	ai_set_s(&u.err, "")
	u.caret_shown = ""
	u.caret_at = 0
	u.open = true
	if d := clay.GetScrollContainerData(clay.ID("act_body")); d.found do d.scrollPosition^ = {}
	if !was_open {
		client_internal(core.Focus_Take{widget = "action_item"})
	}
	app.redraw = true
	return true
}

// Opens the first open action item (or first queued item if none open) on the active local tab.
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

action_item_close :: proc(save_draft := true) {
	u := &action_item_ui
	if !u.open do return
	if save_draft {
		_, _, it := action_item_current()
		if it != nil {
			ai_draft_save(u.tab_id, u.item_id, u.item_rev, u.item_sig, u.selected, tf_text(&u.field))
		}
	}
	prev := strings.clone(u.prev_focus, context.temp_allocator)
	ai_set_s(&u.prev_focus, "")
	u.open = false
	u.submitting = false
	u.changed_notice = false
	u.caret_shown = ""
	u.caret_at = 0
	u.scroll_to_field = false
	ai_set_s(&u.err, "")
	ai_free_md()
	ime_cancel()
	// Always release "action_item" via client_internal in both transports (no inbox_drain workaround),
	// then restore whichever widget held focus before the overlay opened.
	client_internal(core.Focus_Release{widget = "action_item"})
	if prev != "" {
		ui_do(core.Set_Focus{prev})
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

// Caps field contents at core.ACTION_ITEM_ANSWER_TEXT_MAX bytes on a valid UTF-8 boundary.
@(private = "file")
ai_field_clamp :: proc(f: ^Text_Field) {
	if len(f.buf) <= core.ACTION_ITEM_ANSWER_TEXT_MAX do return
	cut := core.cut_utf8(string(f.buf[:]), core.ACTION_ITEM_ANSWER_TEXT_MAX)
	resize(&f.buf, len(cut))
	f.cursor = min(f.cursor, len(f.buf))
	f.anchor = min(f.anchor, len(f.buf))
}

ai_field_insert :: proc(f: ^Text_Field, s: string) {
	if s == "" do return
	lo, hi := tf_selection(f)
	room := core.ACTION_ITEM_ANSWER_TEXT_MAX - (len(f.buf) - (hi - lo))
	if room <= 0 {
		// Still allow replacing a non-empty selection if room > 0; otherwise stay at cap.
		return
	}
	trimmed := core.cut_utf8(s, room)
	if trimmed == "" do return
	tf_insert(f, trimmed)
	ai_field_clamp(f)
}

// Called from main.odin's ime_commit when the action item field received committed text.
action_item_on_ime_commit :: proc() {
	u := &action_item_ui
	if !u.open || u.focus != .Field do return
	ai_field_clamp(&u.field)
	ai_set_s(&u.err, "")
	u.changed_notice = false
	ai_want_field_scroll()
}

ai_want_field_scroll :: proc() {
	action_item_ui.scroll_to_field = true
	action_item_ui.scroll_passes = 0
}

// Scrolls act_body so the answer field shows; a field taller than the body keeps its caret line
// (its last line when the caret is at the end) in view, with a line around it. The caret line is
// counted from the text (ai_caret_line), not taken from the drawn caret: Clay draws no text for
// lines off the window, so a caret there has no rect. Reports whether it scrolled.
@(private = "file")
ai_scroll_field_into_view :: proc() -> bool {
	u := &action_item_ui
	body := clay.GetElementData(clay.ID("act_body"))
	fld := clay.GetElementData(clay.ID("actfield"))
	if !body.found || !fld.found do return false
	r := fld.boundingBox
	if r.height > body.boundingBox.height {
		lh := text_line_height(.UI)
		txt := clay.GetElementData(clay.ID("acttext"))
		if u.field.cursor < len(u.field.buf) && txt.found {
			s := tf_text(&u.field)
			combined := strings.concatenate({s[:u.field.cursor], ime.marked, "▏", s[u.field.cursor:]}, context.temp_allocator)
			w := txt.boundingBox.width
			shown, at := wrap_long_tokens_with_offset(combined, u.field.cursor + clamp(ime.caret, 0, len(ime.marked)), w, FONT_UI)
			y := txt.boundingBox.y + f32(ai_caret_line(shown, at, w)) * lh
			r = {r.x, y - lh - px(SP_2), r.width, 3 * lh + px(2 * SP_2)}
		} else {
			r = {r.x, r.y + r.height - lh - px(2 * SP_2), r.width, lh + px(2 * SP_2)}
		}
	}
	return scroll_keep_rect_visible(clay.ID("act_body"), r)
}

// The line (from 0) of shown that holds byte caret_at, wrapped as Clay wraps .Words text w wide:
// at newlines, and before a word that would pass w. The caret's word counts whole, as Clay wraps it.
@(private = "file")
ai_caret_line :: proc(shown: string, caret_at: int, w: f32) -> int {
	end := clamp(caret_at, 0, len(shown))
	for end < len(shown) && shown[end] != ' ' && shown[end] != '\n' do end += 1
	space := text_width(" ", .UI)
	line := 0
	for para, i in strings.split(shown[:end], "\n", context.temp_allocator) {
		if i > 0 do line += 1
		x := f32(0)
		rest := para
		for word in strings.split_iterator(&rest, " ") {
			ww := text_width(word, .UI)
			if x > 0 && x + ww > w {
				line += 1
				x = 0
			}
			x += ww + space
		}
	}
	return line
}

// ---- inert Markdown rendering (strictly data: no clickable links, no images, no HTML) ----

// Re-runs the core hidden/bidi character filter after md_parse decodes HTML entities
// (such as &#x202E;, &zwj;, &shy;, &rlm;) so escapes cannot re-introduce hidden runes.
@(private = "file")
ai_clean_md_text :: proc(s: string, allocator := context.temp_allocator) -> string {
	return core.action_item_multiline(s, core.ACTION_ITEM_CONTEXT_MAX, allocator)
}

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
	if inl == nil do return ai_clean_md_text(fallback, allocator)
	b := strings.builder_make(context.temp_allocator)
	ai_inlines_text(&b, inl.first)
	return ai_clean_md_text(strings.to_string(b), allocator)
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
			text   = ai_clean_md_text(strings.trim_right(blk.text, "\n"), allocator),
		})
	case .Html_Block:
		append(out, Action_Item_Md_Block{
			kind   = .Raw_Html,
			indent = indent,
			text   = ai_clean_md_text(strings.trim_right(blk.text, "\n"), allocator),
		})
	case .Thematic_Break:
		append(out, Action_Item_Md_Block{kind = .Rule, indent = indent})
	case .Table:
		for row in blk.children {
			if row.kind != .Table_Row do continue
			rb := strings.builder_make(context.temp_allocator)
			for cell, ci in row.children {
				if ci > 0 do strings.write_string(&rb, "  |  ")
				strings.write_string(&rb, ai_inline_root(cell.inl, cell.text, context.temp_allocator))
			}
			append(out, Action_Item_Md_Block{
				kind   = .Table_Row,
				level  = row.header ? 1 : 0,
				indent = indent,
				text   = ai_clean_md_text(strings.to_string(rb), allocator),
			})
		}
	case .Table_Row, .Table_Cell:
	}
}

// Parses Markdown context into inert, hidden-char-stripped blocks (cached on action_item_ui).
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

// Delegates to shared wrap_long_tokens (ui_kit.odin).
@(private = "file")
ai_wrap_long_words :: proc(s: string, max_w: f32, font_id: u16 = FONT_UI) -> string {
	return wrap_long_tokens(s, max_w, font_id)
}

// ---- right sidebar section ----

// Draws the Action items section at the top of the right sidebar when pt has items.
// Clips titles with ellipsis and never displays default_plan in sidebar rows.
// For remote-machine sessions (cs.machine != 0), renders rows read-only (core refuses User_Here).
action_item_section :: proc(cs: ^core.Open_Session, pt: ^core.Tab, width: f32) {
	if pt == nil || len(pt.action_items) == 0 do return
	th := theme()
	local := cs != nil && cs.machine == 0
	open_n := core.tab_open_action_items_count(pt^)
	title := open_n > 0 ? fmt.tprintf("Action items · %d", open_n) : fmt.tprintf("Action items · %d queued", len(pt.action_items))
	folded := core.panel_collapsed(ACTION_ITEMS_FOLD_ID)
	right_section_header(clay.ID("acthead"), ACTION_ITEMS_FOLD_ID, title, width, true, folded)
	if folded do return
	order := action_item_order(pt)
	for item_idx, row_idx in order {
		it := pt.action_items[item_idx]
		rid := clay.ID("actitem", u32(row_idx))
		hov := false
		if local {
			if h, is := ui_hover.(Hit_Action_Item); is && h.tab_id == pt.id && h.item_id == it.id do hov = true
		}
		active := local && action_item_ui.open && action_item_ui.tab_id == pt.id && action_item_ui.item_id == it.id
		rbg, rem := overlay(rid, active, hov)
		queued := it.status == .Answered_Pending
		badge := queued ? "✓" : "●"
		badge_col := queued ? th.done : th.waiting
		suffix := queued ? "queued" : (!local ? "remote" : "")
		// the row's padding, the badge and its gap, and the suffix with its gaps around the spacer
		badge_w := text_w(badge) + px(SP_2)
		suffix_w := suffix != "" ? text_w(suffix, FONT_UI_SMALL) + px(2 * SP_2) : 0
		room := max(width - px(2 * SP_2) - badge_w - suffix_w, 0)
		if clay.UI(rid)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(PANEL_ROW_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
			backgroundColor = local ? rbg : clay.Color{},
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		}) {
			clay.TextDynamic(badge, txt_single(badge_col))
			tcol := (!local || queued) ? mix(th.text_secondary, th.text, rem) : th.text
			clay.TextDynamic(clip(it.title, room), txt(tcol))
			if suffix != "" {
				spacer()
				clay.TextDynamic(suffix, txt_single(th.text_muted, FONT_UI_SMALL))
			}
		}
	}
}

action_item_sidebar_hit :: proc(cs: ^core.Open_Session, pt: ^core.Tab) -> Hit {
	if pt == nil || len(pt.action_items) == 0 do return nil
	if clay.PointerOver(clay.ID("acthead")) do return Hit_Panel_Head(ACTION_ITEMS_FOLD_ID)
	if core.panel_collapsed(ACTION_ITEMS_FOLD_ID) do return nil
	// Another machine's session cannot be answered from this Mac (core refuses User_Here).
	if cs == nil || cs.machine != 0 do return nil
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
			if tab.agent != .Working {
				return fmt.tprintf("%s\nAnswer held for next run — click to edit", it.title), ""
			}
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
ai_source_label :: proc(sess: ^core.Open_Session, tab: ^core.Tab) -> string {
	name := ""
	if tab != nil && tab.title != "" do name = tab.title
	else if sess != nil && sess.title != "" do name = sess.title
	else if sess != nil && sess.home do name = core.agent_name()
	if name == "" do return "From pi"
	return fmt.tprintf("From pi in %s", name)
}

@(private = "file")
ai_draw_md_blocks :: proc(blocks: []Action_Item_Md_Block, inner_w: f32) {
	th := theme()
	for b in blocks {
		indent_px := px(f32(b.indent * SP_3))
		pad_l := pu(f32(b.indent * SP_3))
		avail := max(inner_w - indent_px, px(80))
		switch b.kind {
		case .Heading:
			// Agent headings use small secondary bold text inside the framed agent box,
			// visually distinct from Deckhand's own card title.
			cfg := txt(th.text_secondary, FONT_UI_SMALL)
			cfg.wrapMode = .Words
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pad_l, 0, pu(SP_1), 0}}}) {
				clay.TextDynamic(ai_wrap_long_words(b.text, avail, FONT_UI_SMALL), cfg)
			}
		case .Paragraph:
			cfg := txt(th.text, FONT_UI)
			cfg.wrapMode = .Words
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pad_l, 0, 0, 0}}}) {
				clay.TextDynamic(ai_wrap_long_words(b.text, avail, FONT_UI), cfg)
			}
		case .Quote:
			cfg := txt(th.text_secondary, FONT_UI)
			cfg.wrapMode = .Words
			// nested in a list item: indented like it; the text clears the 2px left border too
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pad_l, 0, 0, 0}}}) {
				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2 + 2), pu(SP_2), pu(SP_1), pu(SP_1)}},
					border = {color = cc(th.border), width = {left = pu(2)}},
				}) {
					clay.TextDynamic(ai_wrap_long_words(b.text, max(avail - px(2 * SP_2 + 2), px(64)), FONT_UI), cfg)
				}
			}
		case .List_Item:
			cfg := txt(th.text, FONT_UI)
			cfg.wrapMode = .Words
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pad_l, 0, 0, 0}, childGap = pu(SP_2)}}) {
				clay.TextDynamic(b.prefix, txt_single(th.text_muted, FONT_UI))
				prefix_w := text_w(b.prefix, FONT_UI) + px(SP_2) // "100." is wider than "•"
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
					clay.TextDynamic(ai_wrap_long_words(b.text, max(avail - prefix_w, px(64)), FONT_UI), cfg)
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
				clay.TextDynamic(ai_wrap_long_words(b.text, max(avail - px(2 * SP_2), px(64)), FONT_MONO), cfg)
			}
		case .Rule:
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(1))}}, backgroundColor = cc(th.border)}) {}
		case .Table_Row:
			font_id: u16 = b.level > 0 ? WEIGHT_BOLD : FONT_MONO
			cfg := txt(b.level > 0 ? th.text : th.text_secondary, font_id)
			cfg.wrapMode = .Words
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pad_l, 0, 0, 0}}}) {
				clay.TextDynamic(ai_wrap_long_words(b.text, avail, font_id), cfg)
			}
		}
	}
}

action_item_layout :: proc(w, h: f32) {
	action_item_ui.caret_shown = ""
	if !action_item_open() do return
	th := theme()
	u := &action_item_ui
	sess, tab, it := action_item_current()
	ai_sync_item_revision(it)

	box_w := min(px(ACTION_ITEM_CARD_MAX_W), max(w - px(2 * SP_4), px(320)))
	max_h := max(min(h - px(SHEET_TOP / 2 + SP_4), h * 0.85), px(280))
	body_inner_w := max(box_w - px(2 * SP_3 + SP_1 + FILES_SCROLL_THUMB + 2), px(180))

	if clay.UI(clay.ID("act_scrim"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(h)}, padding = {pu(SP_4), pu(SP_4), pu(SHEET_TOP / 2), pu(SP_4)}, childAlignment = {x = .Center, y = .Center}},
		backgroundColor = cc(th.scrim),
		floating = {attachTo = .Root, zIndex = Z_MODAL},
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
			// ---- header (Deckhand chrome: source attribution + clipped title + pill + clipped id + close) ----
			if clay.UI(clay.ID("act_head"))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit({min = px(HEADER_H)})}, childGap = pu(SP_2), childAlignment = {y = .Center}},
			}) {
				pill_text := it != nil ? (it.status == .Answered_Pending ? "Queued" : "Open") : ""
				head_inner := max(box_w - px(2 * SP_3), px(120))
				id_shown := ""
				right_w := px(BUTTON_H + SP_2)
				if it != nil {
					id_max := min(head_inner * 0.24, px(120))
					id_shown = clip(it.id, id_max, FONT_UI_SMALL)
					right_w += text_w(pill_text, FONT_UI_SMALL) + px(2 * SP_2 + SP_2) + text_w(id_shown, FONT_UI_SMALL) + px(SP_2)
				}
				title_room := max(head_inner - right_w, px(48))
				title_str := it != nil ? it.title : "Action item unavailable"
				source_str := ai_source_label(sess, tab)

				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(2)},
				}) {
					clay.TextDynamic(clip(source_str, title_room, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
					clay.TextDynamic(clip(title_str, title_room, WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
				}
				if it != nil {
					pill_col := it.status == .Answered_Pending ? th.done : th.waiting
					if clay.UI()({
						layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_SMALL_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
						cornerRadius = clay.CornerRadiusAll(px(CHIP_SMALL_H / 2)),
						border = {color = cc(pill_col), width = clay.BorderOutside(pu(core.BORDER_W))},
					}) {
						clay.TextDynamic(pill_text, txt_single(pill_col, FONT_UI_SMALL))
					}
					clay.TextDynamic(id_shown, txt_single(th.text_muted, FONT_UI_SMALL))
				}
				cid := clay.ID("actbtn", u32(Action_Item_Hit_Kind.Close))
				cbg, cem := overlay(cid, false, ui_hover == Hit(Hit_Action_Item_UI{what = .Close}))
				if clay.UI(cid)({
					layout = {sizing = {clay.SizingFixed(px(BUTTON_H)), clay.SizingFixed(px(BUTTON_H))}, childAlignment = {x = .Center, y = .Center}},
					backgroundColor = cbg,
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					clay.TextDynamic("×", txt_single(mix(th.text_muted, th.text, cem)))
				}
			}

			// ---- scrollable body (vertical clip ONLY so children wrap properly; see clay.h:2502) ----
			if u.scroll_to_field {
				// Clay's geometry is the last layout's, so check again on the next one, and keep at
				// it while the field still moves.
				moved := u.focus == .Field && ai_scroll_field_into_view()
				u.scroll_passes += 1
				if moved || u.scroll_passes < 2 {
					app.redraw = true
				} else {
					u.scroll_to_field = false
				}
			}
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childGap = pu(2)}}) {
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
					clay.TextDynamic(wrap_long_tokens("This action item was delivered, withdrawn, or its tab closed.", body_inner_w, FONT_UI), txt_wrap(th.text_secondary, FONT_UI, .Words))
				} else {
					if u.changed_notice {
						if clay.UI(clay.ID("act_changed"))({
							layout = {sizing = {clay.SizingFixed(body_inner_w), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
							backgroundColor = cc(th.bg_panel),
							cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
							border = {color = cc(th.waiting), width = clay.BorderOutside(pu(core.BORDER_W))},
						}) {
							clay.TextDynamic("The agent changed this question. Review it and answer again.", txt_wrap(th.waiting, FONT_UI_SMALL, .Words))
						}
					}

					if blocks := ai_cached_md_blocks(it.body); len(blocks) > 0 {
						ctx_inner_w := max(body_inner_w - px(2 * SP_2), px(120))
						if clay.UI(clay.ID("act_context"))({
							layout = {
								sizing = {clay.SizingFixed(body_inner_w), clay.SizingFit()},
								layoutDirection = .TopToBottom,
								padding = clay.PaddingAll(pu(SP_2)),
								childGap = pu(SP_2),
							},
							backgroundColor = cc(th.bg_panel),
							cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
							border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
						}) {
							clay.TextDynamic("Agent context", txt_single(th.text_muted, FONT_UI_SMALL))
							ai_draw_md_blocks(blocks, ctx_inner_w)
						}
					}

					if it.default_plan != "" {
						plan_w := max(body_inner_w - px(2 * SP_2), px(120))
						plan_line := fmt.tprintf("Agent's plan if you don't answer: %s", it.default_plan)
						if clay.UI(clay.ID("act_plan"))({
							layout = {sizing = {clay.SizingFixed(body_inner_w), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_2), pu(SP_2)}},
							backgroundColor = cc(th.bg_panel),
							cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
							border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
						}) {
							clay.TextDynamic(wrap_long_tokens(plan_line, plan_w, FONT_UI), txt_wrap(th.text, FONT_UI, .Words))
						}
					}

					if ai_has_options(it) {
						hint := len(it.options) > 9 ? (it.mode == .Multi ? "Choose one or more (keys 1–9, ↑/↓, Space)" : "Choose one (keys 1–9, ↑/↓, Space)") : (it.mode == .Multi ? "Choose one or more (keys 1–9)" : "Choose one (keys 1–9)")
						hint_w, _ := wrap_clip(hint, body_inner_w, 2, FONT_UI_SMALL)
						clay.TextDynamic(hint_w, txt_wrap(th.text_secondary, FONT_UI_SMALL))
						for opt, i in it.options {
							oid := clay.ID("actopt", u32(i))
							sel := i < core.ACTION_ITEM_OPTIONS_MAX && u.selected[i]
							cur := u.focus == .Options && u.opt_cursor == i
							hov := ui_hover == Hit(Hit_Action_Item_UI{what = .Option, index = i})
							obg, _ := overlay(oid, sel, hov)
							border_col := cur ? th.accent : (sel ? th.accent : mix(th.border, th.text_muted, hov ? 0.5 : 0))
							border_w := f32(cur ? FOCUS_RING_W : core.BORDER_W)
							mark := it.mode == .Multi ? (sel ? "☑" : "☐") : (sel ? "●" : "○")
							key_lbl := i < 9 ? fmt.tprintf("%d", i + 1) : ""
							// padding, the mark and its gap, and the key with its gap
							opt_text_w := body_inner_w - px(2 * SP_2) - text_w(mark) - px(SP_2)
							if key_lbl != "" do opt_text_w -= text_w(key_lbl, FONT_UI_SMALL) + px(SP_2)
							opt_text_w = max(opt_text_w, px(100))
							if clay.UI(oid)({
								layout = {
									sizing = {clay.SizingFixed(body_inner_w), clay.SizingFit({min = px(ROW_H + SP_1)})},
									padding = {pu(SP_2), pu(SP_2), pu(SP_2), pu(SP_2)},
									childGap = pu(SP_2),
									childAlignment = {y = .Top},
								},
								backgroundColor = obg,
								cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
								border = {color = cc(border_col), width = clay.BorderOutside(pu(border_w))},
							}) {
								clay.TextDynamic(mark, txt_single(sel ? th.accent : th.text_muted))
								if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(SP_1)}}) {
									lfont: u16 = sel ? WEIGHT_BOLD : WEIGHT_REGULAR
									clay.TextDynamic(wrap_long_tokens(opt.label, opt_text_w, lfont), txt_wrap(th.text, lfont, .Words))
									if opt.description != "" {
										clay.TextDynamic(wrap_long_tokens(opt.description, opt_text_w, FONT_UI_SMALL), txt_wrap(th.text_secondary, FONT_UI_SMALL, .Words))
									}
								}
								if key_lbl != "" do clay.TextDynamic(key_lbl, txt_single(th.text_muted, FONT_UI_SMALL))
							}
						}
					}

					if ai_has_field(it) {
						flabel := it.mode == .Open ? "Your answer" : "Additional note (optional)"
						n_bytes := len(u.field.buf)
						if clay.UI()({layout = {sizing = {clay.SizingFixed(body_inner_w), clay.SizingFit()}, childAlignment = {y = .Center}}}) {
							clay.TextDynamic(flabel, txt_single(th.text_secondary, FONT_UI_SMALL))
							if n_bytes >= ACTION_ITEM_COUNT_HINT_AT {
								spacer()
								cnt_col := n_bytes >= core.ACTION_ITEM_ANSWER_TEXT_MAX ? th.error : th.text_muted
								clay.TextDynamic(fmt.tprintf("%d / %d bytes", n_bytes, core.ACTION_ITEM_ANSWER_TEXT_MAX), txt_single(cnt_col, FONT_UI_SMALL))
							}
						}
						focused := u.focus == .Field
						hov := ui_hover == Hit(Hit_Action_Item_UI{what = .Field})
						field_inner_w := max(body_inner_w - px(2 * SP_2), px(100))
						if clay.UI(clay.ID("actfield"))({
							layout = {
								sizing = {clay.SizingFixed(body_inner_w), clay.SizingFit({min = px(4 * SHEET_ROW_H)})},
								padding = {pu(SP_2), pu(SP_2), pu(SP_2), pu(SP_2)},
								childAlignment = {y = .Top},
							},
							backgroundColor = cc(th.bg_field),
							cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
							border = {color = cc(focused ? th.accent : mix(th.border, th.text_muted, hov ? 0.5 : 0)), width = clay.BorderOutside(pu(focused ? FOCUS_RING_W : core.BORDER_W))},
						}) {
							s := tf_text(&u.field)
							if s == "" && !focused {
								clay.TextDynamic(it.mode == .Open ? "Type your answer… (⌘↩ to submit)" : "Add optional context or explanation…", txt_wrap(th.text_muted, FONT_UI_SMALL, .Words))
							} else {
								shown := s
								if focused {
									combined := strings.concatenate({s[:u.field.cursor], ime.marked, "▏", s[u.field.cursor:]}, context.temp_allocator)
									raw_caret := u.field.cursor + clamp(ime.caret, 0, len(ime.marked))
									shown, u.caret_at = wrap_long_tokens_with_offset(combined, raw_caret, field_inner_w, FONT_UI)
									u.caret_shown = shown
								} else {
									shown = wrap_long_tokens(s, field_inner_w, FONT_UI)
								}
								if clay.UI(focused ? clay.ID("acttext") : clay.ID("acttext_idle"))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
									clay.TextDynamic(shown, txt_wrap(th.text, FONT_UI, .Words))
								}
							}
						}
					}
				}
			}
			scroll_thumb_clay(clay.ID("act_body"), max(max_h - px(HEADER_H + BUTTON_H + 4 * SP_3), px(80)))
			}

			// ---- fixed footer (always visible) ----
			submit_label := (it != nil && it.status == .Answered_Pending) ? "Update answer" : "Submit"
			can_submit := it != nil && !u.submitting && u.pending_req == 0
			cancel_w := text_w("Cancel") + px(2 * SP_3 + SP_2) + text_w("Esc", FONT_UI_SMALL)
			submit_w := text_w(submit_label, WEIGHT_BOLD) + px(2 * SP_3)
			if can_submit do submit_w += px(SP_2) + text_w("⌘↩", FONT_UI_SMALL)
			foot_msg_w := max(box_w - px(2 * SP_3 + 2 * SP_2) - cancel_w - submit_w, px(60))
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
					has_held := false
					if tab != nil && tab.agent != .Working {
						for x in tab.action_items {
							if x.status == .Answered_Pending {
								has_held = true
								break
							}
						}
					}
					foot_err := u.err != "" || it == nil
					foot_msg: string
					if u.err != "" {
						foot_msg = u.err
					} else if it == nil {
						foot_msg = "Item is no longer open"
					} else if u.submitting {
						foot_msg = "Sending answer…"
					} else if u.pending_req != 0 {
						foot_msg = ACTION_ITEM_PREV_PENDING_MSG
					} else if has_held {
						foot_msg = "Held for the agent's next run (submitting while idle sends all queued answers)"
					} else if tab != nil && tab.agent == .Working {
						foot_msg = "Delivered when the agent's turn ends"
					} else {
						foot_msg = "Delivered when the agent's turn ends (or starts a turn if idle)"
					}
					fcfg := txt(foot_err ? th.error : th.text_muted, FONT_UI_SMALL)
					fcfg.wrapMode = .Words
					clay.TextDynamic(wrap_long_tokens(foot_msg, foot_msg_w, FONT_UI_SMALL), fcfg)
				}
				if clay.UI()({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}, border = ai_focus_ring(u.focus == .Cancel), cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD))}) {
					button(clay.ID("actbtn", u32(Action_Item_Hit_Kind.Cancel)), "Cancel", false, ui_hover == Hit(Hit_Action_Item_UI{what = .Cancel}), "Esc")
				}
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
						clay.TextDynamic(submit_label, txt_single(with_alpha(th.text_on_accent, DISABLED_ALPHA), WEIGHT_BOLD))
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
	_, _, it := action_item_current()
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
	case .Close, .Cancel: return "Close without submitting (draft kept)", "Esc"
	case .Submit:         return "Submit answer", "⌘↩"
	case .Option:         return "Select or toggle option", h.index < 9 ? fmt.tprintf("%d", h.index + 1) : ""
	case .Field, .Scrim:  return "", ""
	}
	return "", ""
}

// ---- submission & deferred frame-tick completion ----

@(private = "file")
action_item_send_answer :: proc(cmd: core.Action_Item_Answer) -> (r: core.Result, request_id: u64) {
	return ui_send_user_cmd(cmd, ACTION_ITEM_ANSWER_WAIT)
}

// Runs from frame() (main.odin): finishes any completed answer outside core's emit_event drain,
// including failures that arrived after the user closed the overlay with Esc.
action_item_tick :: proc() -> bool {
	u := &action_item_ui
	ai_drafts_prune()
	if !u.done_ready do return false

	ok := u.done_ok
	err := strings.clone(u.done_err, context.temp_allocator)
	tab_id := u.pending_tab_id
	item_id := strings.clone(u.pending_item_id, context.temp_allocator)
	working := u.pending_working

	u.done_ready = false
	u.done_ok = false
	ai_set_s(&u.done_err, "")
	u.submitting = false
	u.pending_req = 0
	u.pending_tab_id = 0
	ai_set_s(&u.pending_item_id, "")
	u.pending_working = false

	same_open := u.open && u.tab_id == tab_id && u.item_id == item_id
	if u.open && !same_open && u.err == ACTION_ITEM_PREV_PENDING_MSG {
		ai_set_s(&u.err, "")
	}
	if !ok {
		msg := err != "" ? err : "could not submit answer"
		if same_open {
			ai_set_s(&u.err, msg)
			_, _, it := action_item_current()
			ai_sync_item_revision(it)
		} else {
			// User closed the overlay via Esc while "Sending answer…" was in flight: still surface failure.
			toast_show(fmt.tprintf("Action item answer failed: %s", msg), true)
		}
		app.redraw = true
		return true
	}

	ai_draft_delete(tab_id, item_id)
	if same_open {
		action_item_close(save_draft = false)
	}
	toast_show(working ? "Answer queued for end of turn" : "Answer sent", false)
	app.redraw = true
	return true
}

// Records Finished_Event for a pending Action_Item_Answer (hooked in main.odin's test_event).
// Never closes the overlay, moves focus, drains core, or shows a toast here: this runs inside
// core's emit_event drain, so action_item_tick() finishes on the next frame (as files_copy_tick does).
action_item_on_event :: proc(ev: core.Event) {
	f, ok := ev.(core.Finished_Event)
	if !ok do return
	u := &action_item_ui
	if u.pending_req != 0 && f.request_id == u.pending_req {
		u.done_ready = true
		u.done_ok = f.result.ok
		ai_set_s(&u.done_err, f.result.error)
		app.redraw = true
		return
	}
	if !u.calling || len(u.finished) >= 16 do return
	heap := runtime.heap_allocator()
	append(&u.finished, Action_Item_Finished{f.request_id, f.result.ok, strings.clone(f.result.error, heap)})
}

action_item_submit :: proc() {
	u := &action_item_ui
	if !u.open || u.submitting do return
	if u.pending_req != 0 {
		ai_set_s(&u.err, ACTION_ITEM_PREV_PENDING_MSG)
		app.redraw = true
		return
	}
	_, tab, it := action_item_current()
	if it == nil {
		ai_set_s(&u.err, "This action item is no longer open")
		app.redraw = true
		return
	}
	// If the agent edited the question before this click, clear stale ticks and ask the user to review.
	if ai_sync_item_revision(it) {
		ai_set_s(&u.err, "The agent changed this question. Review it and answer again.")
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
		rev      = u.item_rev,
	})
	u.calling = false
	if !r.ok {
		ai_clear_finished()
		ai_set_s(&u.err, r.error != "" ? r.error : "could not submit answer")
		_, _, latest := action_item_current()
		ai_sync_item_revision(latest)
		app.redraw = true
		return
	}
	u.pending_tab_id = u.tab_id
	ai_set_s(&u.pending_item_id, u.item_id)
	u.pending_working = tab != nil && tab.agent == .Working
	if !r.pending || rid == 0 {
		ai_clear_finished()
		u.done_ready = true
		u.done_ok = true
		ai_set_s(&u.done_err, "")
		action_item_tick()
		return
	}
	u.submitting = true
	u.pending_req = rid
	// Fast path: Finished_Event may have arrived while action_item_send_answer was pumping.
	for f, i in u.finished {
		if f.request_id == rid {
			u.done_ready = true
			u.done_ok = f.ok
			ai_set_s(&u.done_err, f.error)
			ordered_remove(&u.finished, i)
			delete(f.error, runtime.heap_allocator())
			ai_clear_finished()
			action_item_tick()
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
	_, _, it := action_item_current()
	if !ai_has_options(it) || idx < 0 || idx >= len(it.options) || idx >= core.ACTION_ITEM_OPTIONS_MAX do return
	u.opt_cursor = idx
	if it.mode == .Single {
		u.selected = {}
		u.selected[idx] = true
	} else {
		u.selected[idx] = !u.selected[idx]
	}
	u.changed_notice = false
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
	case .Scrim:
		// Modal sheet: clicks outside the card do nothing (prevents accidental loss and double-click-close).
	case .Close, .Cancel:
		action_item_close(save_draft = true)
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
	_, _, it := action_item_current()
	ai_sync_item_revision(it)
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
			#partial switch e.key_code {
			case .X, .LEFT, .RIGHT, .BACKSPACE: if u.focus == .Field do ai_want_field_scroll() // the caret moved
			}
			return true
		}

		// Digits 1–9 select/toggle options whenever the text box is NOT focused (options 10–12 use arrows/Space).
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
			action_item_close(save_draft = true)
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
					ai_want_field_scroll()
				}
			}
			return true
		}

		if u.focus == .Field {
			#partial switch e.key_code {
			case .ENTER, .KP_ENTER, .BACKSPACE, .DELETE: app.key_taken = true
			}
			#partial switch e.key_code {
			case .ENTER, .KP_ENTER:
				ai_field_insert(f, "\n")
				ai_want_field_scroll()
			case .BACKSPACE: if alt do tf_delete_word_left(f); else do tf_backspace(f)
			case .DELETE:    tf_delete(f)
			case .LEFT:      if alt do tf_word_left(f, shift); else do tf_move(f, -1, shift)
			case .RIGHT:     if alt do tf_word_right(f, shift); else do tf_move(f, 1, shift)
			case .HOME:      tf_home(f, shift)
			case .END:       tf_end(f, shift)
			case .UP:        tf_line_move(f, -1)
			case .DOWN:      tf_line_move(f, 1)
			}
			#partial switch e.key_code {
			case .BACKSPACE, .DELETE, .LEFT, .RIGHT, .HOME, .END, .UP, .DOWN: ai_want_field_scroll() // the caret moved
			}
			return true
		}

		// Non-field keyboard controls: arrow/space/enter on Options or buttons.
		app.key_taken = true
		switch u.focus {
		case .Options:
			if ai_has_options(it) {
				#partial switch e.key_code {
				case .UP:
					u.opt_cursor = (u.opt_cursor + len(it.options) - 1) % len(it.options)
					scroll_keep_visible(clay.ID("act_body"), clay.ID("actopt", u32(u.opt_cursor)))
				case .DOWN:
					u.opt_cursor = (u.opt_cursor + 1) % len(it.options)
					scroll_keep_visible(clay.ID("act_body"), clay.ID("actopt", u32(u.opt_cursor)))
				case .SPACE, .ENTER, .KP_ENTER: ai_toggle_option(u.opt_cursor)
				}
			}
		case .Cancel:
			if e.key_code == .ENTER || e.key_code == .KP_ENTER || e.key_code == .SPACE do action_item_close(save_draft = true)
		case .Submit:
			if e.key_code == .ENTER || e.key_code == .KP_ENTER || e.key_code == .SPACE do action_item_submit()
		case .Field:
		}
		return true

	case .CHAR:
		if u.focus == .Field && !cmd && e.char_code >= 0x20 && e.char_code != 0x7f {
			if r, ok := utf16_unit(&app_surrogate, e.char_code); ok {
				ai_field_insert(f, utf8_string(r))
				ai_set_s(&u.err, "")
				u.changed_notice = false
				ai_want_field_scroll()
			}
		}
		app.redraw = true
		return true

	case .CLIPBOARD_PASTED:
		if u.focus == .Field {
			ai_field_insert(f, clipboard_text())
			ai_set_s(&u.err, "")
			u.changed_notice = false
			ai_want_field_scroll()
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
