package main

// Command layer tests (`./build.sh test`). They share the global State, so
// the runner is single-threaded (ODIN_TEST_THREADS=1 in build.sh). Processes
// are real but harmless: /bin/sh and `sleep`.

import "base:runtime"
import "core:os"
import "core:reflect"
import "core:strings"
import "core:testing"
import "core"
import gh "ghostty"

@(private = "file")
quits: int

@(private = "file")
reset :: proc() -> runtime.Allocator {
	context.allocator = tk_window_reset()
	quits = 0
	core.platform = {quit = proc() {quits += 1}}
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	return runtime.heap_allocator()
}

@(private = "file")
script :: core.Caller{kind = .Script}

@(test)
appearance_resolution :: proc(t: ^testing.T) {
	context.allocator = reset()
	window_modes: [dynamic]core.Appearance
	defer delete(window_modes)
	@(static) wm: ^[dynamic]core.Appearance
	wm = &window_modes
	win_os.set_appearance = proc(m: core.Appearance) {append(wm, m)}
	testing.expect_value(t, state.settings.appearance, core.Appearance.System)
	core.run_command(core.Add_Project{cwd = "/tmp"}, script)
	sess := core.run_command(core.New_Chat{project_id = state.selected_project}, script).created_id
	term := core.term_of(core.find_session(sess).tabs[0].id)
	bg_of :: proc(term: ^core.Term) -> core.Rgba {
		c: gh.Color_Rgb
		gh.terminal_get(term.gt, .Color_Background_Default, &c)
		return {c.r, c.g, c.b, 255}
	}
	// system follows the OS: dark until the platform says light
	testing.expect(t, !core.theme_is_light())
	testing.expect(t, theme() == &THEMES[.Graphite])
	testing.expect_value(t, bg_of(term), core.TERM_COLORS[.Graphite].bg)
	v := state.version
	core.run_command(core.System_Appearance{light = true})
	testing.expect_value(t, state.version, v + 1)
	testing.expect(t, core.theme_is_light())
	testing.expect(t, theme() == &THEMES_LIGHT[.Graphite])
	testing.expect_value(t, bg_of(term), core.TERM_COLORS_LIGHT[.Graphite].bg) // terminals follow live
	core.run_command(core.System_Appearance{light = true}) // unchanged
	testing.expect_value(t, state.version, v + 1)
	// dark wins over a light OS; the OS still records its changes
	r := core.run_command(core.Set_Appearance{mode = .Dark}, script)
	testing.expect(t, r.ok, r.error)
	testing.expect(t, !core.theme_is_light())
	testing.expect_value(t, bg_of(term), core.TERM_COLORS[.Graphite].bg)
	core.run_command(core.System_Appearance{light = false})
	core.run_command(core.Set_Appearance{mode = .Light}, script)
	testing.expect(t, core.theme_is_light())
	testing.expect_value(t, bg_of(term), core.TERM_COLORS_LIGHT[.Graphite].bg)
	// the look is independent: ghostty light
	core.run_command(core.Set_Theme{name = .Ghostty}, script)
	testing.expect(t, theme() == &THEMES_LIGHT[.Ghostty])
	testing.expect_value(t, bg_of(term), core.Rgba{0xff, 0xff, 0xff, 255})
	core.run_command(core.Set_Appearance{mode = .System}, script) // OS is dark now
	testing.expect(t, theme() == &THEMES[.Ghostty])
	testing.expect_value(t, bg_of(term), core.TERM_COLORS[.Ghostty].bg)
	// the window's own appearance followed each setting
	testing.expect_value(t, len(window_modes), 3)
	if len(window_modes) == 3 do testing.expect(t, window_modes[0] == .Dark && window_modes[1] == .Light && window_modes[2] == .System)
	// snapshot, light palette derivation, who may send it
	g := core.run_command(core.Get_State{}, script)
	testing.expect(t, strings.contains(g.data, `"appearance":"system","light":false`), g.data)
	pal: [256]gh.Color_Rgb
	core.run_command(core.Set_Appearance{mode = .Light}, script)
	gh.terminal_get(term.gt, .Color_Palette_Default, &pal)
	fg, bg := core.TERM_COLORS_LIGHT[.Ghostty].fg, core.TERM_COLORS_LIGHT[.Ghostty].bg
	testing.expect_value(t, pal[16], gh.Color_Rgb{fg.r, fg.g, fg.b}) // cube from the foreground...
	testing.expect_value(t, pal[231], gh.Color_Rgb{bg.r, bg.g, bg.b}) // ...to the background
	for i in 232 ..< 255 do testing.expectf(t, core.lab_of({pal[i].r, pal[i].g, pal[i].b, 255}).l < core.lab_of({pal[i + 1].r, pal[i + 1].g, pal[i + 1].b, 255}).l, "grey ramp runs dark to light at %d", i)
}

@(test)
text_field_editing :: proc(t: ^testing.T) {
	f: Text_Field
	tf_set(&f, "héllo")
	testing.expect_value(t, tf_selected_text(&f), "héllo") // set selects all
	tf_insert(&f, "ab\ncd")
	testing.expect_value(t, tf_text(&f), "abcd") // line breaks dropped
	tf_move(&f, -1, false)
	tf_backspace(&f)
	testing.expect_value(t, tf_text(&f), "abd")
	tf_home(&f, false)
	tf_delete(&f)
	testing.expect_value(t, tf_text(&f), "bd")
	tf_insert(&f, "é")
	tf_move(&f, -1, true)
	testing.expect_value(t, tf_selected_text(&f), "é")
	tf_move(&f, 1, false) // collapses to the right edge
	testing.expect_value(t, tf_text(&f)[:f.cursor], "é")
	tf_select_all(&f)
	tf_backspace(&f)
	testing.expect_value(t, tf_text(&f), "")
	tf_insert(&f, "xyz")
	tf_end(&f, false)
	tf_home(&f, true)
	c, lo, hi := tf_columns(&f)
	testing.expect(t, c == 0 && lo == 0 && hi == 3)
	// setting a shorter text after editing (stale cursor past the end)
	tf_end(&f, false)
	tf_move(&f, -1, true)
	tf_set(&f, "")
	testing.expect_value(t, tf_text(&f), "")
	tf_set(&f, "q")
	testing.expect_value(t, tf_selected_text(&f), "q")
	delete(f.buf)
}

// The app fills in every platform entry, the core's and the window's own: a nil one makes its
// commands succeed without doing anything (Reveal in Finder on a session or project row, a job's
// Open run folder).
@(test)
platform_app_sets_every_entry :: proc(t: ^testing.T) {
	p := platform_app()
	for f in reflect.struct_fields_zipped(core.Platform) {
		v := reflect.struct_field_value_by_name(p, f.name)
		testing.expectf(t, (^rawptr)(v.data)^ != nil, "core.Platform.%s", f.name)
	}
	w := win_os_app()
	for f in reflect.struct_fields_zipped(Win_OS) {
		v := reflect.struct_field_value_by_name(w, f.name)
		testing.expectf(t, (^rawptr)(v.data)^ != nil, "Win_OS.%s", f.name)
	}
}
