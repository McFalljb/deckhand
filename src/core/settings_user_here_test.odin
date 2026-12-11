package core

import "base:runtime"
import "core:testing"

// The settings that bound what agents and other machines may do here are this Mac's user's only
// (User_Here: who sends them is in tests/authority/matrix.golden). The user at this Mac changes them,
// and the two that ask first ask this Mac's user.
@(test)
settings_user_here_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	suh_reset()
	defer suh_reset()
	// refused for every caller but this Mac's user (the cells: tests/authority/matrix.golden), and a
	// refusal with real values changes nothing and parks nothing
	for cmd in ([]Command{Set_Machines_Reachable{on = true}, Set_Remote_Machines{on = true}, Set_Pi_Extension{name = "guardrails", on = false}, Set_Claude_Default_Flags{skip_permissions = true, harness = .Claude}, Set_Chats_Readonly{on = true}}) {
		for c in ([]Caller{{kind = .UI, hub = true}, {kind = .Control, hub = true}, {kind = .Control}, {kind = .Script}, {kind = .Panel, tab_id = 1}}) do run_command(cmd, c)
	}
	testing.expect(t, !state.settings.machines_reachable && !state.settings.remote_machines, "nothing changed")
	testing.expect(t, !state.settings.claude_skip_permissions, "nothing changed")
	testing.expect_value(t, len(state.pending_confirmations), 0)
	// the user at this Mac: the plain ones apply, the two that ask first ask here
	testing.expect(t, run_command(Set_Remote_Machines{on = true}, {kind = .UI}).ok && state.settings.remote_machines)
	testing.expect_value(t, run_command(Set_Chats_Readonly{on = true}, {kind = .UI}).error, CHATS_READONLY_REMOVED) // removed: always refused
	for cmd in ([]Command{Set_Machines_Reachable{on = true}, Set_Claude_Default_Flags{skip_permissions = true, harness = .Claude}}) {
		r := run_command(cmd, {kind = .UI})
		testing.expectf(t, r.error == "needs_confirmation" && r.confirm_token != "", "%s asks this Mac's user: %v", command_type(cmd), r.error)
	}
}

@(private = "file")
suh_reset :: proc() {
	context.allocator = tk_reset()
	core_detach_window()
}
