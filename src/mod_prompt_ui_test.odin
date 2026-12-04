package main

// Window UI unit test for the mod prompt modal overlay (ui_mod_prompt.odin):
// draw order above terminals/panes.

import "base:runtime"
import "core:testing"
import "core"

@(test)
mod_prompt_draw_order_and_over_overlay :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return

	pk_reset()
	core.mod_host_reset(no_spawn = true)
	defer {
		core.mod_host_reset(no_spawn = true)
		pk_reset()
	}

	pk_session(100, "Here", pk_tab(101))
	state.current_session = 100
	_ = pk_view(101, 80, 24)

	// Open the mod prompt through its real command path: user mod.action -> mod_ui_prompt.
	core.mod_host_set_test_window(true)
	r_act := core.run_command(core.Mod_Action{mod_id = "prompter", action_id = "ask"}, {kind = .UI})
	testing.expect(t, r_act.ok, r_act.error)
	mod_caller := core.Caller{kind = .Mod, mod_id = "prompter", mod_caps = {.Display}}
	r_open := core.run_command(core.Mod_UI_Prompt{
		kind        = .Input,
		prompt      = "Visible above terminal?",
		placeholder = "Answer",
	}, mod_caller, request_id = 101)
	testing.expect(t, r_open.ok && r_open.pending, r_open.error)
	testing.expect(t, mod_prompt_open(), "mod prompt opened")
	testing.expect(t, over_overlay(), "over_overlay() is true while mod prompt is open")

	// Standalone mod prompt (no other overlay open): must sit in the post-pane overlay pass.
	cmds := ui_layout(1280, 820)
	scrim_idx := ui_overlay_start(cmds, "mod_prompt_scrim")
	overlay_idx := frame_overlay_start(cmds)
	testing.expect(t, scrim_idx < cmds.length, "mod_prompt_scrim present in render commands")
	testing.expectf(t, overlay_idx <= scrim_idx, "overlay split (%d) must be <= mod_prompt_scrim index (%d) so prompt draws above terminals", overlay_idx, scrim_idx)

	// Close cleanly via Mod_UI_Prompt_Reply.
	r_reply := core.run_command(core.Mod_UI_Prompt_Reply{request_id = 101, accepted = false}, {kind = .UI})
	testing.expect(t, r_reply.ok, r_reply.error)
	testing.expect(t, !mod_prompt_open(), "mod prompt closed after reply")
}
