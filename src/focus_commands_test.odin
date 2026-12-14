package main

// The commands that replaced the window's direct State writes (design §10.2, M2-A):
// focus_take, focus_release, set_last_harness. Deckhand's own; no outside caller sends them.

import "base:runtime"
import "core:mem"
import "core:testing"
import "core"

@(private = "file")
fc_redraws: int

// focus_take frees the string it made when the keyboard moves on or is released, and never one it
// did not make (a literal, another writer's).
@(test)
focus_take_frees_only_its_own :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	state^ = core.State{}
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer mem.tracking_allocator_destroy(&track)
	context.allocator = mem.tracking_allocator(&track)
	state.focus_widget = "palette" // a literal: left alone
	core.run_command(core.Focus_Take{widget = "setup"})
	core.run_command(core.Focus_Take{widget = "browser_url"})
	testing.expect_value(t, state.focus_widget, "browser_url")
	core.run_command(core.Focus_Release{widget = "browser_url"})
	testing.expect_value(t, state.focus_widget, "")
	n := 0
	for _, e in track.allocation_map do if e.size == len("setup") || e.size == len("browser_url") do n += 1
	testing.expectf(t, n == 0, "focus_take's strings freed: %d left", n)
}
