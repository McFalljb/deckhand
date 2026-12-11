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
//   key NAME [cmd alt shift ctrl]   a key, as a scene's `key` (autotest.odin key_event)
//   type TEXT                   as a scene's `type`
//   menu                        the open context menu's rows; it closes
//   audit [NAME INDEX ...]      the layout audit (layout_audit_test.odin) at every AUDIT_WIDTHS with
//                               the left column at its narrowest and at 260, with nothing hovered
//                               and with each element named hovered: the problems, and their count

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
	// attention: the core's rows, and the keyboard's row
	{"attention", proc(tr: ^core.Tr, _: []string, _: map[string]string) {
		core.tr_show_attention(tr)
		fmt.sbprintf(&tr.out, "  sel=%d\n", attention_sel)
	}},
	// action ID: its palette label, its keys, in the palette, in the menu bar
	{"action", proc(tr: ^core.Tr, args: []string, _: map[string]string) {
		for a in ACTIONS do if a.id == args[0] do fmt.sbprintf(&tr.out, "  %s (%s) palette=%v menu=%v\n", a.label, a.keys, !a.no_palette, menubar_find(a.id) != nil)
	}},
}

UI_SETS := [?]core.Tr_Verb {
	{"attention_idle_open", proc(tr: ^core.Tr, args: []string, _: map[string]string) {attention_idle_open = args[0] == "true"}},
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

// The centre of element NAME INDEX in the current layout.
@(private = "file")
ui_at :: proc(tr: ^core.Tr, u: ^Ui, args: []string) -> (x, y: f32, ok: bool) {
	ui_lay(u)
	i, _ := strconv.parse_uint(args[1] if len(args) > 1 else "0")
	d := clay.GetElementData(clay.ID(args[0], u32(i)))
	if !d.found {
		fmt.sbprintf(&tr.out, "  (not drawn)\n")
		return
	}
	b := d.boundingBox
	return b.x + b.width / 2, b.y + b.height / 2, true
}

// What is drawn inside a box: a line per text, [mark] per status mark, in draw order.
@(private = "file")
ui_snap :: proc(tr: ^core.Tr, u: ^Ui, args: []string) {
	ui_lay(u)
	i, _ := strconv.parse_uint(args[1] if len(args) > 1 else "0")
	d := clay.GetElementData(clay.ID(args[0], u32(i)))
	if !d.found {
		fmt.sbprintf(&tr.out, "  (not drawn)\n")
		return
	}
	box := d.boundingBox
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
	hovers := make([dynamic]Hit, context.temp_allocator)
	append(&hovers, nil)
	for i := 0; i < len(args); i += 2 {
		x, y, ok := ui_at(tr, u, args[i:min(i + 2, len(args))])
		if ok do append(&hovers, chrome_hit({x, y}))
	}
	saved_w, saved_hover := state.layout.left_width, ui_hover
	n := 0
	for lw in ([]f32{core.LEFT_MIN, 260}) do for w in AUDIT_WIDTHS do for hv in hovers {
		state.layout.left_width, ui_hover = lw, hv
		for b in audit(ui_layout(w, AUDIT_H), fmt.tprintf("left=%v w=%v hover %s", lw, w, ui_hit_name(hv)), w) {
			n += 1
			if n <= 20 do fmt.sbprintf(&tr.out, "  AUDIT: %s\n", b)
		}
	}
	state.layout.left_width, ui_hover = saved_w, saved_hover
	u.stale = true
	fmt.sbprintf(&tr.out, "  audit: %d problems\n", n)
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
	if !testing.expect(t, audit_ui(), "fonts") do return
	ui_tr_reset()
	defer ui_tr_reset()
	app.window_active = true
	state.layout.left_open = true
	state.settings.reduce_motion = true
	core.tr_changes(&tr, quiet = true)
	u := Ui{w = 1600, h = 900, stale = true}
	tables := core.Tr_Tables{shows = UI_SHOWS[:], sets = UI_SETS[:]}
	script := core.tr_script(&tr, "ui", name, "ui")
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
		args, _ := core.tr_words(rest)
		if verb != "fixture" do core.tr_settle(&tr)
		switch verb {
		case "size":
			w, _ := strconv.parse_f32(args[0])
			h, _ := strconv.parse_f32(args[1])
			u.w, u.h, u.stale = w, h, true
			continue
		case "snap":
			ui_snap(&tr, &u, args)
			continue
		case "rows":
			ui_lay(&u)
			fmt.sbprintf(&tr.out, "  %v\n", drawn.open[:])
			continue
		case "click":  ui_pointer(&tr, &u, args, .LEFT, false)
		case "rclick": ui_pointer(&tr, &u, args, .RIGHT, false)
		case "hover":  ui_pointer(&tr, &u, args, .LEFT, true)
		case "key":
			mods: u32
			for m in args[1:] do switch m {
			case "cmd":   mods |= sapp.MODIFIER_SUPER
			case "alt":   mods |= sapp.MODIFIER_ALT
			case "shift": mods |= sapp.MODIFIER_SHIFT
			case "ctrl":  mods |= sapp.MODIFIER_CTRL
			}
			key_event(args[0], mods)
		case "type":
			type_text(rest)
		case "menu":
			if !menu.open do fmt.sbprintf(&tr.out, "  (no menu)\n")
			else {
				for it in menu_items() do fmt.sbprintf(&tr.out, "  - %s\n", it.sep ? "--" : it.label)
				menu_close()
			}
		case "audit":
			ui_audit(&tr, &u, args)
			continue
		case:
			if !core.tr_line(&tr, line, tables) do core.tr_fail(&tr, fmt.tprintf("unknown line: %s", line))
			u.stale = true
			continue
		}
		// an input: what it sent the core runs, and what changed is written
		core.inbox_drain()
		core.tr_changes(&tr)
		core.tr_never(&tr)
		u.stale = true
	}
	core.tr_end(&tr, "ui", name)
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
