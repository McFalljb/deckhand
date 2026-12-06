package main

// Unified per-session Review Queue & pending comments (model: src/core/comments.odin).
// Combines Code (diffs & editors), Browser (page Annotate picks) and App (Inspect boxes)
// comments in one strip and filterable Review Queue:
//   - Source filter pills: All, Code, Browser, App (with live counts)
//   - Status filter pills: Open / All, plus per-comment Resolve / Reopen (Comment_Resolve)
//   - Clickable file:line jump badges on Code comments
//   - "Send to agent" delivers unresolved comments cleanly formatted with file:line citations
// Also hosts the shared new-comment composer bar (browser, app, and code) and the minimal
// editor-gutter click/indicator helpers used by editor_view.odin and diff_view.odin.

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"
import stbi "vendor:stb/image"

Comments_Part :: enum u8 {
	View,
	Send,
	Clear,
	Filter_All,
	Filter_Code,
	Filter_Browser,
	Filter_App,
	Status_Open,
	Status_All,
	Jump, // index: shown row slot
	Resolve, // index: shown row slot
	Edit, // index: shown row slot
	Delete, // index: shown row slot
	Save,
	Cancel,
	Field,
	Ask_Send,
	Ask_Drop,
	Ask_Cancel,
	New_Add, // the new-comment bar
	New_Cancel,
	New_Field,
}

Hit_Comments :: struct {
	part:  Comments_Part,
	index: int,
}

Review_Source_Filter :: enum u8 {
	All,
	Code,
	Browser,
	App,
}

@(private = "file")
IDS := [Comments_Part]string {
	.View           = "cm_view",
	.Send           = "cm_send",
	.Clear          = "cm_clear",
	.Filter_All     = "cm_f_all",
	.Filter_Code    = "cm_f_code",
	.Filter_Browser = "cm_f_browser",
	.Filter_App     = "cm_f_app",
	.Status_Open    = "cm_st_open",
	.Status_All     = "cm_st_all",
	.Jump           = "cm_jump",
	.Resolve        = "cm_resolve",
	.Edit           = "cm_edit",
	.Delete         = "cm_delete",
	.Save           = "cm_save",
	.Cancel         = "cm_cancel",
	.Field          = "cm_edit_box",
	.Ask_Send       = "cm_ask_send",
	.Ask_Drop       = "cm_ask_drop",
	.Ask_Cancel     = "cm_ask_cancel",
	.New_Add        = "cm_new_add",
	.New_Cancel     = "cm_new_cancel",
	.New_Field      = "cm_new_box",
}

COMMENTS_LIST_ROWS :: 8 // rows shown; the rest counted

// UI state: the Review Queue open state, filters, active edit, and new-comment draft.
comments_ui: struct {
	open:          bool,
	edit_id:       u64,
	draft:         Comment_Draft, // a comment being written (tab_id 0 = none)
	source_filter: Review_Source_Filter,
	show_resolved: bool, // false = Open only, true = All (including resolved)
	shown_ids:     [COMMENTS_LIST_ROWS]u64, // displayed row slot -> comment_id
	shown_n:       int,
}
comment_edit_field: Text_Field
comment_new_field: Text_Field

// What a new comment is about until the user adds it: an app tab's box, a browser tab's pick,
// or a code line in a Changes diff or Editor tab.
Comment_Draft :: struct {
	tab_id:        u64,
	box_id, label: string, // owned (app)
	rect:          core.App_Rect,
	pick:          ^Annot_Pick, // owned (browser)
	is_code:       bool,
	file:          string, // owned (code: relative path)
	line:          int,
	end_line:      int,
	snippet:       string, // owned (code: line/hunk preview)
	crop:          string, // owned: the crop file taken at the click ("" none); removed on Cancel
}

// A click on an Inspect box (app_tab.odin, with its crop taken then): the new-comment bar for it,
// with the keyboard. The draft owns crop from here.
comments_draft_box :: proc(tab_id: u64, box: core.App_Box, crop: string) {
	comments_draft_end()
	comments_ui.draft = {tab_id = tab_id, box_id = strings.clone(box.id), label = strings.clone(box.label), rect = box.rect, crop = crop}
	tf_set(&comment_new_field, "")
	ui_do(core.Set_Focus{"comment_new"})
	app.redraw = true
}

// A pick in a browser tab's comment mode (browser_annotate.odin, its crop taken then): the
// new-comment bar for it, with the keyboard. The draft owns pick and crop from here.
comments_draft_pick :: proc(tab_id: u64, pick: ^Annot_Pick, crop: string) {
	comments_draft_end()
	comments_ui.draft = {tab_id = tab_id, pick = pick, crop = crop}
	tf_set(&comment_new_field, "")
	ui_do(core.Set_Focus{"comment_new"})
	app.redraw = true
}

// A click on a diff or editor gutter line: opens the code-comment composer anchored to (file, line).
comments_draft_code :: proc(tab_id: u64, file: string, line: int, end_line := 0, snippet := "") {
	if tab_id == 0 || file == "" || line <= 0 do return
	s, _, _ := find_tab(tab_id)
	if s == nil || s.home || s.agent == .Files do return
	comments_draft_end()
	comments_ui.draft = {
		tab_id   = tab_id,
		is_code  = true,
		file     = strings.clone(file),
		line     = line,
		end_line = end_line > line ? end_line : line,
		snippet  = strings.clone(strings.trim_space(core.one_line(snippet, context.temp_allocator))),
	}
	tf_set(&comment_new_field, "")
	ui_do(core.Set_Focus{"comment_new"})
	app.redraw = true
}

// A marker's badge was clicked: the list opens with its comment in the edit field.
comments_edit_open :: proc(comment_id: u64) {
	_, pc, _ := core.comment_find(comment_id)
	if pc == nil do return
	comments_ui.open = true
	comments_ui.source_filter = .All
	if pc.resolved do comments_ui.show_resolved = true
	comments_ui.edit_id = comment_id
	tf_set(&comment_edit_field, pc.text)
	ui_do(core.Set_Focus{"comment_edit"})
	app.redraw = true
}

comments_draft_end :: proc() {
	d := &comments_ui.draft
	delete(d.box_id)
	delete(d.label)
	delete(d.file)
	delete(d.snippet)
	annot_pick_free(d.pick)
	if d.crop != "" do os.remove(d.crop) // not added: nothing else has it
	delete(d.crop)
	d^ = {}
	if state.focus_widget == "comment_new" do ui_do(core.Set_Focus{""})
}

@(private = "file")
draft_add :: proc() {
	d := comments_ui.draft
	text := strings.trim_space(tf_text(&comment_new_field))
	if d.tab_id == 0 || text == "" do return
	if d.is_code {
		code_comment_add(d.tab_id, d.file, d.line, d.end_line, d.snippet, text)
	} else if d.pick != nil {
		annot_pick_add(d.tab_id, d.pick, text, d.crop) // the comment has the file now
	} else {
		app_comment_add(d.tab_id, d.box_id, d.label, d.rect, text, d.crop)
	}
	comments_ui.draft.crop = ""
	delete(d.crop)
	comments_draft_end()
}

// The draft's tab is on screen.
@(private = "file")
draft_shown :: proc() -> bool {
	t := core.active_tab()
	return comments_ui.draft.tab_id != 0 && t != nil && t.id == comments_ui.draft.tab_id
}

// The session whose Review Queue strip shows: the one on screen, while its agent, browser,
// app, Changes, editor or Markdown tab is active. Never another session's comments.
comments_strip_session :: proc() -> ^core.Open_Session {
	s := core.cur()
	if s == nil || s.home || len(s.comments) == 0 do return nil
	t := core.active_tab()
	if t == nil do return nil
	#partial switch _ in t.kind {
	case core.Pi_Tab, core.Browser_Tab, core.App_Tab, core.Claude_Tab, core.Changes_Tab, core.Editor_Tab, core.Markdown_Tab:
		return s
	}
	return nil
}

@(private = "file")
plural :: proc(n: int) -> string {return n == 1 ? "comment" : "comments"}

// The strip's message and whether Send to agent may go (and why not).
comments_message :: proc(s: ^core.Open_Session) -> (msg: string, can_send: bool, why: string) {
	open_n := core.comments_open_count(s)
	res_n := len(s.comments) - open_n
	can_send, why = core.comments_can_send(s)
	if open_n == 0 {
		return fmt.tprintf("%d resolved %s in review queue", res_n, plural(res_n)), false, why
	}
	suffix := res_n > 0 ? fmt.tprintf(" · %d resolved", res_n) : ""
	if s.attach.sending != 0 do return fmt.tprintf("Sending %d %s to %s…%s", open_n, plural(open_n), comments_to_word(s), suffix), false, why
	if core.comments_claude_target(s) != nil do return fmt.tprintf("%d %s will go with your next message%s", open_n, plural(open_n), suffix), can_send, why
	if ok, wait := core.comments_ready(s); !ok do return fmt.tprintf("%d %s wait: %s%s", open_n, plural(open_n), wait, suffix), can_send, why
	return fmt.tprintf("%d %s will go with your next message%s", open_n, plural(open_n), suffix), can_send, why
}

// The close prompt's tab or session, if it still has unresolved comments to ask about.
@(private = "file")
ask_target :: proc() -> (s: ^core.Open_Session, tab: ^core.Tab, n: int) {
	a := state.comments_ask
	if a.session == 0 do return nil, nil, 0
	s = core.find_session(a.session)
	if s == nil do return nil, nil, 0
	if a.tab_id != 0 {
		_, tab, _ = find_tab(a.tab_id)
		if tab == nil do return nil, nil, 0
		n = core.comments_open_of_tab(s, a.tab_id)
	} else do n = core.comments_open_count(s)
	if n == 0 do return nil, nil, 0
	return
}

// The bars at the top of the centre (ui.odin): close prompt, new-comment composer, Review Queue strip & panel.
comments_bars :: proc() {
	if s, tab, n := ask_target(); s != nil do ask_bar(s, tab, n)
	if comments_ui.draft.tab_id != 0 {
		if _, t, _ := find_tab(comments_ui.draft.tab_id); t == nil do comments_draft_end() // its tab closed
		else if draft_shown() do new_bar()
	}
	s := comments_strip_session()
	if s == nil {
		comments_ui.open = false
		comments_ui.shown_n = 0
		return
	}
	strip(s)
	if comments_ui.open do list(s)
	else do comments_ui.shown_n = 0
}

@(private = "file")
bar_layout :: proc() -> clay.ElementDeclaration {
	th := theme()
	return {
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(BAR_H))}, padding = {pu(TERM_PAD), pu(TERM_PAD), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_elevated),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}
}

// A button; disabled: muted, no hover (its tip says why).
@(private = "file")
strip_button :: proc(part: Comments_Part, label: string, primary: bool, enabled := true, index := 0) {
	id := clay.ID(IDS[part], u32(index))
	hovered := ui_hover == Hit(Hit_Comments{part, index})
	if enabled {
		button(id, label, primary, hovered)
		return
	}
	th := theme()
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(BUTTON_H))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(mix(th.bg_elevated, th.text, TINT_BUTTON / 2)),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
	}) {
		clay.TextDynamic(label, txt(th.text_muted))
	}
}

@(private = "file")
filter_pill :: proc(part: Comments_Part, label: string, active: bool) {
	th := theme()
	id := clay.ID(IDS[part], 0)
	hovered := ui_hover == Hit(Hit_Comments{part, 0})
	bg := active ? with_alpha(th.accent, 0.22) : (hovered ? mix(th.bg_elevated, th.text, TINT_BUTTON_HOVER) : mix(th.bg_elevated, th.text, TINT_BUTTON))
	col := active ? th.accent : (hovered ? th.text : th.text_secondary)
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_SMALL_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(bg),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = active ? {color = cc(with_alpha(th.accent, 0.5)), width = {pu(1), pu(1), pu(1), pu(1), 0}} : {},
	}) {
		clay.TextDynamic(label, txt(col, active ? (FONT_UI_SMALL | WEIGHT_BOLD) : FONT_UI_SMALL))
	}
}

@(private = "file")
row_action_btn :: proc(part: Comments_Part, label: string, index: int, accent := false) {
	th := theme()
	id := clay.ID(IDS[part], u32(index))
	hovered := ui_hover == Hit(Hit_Comments{part, index})
	bg := hovered ? mix(th.bg_elevated, th.text, TINT_BUTTON_HOVER) : mix(th.bg_elevated, th.text, TINT_BUTTON)
	col := accent ? th.accent : (hovered ? th.text : th.text_secondary)
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_SMALL_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(bg),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		clay.TextDynamic(label, txt(col, FONT_UI_SMALL))
	}
}

@(private = "file")
labels_w :: proc(labels: []string) -> f32 {
	w: f32
	for l in labels do w += text_w(l, WEIGHT_BOLD) + px(2 * SP_3 + SP_2)
	return w
}

// Who a session's comments go to, in words: its Claude or Codex in a Claude-only session (no pi),
// else pi.
comments_agent_word :: proc(s: ^core.Open_Session) -> string {
	if s == nil || s.agent != .Claude do return "pi"
	return core.harness_short(core.open_session_harness(s))
}

// Who the strip's comments go to now: the Claude or Codex tab on screen (comments_claude_target)
// or a Claude-only session's, else pi.
comments_to_word :: proc(s: ^core.Open_Session) -> string {
	if s != nil do if tab := core.comments_claude_target(s); tab != nil do return core.harness_short(core.tab_harness(tab^))
	return comments_agent_word(s)
}

// The close prompt's line and its send button (a tab's close, or the session's: tab nil).
comments_ask_text :: proc(s: ^core.Open_Session, tab: ^core.Tab, n: int) -> (msg, send: string) {
	agent := comments_agent_word(s)
	if tab != nil do return fmt.tprintf("Close %q? %d %s on it %s not sent to %s yet", tab.title, n, plural(n), n == 1 ? "is" : "are", agent), "Send and close"
	return fmt.tprintf("Close this session? %d %s %s not sent to %s yet (closing stops %s)", n, plural(n), n == 1 ? "is" : "are", agent, agent), "Send now"
}

@(private = "file")
ask_bar :: proc(s: ^core.Open_Session, tab: ^core.Tab, n: int) {
	th := theme()
	msg, send := comments_ask_text(s, tab, n)
	can, _ := core.comments_can_send(s, for_tab = tab != nil)
	used := px(2 * TERM_PAD + DOT + 2 * SP_2) + labels_w({"Cancel", "Drop and close", send})
	if clay.UI(clay.ID("cm_ask_bar"))(bar_layout()) {
		dot(th.waiting)
		clay.TextDynamic(clip(msg, max(centre_width() - used, px(80))), txt(th.text))
		spacer()
		strip_button(.Ask_Cancel, "Cancel", false)
		strip_button(.Ask_Drop, "Drop and close", false)
		strip_button(.Ask_Send, send, true, can)
	}
}

@(private = "file")
new_bar :: proc() {
	th := theme()
	d := comments_ui.draft
	head: string
	if d.is_code {
		head = fmt.tprintf("Comment on %s:", core.code_comment_what(d.file, d.line, d.end_line, ""))
	} else if d.pick != nil {
		head = fmt.tprintf("Comment on %s:", annot_pick_head(d.pick))
	} else {
		head = fmt.tprintf("Comment on box %q:", d.label != "" ? d.label : d.box_id)
	}
	max_head := max(centre_width() * 0.4, px(120))
	head_clipped := clip(head, max_head)
	room := centre_width() - px(2 * TERM_PAD + DOT + 3 * SP_2) - text_w(head_clipped) - labels_w({"Cancel", "Add"})
	focused := state.focus_widget == "comment_new"
	target_s, _, _ := find_tab(d.tab_id)
	if clay.UI(clay.ID("cm_new_bar"))(bar_layout()) {
		dot(th.accent)
		clay.TextDynamic(head_clipped, txt(th.text))
		if clay.UI(clay.ID(IDS[.New_Field]))({
			layout = {sizing = {clay.SizingFixed(max(room, px(SP_6 * 3))), clay.SizingFixed(px(BUTTON_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
			backgroundColor = cc(th.bg_field),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			border = {color = cc(focused ? th.accent : th.border), width = {pu(FOCUS_RING_W), pu(FOCUS_RING_W), pu(FOCUS_RING_W), pu(FOCUS_RING_W), 0}},
			clip = {horizontal = true, childOffset = {}},
		}) {
			shown, _, _ := tf_display(&comment_new_field, focused ? ime.marked : "")
			if clay.UI(clay.ID("cm_new_text"))({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
				if shown == "" && !focused do clay.TextDynamic(fmt.tprintf("What should %s know about it?", comments_to_word(target_s)), txt(th.text_muted))
				else do clay.TextDynamic(shown, txt(th.text))
			}
		}
		spacer()
		strip_button(.New_Cancel, "Cancel", false)
		strip_button(.New_Add, "Add", true, strings.trim_space(tf_text(&comment_new_field)) != "")
	}
}

@(private = "file")
strip :: proc(s: ^core.Open_Session) {
	th := theme()
	msg, can, _ := comments_message(s)
	open_n := core.comments_open_count(s)
	ready, _ := core.comments_ready(s)
	if core.comments_claude_target(s) != nil do ready = true
	view := comments_ui.open ? "Hide" : "Review Queue"
	send_label := "Send to agent"
	used := px(2 * TERM_PAD + DOT + 2 * SP_2) + labels_w({view, "Clear", send_label})
	if clay.UI(clay.ID("cm_strip"))(bar_layout()) {
		dot(open_n == 0 ? th.done : (ready ? th.accent : th.waiting))
		if clay.UI(clay.ID("cm_message"))({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
			clay.TextDynamic(clip(msg, max(centre_width() - used, px(80))), txt(th.text))
		}
		spacer()
		strip_button(.View, view, false)
		strip_button(.Clear, "Clear", false)
		strip_button(.Send, send_label, true, can)
	}
}

@(private = "file")
comment_matches_filter :: proc(c: core.Pending_Comment, sf: Review_Source_Filter, show_resolved: bool) -> bool {
	if !show_resolved && c.resolved do return false
	switch sf {
	case .All:     return true
	case .Code:    return c.source == .Code
	case .Browser: return c.source == .Browser
	case .App:     return c.source == .App
	}
	return true
}

@(private = "file")
source_badge_label :: proc(src: core.Comment_Source) -> string {
	switch src {
	case .Code:    return "Code"
	case .Browser: return "Browser"
	case .App:     return "App"
	}
	return "Note"
}

@(private = "file")
source_badge_color :: proc(src: core.Comment_Source, resolved: bool) -> core.Rgba {
	th := theme()
	if resolved do return th.text_muted
	switch src {
	case .Code:    return th.accent
	case .Browser: return th.running
	case .App:     return th.waiting
	}
	return th.text_secondary
}

@(private = "file")
list :: proc(s: ^core.Open_Session) {
	th := theme()
	comments_ui.shown_n = 0

	// Live counts for source filter pills (respecting current Open/All status filter)
	n_all, n_code, n_browser, n_app := 0, 0, 0, 0
	n_open := core.comments_open_count(s)
	n_total := len(s.comments)
	for c in s.comments {
		if !comments_ui.show_resolved && c.resolved do continue
		n_all += 1
		switch c.source {
		case .Code:    n_code += 1
		case .Browser: n_browser += 1
		case .App:     n_app += 1
		}
	}

	if clay.UI(clay.ID("cm_list"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(TERM_PAD), pu(TERM_PAD), pu(SP_2), pu(SP_2)}, childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		// Filter bar: source pills + status toggle
		if clay.UI(clay.ID("cm_filters"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(CHIP_SMALL_H + SP_1))}, childGap = pu(GAP_BUTTONS), childAlignment = {y = .Center}},
		}) {
			filter_pill(.Filter_All, fmt.tprintf("All %d", n_all), comments_ui.source_filter == .All)
			filter_pill(.Filter_Code, fmt.tprintf("Code %d", n_code), comments_ui.source_filter == .Code)
			filter_pill(.Filter_Browser, fmt.tprintf("Browser %d", n_browser), comments_ui.source_filter == .Browser)
			filter_pill(.Filter_App, fmt.tprintf("App %d", n_app), comments_ui.source_filter == .App)
			spacer()
			filter_pill(.Status_Open, fmt.tprintf("Open %d", n_open), !comments_ui.show_resolved)
			filter_pill(.Status_All, fmt.tprintf("All %d", n_total), comments_ui.show_resolved)
		}

		room := centre_width() - px(2 * TERM_PAD)
		matched := 0
		for c in s.comments {
			if !comment_matches_filter(c, comments_ui.source_filter, comments_ui.show_resolved) do continue
			matched += 1
			if comments_ui.shown_n == COMMENTS_LIST_ROWS do continue
			slot := comments_ui.shown_n
			comments_ui.shown_ids[slot] = c.id
			comments_ui.shown_n += 1

			if clay.UI(clay.ID("cm_row", u32(slot)))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(BUTTON_H))}, childGap = pu(SP_2), childAlignment = {y = .Center}},
			}) {
				if comments_ui.edit_id == c.id {
					edit_row(slot, room - labels_w({"Cancel", "Save"}))
					strip_button(.Cancel, "Cancel", false, true, slot)
					strip_button(.Save, "Save", true, true, slot)
				} else {
					// Source badge pill
					scol := source_badge_color(c.source, c.resolved)
					slabel := source_badge_label(c.source)
					if clay.UI()({
						layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(18))}, padding = {pu(SP_1 + 2), pu(SP_1 + 2), 0, 0}, childAlignment = {y = .Center}},
						backgroundColor = cc(with_alpha(scol, 0.16)),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						clay.TextDynamic(slabel, txt(scol, FONT_UI_SMALL | WEIGHT_BOLD))
					}
					used := text_w(slabel, FONT_UI_SMALL | WEIGHT_BOLD) + px(2 * (SP_1 + 2) + SP_2)

					// For Code comments: clickable file:line jump badge
					if c.source == .Code && c.file != "" {
						loc := c.line > 0 ? (c.end_line > c.line ? fmt.tprintf("%s:%d-%d", c.file, c.line, c.end_line) : fmt.tprintf("%s:%d", c.file, c.line)) : c.file
						loc_shown := clip(loc, max(room * 0.32, px(90)), FONT_UI_SMALL)
						jhov := ui_hover == Hit(Hit_Comments{.Jump, slot})
						jbg := jhov ? with_alpha(th.accent, 0.22) : mix(th.bg_elevated, th.text, TINT_BUTTON)
						if clay.UI(clay.ID(IDS[.Jump], u32(slot)))({
							layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_SMALL_H))}, padding = {pu(SP_1 + 2), pu(SP_1 + 2), 0, 0}, childAlignment = {y = .Center}},
							backgroundColor = cc(jbg),
							cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
						}) {
							clay.TextDynamic(loc_shown, txt(c.resolved ? th.text_muted : th.accent, FONT_UI_SMALL))
						}
						used += text_w(loc_shown, FONT_UI_SMALL) + px(2 * (SP_1 + 2) + SP_2)
					}

					res_label := c.resolved ? "Reopen" : "Resolve"
					btns_w := text_w(res_label, FONT_UI_SMALL) + text_w("Edit", FONT_UI_SMALL) + text_w("Delete", FONT_UI_SMALL) + px(6 * SP_2 + 3 * SP_2)
					text_room := max(room - used - btns_w, px(60))

					body: string
					if c.source == .Code {
						if c.hunk != "" do body = fmt.tprintf("%s · %s", c.text, c.hunk)
						else do body = c.text
					} else {
						body = fmt.tprintf("%s — %s%s", c.text, c.what, c.crop != "" ? " · image" : "")
					}
					if c.resolved do body = fmt.tprintf("[Resolved] %s", body)
					tcol := c.resolved ? th.text_muted : th.text_secondary
					clay.TextDynamic(clip(strings.trim_space(core.one_line(body, context.temp_allocator)), text_room), txt(tcol))
					spacer()
					row_action_btn(.Resolve, res_label, slot, accent = c.resolved)
					row_action_btn(.Edit, "Edit", slot)
					row_action_btn(.Delete, "Delete", slot)
				}
			}
		}
		if matched == 0 {
			clay.TextDynamic("No comments match this filter", txt(th.text_muted, FONT_UI_SMALL))
		} else if matched > COMMENTS_LIST_ROWS {
			clay.TextDynamic(fmt.tprintf("+%d more", matched - COMMENTS_LIST_ROWS), txt(th.text_muted, FONT_UI_SMALL))
		}
	}
}

@(private = "file")
edit_row :: proc(i: int, w: f32) {
	th := theme()
	focused := state.focus_widget == "comment_edit"
	if clay.UI(clay.ID(IDS[.Field]))({
		layout = {sizing = {clay.SizingFixed(max(w, px(SP_6 * 3))), clay.SizingFixed(px(BUTTON_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_field),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = {color = cc(focused ? th.accent : th.border), width = {pu(FOCUS_RING_W), pu(FOCUS_RING_W), pu(FOCUS_RING_W), pu(FOCUS_RING_W), 0}},
		clip = {horizontal = true, childOffset = {}},
	}) {
		shown, _, _ := tf_display(&comment_edit_field, focused ? ime.marked : "")
		if clay.UI(clay.ID("cm_edit_text"))({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
			clay.TextDynamic(shown, txt(th.text))
		}
	}
	spacer()
}

comments_hit :: proc() -> Hit {
	if draft_shown() && clay.PointerOver(clay.ID("cm_new_bar")) {
		for p in ([]Comments_Part{.New_Add, .New_Cancel}) do if clay.PointerOver(clay.ID(IDS[p], 0)) do return Hit_Comments{p, 0}
		if clay.PointerOver(clay.ID(IDS[.New_Field])) do return Hit_Comments{.New_Field, 0}
		return nil
	}
	if clay.PointerOver(clay.ID("cm_ask_bar")) {
		for p in ([]Comments_Part{.Ask_Send, .Ask_Drop, .Ask_Cancel}) do if clay.PointerOver(clay.ID(IDS[p], 0)) do return Hit_Comments{p, 0}
		return nil
	}
	s := comments_strip_session()
	if s == nil do return nil
	for p in ([]Comments_Part{.View, .Send, .Clear}) do if clay.PointerOver(clay.ID(IDS[p], 0)) do return Hit_Comments{p, 0}
	if !comments_ui.open do return nil
	for p in ([]Comments_Part{.Filter_All, .Filter_Code, .Filter_Browser, .Filter_App, .Status_Open, .Status_All}) {
		if clay.PointerOver(clay.ID(IDS[p], 0)) do return Hit_Comments{p, 0}
	}
	if clay.PointerOver(clay.ID(IDS[.Field])) do return Hit_Comments{.Field, 0}
	for slot in 0 ..< comments_ui.shown_n {
		for p in ([]Comments_Part{.Jump, .Resolve, .Edit, .Delete, .Save, .Cancel}) {
			if clay.PointerOver(clay.ID(IDS[p], u32(slot))) do return Hit_Comments{p, slot}
		}
	}
	return nil
}

comments_tip :: proc(h: Hit_Comments) -> (label, keys: string) {
	switch h.part {
	case .View:           return comments_ui.open ? "Hide the Review Queue" : "Open the Review Queue: filter, resolve, jump or edit comments", ""
	case .Clear:          return "Remove every comment (nothing is sent)", ""
	case .Filter_All:     return "Show comments from all sources (Code, Browser, App)", ""
	case .Filter_Code:    return "Show only Code comments (diffs and editors)", ""
	case .Filter_Browser: return "Show only Browser comments", ""
	case .Filter_App:     return "Show only App comments", ""
	case .Status_Open:    return "Show only open (unresolved) comments", ""
	case .Status_All:     return "Show open and resolved comments", ""
	case .Jump:           return "Jump to this file and line", ""
	case .Resolve:
		if h.index >= 0 && h.index < comments_ui.shown_n {
			if _, pc, _ := core.comment_find(comments_ui.shown_ids[h.index]); pc != nil && pc.resolved {
				return "Reopen this comment so it goes to the agent", ""
			}
		}
		return "Mark this comment resolved (skipped when sending to the agent)", ""
	case .Send:
		if s := comments_strip_session(); s != nil {
			if ok, why := core.comments_can_send(s); !ok do return strings.concatenate({"Cannot send now: ", why}, context.temp_allocator), ""
			if core.comments_claude_target(s) != nil || s.agent == .Claude do return fmt.tprintf("Send open comments to %s now, as a message of their own", comments_to_word(s)), ""
		}
		return "Send open comments to pi now, as a message of their own", ""
	case .Edit:   return "Change this comment's text", ""
	case .Delete: return "Remove this comment", ""
	case .Save:   return "Save the comment", "Enter"
	case .Cancel: return "Keep the comment as it was", "Esc"
	case .Field:  return "", ""
	case .Ask_Send:
		agent := "pi"
		if s, _, _ := ask_target(); s != nil {
			if ok, why := core.comments_can_send(s, for_tab = state.comments_ask.tab_id != 0); !ok do return strings.concatenate({"Cannot send now: ", why}, context.temp_allocator), ""
			agent = comments_agent_word(s)
			if s.agent == .Claude && state.comments_ask.tab_id != 0 do return fmt.tprintf("Send the session's comments to %s now (its next message takes them all), then close the tab", agent), ""
		}
		return state.comments_ask.tab_id != 0 ? fmt.tprintf("Send its comments to %s now, then close the tab", agent) : fmt.tprintf("Send the comments to %s now; the session stays open", agent), ""
	case .Ask_Drop:   return "Remove the comments and close", ""
	case .Ask_Cancel: return "Keep it open, with its comments", ""
	case .New_Add:
		s, _, _ := find_tab(comments_ui.draft.tab_id)
		return fmt.tprintf("Add the comment: it goes to this session's %s with your next message", comments_to_word(s)), "Enter"
	case .New_Cancel: return "Forget this comment", "Esc"
	case .New_Field:  return "", ""
	}
	return "", ""
}

@(private = "file")
edit_end :: proc() {
	comments_ui.edit_id = 0
	if state.focus_widget == "comment_edit" do ui_do(core.Set_Focus{""})
}

@(private = "file")
edit_save :: proc() {
	if comments_ui.edit_id != 0 do ui_do(core.Comment_Edit{comment_id = comments_ui.edit_id, text = tf_text(&comment_edit_field)})
	edit_end()
}

// Jumps directly to a Code comment's file:line (opens/focuses the file at that line,
// or selects it in Changes if deleted on disk).
@(private = "file")
code_comment_jump :: proc(s: ^core.Open_Session, pc: ^core.Pending_Comment) {
	if s == nil || pc == nil || pc.file == "" do return
	full := code_comment_full_path(s, pc.file)
	if os.exists(full) {
		ui_do(core.Open_File{path = full, line = max(pc.line, 1), session = s.id})
		return
	}
	// Deleted or non-disk path: focus Changes tab and select the file if listed
	for tab in s.tabs {
		if _, is := tab.kind.(core.Changes_Tab); is {
			if v := core.changes_view(tab.id); v != nil {
				r := core.changes_repo(v.root)
				rel := pc.file
				if core.within_dir(full, v.root) && len(full) > len(v.root) + 1 {
					rel = full[len(v.root) + 1:]
				}
				if f := core.changes_find(r, rel, .Uncommitted); f != nil {
					ui_do(core.Focus_Tab{tab_id = tab.id})
					core.changes_select(v, f.path, f.scope, f.status)
					return
				} else if f2 := core.changes_find(r, rel, .Committed); f2 != nil {
					ui_do(core.Focus_Tab{tab_id = tab.id})
					core.changes_select(v, f2.path, f2.scope, f2.status)
					return
				}
			}
		}
	}
}

// A click on the strip, the Review Queue or the close prompt (main.odin).
comments_click :: proc(h: Hit_Comments) {
	app.redraw = true
	a := state.comments_ask
	switch h.part {
	case .Ask_Send:
		s, _, _ := ask_target()
		if s == nil do return
		if ok, _ := core.comments_can_send(s, for_tab = a.tab_id != 0); !ok do return
		if a.tab_id != 0 {
			closed_tab_answered(core.Close_Tab{tab_id = a.tab_id}, true)
			ui_do(core.Close_Tab{tab_id = a.tab_id, comments = .Send})
		} else {
			ui_do(core.Comments_Send_Now{session = a.session})
			ui_do(core.Comments_Ask_Cancel{})
		}
		return
	case .Ask_Drop:
		if a.tab_id != 0 {
			closed_tab_answered(core.Close_Tab{tab_id = a.tab_id}, true)
			ui_do(core.Close_Tab{tab_id = a.tab_id, comments = .Drop})
		} else if a.session != 0 do ui_do(core.Close_Session{session = a.session, comments = .Drop})
		return
	case .Ask_Cancel:
		if a.tab_id != 0 do closed_tab_answered(core.Close_Tab{tab_id = a.tab_id}, false)
		ui_do(core.Comments_Ask_Cancel{})
		return
	case .New_Add:
		draft_add()
		return
	case .New_Cancel:
		comments_draft_end()
		return
	case .New_Field:
		if state.focus_widget != "comment_new" do ui_do(core.Set_Focus{"comment_new"})
		return
	case .View, .Send, .Clear, .Filter_All, .Filter_Code, .Filter_Browser, .Filter_App, .Status_Open, .Status_All, .Jump, .Resolve, .Edit, .Delete, .Save, .Cancel, .Field:
	}
	s := comments_strip_session()
	if s == nil do return
	switch h.part {
	case .View:
		comments_ui.open = !comments_ui.open
		if !comments_ui.open do edit_end()
	case .Send:
		if ok, _ := core.comments_can_send(s); ok do ui_do(core.Comments_Send_Now{session = s.id})
	case .Clear:
		edit_end()
		ui_do(core.Comments_Clear{session = s.id})
	case .Filter_All:     comments_ui.source_filter = .All
	case .Filter_Code:    comments_ui.source_filter = .Code
	case .Filter_Browser: comments_ui.source_filter = .Browser
	case .Filter_App:     comments_ui.source_filter = .App
	case .Status_Open:    comments_ui.show_resolved = false
	case .Status_All:     comments_ui.show_resolved = true
	case .Jump:
		if h.index < 0 || h.index >= comments_ui.shown_n do return
		_, pc, _ := core.comment_find(comments_ui.shown_ids[h.index])
		code_comment_jump(s, pc)
	case .Resolve:
		if h.index < 0 || h.index >= comments_ui.shown_n do return
		cid := comments_ui.shown_ids[h.index]
		if _, pc, _ := core.comment_find(cid); pc != nil {
			ui_do(core.Comment_Resolve{comment_id = cid, resolved = !pc.resolved})
		}
	case .Edit:
		if h.index < 0 || h.index >= comments_ui.shown_n do return
		cid := comments_ui.shown_ids[h.index]
		if _, pc, _ := core.comment_find(cid); pc != nil {
			comments_ui.edit_id = pc.id
			tf_set(&comment_edit_field, pc.text)
			ui_do(core.Set_Focus{"comment_edit"})
		}
	case .Delete:
		if h.index < 0 || h.index >= comments_ui.shown_n do return
		cid := comments_ui.shown_ids[h.index]
		if comments_ui.edit_id == cid do edit_end()
		ui_do(core.Comment_Delete{comment_id = cid})
	case .Save:   edit_save()
	case .Cancel: edit_end()
	case .Field:  if state.focus_widget != "comment_edit" do ui_do(core.Set_Focus{"comment_edit"})
	case .Ask_Send, .Ask_Drop, .Ask_Cancel, .New_Add, .New_Cancel, .New_Field:
	}
}

// Enter and Esc in the edit / new-comment fields (main.odin). True if consumed.
comments_field_key :: proc(e: ^sapp.Event) -> bool {
	if state.focus_widget == "comment_new" && e.type == .KEY_DOWN {
		#partial switch e.key_code {
		case .ENTER, .KP_ENTER:
			app.key_taken = true
			draft_add()
			return true
		case .ESCAPE:
			comments_draft_end()
			return true
		}
		return false
	}
	if state.focus_widget != "comment_edit" || e.type != .KEY_DOWN do return false
	#partial switch e.key_code {
	case .ENTER, .KP_ENTER:
		app.key_taken = true // its CHAR must not reach anything
		edit_save()
		return true
	case .ESCAPE:
		edit_end()
		return true
	}
	return false
}

// ---- code comments & editor gutter helpers ----

// Canonical base folder for Code comment paths in session s (temp allocator):
// the checkout root holding s.cwd when inside a git repo, else realpath(s.cwd).
code_comment_base :: proc(s: ^core.Open_Session) -> string {
	if s == nil || s.cwd == "" do return ""
	if root := core.changes_root_of(s.cwd); root != "" do return root
	return core.fs_real(s.cwd)
}

// Resolves a stored Code comment path (relative to code_comment_base(s) or absolute)
// to its full path on disk (temp allocator).
code_comment_full_path :: proc(s: ^core.Open_Session, file: string) -> string {
	if file == "" do return ""
	if filepath.is_abs(file) do return file
	base := code_comment_base(s)
	if base == "" do return file
	return strings.concatenate({base, "/", file}, context.temp_allocator)
}

// Relative path of abs_path within the tab's session code_comment_base (temp allocator).
// Returns ok = false for Atlas embedded tabs (tab_id == 0), Home, or Files-only sessions.
code_comment_rel_path :: proc(tab_id: u64, abs_path: string) -> (rel: string, ok: bool) {
	if tab_id == 0 || abs_path == "" do return "", false
	s, _, _ := find_tab(tab_id)
	if s == nil || s.home || s.agent == .Files do return "", false
	real := core.fs_real(abs_path)
	base := code_comment_base(s)
	if base != "" && core.within_dir(real, base) && len(real) > len(base) + 1 {
		return strings.clone(real[len(base) + 1:], context.temp_allocator), true
	}
	return strings.clone(real, context.temp_allocator), true
}

// Cached relative path for code comments on Editor e (zero per-frame realpath syscalls).
// Recomputes only when e.path or e.tab_id changes.
editor_comment_file :: proc(e: ^Editor) -> (rel: string, ok: bool) {
	if e == nil do return "", false
	if e.tab_id == e.comment_file_tab && e.path == e.comment_file_of {
		return e.comment_file, e.comment_file_ok
	}
	delete(e.comment_file)
	delete(e.comment_file_of)
	e.comment_file = ""
	e.comment_file_of = ""
	e.comment_file_tab = e.tab_id
	e.comment_file_ok = false
	if e.path != "" {
		e.comment_file_of = strings.clone(e.path)
		r, rok := code_comment_rel_path(e.tab_id, e.path)
		e.comment_file_ok = rok
		if rok && r != "" do e.comment_file = strings.clone(r)
	}
	return e.comment_file, e.comment_file_ok
}

// Counts open and resolved Code comments in tab_id's session covering (rel_file, line).
code_comments_on_line :: proc(tab_id: u64, rel_file: string, line: int) -> (open_count, resolved_count: int) {
	if tab_id == 0 || rel_file == "" || line <= 0 do return 0, 0
	s, _, _ := find_tab(tab_id)
	if s == nil do return 0, 0
	for c in s.comments {
		if c.source != .Code || c.file != rel_file || c.line <= 0 do continue
		hi := max(c.end_line, c.line)
		if line >= c.line && line <= hi {
			if c.resolved do resolved_count += 1
			else do open_count += 1
		}
	}
	return
}

// Submits a Code comment for a Changes diff or Editor tab.
code_comment_add :: proc(tab_id: u64, file: string, line: int, end_line: int, snippet, text: string) -> (id: u64, err: string) {
	r := client_call(core.Comment_Add {
		source   = .Code,
		tab_id   = tab_id,
		what     = core.code_comment_what(file, line, end_line, snippet),
		text     = text,
		file     = file,
		line     = line,
		end_line = end_line,
		hunk     = snippet,
	}, .Internal)
	if r.pending do return 0, "the comment is still being added"
	return r.created_id, r.error
}

// Maps a vertical pixel coordinate in editor e's gutter to its 0-based buffer line (-1 = none),
// using row_breaks() so soft-wrapped lines match editor_view.odin word wrapping exactly.
editor_gutter_line_at_y :: proc(e: ^Editor, my: f32) -> int {
	if e == nil do return -1
	m := e.area
	if my < m.y || my >= m.y + m.h || m.lh <= 0 do return -1
	n := tb_line_count(&e.buf)
	ry := m.y - e.frac
	line, sub := e.top, e.top_sub
	for line < n && ry < m.y + m.h {
		rows := 1
		if e.wrap {
			text := tb_line(&e.buf, line, &e.scratch_draw)
			row_breaks(e, text, m.cols, &e.breaks)
			rows = max(len(e.breaks), 1)
		}
		for ; sub < rows && ry < m.y + m.h; sub += 1 {
			if my >= ry && my < ry + m.lh do return line
			ry += m.lh
		}
		line += 1
		sub = 0
	}
	return -1
}

// Minimal gutter click hook for editor_view.odin: clicking the line-number gutter on a project
// file tab opens the Code comment composer for (rel_path, line). Returns true if consumed.
editor_gutter_comment_click :: proc(e: ^Editor, mx, my: f32) -> bool {
	if e == nil || e.tab_id == 0 || e.view != .File || e.refused != "" || e.image_tab || e.img != nil do return false
	m := e.area
	if mx < m.gutter_x || mx >= m.x || my < m.y || my >= m.y + m.h do return false
	rel, ok := editor_comment_file(e)
	if !ok do return false
	hit_line := editor_gutter_line_at_y(e, my)
	if hit_line < 0 do return false
	snippet := tb_line(&e.buf, hit_line, &e.scratch_draw)
	comments_draft_code(e.tab_id, rel, hit_line + 1, 0, snippet)
	return true
}

// Minimal gutter indicator hook for editor_view.odin: draws an open (accent) or resolved (done)
// dot next to the line number on lines that have code comments in this session.
editor_gutter_draw_comment_dot :: proc(tab_id: u64, rel_file: string, line_1based: int, gutter_x, row_y, lh: f32) {
	if tab_id == 0 || rel_file == "" || line_1based <= 0 do return
	open_n, res_n := code_comments_on_line(tab_id, rel_file, line_1based)
	if open_n == 0 && res_n == 0 do return
	th := theme()
	col := open_n > 0 ? th.accent : th.done
	sz := px(DOT)
	draw_rect(gutter_x + px(SP_1 - 1), row_y + (lh - sz) / 2, sz, sz, col)
}

// ---- crops & browser/app sources ----

// Crops box (logical px of the frame's top-left, margin added) from the slot on screen of a frame
// ring into a new crop file: the frame read app_screenshot uses (dh_frames_read), scaled down to
// COMMENT_CROP_SIDE, PNG by stb. "" = no frame to crop.
@(private = "file")
ring_crop :: proc(tab_id: u64, ring: ^Frame_Ring, content_w, content_h: int, scale: f32, box: [4]int) -> string {
	when ODIN_OS != .Darwin do return ""
	if ring.shown_gen == 0 || content_w <= 0 || content_h <= 0 do return ""
	m := core.COMMENT_CROP_MARGIN
	x0, y0 := max(int(f32(box[0] - m) * scale), 0), max(int(f32(box[1] - m) * scale), 0)
	x1, y1 := min(int(f32(box[0] + box[2] + m) * scale), content_w), min(int(f32(box[1] + box[3] + m) * scale), content_h)
	w, h := x1 - x0, y1 - y0
	if w <= 0 || h <= 0 do return ""
	px_buf := make([]u8, w * h * 4, context.temp_allocator)
	if !frames_read(tab_id, ring.shown_gen, ring.shown_slot, x0, y0, w, h, px_buf) do return ""
	k := min(1, f32(core.COMMENT_CROP_SIDE) / f32(max(w, h)))
	dw, dh := max(int(f32(w) * k), 1), max(int(f32(h) * k), 1)
	out := make([]u8, dw * dh * 4, context.temp_allocator)
	for y in 0 ..< dh {
		sy := min(int(f32(y) / k), h - 1)
		for x in 0 ..< dw {
			sx := min(int(f32(x) / k), w - 1)
			s, d := (sy * w + sx) * 4, (y * dw + x) * 4
			out[d], out[d + 1], out[d + 2], out[d + 3] = px_buf[s + 2], px_buf[s + 1], px_buf[s], 255
		}
	}
	png := make([dynamic]u8, 0, len(out) / 4, context.temp_allocator)
	sink :: proc "c" (ctx: rawptr, data: rawptr, size: c.int) {
		context = runtime.default_context()
		dst := (^[dynamic]u8)(ctx)
		append(dst, ..([^]u8)(data)[:size])
	}
	if stbi.write_png_to_func(sink, &png, c.int(dw), c.int(dh), 4, raw_data(out), c.int(dw * 4)) == 0 do return ""
	path := core.comments_crop_path()
	if os.write_entire_file(path, png[:], {.Read_User, .Write_User}) != nil {
		delete(path)
		return ""
	}
	return path
}

browser_comment_add :: proc(tab_id: u64, box: [4]int, what, text: string) -> (id: u64, err: string) {
	b := browser_of(tab_id)
	if b == nil do return 0, "no such browser tab"
	crop := ring_crop(tab_id, &b.ring, b.content_w, b.content_h, app.dpi, box)
	r := client_call(core.Comment_Add{source = .Browser, tab_id = tab_id, what = core.browser_comment_what(box, what, b.title, b.url), text = text, crop = crop}, .Internal)
	if !r.ok && crop != "" do os.remove(crop)
	if crop != "" do delete(crop)
	if r.pending do return 0, "the comment is still being added"
	return r.created_id, r.error
}

app_comment_add :: proc(tab_id: u64, box_id, label: string, rect: core.App_Rect, text, crop: string) -> (id: u64, err: string) {
	r := client_call(core.Comment_Add{source = .App, tab_id = tab_id, what = core.app_comment_what(box_id, label, rect), text = text, crop = crop}, .Internal)
	if !r.ok && crop != "" do os.remove(crop)
	return r.created_id, r.error
}

browser_box_crop :: proc(tab_id: u64, box: [4]int) -> string {
	b := browser_of(tab_id)
	if b == nil do return ""
	return ring_crop(tab_id, &b.ring, b.content_w, b.content_h, app.dpi, box)
}

app_box_crop :: proc(tab_id: u64, rect: core.App_Rect) -> string {
	a := app_of(tab_id)
	if a == nil do return ""
	g := ring_gen(&a.ring, a.ring.shown_gen)
	if g == nil do return ""
	return ring_crop(tab_id, &a.ring, g.w, g.h, g.scale, {int(rect.x), int(rect.y), int(rect.w), int(rect.h)})
}

// Deckhand quits: the comment bar's draft crop goes too (comments_shutdown removes the comments').
comments_draft_shutdown :: proc() {
	d := &comments_ui.draft
	if d.crop != "" {
		os.remove(d.crop)
		delete(d.crop)
		d.crop = ""
	}
	delete(d.file)
	delete(d.snippet)
	d.file, d.snippet = "", ""
}
