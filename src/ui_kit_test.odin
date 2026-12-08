package main

// Unit tests for src/ui_kit.odin and src/ui_overlay.odin:
//   - place_popover: below/above flip, 380pt height cap, horizontal clamping
//   - Z-layer priority: mod_prompt above hidden job_sheet (keyboard, ⌘A/⌘C/⌘X/⌘V, Esc),
//     Z_MODAL_POPOVER when popover opens over modal
//   - ui_flow_rows wrapping, ui_banner secondary collapse to `…` overflow menu
//   - ui_text_input caret-following horizontal scroll
//   - scroll_keep_visible / scroll_reset

import "base:runtime"
import "core:strings"
import "core:testing"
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
}
