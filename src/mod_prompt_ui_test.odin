package main

// Window UI unit tests for the mod prompt modal overlay (ui_mod_prompt.odin):
// draw order above terminals/panes, coexistence under toast/tooltip, and closing peek.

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
		toast = {}
		tip = {}
		ui_hover = nil
		pk_reset()
	}

	pk_session(100, "Here", pk_tab(101))
	pk_session(200, "Other", pk_tab(201))
	state.current_session = 100
	_ = pk_view(101, 80, 24)
	_ = pk_view(201, 80, 24)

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

	// Coexistence: toast and tooltip must still draw after (above) the mod prompt sheet,
	// matching jobsheet_scrim and act_scrim.
	toast_show("Notice")
	tip = {shown = true, at = {200, 40}}
	ui_hover = Hit_Button(.Settings)
	cmds2 := ui_layout(1280, 820)
	scrim_idx2 := ui_overlay_start(cmds2, "mod_prompt_scrim")
	toast_idx := ui_overlay_start(cmds2, "toast")
	tip_idx := ui_overlay_start(cmds2, "tooltip")
	overlay_idx2 := frame_overlay_start(cmds2)
	testing.expect(t, scrim_idx2 < cmds2.length && toast_idx < cmds2.length && tip_idx < cmds2.length, "scrim, toast and tooltip all present")
	testing.expectf(t, overlay_idx2 <= scrim_idx2, "overlay split (%d) must be <= mod_prompt_scrim (%d)", overlay_idx2, scrim_idx2)
	testing.expectf(t, scrim_idx2 < toast_idx, "mod_prompt_scrim (%d) must draw before toast (%d)", scrim_idx2, toast_idx)
	testing.expectf(t, scrim_idx2 < tip_idx, "mod_prompt_scrim (%d) must draw before tooltip (%d)", scrim_idx2, tip_idx)

	// Peek closes when a mod prompt is open (just like job_sheet_open, action_item_open, setup_open),
	// so peek (zIndex 11..13) cannot cover mod_prompt_scrim (zIndex 10).
	testing.expect(t, peek_open_session(200), "peek opens on background session")
	testing.expect(t, peek_is_open(), "peek is open")
	peek_tick()
	testing.expect(t, !peek_is_open(), "peek closes when mod prompt opens")

	// Close cleanly via Mod_UI_Prompt_Reply.
	r_reply := core.run_command(core.Mod_UI_Prompt_Reply{request_id = 101, accepted = false}, {kind = .UI})
	testing.expect(t, r_reply.ok, r_reply.error)
	testing.expect(t, !mod_prompt_open(), "mod prompt closed after reply")
}
