package main

// Tests for smooth macOS pixel scrolling (src/scroll.odin, src/term_view.odin, src/markdown_view.odin):
// - Precise trackpad point accumulation scaled by cell_h / dpi across frames and momentumPhase
// - Accumulator resets on NSEventPhaseBegan, direction reversal, pane switch, and view_scroll_bottom
// - Discrete notched mouse wheel (!precise) and synthetic fallback (!valid) behavior
// - Real Ghostty terminal viewport scrollback, alternate-screen arrows, and SGR mouse-wheel encoding
// - Markdown preview 1:1 physical point scrolling (including HiDPI and clamping) vs discrete/fallback

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core"
import gh "ghostty"
import sapp "../vendor/sokol-odin/sokol/app"

@(test)
smooth_scroll_term_precise_accumulation_and_dpi :: proc(t: ^testing.T) {
	v1: Term_View
	v2: Term_View
	ev := sapp.Event{type = .MOUSE_SCROLL}

	// 1. Retina 2x: cell_h = 38 fb px => cell_h_pt = 19 pt.
	// Fractional trackpad deltas accumulate cleanly across frames and preserve sub-cell remainder.
	s1 := term_scroll_steps(&v1, &ev, {valid = true, precise = true, delta_y = -6.0, phase = NATIVE_SCROLL_PHASE_BEGAN}, 38, 2)
	testing.expect_value(t, s1, 0)
	testing.expect_value(t, v1.scroll_px_acc, f32(-6.0))

	s2 := term_scroll_steps(&v1, &ev, {valid = true, precise = true, delta_y = -7.0, phase = NATIVE_SCROLL_PHASE_CHANGED}, 38, 2)
	testing.expect_value(t, s2, 0)
	testing.expect_value(t, v1.scroll_px_acc, f32(-13.0))

	s3 := term_scroll_steps(&v1, &ev, {valid = true, precise = true, delta_y = -8.0, phase = NATIVE_SCROLL_PHASE_CHANGED}, 38, 2)
	testing.expect_value(t, s3, -1)
	testing.expect_value(t, v1.scroll_px_acc, f32(-2.0))

	// 2. Momentum coasting preserves the -2.0 pt sub-cell remainder seamlessly across finger lift.
	s4 := term_scroll_steps(&v1, &ev, {valid = true, precise = true, delta_y = -18.0, momentum_phase = NATIVE_SCROLL_PHASE_BEGAN}, 38, 2)
	testing.expect_value(t, s4, -1)
	testing.expect_value(t, v1.scroll_px_acc, f32(-1.0))

	s5 := term_scroll_steps(&v1, &ev, {valid = true, precise = true, delta_y = -38.0, momentum_phase = NATIVE_SCROLL_PHASE_CHANGED}, 38, 2)
	testing.expect_value(t, s5, -2)
	testing.expect_value(t, v1.scroll_px_acc, f32(-1.0))

	// Momentum end emits any final step and zeroes the remainder so no stale fraction lingers.
	s6 := term_scroll_steps(&v1, &ev, {valid = true, precise = true, delta_y = -5.0, momentum_phase = NATIVE_SCROLL_PHASE_ENDED}, 38, 2)
	testing.expect_value(t, s6, 0)
	testing.expect_value(t, v1.scroll_px_acc, f32(0.0))

	// 3. New gesture (NSEventPhaseBegan) resets leftover remainder before accumulating.
	_ = term_scroll_steps(&v1, &ev, {valid = true, precise = true, delta_y = 15.0, phase = NATIVE_SCROLL_PHASE_CHANGED}, 20, 1)
	testing.expect_value(t, v1.scroll_px_acc, f32(15.0))
	s7 := term_scroll_steps(&v1, &ev, {valid = true, precise = true, delta_y = 10.0, phase = NATIVE_SCROLL_PHASE_BEGAN}, 20, 1)
	testing.expect_value(t, s7, 0) // 15 was discarded on Began; only 10 accumulated (< 20)
	testing.expect_value(t, v1.scroll_px_acc, f32(10.0))

	// 4. Direction reversal resets opposite-sign remainder immediately (no sluggish turnaround).
	s8 := term_scroll_steps(&v1, &ev, {valid = true, precise = true, delta_y = -21.0, phase = NATIVE_SCROLL_PHASE_CHANGED}, 20, 1)
	testing.expect_value(t, s8, -1) // +10 was cleared; -21 => -1 step with -1 remainder
	testing.expect_value(t, v1.scroll_px_acc, f32(-1.0))

	// 5. Pane switch resets accumulators when switching panes and returning.
	_ = term_scroll_steps(&v1, &ev, {valid = true, precise = true, delta_y = -15.0, phase = NATIVE_SCROLL_PHASE_CHANGED}, 20, 1)
	testing.expect_value(t, v1.scroll_px_acc, f32(-16.0))
	s9 := term_scroll_steps(&v2, &ev, {valid = true, precise = true, delta_y = -5.0, phase = NATIVE_SCROLL_PHASE_CHANGED}, 20, 1)
	testing.expect_value(t, s9, 0)
	testing.expect_value(t, v2.scroll_px_acc, f32(-5.0))
	// Returning to v1 resets v1's stale -16.0 remainder before accumulating -5.0.
	s10 := term_scroll_steps(&v1, &ev, {valid = true, precise = true, delta_y = -5.0, phase = NATIVE_SCROLL_PHASE_CHANGED}, 20, 1)
	testing.expect_value(t, s10, 0)
	testing.expect_value(t, v1.scroll_px_acc, f32(-5.0))
}

@(test)
smooth_scroll_term_discrete_fallback_and_modes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_dpi := app.dpi
	saved_cell_h := font.cell_h
	saved_cell_w := font.cell_w
	saved_hook := term_view_input_hook
	defer {
		app.dpi = saved_dpi
		font.cell_h = saved_cell_h
		font.cell_w = saved_cell_w
		term_view_input_hook = saved_hook
	}
	app.dpi = 2
	font.cell_h = 40 // 20 pt at 2x
	font.cell_w = 16

	tv: Term_View
	term_view_init(&tv)
	defer term_view_free(&tv)
	testing.expect_value(t, gh.terminal_new(nil, &tv.gt, 40, 10), gh.Result.Success)
	core.gt_setup(tv.gt, core.term_colors())
	tv.cols, tv.rows = 40, 10
	tv.w, tv.h = 40 * font.cell_w, 10 * font.cell_h

	// Populate scrollback with 50 lines so viewport can scroll up.
	for i in 1 ..= 50 {
		line := fmt.tprintf("line %02d\r\n", i)
		gh.terminal_vt_write(tv.gt, raw_data(line), len(line))
	}
	sb0: gh.Scrollbar
	gh.terminal_get(tv.gt, .Scrollbar, &sb0)
	testing.expect(t, sb0.offset > 10, "scrollback exists")

	// Precise positive delta_y scrolls UP into scrollback (offset decreases).
	ev := sapp.Event{type = .MOUSE_SCROLL, mouse_x = 40, mouse_y = 40}
	term_scroll_with_info(&tv, &ev, {valid = true, precise = true, delta_y = 10.0, phase = NATIVE_SCROLL_PHASE_BEGAN})
	sb1: gh.Scrollbar
	gh.terminal_get(tv.gt, .Scrollbar, &sb1)
	testing.expect_value(t, sb1.offset, sb0.offset) // 10 pt < 20 pt cell height

	term_scroll_with_info(&tv, &ev, {valid = true, precise = true, delta_y = 12.0, phase = NATIVE_SCROLL_PHASE_CHANGED})
	sb2: gh.Scrollbar
	gh.terminal_get(tv.gt, .Scrollbar, &sb2)
	testing.expect_value(t, sb2.offset, sb0.offset - 1) // 22 pt => 1 line up, 2 pt remainder
	testing.expect_value(t, tv.scroll_px_acc, f32(2.0))

	// Discrete notched mouse wheel (!precise) clears scroll_px_acc and steps crisply by line deltas.
	term_scroll_with_info(&tv, &ev, {valid = true, precise = false, delta_y = 3.0})
	sb3: gh.Scrollbar
	gh.terminal_get(tv.gt, .Scrollbar, &sb3)
	testing.expect_value(t, sb3.offset, sb2.offset - 3)
	testing.expect_value(t, tv.scroll_px_acc, f32(0.0))

	// Synthetic / non-Darwin fallback (!valid) uses e.scroll_y directly.
	ev_down := sapp.Event{type = .MOUSE_SCROLL, scroll_y = -2.0, mouse_x = 40, mouse_y = 40}
	term_scroll_with_info(&tv, &ev_down, {})
	sb4: gh.Scrollbar
	gh.terminal_get(tv.gt, .Scrollbar, &sb4)
	testing.expect_value(t, sb4.offset, sb3.offset + 2)

	// view_scroll_bottom zeroes scroll accumulators.
	tv.scroll_px_acc = 9.5
	tv.scroll_acc = 0.5
	view_scroll_bottom(&tv)
	testing.expect_value(t, tv.scroll_px_acc, f32(0.0))
	testing.expect_value(t, tv.scroll_acc, f32(0.0))

	// Capture terminal input for alternate-screen and mouse-tracking verification.
	@(static) captured: [dynamic]u8
	captured = make([dynamic]u8, 0, 64, runtime.heap_allocator())
	defer {
		delete(captured)
		captured = nil
	}
	term_view_input_hook = proc(v: ^Term_View, bytes: []u8) {
		append(&captured, ..bytes)
	}

	// Alternate screen: wheel emits Arrow_Up / Arrow_Down without dropping discrete ticks.
	alt_on := "\x1b[?1049h"
	gh.terminal_vt_write(tv.gt, raw_data(alt_on), len(alt_on))
	term_scroll_with_info(&tv, &ev, {valid = true, precise = false, delta_y = 1.0})
	testing.expect_value(t, string(captured[:]), "\x1b[A")
	clear(&captured)
	term_scroll_with_info(&tv, &ev, {valid = true, precise = true, delta_y = -20.0, phase = NATIVE_SCROLL_PHASE_BEGAN})
	testing.expect_value(t, string(captured[:]), "\x1b[B")

	// Mouse tracking (SGR 1000 + 1006): wheel encodes button 4 (64) / button 5 (65).
	clear(&captured)
	mouse_on := "\x1b[?1000h\x1b[?1006h"
	gh.terminal_vt_write(tv.gt, raw_data(mouse_on), len(mouse_on))
	term_scroll_with_info(&tv, &ev, {valid = true, precise = false, delta_y = 1.0})
	testing.expect(t, strings.has_prefix(string(captured[:]), "\x1b[<64;"), string(captured[:]))
	clear(&captured)
	term_scroll_with_info(&tv, &ev, {valid = true, precise = true, delta_y = -20.0, phase = NATIVE_SCROLL_PHASE_BEGAN})
	testing.expect(t, strings.has_prefix(string(captured[:]), "\x1b[<65;"), string(captured[:]))
}

@(test)
smooth_scroll_markdown_precise_discrete_and_fallback :: proc(t: ^testing.T) {
	saved_dpi := app.dpi
	saved_redraw := app.redraw
	defer {
		app.dpi = saved_dpi
		app.redraw = saved_redraw
	}

	ev := sapp.Event{type = .MOUSE_SCROLL, scroll_y = -1.5}

	// 1. Precise trackpad: 1:1 points scaled by dpi (ignores sokol's 0.1x scroll_y).
	testing.expect_value(t, md_scroll_delta_px(&ev, {valid = true, precise = true, delta_y = -12.5}, 1), f32(12.5))
	testing.expect_value(t, md_scroll_delta_px(&ev, {valid = true, precise = true, delta_y = -12.5}, 2), f32(25.0))
	testing.expect_value(t, md_scroll_delta_px(&ev, {valid = true, precise = true, delta_y = 3.25, momentum_phase = NATIVE_SCROLL_PHASE_CHANGED}, 2), f32(-6.5))

	// 2. Discrete notched wheel: multi-line step by MD_SCROLL_LINE * dpi.
	testing.expect_value(t, md_scroll_delta_px(&ev, {valid = true, precise = false, delta_y = -1.0}, 1), f32(MD_SCROLL_LINE))
	testing.expect_value(t, md_scroll_delta_px(&ev, {valid = true, precise = false, delta_y = 2.0}, 2), f32(-4 * MD_SCROLL_LINE))

	// 3. Fallback (!valid): uses ev.scroll_y * MD_SCROLL_LINE * dpi identically to legacy path.
	testing.expect_value(t, md_scroll_delta_px(&ev, {}, 2), f32(1.5 * MD_SCROLL_LINE * 2))

	// 4. End-to-end md_preview_scroll clamping and momentum accumulation at 2x Retina.
	app.dpi = 2
	v: Md_View
	v.area = {0, 0, 800, 400} // 400 fb px tall viewport
	v.lay.height = 1000 // max scroll = 600 fb px

	md_preview_scroll(&v, &ev, {valid = true, precise = true, delta_y = -10.0, phase = NATIVE_SCROLL_PHASE_BEGAN})
	testing.expect_value(t, v.scroll, f32(20.0))

	md_preview_scroll(&v, &ev, {valid = true, precise = true, delta_y = -5.5, momentum_phase = NATIVE_SCROLL_PHASE_CHANGED})
	testing.expect_value(t, v.scroll, f32(31.0))

	// Clamp at bottom (600) and top (0).
	md_preview_scroll(&v, &ev, {valid = true, precise = true, delta_y = -500.0})
	testing.expect_value(t, v.scroll, f32(600.0))

	md_preview_scroll(&v, &ev, {valid = true, precise = true, delta_y = 900.0})
	testing.expect_value(t, v.scroll, f32(0.0))
}

@(test)
smooth_scroll_info_guarded_outside_os_events :: proc(t: ^testing.T) {
	saved_autotest := core.autotest_active
	saved_injecting := autotest.injecting
	defer {
		scroll_info_end()
		core.autotest_active = saved_autotest
		autotest.injecting = saved_injecting
	}

	// Outside event_os(), scroll_info_current() is always invalid (direct event() callers fall back).
	testing.expect(t, !scroll_info_current().valid, "invalid outside event_os")

	// Under autotest mode, scroll_info_begin() must leave valid == false even when injecting == false
	// (so autotest's `scroll` and `web_scroll` can never pick up a stale NSApp.currentEvent).
	core.autotest_active = true
	autotest.injecting = false
	scroll_info_begin()
	testing.expect(t, !scroll_info_current().valid, "autotest mode never captures native scroll info")

	scroll_info_end()
	testing.expect(t, !scroll_info_current().valid, "cleared after scroll_info_end")
}
