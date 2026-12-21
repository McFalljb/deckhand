package main

// The harness manifest and checklist (harness_manifest.odin) and its install runner
// (harness_install.odin). Fake install layouts under a fake HOME and a fake stand-in command,
// checked by its argv; never a real pi, claude or install command.

import "core:encoding/json"
import "core:strings"
import "core:testing"
import "core"

@(test)
setup_install_refusals :: proc(t: ^testing.T) {
	old, focus, live := core.harness_run, state.focus_widget, ui_bridge_live
	defer {core.harness_run, state.focus_widget, ui_bridge_live = old, focus, live}
	b: UI_Host_Bridge
	ui_bridge_live, state.focus_widget = &b, "setup"
	args := make(json.Object, context.temp_allocator)
	args["item"] = json.String("claude")
	b.cfg.platform = "web"
	for id in ([]string{"setup_run", "setup_close"}) do testing.expect_value(t, ui_bridge_native(&b, id, args), "not the local setup sheet")
	b.cfg.platform = "macos"
	args["item"] = json.String("not-a-manifest-id")
	testing.expect_value(t, ui_bridge_native(&b, "setup_run", args), "no such item")
	core.harness_run = {status = .Running, term_id = 42}
	args["item"] = json.String("claude")
	for id in ([]string{"setup_run", "setup_close"}) do testing.expect_value(t, ui_bridge_native(&b, id, args), "an install is running")
	// The core independently refuses a request that raced the window gate.
	testing.expect(t, strings.has_prefix(core.harness_run_start("pi"), "Another install is running"))
	testing.expect_value(t, core.harness_run.term_id, 42)
}
