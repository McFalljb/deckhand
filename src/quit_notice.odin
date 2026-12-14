package main

// A separate core's window closing (QUIT_REQUESTED, every route: the close button, ⌘Q, the menu's
// and palette's Quit, the Dock's Quit). The first time on a data dir (QUIT_NOTICE_FILE) a bar in
// the window, in the confirmation bar's place, says the sessions run on and how to stop them, and
// the close waits for it: Close Window (or closing again) closes; Stop All Sessions and Quit… is
// the menu's; Cancel keeps the window. Like the confirmation bar it takes clicks, never keys.
//
// Never an AppKit alert: it ran inside sokol's QUIT_REQUESTED, and its modal session kept the
// display link's frames running, each calling -performClose: again while sokol's quit_requested
// held (sokol_app.h:6190, _sapp_macos_frame), which AppKit refused with a beep many times a second.
// So the quit is cancelled first, and nothing modal runs in that callback.

import "core:fmt"
import "core:os"
import "core:time"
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

quit_notice: struct {
	shown:    bool,
	shown_at: time.Tick, // a second close sooner than BAR_GUARD after is not an answer (a held ⌘Q)
	answered: bool, // Close Window: the next close goes ahead (kept here: the marker may not be writable)
	dock:     bool, // the close is the Dock's Quit (on_terminate): the app comes forward for the bar
}

Quit_Close :: enum u8 {
	Close, // the window closes; the core runs on
	Unsaved, // files with unsaved changes: the window stays
	Notice, // the first close: the bar shows, the window stays until it is answered
	Ignore, // a second close right after the bar showed: the window stays
}

// What a separate core's close does now (true: it goes ahead). main.odin's QUIT_REQUESTED.
quit_close_separate :: proc(unsaved: bool) -> (go_on: bool) {
	dock := quit_notice.dock
	quit_notice.dock = false
	switch quit_close_decide(unsaved, time.tick_now()) {
	case .Close:
		return true
	case .Unsaved:
		sapp.cancel_quit()
		toast_show(client.lost ? "Save (⌘S) or close the files with unsaved changes first: Deckhand's background core is gone" : "Save or close the files with unsaved changes first: the window closes, the sessions run on", true)
	case .Ignore:
		sapp.cancel_quit()
	case .Notice:
		sapp.cancel_quit()
		// in sight: a minimised window comes back, raised without taking the keyboard; the Dock's
		// Quit (a click on Deckhand) brings the app forward, from another Space too
		if window_minimised() do window_restore()
		window_raise_without_focus()
		if dock do app_activate()
		if core.autotest_active do fmt.println(dock ? "[autotest] quit notice shown (activating)" : "[autotest] quit notice shown")
	}
	return false
}

// The decision, and the notice's state with it. The marker is written only as the window closes
// after Close Window (a close the unsaved-files guard stops asks again next time).
quit_close_decide :: proc(unsaved: bool, now: time.Tick) -> Quit_Close {
	if core.app_quitting do return .Close // a confirmed quit (Stop All, the core's): asked already
	if unsaved {
		quit_notice.answered = false
		return .Unsaved
	}
	if app.closing do return .Close
	if client.lost { 	// the core is gone (the give-up, Take Back's Quit): nothing runs on to tell of
		quit_notice.shown = false
		return .Close
	}
	if quit_notice.shown {
		if time.tick_diff(quit_notice.shown_at, now) < BAR_GUARD do return .Ignore
		quit_notice.shown, quit_notice.answered = false, true // closing again: Close Window
		app.redraw = true
	}
	if quit_notice.answered {
		_ = os.write_entire_file(fmt.tprintf("%s/%s", core.home_root, QUIT_NOTICE_FILE), transmute([]u8)string("shown\n"))
		return .Close
	}
	if core.home_root == "" || os.exists(fmt.tprintf("%s/%s", core.home_root, QUIT_NOTICE_FILE)) do return .Close
	quit_notice.shown, quit_notice.shown_at = true, now
	app.redraw = true
	return .Notice
}

// ⌘Q's auto-repeat while the bar shows: not a second close (main.odin's ⌘Q).
quit_notice_key_repeat :: proc(e: ^sapp.Event) -> bool {return quit_notice.shown && e.key_repeat}

quit_notice_answer :: proc(h: Hit_Quit_Notice) {
	if !quit_notice.shown do return
	if core.autotest_active do fmt.println("[autotest] quit notice:", h)
	quit_notice.shown = false
	app.redraw = true
	switch h {
	case .Cancel:
	case .Stop_All: action_run("quit_stop_sessions") // the core asks first, as from the menu
	case .Close:
		quit_notice.answered = true
		app_request_quit()
	}
}

// The bar's text, wrapped to the room left of its buttons (at most CONFIRM_LINES lines).
@(private = "file")
quit_notice_text :: proc() -> (text: string, lines: int) {
	left, _ := column_widths()
	bar_w := ui_win_w - left * app.dpi
	used := px(2 * TERM_PAD + DOT + SP_1 + 5 * SP_2 + 6 * SP_3) + text_w("Cancel") + text_w("Stop All Sessions and Quit…") + text_w("Close Window", WEIGHT_BOLD)
	return wrap_clip(QUIT_NOTICE_TEXT, max(bar_w - used, px(80)), CONFIRM_LINES)
}

// The bar's height (0 when it is not shown): one line's bar, taller when its text wraps.
quit_notice_h :: proc() -> f32 {
	if !quit_notice.shown do return 0
	_, n := quit_notice_text()
	return max(px(BAR_H), f32(n) * text_line_height(.UI) + px(2 * SP_2))
}

// Over the tabs, where the confirmation bar shows (ui.odin), with its look.
quit_notice_bar :: proc() {
	if !quit_notice.shown do return
	th := theme()
	text, _ := quit_notice_text()
	if clay.UI(clay.ID("quit_notice"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(quit_notice_h())}, padding = {pu(TERM_PAD), pu(TERM_PAD), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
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
		ui_button(clay.ID(QUIT_NOTICE_IDS[.Cancel]), "Cancel", .Secondary, hovered = ui_hover == Hit(Hit_Quit_Notice.Cancel))
		ui_button(clay.ID(QUIT_NOTICE_IDS[.Stop_All]), "Stop All Sessions and Quit…", .Secondary, hovered = ui_hover == Hit(Hit_Quit_Notice.Stop_All))
		ui_button(clay.ID(QUIT_NOTICE_IDS[.Close]), "Close Window", .Primary, hovered = ui_hover == Hit(Hit_Quit_Notice.Close))
	}
}

quit_notice_hit :: proc() -> Hit {
	if !quit_notice.shown do return nil
	for id, h in QUIT_NOTICE_IDS do if clay.PointerOver(clay.ID(id)) do return h
	return nil
}

quit_notice_tip :: proc(h: Hit_Quit_Notice) -> (label, keys: string) {
	switch h {
	case .Cancel: return "Keep the window open", ""
	case .Stop_All: return "Quit Deckhand and stop every session and job (asks first)", ""
	case .Close: return "Close the window: the sessions keep running in the background core", "⌘Q"
	}
	return "", ""
}
