package main

// Unit tests for src/ui_kit.odin and src/ui_overlay.odin:
//   - place_popover: below/above flip, 380pt height cap, horizontal clamping
//   - Z-layer priority: mod_prompt above hidden job_sheet (keyboard, ⌘A/⌘C/⌘X/⌘V, Esc),
//     Z_MODAL_POPOVER when popover opens over modal
//   - ui_flow_rows wrapping, ui_banner secondary collapse to `…` overflow menu
//   - ui_text_input caret-following horizontal scroll
//   - scroll_keep_visible / scroll_reset

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(test)
ui_overlay_place_popover_flips_caps_and_clamps :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1

	win_w, win_h: f32 = 1000, 700
	// Anchor near top-left: opens below and fits cleanly.
	p1 := place_popover({20, 40, 120, 28}, 220, 180, win_w, win_h)
	testing.expect(t, !p1.flipped, "opens below when space fits")
	testing.expectf(t, p1.y >= 40 + 28, "y=%.1f below anchor", p1.y)
	testing.expectf(t, p1.h == 180, "full height %.1f kept", p1.h)
	testing.expectf(t, p1.x >= px(SP_2) && p1.x + p1.w <= win_w - px(SP_2) + 0.5, "clamped x=%.1f w=%.1f", p1.x, p1.w)

	// Anchor near bottom-right: flips above and clamps horizontally.
	p2 := place_popover({900, 640, 80, 28}, 260, 200, win_w, win_h)
	testing.expect(t, p2.flipped, "flips above near bottom edge")
	testing.expectf(t, p2.y + p2.h <= 640 + 0.5, "bottom %.1f stays above anchor top 640", p2.y + p2.h)
	testing.expectf(t, p2.y >= px(SP_2) - 0.5, "top %.1f inside window", p2.y)
	testing.expectf(t, p2.x + p2.w <= win_w - px(SP_2) + 0.5, "right %.1f clamped to window", p2.x + p2.w)

	// Very tall popover: height capped at px(380) and available space.
	p3 := place_popover({100, 60, 100, 24}, 240, 900, win_w, win_h)
	testing.expectf(t, p3.h <= px(380) + 0.5, "tall popover capped at 380pt, got %.1f", p3.h)
	testing.expectf(t, p3.y + p3.h <= win_h - px(SP_2) + 0.5, "tall popover stays in window")

	// Short window (480pt): height capped at available side space.
	p4 := place_popover({100, 220, 100, 24}, 240, 500, 800, 480)
	testing.expectf(t, p4.h <= 230 && p4.y >= px(SP_2) - 0.5 && p4.y + p4.h <= 480 - px(SP_2) + 0.5, "short window placement %v stays inside 480", p4)
}

@(test)
ui_overlay_mod_prompt_beats_hidden_job_sheet_and_clipboard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return

	copied := ""
	saved_os := win_os
	saved_home := state.settings.home_dir
	state.settings.home_dir = "/tmp"
	win_os.set_clipboard = proc(s: string) {}
	defer {
		win_os = saved_os
		state.settings.home_dir = saved_home
		_, _ = job_sheet_apply(core.Job_Sheet{open = false}, {kind = .UI})
		state.mod_prompt = {}
		mod_prompt_ui = {}
		menu_close()
	}

	// Open job_sheet first.
	r_js, _ := job_sheet_apply(core.Job_Sheet{open = true}, {kind = .UI})
	testing.expect(t, r_js.ok, r_js.error)
	testing.expect(t, job_sheet_open(), "job sheet open")
	testing.expect(t, modal_open(), "modal_open true for job_sheet")
	testing.expect(t, overlay_active(), "overlay_active true for job_sheet")
	testing.expect_value(t, z_for_popover(), i16(Z_MODAL_POPOVER))
	tf_set(&job_sheet.fields[.Name], "keep-job-name")

	// Open mod_prompt on top of job_sheet.
	state.mod_prompt = {
		request_id  = 42,
		mod_id      = "test-mod",
		kind        = .Input,
		prompt      = "Enter token",
		placeholder = "value",
	}
	mod_prompt_ui = {}
	testing.expect(t, mod_prompt_open(), "mod prompt open")
	testing.expect(t, z_for_popover() == Z_MODAL_POPOVER, "popover over modal gets Z_MODAL_POPOVER")

	// Typing goes to mod_prompt, NOT hidden job_sheet underneath.
	for ch in "abc" {
		ev := sapp.Event{type = .CHAR, char_code = u32(ch)}
		testing.expect(t, overlay_modal_event(&ev), "mod_prompt consumes CHAR")
	}
	testing.expect_value(t, tf_text(&mod_prompt_ui.field), "abc")
	testing.expect_value(t, tf_text(&job_sheet.fields[.Name]), "keep-job-name")

	// ⌘A selects all in mod_prompt.
	sel_all := sapp.Event{type = .KEY_DOWN, key_code = .A, modifiers = sapp.MODIFIER_SUPER}
	testing.expect(t, overlay_modal_event(&sel_all), "mod_prompt consumes Cmd+A")
	lo, hi := tf_selection(&mod_prompt_ui.field)
	testing.expect(t, lo == 0 && hi == 3, "Cmd+A selected all 3 bytes")

	// ⌘X cuts selected text.
	cut_ev := sapp.Event{type = .KEY_DOWN, key_code = .X, modifiers = sapp.MODIFIER_SUPER}
	testing.expect(t, overlay_modal_event(&cut_ev), "mod_prompt consumes Cmd+X")
	testing.expect_value(t, tf_text(&mod_prompt_ui.field), "")
	testing.expect_value(t, tf_text(&job_sheet.fields[.Name]), "keep-job-name")

	// ⌘V (.CLIPBOARD_PASTED) pastes into mod_prompt (verify handler consumes it without touching job_sheet).
	paste_key := sapp.Event{type = .KEY_DOWN, key_code = .V, modifiers = sapp.MODIFIER_SUPER}
	testing.expect(t, overlay_modal_event(&paste_key), "mod_prompt consumes Cmd+V keydown")
	testing.expect_value(t, tf_text(&job_sheet.fields[.Name]), "keep-job-name")

	// Esc dismisses mod_prompt ONLY — job_sheet underneath stays open!
	esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	testing.expect(t, overlay_modal_event(&esc), "Esc consumed by mod_prompt")
	testing.expect(t, job_sheet_open(), "job_sheet stays open after mod_prompt Esc")
	_ = copied
}

@(test)
ui_kit_flow_rows_and_banner_overflow :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1

	// Flow rows wrap cleanly at 200px.
	ws := [5]f32{80, 80, 80, 60, 60}
	rows := ui_flow_rows(ws[:], 200, 8)
	testing.expect_value(t, len(rows), 3)
	if len(rows) == 3 {
		testing.expect(t, rows[0] == {0, 2} && rows[1] == {2, 4} && rows[2] == {4, 5}, "greedy wrap ranges match")
	}

	// ui_banner at tight width collapses secondary actions into `…` overflow menu and keeps primary visible.
	ui_hit_reset()
	clay.SetLayoutDimensions({340, 200})
	clay.BeginLayout()
	bar_id := clay.ID("test_banner_ov")
	acts := [3]UI_Banner_Action{
		{id = clay.ID("tb_sec1"), label = "Secondary Action One", hit = Hit_Update{.Later}},
		{id = clay.ID("tb_sec2"), label = "Secondary Action Two", hit = Hit_Update{.Notes}},
		{id = clay.ID("tb_pri"), label = "Install Now", hit = Hit_Update{.Install}, primary = true},
	}
	if clay.UI()({layout = {sizing = {clay.SizingFixed(340), clay.SizingFit()}, layoutDirection = .TopToBottom}}) {
		ui_banner({
			id      = bar_id,
			msg     = "Deckhand 0.99.0 is ready to install with several important fixes and improvements",
			width   = 340,
			actions = acts[:],
		})
	}
	_ = clay.EndLayout(0)

	ov := ui_overflow_get(bar_id.id)
	testing.expect(t, len(ov) >= 1, "at least one secondary button collapsed into overflow menu at 340px")
	pri_d := clay.GetElementData(clay.ID("tb_pri"))
	bar_d := clay.GetElementData(bar_id)
	ov_d := clay.GetElementData(clay.ID("banner_ov", bar_id.id))
	testing.expect(t, bar_d.found && pri_d.found && ov_d.found, "banner, primary, and overflow button laid out")
	testing.expect(t, pri_d.boundingBox.x + pri_d.boundingBox.width <= bar_d.boundingBox.x + bar_d.boundingBox.width + 1, "primary stays inside banner")
}

@(test)
ui_kit_text_input_scrolls_to_follow_caret :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1

	f: Text_Field
	defer delete(f.buf)
	long_val := strings.repeat("abcdefghij", 12, context.temp_allocator)
	tf_set(&f, long_val) // cursor at end (120)

	ui_text_input_sync_scroll(&f, 140, true)
	testing.expectf(t, f.scroll_x > 0, "scroll_x (%.1f) advances to keep caret at end visible", f.scroll_x)
	caret_x := text_w(long_val)
	testing.expectf(t, caret_x - f.scroll_x <= 140, "caret screen x (%.1f) within 140px viewport", caret_x - f.scroll_x)

	// Move caret back to start -> scroll_x returns to 0.
	f.cursor = 0
	f.anchor = 0
	ui_text_input_sync_scroll(&f, 140, true)
	testing.expectf(t, f.scroll_x == 0, "scroll_x returns to 0 at start, got %.1f", f.scroll_x)

	// Move back to end, then unfocus -> scroll_x resets to 0.
	f.cursor = len(f.buf)
	ui_text_input_sync_scroll(&f, 140, true)
	testing.expect(t, f.scroll_x > 0, "scrolled again")
	ui_text_input_sync_scroll(&f, 140, false)
	testing.expect(t, f.scroll_x == 0, "unfocused resets scroll_x to 0")
}

@(test)
ui_overlay_scroll_keep_visible_and_reset :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return

	clay.SetLayoutDimensions({400, 300})
	chrome_scroll_flush()
	clay.BeginLayout()
	list_id := clay.ID("test_scroll_list")
	if clay.UI(list_id)({
		layout = {sizing = {clay.SizingFixed(200), clay.SizingFixed(100)}, layoutDirection = .TopToBottom},
		clip   = {vertical = true, childOffset = clay.GetScrollOffset()},
	}) {
		for i in 0 ..< 10 {
			if clay.UI(clay.ID("test_scroll_row", u32(i)))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(28)}},
			}) {}
		}
	}
	_ = clay.EndLayout(0)

	// Row 8 is below the 100px viewport -> scroll_keep_visible moves scroll offset negative.
	scroll_keep_visible(list_id, clay.ID("test_scroll_row", 8))
	sc := clay.GetScrollContainerData(list_id)
	testing.expect(t, sc.found && sc.scrollPosition != nil && sc.scrollPosition.y < 0, "scrolled down to reveal row 8")

	// scroll_reset returns scrollPosition to (0, 0).
	scroll_reset(list_id)
	testing.expect(t, sc.scrollPosition.x == 0 && sc.scrollPosition.y == 0, "scroll_reset restores (0,0)")

	// Persistent chrome list ("nav") preserves scroll position across multi-frame hide/show
	// even while chrome_scroll_flush() prunes closed Clay containers.
	nav_id := clay.ID("nav")
	scroll_reset(nav_id)
	layout_nav :: proc(show: bool) {
		clay.SetLayoutDimensions({400, 300})
		chrome_scroll_flush()
		clay.BeginLayout()
		if show {
			if clay.UI(clay.ID("nav"))({
				layout = {sizing = {clay.SizingFixed(200), clay.SizingFixed(100)}, layoutDirection = .TopToBottom},
				clip   = {vertical = true, childOffset = clay.GetScrollOffset()},
			}) {
				for i in 0 ..< 10 {
					if clay.UI(clay.ID("test_nav_row", u32(i)))({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(28)}}}) {}
				}
			}
		}
		_ = clay.EndLayout(0)
		chrome_scroll_sync()
	}
	layout_nav(true)
	scroll_keep_visible(nav_id, clay.ID("test_nav_row", 8))
	chrome_scroll_sync()
	sc_before := clay.GetScrollContainerData(nav_id)
	saved_y := sc_before.scrollPosition.y
	testing.expect(t, saved_y < -50, "nav scrolled down before hide")
	// Hide for 2 frames so Clay prunes nav from scrollContainerDatas.
	layout_nav(false)
	layout_nav(false)
	// Show again: chrome_scroll_sync restores saved_y cleanly.
	layout_nav(true)
	sc_after := clay.GetScrollContainerData(nav_id)
	testing.expectf(t, sc_after.found && sc_after.scrollPosition != nil && sc_after.scrollPosition.y == saved_y, "nav scroll restored after hide/show (got %.1f, want %.1f)", sc_after.scrollPosition != nil ? sc_after.scrollPosition.y : 0, saved_y)
	scroll_reset(nav_id)
}

@(test)
ui_kit_wrap_long_tokens_utf8_and_caret :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1

	max_w: f32 = 120
	limit := max(max_w - px(8), px(32))
	cases := [4]struct {
		name:  string,
		token: string,
	}{
		{"2-byte latin", strings.repeat("é", 40, context.temp_allocator)},
		{"3-byte CJK", strings.repeat("漢", 30, context.temp_allocator)},
		{"3-byte Thai", strings.repeat("ก", 30, context.temp_allocator)},
		{"4-byte emoji", strings.repeat("🚀", 30, context.temp_allocator)},
	}
	for c in cases {
		wrapped := wrap_long_tokens(c.token, max_w, FONT_UI)
		testing.expectf(t, utf8.valid_string(wrapped), "%s: valid UTF-8", c.name)
		testing.expectf(t, strings.contains(wrapped, "\n"), "%s: long token wrapped onto multiple lines", c.name)
		rejoined, _ := strings.replace_all(wrapped, "\n", "", context.temp_allocator)
		testing.expectf(t, rejoined == c.token, "%s: no runes lost or split", c.name)
		for line in strings.split_lines(wrapped, context.temp_allocator) {
			testing.expectf(t, utf8.valid_string(line), "%s: line valid UTF-8", c.name)
			if utf8.rune_count_in_string(line) > 1 {
				testing.expectf(t, text_w(line, FONT_UI) <= limit + 0.5, "%s: line width %.1f <= limit %.1f", c.name, text_w(line, FONT_UI), limit)
			}
		}
	}

	// Caret in the middle of a 160-char unbroken token must not create a 2x-wide combined line,
	// and mapped caret offset must point directly at the caret glyph.
	tok := strings.repeat("abcdefghij0123456789", 8, context.temp_allocator)
	mid := 80
	combined := strings.concatenate({tok[:mid], "▏", tok[mid:]}, context.temp_allocator)
	wrapped_caret, out_off := wrap_long_tokens_with_offset(combined, mid, 160, FONT_UI)
	testing.expect(t, strings.has_prefix(wrapped_caret[out_off:], "▏"), "mapped caret offset points to caret glyph")
	caret_limit := max(f32(160) - px(8), px(32))
	for line in strings.split_lines(wrapped_caret, context.temp_allocator) {
		testing.expectf(t, text_w(line, FONT_UI) <= caret_limit + 0.5, "combined caret line %.1f <= %.1f", text_w(line, FONT_UI), caret_limit)
	}
}

@(test)
ui_overlay_mod_prompt_pick_focus_tooltip_menu_and_toast :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1

	saved_home := state.settings.home_dir
	state.settings.home_dir = "/tmp"
	defer {
		state.settings.home_dir = saved_home
		_, _ = job_sheet_apply(core.Job_Sheet{open = false}, {kind = .UI})
		state.mod_prompt = {}
		mod_prompt_ui = {}
		menu_close()
		toast_clear()
		tip_dismiss()
		set_hover(nil, false)
	}

	// Open job_sheet + a pre-existing menu + hover/tooltip state.
	r_js, _ := job_sheet_apply(core.Job_Sheet{open = true}, {kind = .UI})
	testing.expect(t, r_js.ok, r_js.error)
	menu_open(Menu_New{}, {40, 40})
	testing.expect(t, menu.open, "pre-existing menu open")
	set_hover(Hit_New{}, false)
	tip.shown = true
	tip.off = false

	// Open Pick mod_prompt: must not leak job_sheet focus, must close pre-existing menu, clear hover, and suppress tooltip.
	items := make([dynamic]string, context.temp_allocator)
	append(&items, "Option A", "Option B")
	state.mod_prompt = {
		request_id = 77,
		mod_id     = "picker-mod",
		kind       = .Pick,
		prompt     = "Choose one",
		items      = items,
	}
	mod_prompt_ui = {}

	f, _, _ := focused_field()
	testing.expect(t, f == nil, "focused_field() returns nil when Pick mod_prompt is open over job_sheet")

	_ = ui_layout(1000, 700)
	testing.expect(t, !menu.open, "mod_prompt_sync closes pre-existing menu")
	testing.expect(t, ui_hover == nil, "mod_prompt_sync clears ui_hover")
	testing.expect(t, !clay.GetElementData(clay.ID("tooltip")).found, "tooltip suppressed behind mod_prompt")

	// If a menu were somehow opened while mod_prompt is open, mod_prompt still beats it in ui_hit / overlay_modal_event.
	menu_open(Menu_New{}, {40, 40})
	testing.expect(t, ui_hit() == nil, "mod_prompt suppresses menu_hit")
	down_ev := sapp.Event{type = .KEY_DOWN, key_code = .DOWN}
	testing.expect(t, overlay_modal_event(&down_ev), "mod_prompt handles DOWN")
	testing.expect_value(t, mod_prompt_ui.selected, 1)
	menu_close()

	// Visible toast with action button (Z_TOAST = 40) receives clicks via toast_event before overlay_modal_event.
	@(static) toast_clicked_arg: u64
	toast_clicked_arg = 0
	toast_show_action("File trashed", "Undo", proc(arg: u64) { toast_clicked_arg = arg }, 99)
	_ = ui_layout(1000, 700)
	tb := clay.GetElementData(clay.ID("toast_action"))
	testing.expect(t, tb.found && tb.boundingBox.width > 0, "toast_action laid out")
	click := sapp.Event{
		type         = .MOUSE_DOWN,
		mouse_button = .LEFT,
		mouse_x      = tb.boundingBox.x + tb.boundingBox.width * 0.5,
		mouse_y      = tb.boundingBox.y + tb.boundingBox.height * 0.5,
	}
	event(&click)
	testing.expect_value(t, toast_clicked_arg, u64(99))
}

@(test)
ui_overlay_palette_dynamic_vis_rows :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1

	saved_h := ui_win_h
	saved_focus := state.focus_widget
	defer {
		ui_win_h = saved_h
		state.focus_widget = saved_focus
		palette_reset()
	}

	// Short window (360pt): vis_rows must be strictly less than PALETTE_ROWS (9).
	short_h: f32 = 360
	vis := palette_vis_rows(short_h)
	testing.expectf(t, vis >= 3 && vis < PALETTE_ROWS, "short window vis_rows=%d in [3, %d)", vis, PALETTE_ROWS)

	palette_reset()
	state.focus_widget = "palette"
	_ = ui_layout(900, short_h) // sets ui_win_h = short_h
	rs := palette_results()
	testing.expectf(t, len(rs) > PALETTE_ROWS, "palette has > PALETTE_ROWS (%d) items", len(rs))

	// Moving down by `vis` must scroll `palette.first` immediately (not wait for PALETTE_ROWS).
	palette_move(vis)
	testing.expect_value(t, palette.selected, vis)
	testing.expect_value(t, palette.first, 1)

	// Mouse wheel clamp at the bottom must allow scrolling to `len(rs) - vis` (not stopping at `len(rs) - PALETTE_ROWS`).
	scroll_ev := sapp.Event{type = .MOUSE_SCROLL, scroll_y = -1000}
	testing.expect(t, widget_event(&scroll_ev), "palette consumes MOUSE_SCROLL")
	testing.expect_value(t, palette.first, max(len(rs) - vis, 0))
}

@(private = "file")
mod_bar_dispatch_seen: bool

@(test)
ui_kit_dispatch_hit_mod_bar :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	mod_bar_dispatch_seen = false
	saved_emit := core.window.test_event
	core.window.test_event = proc(ev: core.Event) {
		if ma, ok := ev.(core.Mod_Action_Event); ok {
			if ma.mod_id == "bar-mod" && ma.action_id == "run_it" do mod_bar_dispatch_seen = true
		}
	}
	append(&state.mod_bars, core.Mod_Bar{
		mod_id    = "bar-mod",
		bar_id    = "b1",
		text      = "Mod action ready",
		action_id = "run_it",
	})
	defer {
		core.window.test_event = saved_emit
		clear(&state.mod_bars)
	}

	ui_dispatch_hit(Hit_Mod_Bar{mod_id = "bar-mod", bar_id = "b1", action_id = "run_it"})
	core.inbox_drain()
	testing.expect(t, mod_bar_dispatch_seen, "ui_dispatch_hit(Hit_Mod_Bar) emits Mod_Action_Event")
}

@(test)
ui_kit_input_weight_clip_and_vertical_wheel_passthrough :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1

	f: Text_Field
	defer delete(f.buf)
	tf_set(&f, strings.repeat("small_font_input_segment_", 6, context.temp_allocator))

	// Build a vertical scroll container holding a ui_text_input (with lead_icon + show_clear + FONT_UI_SMALL)
	// plus tall filler rows so the vertical container overflows.
	vscroll_id := clay.ID("test_vscroll_parent")
	box_id := clay.ID("test_in_box")
	text_id := clay.ID("test_in_text")
	clip_id := clay.ID("ui_in_clip", text_id.id)

	layout_once :: proc(vscroll_id, box_id, text_id: clay.ElementId, f: ^Text_Field) {
		ui_hit_reset()
		clay.SetLayoutDimensions({400, 200})
		chrome_scroll_flush()
		clay.BeginLayout()
		if clay.UI(vscroll_id)({
			layout = {sizing = {clay.SizingFixed(300), clay.SizingFixed(160)}, layoutDirection = .TopToBottom, childGap = 8, padding = clay.PaddingAll(8)},
			clip   = {vertical = true, childOffset = clay.GetScrollOffset()},
		}) {
			ui_text_input({
				box_id     = box_id,
				text_id    = text_id,
				field      = f,
				focused    = true,
				height     = ROW_H,
				weight     = FONT_UI_SMALL,
				lead_icon  = .Search,
				show_clear = true,
				clear_id   = clay.ID("test_in_clear"),
			})
			for i in 0 ..< 10 {
				if clay.UI(clay.ID("test_vfill", u32(i)))({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(40)}}}) {}
			}
		}
		_ = clay.EndLayout(0)
	}

	layout_once(vscroll_id, box_id, text_id, &f)
	testing.expect_value(t, ui_input_weight(text_id), u16(FONT_UI_SMALL))

	box_d := clay.GetElementData(box_id)
	clip_d := clay.GetElementData(clip_id)
	testing.expect(t, box_d.found && clip_d.found, "box_id and ui_in_clip laid out")
	testing.expectf(t, clip_d.boundingBox.x > box_d.boundingBox.x + px(ICON_SIZE_SM), "ui_in_clip starts after lead_icon (%.1f vs %.1f)", clip_d.boundingBox.x, box_d.boundingBox.x)
	testing.expectf(t, clip_d.boundingBox.x + clip_d.boundingBox.width < box_d.boundingBox.x + box_d.boundingBox.width - px(ROW_BUTTON), "ui_in_clip ends before clear button")

	// Vertical wheel scroll while hovering directly over ui_in_clip must scroll the enclosing vscroll container.
	pt := [2]f32{clip_d.boundingBox.x + clip_d.boundingBox.width * 0.5, clip_d.boundingBox.y + clip_d.boundingBox.height * 0.5}
	chrome_scroll(pt, {0, -2})
	layout_once(vscroll_id, box_id, text_id, &f)
	sc := clay.GetScrollContainerData(vscroll_id)
	testing.expectf(t, sc.found && sc.scrollPosition != nil && sc.scrollPosition.y < -1, "vertical wheel over ui_in_clip scrolled parent list (y=%.1f)", sc.scrollPosition != nil ? sc.scrollPosition.y : 0)
}

@(test)
ui_kit_primitives_and_short_project_lead :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-kit-prim-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(root)
	defer os.remove_all(root)
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	state^ = core.State{
		layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, right_open = true},
	}
	core.home_root = fmt.tprintf("%s/data", root)
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1

	// Exercise kept ui_kit primitives (ui_badge, ui_card_cfg, ui_section_header, ui_err_line).
	th := theme()
	ui_hit_reset()
	clay.SetLayoutDimensions({360, 240})
	clay.BeginLayout()
	if clay.UI(clay.ID("test_kit_card"))(ui_card_cfg(width = 320)) {
		ui_section_header("Section", 296, right_meta = "Meta", count = 3)
		ui_badge("Ready", th.accent, max_w = 120)
		ui_err_line("Something went wrong across a long line that wraps cleanly.", 296)
	}
	_ = clay.EndLayout(0)
	card_d := clay.GetElementData(clay.ID("test_kit_card"))
	testing.expect(t, card_d.found && card_d.boundingBox.width > 0 && card_d.boundingBox.height > 0, "ui_card_cfg laid out")

	// Short 2-char project name ("ui") must NOT drop its "ui · " lead on a wide sidebar.
	ui_dir := fmt.tprintf("%s/ui", root)
	os.make_directory_all(ui_dir)
	r := core.run_command(core.Add_Project{cwd = ui_dir}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	pid_val := state.selected_project
	s := core.Open_Session{
		id            = core.new_id(),
		project_id    = pid_val,
		pi_session_id = strings.clone("short-lead-1"),
		cwd           = strings.clone(ui_dir),
		title         = strings.clone("Fix sidebar"),
	}
	tp := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = strings.clone("pi"), status = .Running, agent = .Idle}
	append(&s.tabs, tp)
	s.active_tab = tp.id
	append(&state.open_sessions, s)
	state.current_session = s.id
	state.layout.left_open = true
	state.layout.left_width = 280
	state.layout.left_tab = .Sessions
	cmds := ui_layout(1200, 700)
	found_lead := false
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType != .Text do continue
		txt := string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length])
		if txt == "ui ·" {
			found_lead = true
			break
		}
	}
	testing.expect(t, found_lead, "short project lead 'ui ·' preserved on wide sidebar")
	core.close_all()
}

// ui_button sizes to its label (ui_button_w) in a roomy row and shrinks with a row squeezed below
// that, as the job sheet's footer is in a narrow window: every button stays inside the row.
@(test)
ui_kit_button_shrinks_in_a_squeezed_row :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1
	labels := [3]string{"Back to form", "Keep editing", "Open in Editor"}
	natural, least: f32 = 2 * SP_2, 2 * SP_2 // the gaps
	for l in labels {
		natural += ui_button_w(l)
		widest: f32
		for word in strings.split(l, " ", context.temp_allocator) do widest = max(widest, text_w(word))
		least += widest + 2 * SP_3
	}
	for row_w in ([]f32{natural + 40, (natural + least) / 2}) {
		testing.expectf(t, row_w > least, "%v: the row fits the buttons' narrowest", row_w)
		ui_hit_reset()
		clay.SetLayoutDimensions({800, 200})
		clay.BeginLayout()
		row := clay.ID("btn_row")
		if clay.UI(row)({layout = {sizing = {clay.SizingFixed(row_w), clay.SizingFixed(40)}, childGap = pu(SP_2)}}) {
			for l, i in labels do ui_button(clay.ID("btn_sq", u32(i)), l, hovered = false)
		}
		_ = clay.EndLayout(0)
		r := clay.GetElementData(row).boundingBox
		for l, i in labels {
			b := clay.GetElementData(clay.ID("btn_sq", u32(i))).boundingBox
			testing.expectf(t, b.x >= r.x && b.x + b.width <= r.x + r.width + 0.5, "%v: %q inside the row (%v of %v..%v)", row_w, l, b, r.x, r.x + r.width)
			if row_w > natural do testing.expectf(t, abs(b.width - ui_button_w(l)) < 0.5, "%q: its natural width %v, got %v", l, ui_button_w(l), b.width)
		}
	}
}
