package main

// Native macOS scroll wheel metadata forwarded past sokol (src/native/platform_macos.m).
//
// During a real AppKit MOUSE_SCROLL dispatch in event_os(), main.odin captures
// platform_scroll_info() into scroll_event_info so term_view.odin and markdown_view.odin can
// distinguish precise trackpad point deltas (and native momentumPhase coasting) from discrete
// notched mouse wheels and synthetic test events. Direct event() callers (autotest, web_scroll,
// unit tests) never populate scroll_event_info.

import "core"

// AppKit NSEventPhase bitmask values.
NATIVE_SCROLL_PHASE_NONE :: u32(0)
NATIVE_SCROLL_PHASE_BEGAN :: u32(1 << 0)
NATIVE_SCROLL_PHASE_STATIONARY :: u32(1 << 1)
NATIVE_SCROLL_PHASE_CHANGED :: u32(1 << 2)
NATIVE_SCROLL_PHASE_ENDED :: u32(1 << 3)
NATIVE_SCROLL_PHASE_CANCELLED :: u32(1 << 4)
NATIVE_SCROLL_PHASE_MAY_BEGIN :: u32(1 << 5)

Native_Scroll_Info :: struct {
	valid:          bool,
	precise:        bool,
	delta_x:        f32, // points when precise, lines when discrete
	delta_y:        f32, // points when precise, lines when discrete (same sign as sokol scroll_y)
	phase:          u32,
	momentum_phase: u32,
}

@(private = "file")
scroll_event_info: Native_Scroll_Info

// Captures the live native scroll event at the start of event_os() for real OS .MOUSE_SCROLL
// dispatches. Any call while autotest mode is active leaves valid = false so synthetic events
// always fall back to sokol's deltas and never read a stale NSApp.currentEvent.
scroll_info_begin :: proc() {
	if core.autotest_active {
		scroll_event_info = {}
		return
	}
	scroll_event_info = platform_scroll_info()
}

// Clears the captured scroll info when event_os() finishes.
scroll_info_end :: proc() {
	scroll_event_info = {}
}

// Returns the scroll info captured for the active OS .MOUSE_SCROLL dispatch ({} outside event_os()).
scroll_info_current :: proc() -> Native_Scroll_Info {
	return scroll_event_info
}
