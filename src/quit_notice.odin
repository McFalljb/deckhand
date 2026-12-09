package main

// The first time the window closes over a separate core (once per data dir: QUIT_NOTICE_FILE): a
// bar in the window, in the confirmation bar's place, says the sessions run on and how to stop
// them. The close waits for it: Close Window (or Enter, or closing again) writes the file and
// closes; Stop All Sessions and Quit… is the menu's; Cancel (or Esc) keeps the window.
//
// Never an AppKit alert: it ran inside sokol's QUIT_REQUESTED, and its modal session kept the
// display link's frames running, each calling -performClose: again (sokol_app.h, _sapp_macos_frame,
// while quit_requested holds), which AppKit refused with a beep many times a second.

import "core:fmt"
import "core:os"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

QUIT_NOTICE_FILE :: "background-core-noticed"
QUIT_NOTICE_TEXT :: "Your sessions keep running. The window closes, and Deckhand's background core keeps your sessions and jobs running: open Deckhand again to see them. Stop All Sessions and Quit… stops them too."

Hit_Quit_Notice :: enum u8 {
	Cancel,
	Stop_All,
	Close,
}

@(private = "file")
QUIT_NOTICE_IDS := [Hit_Quit_Notice]string {
	.Cancel   = "quit_notice_cancel",
	.Stop_All = "quit_notice_stop",
	.Close    = "quit_notice_close",
}

quit_notice_shown: bool

// QUIT_REQUESTED with a separate core, before the window closes: true when this close is the
// first (the notice shows instead; the caller cancels the quit). Closing again while it shows is
// its Close Window.
quit_notice_due :: proc() -> bool {
	if quit_notice_shown {
		quit_notice_seen()
		return false
	}
	if core.home_root == "" do return false
	return !os.exists(fmt.tprintf("%s/%s", core.home_root, QUIT_NOTICE_FILE))
}

// The notice shows (in sight: a minimised window comes back, raised without taking the keyboard).
quit_notice_open :: proc() {
	quit_notice_shown = true
	app.redraw = true
	if window_minimised() do window_restore()
	window_raise_without_focus()
	if core.autotest_active do fmt.println("[autotest] quit notice shown")
}

// Answered with Close Window: not asked again on this data dir.
@(private = "file")
quit_notice_seen :: proc() {
	quit_notice_shown = false
	app.redraw = true
	path := fmt.tprintf("%s/%s", core.home_root, QUIT_NOTICE_FILE)
	_ = os.write_entire_file(path, transmute([]u8)string("shown\n"))
}

quit_notice_answer :: proc(h: Hit_Quit_Notice) {
	if !quit_notice_shown do return
	if core.autotest_active do fmt.println("[autotest] quit notice:", h)
	switch h {
	case .Cancel:
		quit_notice_shown = false
		app.redraw = true
	case .Stop_All:
		quit_notice_shown = false
		app.redraw = true
		action_run("quit_stop_sessions") // the core asks first, as from the menu
	case .Close:
		quit_notice_seen()
		app_request_quit() // closes now: the file is there
	}
}

// Enter is Close Window, Esc is Cancel, while the notice shows.
quit_notice_event :: proc(e: ^sapp.Event) -> bool {
	if !quit_notice_shown || e.type != .KEY_DOWN || e.key_repeat || e.modifiers != {} do return false
	#partial switch e.key_code {
	case .ENTER, .KP_ENTER: quit_notice_answer(.Close)
	case .ESCAPE: quit_notice_answer(.Cancel)
	case: return false
	}
	app.key_taken = true
	return true
}

// Over the tabs, where the confirmation bar shows (ui.odin), with its look.
quit_notice_bar :: proc() {
	if !quit_notice_shown do return
	th := theme()
	left, _ := column_widths()
	bar_w := ui_win_w - left * app.dpi
	used := px(2 * TERM_PAD + DOT + SP_1 + 5 * SP_2 + 6 * SP_3) + text_w("Cancel") + text_w("Stop All Sessions and Quit…") + text_w("Close Window", WEIGHT_BOLD)
	text, n := wrap_clip(QUIT_NOTICE_TEXT, max(bar_w - used, px(80)), CONFIRM_LINES)
	if clay.UI(clay.ID("quit_notice"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(max(px(BAR_H), f32(n) * text_line_height(.UI) + px(2 * SP_2)))}, padding = {pu(TERM_PAD), pu(TERM_PAD), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_elevated),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		dot(th.waiting)
		if clay.UI()({layout = {sizing = {clay.SizingFixed(px(SP_1)), clay.SizingFit()}}}) {}
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}, clip = {horizontal = true}}) {
			cfg := txt(th.text)
			cfg.wrapMode = .Newlines
			clay.TextDynamic(text, cfg)
		}
		button(clay.ID(QUIT_NOTICE_IDS[.Cancel]), "Cancel", false, ui_hover == Hit(Hit_Quit_Notice.Cancel))
		button(clay.ID(QUIT_NOTICE_IDS[.Stop_All]), "Stop All Sessions and Quit…", false, ui_hover == Hit(Hit_Quit_Notice.Stop_All))
		button(clay.ID(QUIT_NOTICE_IDS[.Close]), "Close Window", true, ui_hover == Hit(Hit_Quit_Notice.Close))
	}
}

quit_notice_hit :: proc() -> Hit {
	if !quit_notice_shown do return nil
	for id, h in QUIT_NOTICE_IDS do if clay.PointerOver(clay.ID(id)) do return h
	return nil
}

quit_notice_tip :: proc(h: Hit_Quit_Notice) -> (label, keys: string) {
	switch h {
	case .Cancel: return "Keep the window open", "Esc"
	case .Stop_All: return "Quit Deckhand and stop every session and job (asks first)", ""
	case .Close: return "Close the window: the sessions keep running in the background core", "Enter"
	}
	return "", ""
}
