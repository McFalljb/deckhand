package main

// UI transcripts (docs/TESTING.md, "Transcripts"): tests/ui/NAME.ui, in the scenes' words, run in
// the test process against ui_layout (no window, no frame loop) and compared with
// tests/ui/NAME.golden as the command transcripts are (src/core/transcript_test.odin: every line
// of theirs works here too, and the stream's changes, stubs and files are written the same way).
// A layout runs only for a line that reads one, and only when something changed since the last.
//
//   size W H                    the window (default 1600 900)
//   snap NAME [INDEX]           the texts and status marks drawn inside that element, in draw order
//   rows                        the Open rows drawn, top to bottom (session ids)
//   click|rclick NAME [INDEX]   a press and release at its centre through event(); what it hit
//   hover NAME [INDEX]          the pointer moves there; what it is over, and its tooltip
//   key NAME [cmd alt shift ctrl]   a key, as a scene's `key` (autotest.odin key_event, key_named)
//   type TEXT                   as a scene's `type`
//   menu                        the open context menu's rows; it closes
//   audit [NAME INDEX ...]      the layout audit (layout_audit_test.odin) at every AUDIT_WIDTHS with
//                               the left column at its narrowest and at 260, with nothing hovered
//                               and with each element named hovered: the problems (each FAILED),
//                               and their count
//
// What snap, rows, hover and the rest write goes through `never` as a command's does. `(not
// drawn)`, `(no menu)` are what the layout showed, golden text (a test of them fails on the
// golden's difference), not FAILED lines. A script starts from tk_window_reset and ui_tr_reset:
// the window's globals a script can move are put back there, at its end too.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:reflect"
import "core:strconv"
import "core:strings"
import "core:testing"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
Ui :: struct {
	w, h:  f32,
	cmds:  clay.ClayArray(clay.RenderCommand),
	stale: bool,
}

UI_SHOWS := [?]core.Tr_Verb {
	// attention_keys: the core's rows (show attention), and the keyboard's row
	{"attention_keys", "", 0, proc(tr: ^core.Tr, _: []string, _: map[string]string) {
		core.tr_show_attention(tr)
		fmt.sbprintf(&tr.out, "  sel=%d\n", attention_sel)
	}},
	// action ID: its palette label, its keys, in the palette, in the menu bar
	{"action", "", 1, proc(tr: ^core.Tr, args: []string, _: map[string]string) {
		if len(args) != 1 {
			core.tr_fail(tr, "show action ID")
			return
		}
		for a in ACTIONS do if a.id == args[0] {
			fmt.sbprintf(&tr.out, "  %s (%s) palette=%v menu=%v\n", a.label, a.keys, !a.no_palette, menubar_find(a.id) != nil)
			return
		}
		core.tr_fail(tr, fmt.tprintf("no action %s", args[0]))
	}},
}

UI_SETS := [?]core.Tr_Verb {
	{"attention_idle_open", "", 1, proc(tr: ^core.Tr, args: []string, _: map[string]string) {
		if len(args) != 1 || (args[0] != "true" && args[0] != "false") do core.tr_fail(tr, "set attention_idle_open true|false")
		else do attention_idle_open = args[0] == "true"
	}},
}

@(private = "file")
ui_hit_name :: proc(h: Hit) -> string {
	if h == nil do return "nothing"
	return fmt.tprintf("%v %v", reflect.union_variant_typeid(h), h)
}

@(private = "file")
ui_lay :: proc(u: ^Ui) {
	if !u.stale do return
	u.cmds = ui_layout(u.w, u.h)
	u.stale = false
}

// Element NAME [INDEX] in the current layout (the script fails on anything else; `(not drawn)`
// is written when it is not there).
@(private = "file")
ui_element :: proc(tr: ^core.Tr, u: ^Ui, args: []string) -> (box: clay.BoundingBox, ok: bool) {
	if len(args) < 1 || len(args) > 2 {
		core.tr_fail(tr, "an element is NAME [INDEX]")
		return
	}
	i: uint
	if len(args) == 2 {
		n, nok := strconv.parse_uint(args[1], 10)
		if !nok {
			core.tr_fail(tr, fmt.tprintf("not an index: %s", args[1]))
			return
		}
		i = n
	}
	ui_lay(u)
	d := clay.GetElementData(clay.ID(args[0], u32(i)))
	if !d.found {
		fmt.sbprintf(&tr.out, "  (not drawn)\n")
		return
	}
	return d.boundingBox, true
}

// The centre of element NAME INDEX in the current layout.
@(private = "file")
ui_at :: proc(tr: ^core.Tr, u: ^Ui, args: []string) -> (x, y: f32, ok: bool) {
	b := ui_element(tr, u, args) or_return
	return b.x + b.width / 2, b.y + b.height / 2, true
}

// What is drawn inside a box: a line per text, [mark] per status mark, in draw order.
@(private = "file")
ui_snap :: proc(tr: ^core.Tr, u: ^Ui, args: []string) {
	box, ok := ui_element(tr, u, args)
	if !ok do return
	for k in 0 ..< u.cmds.length {
		c := &u.cmds.internalArray[k]
		x := c.boundingBox
		if !(x.x >= box.x - 0.5 && x.y >= box.y - 0.5 && x.x + x.width <= box.x + box.width + 0.5 && x.y + x.height <= box.y + box.height + 0.5) do continue
		#partial switch c.commandType {
		case .Text:
			tx := c.renderData.text
			fmt.sbprintf(&tr.out, "  | %s\n", string(tx.stringContents.chars[:tx.stringContents.length]))
		case .Custom:
			if ic, _, _ := icon_of_command(c); ic >= .Mark_Idle && ic <= .Mark_Error do fmt.sbprintf(&tr.out, "  | [%v]\n", ic)
		}
	}
}

@(private = "file")
ui_audit :: proc(tr: ^core.Tr, u: ^Ui, args: []string) {
	if len(args) % 2 != 0 {
		core.tr_fail(tr, "audit [NAME INDEX ...]")
		return
	}
	hovers := make([dynamic]Hit, context.temp_allocator)
	append(&hovers, nil)
	for i := 0; i < len(args); i += 2 {
		x, y, ok := ui_at(tr, u, args[i:i + 2])
		if ok do append(&hovers, chrome_hit({x, y}))
	}
	saved_w, saved_hover := state.layout.left_width, ui_hover
	problems := make([dynamic]string, context.temp_allocator)
	for lw in ([]f32{core.LEFT_MIN, 260}) do for w in AUDIT_WIDTHS do for hv in hovers {
		state.layout.left_width, ui_hover = lw, hv
		append(&problems, ..audit(ui_layout(w, AUDIT_H), fmt.tprintf("left=%v w=%v hover %s", lw, w, ui_hit_name(hv)), w)[:])
	}
	state.layout.left_width, ui_hover = saved_w, saved_hover
	u.stale = true
	ui_audit_report(tr, problems[:])
}

// An audit's problems: each a FAILED line (the first 20; one more for the rest), then the count.
@(private = "file")
ui_audit_report :: proc(tr: ^core.Tr, problems: []string) {
	for b in problems[:min(len(problems), 20)] do core.tr_fail(tr, fmt.tprintf("AUDIT: %s", b))
	if len(problems) > 20 do core.tr_fail(tr, fmt.tprintf("AUDIT: %d more", len(problems) - 20))
	fmt.sbprintf(&tr.out, "  audit: %d problems\n", len(problems))
}

@(private = "file")
ui_pointer :: proc(tr: ^core.Tr, u: ^Ui, args: []string, button: sapp.Mousebutton, move: bool) {
	x, y, ok := ui_at(tr, u, args)
	if !ok do return
	if move {
		ev := sapp.Event{type = .MOUSE_MOVE, mouse_x = x, mouse_y = y}
		event(&ev)
		fmt.sbprintf(&tr.out, "  over %s\n", ui_hit_name(ui_hover))
		if label, keys := hit_tip(ui_hover); label != "" do fmt.sbprintf(&tr.out, "  tip %s (%s)\n", label, keys)
		return
	}
	fmt.sbprintf(&tr.out, "  hit %s\n", ui_hit_name(chrome_hit({x, y})))
	ev := sapp.Event{type = .MOUSE_DOWN, mouse_button = button, mouse_x = x, mouse_y = y}
	event(&ev)
	ev.type = .MOUSE_UP
	event(&ev)
}

// The window's globals a UI script starts and ends with (beside tk_window_reset's).
ui_tr_reset :: proc() {
	if menu.open do menu_close()
	tf_set(&filter_field, "")
	ui_hover = nil
	scroll_reset(clay.ID("nav")) // Clay keeps a list's scroll from one layout (and test) to the next
	attention_idle_open, attention_sel, attention_keyed, attention_scroll = false, 0, false, false
	toast_clear()
}

// Runs tests/ui/NAME.ui against tests/ui/NAME.golden.
uisnap :: proc(t: ^testing.T, name: string) {
	tk_window_reset()
	tr: core.Tr
	context.allocator = core.tr_begin(&tr, t)
	if !audit_ui() {
		core.tr_stop(&tr)
		testing.expect(t, false, "fonts")
		return
	}
	ui_tr_reset()
	defer ui_tr_reset()
	ui_run(&tr, core.tr_script(&tr, "ui", name, "ui"))
	core.tr_end(&tr, "ui", name)
}

// A key's modifiers by name; false (the script fails): one is not a name.
@(private = "file")
ui_mods :: proc(tr: ^core.Tr, names: []string) -> (mods: u32, ok: bool) {
	for m in names do switch m {
	case "cmd":   mods |= sapp.MODIFIER_SUPER
	case "alt":   mods |= sapp.MODIFIER_ALT
	case "shift": mods |= sapp.MODIFIER_SHIFT
	case "ctrl":  mods |= sapp.MODIFIER_CTRL
	case:
		core.tr_fail(tr, fmt.tprintf("no modifier %s: cmd alt shift ctrl", m))
		return
	}
	return mods, true
}

// The first words of the lines ui_run takes before the core's tr_line (none may be one of its).
UI_LINE_VERBS := [?]string{"size", "snap", "rows", "audit", "click", "rclick", "hover", "key", "type", "menu"}

// The lines of a UI script, each echoed then run.
@(private = "file")
ui_run :: proc(tr: ^core.Tr, script: []string) {
	app.window_active = true
	state.layout.left_open = true
	state.settings.reduce_motion = true
	core.tr_changes(tr, quiet = true)
	u := Ui{w = 1600, h = 900, stale = true}
	tables := core.Tr_Tables{shows = UI_SHOWS[:], sets = UI_SETS[:]}
	if twice := core.tr_verbs_twice(tr, tables, UI_LINE_VERBS[:]); twice != "" do core.tr_fail(tr, fmt.tprintf("defined twice (UI_SHOWS, UI_SETS, UI_LINE_VERBS, the core's, TR_AREAS'):%s", twice))
	temp := runtime.default_temp_allocator_temp_begin()
	defer runtime.default_temp_allocator_temp_end(temp)
	for line in script {
		// what the lines allocated goes once their layout is stale (its texts are in it)
		if u.stale {
			runtime.default_temp_allocator_temp_end(temp)
			temp = runtime.default_temp_allocator_temp_begin()
		}
		fmt.sbprintf(&tr.out, "%s\n", line)
		tr.mark = len(tr.out.buf)
		verb, _, rest := strings.partition(line, " ")
		if verb != "fixture" do core.tr_settle(tr)
		args: []string
		switch verb {
		case "size", "snap", "rows", "audit", "click", "rclick", "hover", "key", "menu":
			kv: map[string]string
			args, kv = core.tr_words(rest)
			if len(kv) > 0 {
				core.tr_fail(tr, fmt.tprintf("%s takes no k= words", verb))
				continue
			}
		}
		switch verb {
		case "size":
			w, wok := strconv.parse_f32(args[0] if len(args) == 2 else "")
			h, hok := strconv.parse_f32(args[1] if len(args) == 2 else "")
			if !wok || !hok || w <= 0 || h <= 0 do core.tr_fail(tr, "size W H")
			else do u.w, u.h, u.stale = w, h, true
			continue
		case "snap":
			ui_snap(tr, &u, args)
		case "rows":
			if len(args) != 0 do core.tr_fail(tr, "rows")
			ui_lay(&u)
			fmt.sbprintf(&tr.out, "  %v\n", drawn.open[:])
		case "audit":
			ui_audit(tr, &u, args)
		case "click", "rclick", "hover", "key", "type", "menu":
			switch verb {
			case "click":  ui_pointer(tr, &u, args, .LEFT, false)
			case "rclick": ui_pointer(tr, &u, args, .RIGHT, false)
			case "hover":  ui_pointer(tr, &u, args, .LEFT, true)
			case "key":
				_, _, known := key_named(args[0] if len(args) > 0 else "")
				mods, mok := ui_mods(tr, args[1:] if len(args) > 0 else nil)
				if !known do core.tr_fail(tr, fmt.tprintf("no key %q (autotest.odin key_named)", args[0] if len(args) > 0 else ""))
				if !known || !mok do continue
				key_event(args[0], mods)
			case "type":
				type_text(rest)
			case "menu":
				if len(args) != 0 do core.tr_fail(tr, "menu")
				if !menu.open do fmt.sbprintf(&tr.out, "  (no menu)\n")
				else {
					for it in menu_items() do fmt.sbprintf(&tr.out, "  - %s\n", it.sep ? "--" : it.label)
					menu_close()
				}
			}
			// an input: what it sent the core runs, and what changed is written
			core.inbox_drain()
			core.tr_changes(tr)
			u.stale = true
		case:
			if !core.tr_line(tr, line, tables) do core.tr_fail(tr, fmt.tprintf("unknown line: %s", line))
			u.stale = true
			continue // tr_line checked its own never texts
		}
		core.tr_never(tr)
	}
}

// The window's harness reports its own failure modes as the core's does (cmd_harness_reports):
// the script fails, also while DECKHAND_GOLDEN_UPDATE=1 writes the golden.
@(test)
ui_harness_reports :: proc(t: ^testing.T) {
	root := core.tk_dir(t, "uih")
	os.make_directory_all(fmt.tprintf("%s/tests/ui", root))
	core.tk_env(t, "DECKHAND_GOLDEN_UPDATE", "1")
	S :: "fixture session id=5 title=Secretive tabs=51:pi.working"
	Case :: struct {
		name, want: string, // want: in the FAILED lines
		lines:      []string,
		hook:       proc(tr: ^core.Tr),
	}
	cases := []Case {
		{"clean", "", {S, "snap nav", "rows", "key escape", "show action toggle_left"}, nil},
		{"never in a snap", `never "Secretive"`, {S, "never Secretive", "snap nav"}, nil},
		{"never in rows", `never "[5]"`, {S, "never [5]", "rows"}, nil},
		{"never in an audit", `never "audit: 0"`, {S, "never audit: 0", "audit"}, nil},
		{"an audit's problem", "AUDIT: a button with no room", {S}, proc(tr: ^core.Tr) {ui_audit_report(tr, {"a button with no room"})}},
		{"unknown key", `no key "escp"`, {"key escp"}, nil},
		{"unknown modifier", "no modifier command", {"key escape command"}, nil},
		{"bad size", "size W H", {"size wide 900"}, nil},
		{"bad index", "not an index: x", {S, "snap nav x"}, nil},
		{"element with no name", "an element is NAME [INDEX]", {"click"}, nil},
		{"audit with half a pair", "audit [NAME INDEX ...]", {"audit nav"}, nil},
		{"unknown verb", "unknown line: frobnicate", {"frobnicate"}, nil},
		{"indented line", "an indented line", {"  | Secretive"}, nil},
		{"unknown action", "no action nonsense", {"show action nonsense"}, nil},
		{"k= on a window verb", "snap takes no k= words", {S, "snap nav index=1"}, nil},
		{"a quote left open on a window verb", "a quote left open", {S, `snap "nav`}, nil},
		{"menu with a word", "FAILED: menu", {"menu now"}, nil},
		{"show action with a key", "no key id=", {"show action id=toggle_left"}, nil},
		{"set a window bool to yes", "set attention_idle_open true|false", {"set attention_idle_open yes"}, nil},
	}
	if !audit_ui() {
		testing.expect(t, false, "fonts")
		return
	}
	for c in cases {
		tk_window_reset()
		tr: core.Tr
		context.allocator = core.tr_begin(&tr, t)
		tr.root = root
		ui_tr_reset()
		ui_run(&tr, c.lines)
		if c.hook != nil do c.hook(&tr)
		ui_run(&tr, {"rows"}) // a line after the failure still runs
		ok, msg := core.tr_finish(&tr, "ui", "self")
		ui_tr_reset()
		out := strings.to_string(tr.out)
		golden, _ := os.read_entire_file(fmt.tprintf("%s/tests/ui/self.golden", root), context.temp_allocator)
		testing.expectf(t, len(golden) > 0, "%s: the update wrote the golden", c.name)
		os.remove(fmt.tprintf("%s/tests/ui/self.golden", root))
		testing.expectf(t, strings.has_suffix(out, "rows\n  []\n") || strings.contains(out, "rows\n  [5]"), "%s: the lines after it ran:\n%s", c.name, out)
		if c.name == "clean" do testing.expectf(t, ok && tr.failures == 0, "clean: %s", msg)
		else do testing.expectf(t, !ok && tr.failures > 0 && strings.contains(msg, c.want), "%s: not reported as %q:\n%s", c.name, c.want, out)
	}
}

// ui_run fails a script while a name is defined twice: here an area's show named as a window's.
@(test)
ui_harness_names_twice :: proc(t: ^testing.T) {
	tk_window_reset()
	tr: core.Tr
	context.allocator = core.tr_begin(&tr, t)
	if !audit_ui() {
		core.tr_stop(&tr)
		testing.expect(t, false, "fonts")
		return
	}
	ui_tr_reset()
	defer ui_tr_reset()
	append(&tr.areas, core.Tr_Area{tables = {shows = UI_SHOWS[:1]}})
	ui_run(&tr, {"rows"})
	out := strings.clone(strings.to_string(tr.out), context.temp_allocator)
	core.tr_stop(&tr)
	testing.expectf(t, tr.failures == 1 && strings.contains(out, "FAILED: defined twice (UI_SHOWS, UI_SETS, UI_LINE_VERBS, the core's, TR_AREAS'): show attention_keys\n"), "%s", out)
}

// One test per script, so each runs alone (--only ui_NAME) and a script cannot be left out.
@(test)
ui_scripts_have_tests :: proc(t: ^testing.T) {
	list, _ := os.read_all_directory_by_path(fmt.tprintf("%s/tests/ui", core.tr_root()), context.temp_allocator)
	src, _ := os.read_entire_file(#file, context.temp_allocator)
	for f in list do if strings.has_suffix(f.name, ".ui") {
		testing.expectf(t, strings.contains(string(src), fmt.tprintf("uisnap(t, %q)", f.name[:len(f.name) - 3])), "tests/ui/%s has no @(test) in %s", f.name, #file)
	}
}

@(test)
ui_attention :: proc(t: ^testing.T) {uisnap(t, "attention")}
