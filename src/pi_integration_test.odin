package main

// Deckhand's pi integration (pi_integration.odin, integrations/pi): which `-e` paths a pi start
// gets, the DECKHAND_* environment of pi tabs and Atlas, and the minimum pi.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
pin_dir :: proc(t: ^testing.T) -> string {
	dir := fmt.aprintf("%s/pd-pi-int-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(dir)
	manifest := `{"about": "x", "extensions": [
		{"name": "bridge", "required": true, "does": "a"},
		{"name": "desk", "required": true},
		{"name": "extra", "required": false, "does": "an optional one"},
		{"name": "../escape", "required": true},
		{"name": "gone", "required": true},
		{"name": "guard", "required": false, "default": true, "does": "on by default"}
	]}`
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/extensions.json", dir), transmute([]u8)manifest) == nil)
	os.make_directory_all(fmt.tprintf("%s/lib", dir))
	for n in ([]string{"bridge", "desk", "extra", "guard"}) {
		os.make_directory_all(fmt.tprintf("%s/extensions/%s", dir, n))
		_ = os.write_entire_file(fmt.tprintf("%s/extensions/%s/index.ts", dir, n), transmute([]u8)string("export default function () {}\n"))
	}
	os.make_directory_all(fmt.tprintf("%s/skills/deckhand-desk", dir))
	_ = os.write_entire_file(fmt.tprintf("%s/skills/deckhand-desk/SKILL.md", dir), transmute([]u8)string("---\nname: deckhand-desk\ndescription: x\n---\n"))
	return dir
}

// Other tests: a minimal integration folder as the override (a pi start loads it, so a pi tab
// gets the DECKHAND_* environment). Undo with pi_integration_test_done.
pi_integration_for_test :: proc(t: ^testing.T) -> string {
	dir := pin_dir(t)
	core.pi_integration_override = dir
	core.pi_integration_forget()
	return dir
}

pi_integration_test_done :: proc(dir: string) {
	core.pi_integration_override = ""
	core.pi_integration_forget()
	os.remove_all(dir)
	delete(dir)
}

// A choice applies at a tab's next start: each pi tab keeps which optional extensions it started
// with, and one that differs from the choices now is offered a restart ("pi extensions changed").
@(test)
pi_extension_change_offers_a_restart :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	pin := pi_integration_for_test(t)
	defer pi_integration_test_done(pin)
	old_s := state^
	defer state^ = old_s
	state^ = core.State{}
	tab := core.Tab{id = 7171, kind = core.Pi_Tab{}, status = .Running, agent = .Idle}
	tab.reload.started = true
	tab.reload.extras = core.pi_integration_extras() // as start_pi records it
	s := core.Open_Session{id = 7170, cwd = "/tmp"}
	append(&s.tabs, tab)
	append(&state.open_sessions, s)
	t0 := &state.open_sessions[0].tabs[0]
	state.focus_widget = "palette"
	old_frame := core.app_frames_called
	defer core.app_frames_called = old_frame
	core.app_frames_called += 1 // one frame: changing settings must invalidate the live mask immediately
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !testing.expect(t, ui_bridge_init(&b, {ui_dir = #directory + "/../ui"})) do return
	// Exercise the actual sync, both in process (nil) and with a retained store
	// snapshot. Neither may need another inventory scan to match the restart bar.
	palette_twin :: proc(t: ^testing.T, b: ^UI_Host_Bridge, cp: ^core.Ui_Control_Plane) {
		ui_bridge_sync_views(b, state, cp)
		web, _ := core.ui_view_json(state, "actions", {web = true}, cp)
		for text, i in ([]string{b.host.views["actions"].json, web}) {
			v, err := json.parse_string(text, allocator = context.temp_allocator)
			if !testing.expect(t, err == nil) do continue
			found := false
			for item in v.(json.Object)["items"].(json.Array) {
				r := item.(json.Object)
				if r["id"].(json.String) != "restart_updated_pi" do continue
				found = true
				enabled := bool(r["enabled"].(json.Boolean))
				allowed := i == 0 || core.ui_palette_allowed("pi_restart_updated")
				testing.expectf(t, enabled == (allowed && core.restart_bar_shows()), "web=%v cp=%v enabled=%v restart=%v", i == 1, cp != nil, enabled, core.restart_bar_shows())
			}
			testing.expect(t, found)
		}
	}
	palette_twin(t, &b, nil)
	cp := core.ui_control_plane_gather(atlas = false, settings = false)
	palette_twin(t, &b, &cp)
	testing.expect(t, !core.reload_outdated(t0) && !core.restart_bar_shows())
	testing.expect(t, core.run_command(core.Set_Pi_Extension{name = "guard", on = false}, {kind = .UI}).ok)
	testing.expect(t, core.reload_outdated(t0), "started with guard, which is off now")
	palette_twin(t, &b, nil)
	palette_twin(t, &b, &cp)
	testing.expect(t, core.restart_bar_shows())
	msg, can := core.reload_message(true)
	testing.expect_value(t, msg, "pi extensions changed — Restart 1 idle tab")
	testing.expect(t, can)
	// Later hides it; another change shows it again
	testing.expect(t, core.run_command(core.Pi_Reload_Later{restart = true}, {kind = .UI}).ok)
	testing.expect(t, !core.restart_bar_shows())
	testing.expect(t, core.run_command(core.Set_Pi_Extension{name = "extra", on = true}, {kind = .UI}).ok)
	testing.expect(t, core.restart_bar_shows())
	// back as it started: nothing to restart
	testing.expect(t, core.run_command(core.Set_Pi_Extension{name = "guard", on = true}, {kind = .UI}).ok)
	testing.expect(t, core.run_command(core.Set_Pi_Extension{name = "extra", on = false}, {kind = .UI}).ok)
	testing.expect(t, !core.reload_outdated(t0) && !core.restart_bar_shows())
}
