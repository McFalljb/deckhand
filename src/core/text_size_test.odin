package core

// The gear's text size (Settings.text_size): the command (its JSON: tests/command-codec/golden.txt),
// saving and restoring it, the fonts it opens, proportional measuring at each size (text
// field caret and clicks, ellipsis), the gear's keyboard order. The window's layout invariants
// hold on every frame the tree lays out (surface_registry_check: ui_proof_test.odin).

import "base:runtime"
import "core:strings"
import "core:testing"

@(test)
text_size_command :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	state = State{}
	persist = {}
	defer state.settings.text_size = .Default
	// anyone but a panel; unchanged = no new version
	v := state.version
	r := run_command(Set_Text_Size{.Large}, Caller{kind = .Script})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, state.settings.text_size, Text_Size.Large)
	testing.expect_value(t, state.version, v + 1)
	run_command(Set_Text_Size{.Large}, Caller{kind = .Script})
	testing.expect_value(t, state.version, v + 1)
	g := run_command(Get_State{}, Caller{kind = .Script})
	testing.expect(t, strings.contains(g.data, `"text_size":"large"`), g.data)
	// the palette's actions
	tk_action_run("text_medium")
	testing.expect_value(t, state.settings.text_size, Text_Size.Medium)
}

@(test)
text_size_saved :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	state = State{}
	persist = {}
	defer state.settings.text_size = .Default
	// the default is not written
	testing.expect(t, !strings.contains(workspace_json(), "text_size"), workspace_json())
	run_command(Set_Text_Size{.Large})
	saved := strings.clone(workspace_json())
	testing.expect(t, strings.contains(saved, `"text_size":"large"`), saved)
	state = State{}
	persist = {}
	err := workspace_restore(saved)
	testing.expect_value(t, err, "")
	testing.expect_value(t, state.settings.text_size, Text_Size.Large)
	// an unknown size is ignored (the default stays)
	state = State{}
	persist = {}
	bad, _ := strings.replace_all(saved, `"text_size":"large"`, `"text_size":"huge"`, context.temp_allocator)
	testing.expect_value(t, workspace_restore(bad), "")
	testing.expect_value(t, state.settings.text_size, Text_Size.Default)
}
