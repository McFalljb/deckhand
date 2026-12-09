package core

// A command whose command_table row says it is never broadcast must not produce a
// Command_Event: command_sends_no_event (commands.odin) decides, for every such row.

import "core:reflect"
import "core:strings"
import "core:testing"

// Whether a command_table description promises the command stays its caller's.
@(private = "file")
no_event_promised :: proc(does: string) -> bool {
	low := strings.to_lower(does, context.temp_allocator)
	for w in ([]string{"never broadcast", "never in an event", "not broadcast in an event"}) {
		if strings.contains(low, w) do return true
	}
	return false
}

@(test)
command_never_broadcast_rows_send_no_event :: proc(t: ^testing.T) {
	promised := 0
	for spec in COMMAND_SPECS {
		if !no_event_promised(spec.does) do continue
		promised += 1
		tag := -1
		for info, i in command_infos do if info.name == spec.type do tag = i + 1
		if !testing.expectf(t, tag > 0, "%s: no Command variant has this wire name", spec.type) do continue
		cmd: Command
		reflect.set_union_variant_raw_tag(cmd, i64(tag))
		if !testing.expectf(t, command_type(cmd) == spec.type, "%s: built %q", spec.type, command_type(cmd)) do continue
		// changed or not: a promise of no event holds either way
		testing.expectf(t, command_sends_no_event(cmd, false), "%s promises \"never broadcast\" but would emit a Command_Event", spec.type)
		testing.expectf(t, command_sends_no_event(cmd, true), "%s promises \"never broadcast\" but would emit a Command_Event when it changed state", spec.type)
	}
	testing.expect(t, promised >= 48, "the table's never-broadcast rows were found")
}

// The two read-only Atlas commands that carry Case text, run for real: no Command_Event.
@(test)
atlas_case_text_commands_send_no_event :: proc(t: ^testing.T) {
	@(static) got_cmd_ev: int
	got_cmd_ev = 0
	old := window.test_event
	defer window.test_event = old
	window.test_event = proc(ev: Event) {
		if _, is_cmd := ev.(Command_Event); is_cmd do got_cmd_ev += 1
	}
	// Refused before any read (no case_id) or not, the result is the caller's.
	_ = run_command(Atlas_Fix_Session_Preview{}, Caller{kind = .UI})
	_ = run_command(Atlas_Case_Issue_Draft{}, Caller{kind = .UI})
	testing.expect_value(t, got_cmd_ev, 0)
	// The hook does see an ordinary command's event, refused the same way (the check is not vacuous).
	_ = run_command(Atlas_Case_Resolve{}, Caller{kind = .UI})
	testing.expect_value(t, got_cmd_ev, 1)
}
