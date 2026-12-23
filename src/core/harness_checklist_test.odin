package core

// The cached checklist (harness_checklist_refresh) keeps its strings on the heap, whatever
// allocator the caller has: a refresh from one test's (or one request's) allocator must not leave
// strings that a later refresh frees with another (a crash on Linux: the core's unit tests in
// one process, after Install agy's command refreshed the checklist from its test).

import "base:runtime"
import "core:fmt"
import "core:mem"
import "core:strings"
import "core:testing"
import cw "../corewire"

@(test)
harness_checklist_strings_on_the_heap :: proc(t: ^testing.T) {
	saved := harness_facts_probe
	defer {
		harness_facts_probe = saved
		harness_checklist_refresh(bump = false)
	}
	harness_facts_probe = proc() -> Harness_Facts {
		f: Harness_Facts
		f.installed[.Pi] = true
		f.bin[.Pi] = "/u/.pi/agent/bin/pi"
		f.version[.Pi] = "99.0.0"
		return f
	}
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	{
		context.allocator = mem.tracking_allocator(&track)
		harness_checklist_refresh(bump = false)
	}
	testing.expectf(t, len(track.allocation_map) == 0, "the checklist kept %d allocations of the caller's allocator", len(track.allocation_map))
	found := false
	for it in harness_items do if it.version == "99.0.0" do found = true
	testing.expect(t, found, "pi's version kept")
}

@(private = "file")
rows_pi_there: bool

// A window over core.sock shows the core's harness rows (its control plane): the core looks at its
// checklist again each time the window opens Settings or the setup sheet, and when it asks again
// there (Refresh settings files: set_focus settings), as the window's own bridge did in process.
// An install that ended elsewhere (a terminal's) shows then.
@(test)
harness_rows_say_how_this_copy_updates :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	saved := harness_facts_probe
	defer {
		harness_facts_probe = saved
		harness_checklist_refresh(bump = false)
	}
	harness_facts_probe = proc() -> Harness_Facts {
		f: Harness_Facts
		f.installed[.Pi], f.bin[.Pi], f.real[.Pi], f.version[.Pi] = true, "/u/.pi/agent/bin/pi", "/nix/store/abc-pi-1.3.2/bin/pi", "1.3.2"
		f.installed[.Claude], f.bin[.Claude], f.real[.Claude], f.version[.Claude] = true, "/u/.local/bin/claude", "/u/.local/share/mise/installs/claude-code/2.1.100/bin/claude", "2.1.100"
		return f
	}
	harness_checklist_refresh(bump = false)
	mac, _ := ui_view_json(&state, "settings", {}, ui_cp_now())
	of :: proc(text: string, h: Harness, field: string) -> string {return json_path(text, fmt.tprintf("harnesses.%d.%s", int(h), field))}
	testing.expect_value(t, of(mac, .Pi, "update_command"), "nix profile upgrade pi")
	testing.expect_value(t, of(mac, .Pi, "update_note"), "Installed with nix: update it there")
	testing.expect(t, !strings.contains(mac, `/claude update"`) && strings.has_prefix(of(mac, .Claude, "update_note"), "Installed with mise"), of(mac, .Claude, "update_note"))
	web, _ := ui_view_json(&state, "settings", {web = true}, ui_cp_now())
	testing.expect_value(t, of(web, .Pi, "update_available"), "true")
	testing.expect(t, !strings.contains(web, "update_command") && !strings.contains(web, "update_note"), "nothing of this Mac's to a browser")
}

@(test)
harness_rows_for_a_window_apart :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	saved := harness_facts_probe
	defer {
		harness_facts_probe = saved
		harness_checklist_refresh(bump = false)
		live_hub_checked = false
	}
	harness_facts_probe = proc() -> Harness_Facts {
		f: Harness_Facts
		f.installed[.Pi], f.bin[.Pi], f.version[.Pi] = rows_pi_there, rows_pi_there ? "/u/.pi/agent/bin/pi" : "", rows_pi_there ? "99.0.0" : ""
		return f
	}
	when TEST_HOOKS {
		sock: cw.Sock_Transport
		window := Window_Link{sock = &sock}
		prev := window_link_swap_for_test(&window)
		defer window_link_swap_for_test(prev)
		rows_pi_there = false
		harness_checklist_refresh(bump = false)
		rows_pi_there = true // pi installed in a terminal
		core_live_tick()
		testing.expect(t, !harness_item_installed(.Pi), "nothing shows the rows: not looked at")
		state.focus_widget = "settings"
		core_live_tick()
		testing.expect(t, harness_item_installed(.Pi), "the window opened Settings: the core looked again")
		rows_pi_there = false
		core_live_tick()
		testing.expect(t, harness_item_installed(.Pi), "not again each tick")
		ui_control_plane_note(Set_Focus{"settings"}, {ok = true}, .UI) // Refresh settings files
		core_live_tick()
		testing.expect(t, !harness_item_installed(.Pi), "asked again: looked again")
	}
}
