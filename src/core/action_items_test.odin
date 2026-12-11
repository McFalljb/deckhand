package core

// What the wire cannot reach (tests/cmd/action_items.cmd has the rest): the parser refuses more
// than ACTION_ITEMS_MAX items first, so run_command's own limit is checked with a typed command.

import "core:fmt"
import "core:testing"

@(test)
action_items_over_the_limit :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	tr_session(10, "", "101:pi.working")
	items := make([]Action_Item_In, ACTION_ITEMS_MAX + 1, context.temp_allocator)
	for &it, i in items do it = {id = fmt.tprintf("ai-%d", i + 1), title = "T", mode = .Open}
	testing.expect_value(t, run_command(Action_Items_Set{tab_id = 101, items = items}, {kind = .Panel, tab_id = 101}).error, "too many action items (max 20)")
}
