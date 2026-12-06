package main

// Native macOS scroll wheel metadata forwarded past sokol (src/native/platform_macos.m).
//
// During a real AppKit MOUSE_SCROLL dispatch, main.odin captures platform_scroll_info() into
// scroll_event_info so term_view.odin and markdown_view.odin can distinguish precise trackpad
// point deltas (and native momentumPhase coasting) from discrete notched mouse wheels and
// synthetic test events.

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

// Captures the live native scroll event at the start of event() for .MOUSE_SCROLL.
// Synthetic autotest events always leave valid = false so they fall back to sokol's deltas.
scroll_info_begin :: proc() {
	if core.autotest_active && autotest.injecting {
		scroll_event_info = {}
		return
	}
	scroll_event_info = platform_scroll_info()
}

// Clears the captured scroll info when event() finishes.
scroll_info_end :: proc() {
	scroll_event_info = {}
}

// Returns the scroll info captured for the active .MOUSE_SCROLL dispatch ({} outside it).
scroll_info_current :: proc() -> Native_Scroll_Info {
	return scroll_event_info
}
