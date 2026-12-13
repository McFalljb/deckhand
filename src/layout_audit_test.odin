package main

// Layout audit: the real chrome laid out (Clay, system fonts, no window) at
// several window widths, in every look, light and dark, with the left and
// right columns on and off, on the Sessions and Files tabs, with an editor
// tab, a Markdown tab (and its preview's own layout: markdown_preview_audit),
// and with the settings popover open. Every piece of text and every
// icon must stay clear of the others and inside the rows, buttons, bars and
// columns it sits in; text in a scrolling list counts only where the list
// shows it. The settings popover must be opaque, and no text of the right
// column may peek out half-covered beside it. Same rules as core_test.odin
// (one thread, harmless processes).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"

AUDIT_WIDTHS :: [?]f32{WINDOW_MIN_W, 1280, 1600, 2000}
AUDIT_H :: 860

@(private = "file")
Box :: struct {
	x0, y0, x1, y1: f32,
}

@(private = "file")
Piece :: struct {
	box:     Box,
	raw_box: Box, // pre-scissor bounding box
	text:    string, // "" for an icon
	z:       i16,
	clip:    Maybe(Box), // the scrolling list it is drawn in
	hscroll: bool, // inside an intentional horizontal-scroll viewport (tabs_scroll, ui_text_input)
}

@(private = "file")
box_of :: proc(b: clay.BoundingBox) -> Box {return {b.x, b.y, b.x + b.width, b.y + b.height}}

@(private = "file")
meet :: proc(a, b: Box) -> Box {return {max(a.x0, b.x0), max(a.y0, b.y0), min(a.x1, b.x1), min(a.y1, b.y1)}}

@(private = "file")
empty :: proc(b: Box) -> bool {return b.x1 - b.x0 <= 0.5 || b.y1 - b.y0 <= 0.5}

// Inside, allowing half a pixel of rounding.
@(private = "file")
inside_box :: proc(a, b: Box) -> bool {return a.x0 >= b.x0 - 0.5 && a.y0 >= b.y0 - 0.5 && a.x1 <= b.x1 + 0.5 && a.y1 <= b.y1 + 0.5}

@(private = "file")
is_hscroll_scissor :: proc(id: u32) -> bool {
	if id == 0 do return false
	if id == clay.ID("tabs_scroll").id do return true
	if ui_is_hscroll_clip(id) do return true
	if cs := core.cur_view(); cs != nil {
		for &p in cs.panes {
			if id == pid(&p, "pane_tabs_scroll").id do return true
		}
	}
	return false
}

@(private = "file")
is_ellipsis_control :: proc(b: Box) -> bool {
	cx, cy := (b.x0 + b.x1) * 0.5, (b.y0 + b.y1) * 0.5
	for e in ui_hits {
		#partial switch h in e.hit {
		case Hit_Overflow, Hit_Machine_More:
			if d := clay.GetElementData(e.id); d.found && inside_box({cx, cy, cx, cy}, box_of(d.boundingBox)) do return true
		case Hit_Files:
			if h.what == .More {
				if d := clay.GetElementData(e.id); d.found && inside_box({cx, cy, cx, cy}, box_of(d.boundingBox)) do return true
			}
		}
	}
	return false
}

// The texts and icons of a layout, each cut to the scrolling list it is in
// (dropped when the list does not show it).
@(private = "file")
pieces :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> [dynamic]Piece {
	Scissor_Frame :: struct {
		box:     Box,
		hscroll: bool,
	}
	out := make([dynamic]Piece, context.temp_allocator)
	scissor: [dynamic]Scissor_Frame
	scissor.allocator = context.temp_allocator
	for i in 0 ..< cmds.length {
		cmd := &cmds.internalArray[i]
		b := box_of(cmd.boundingBox)
		#partial switch cmd.commandType {
		case .ScissorStart:
			hs := is_hscroll_scissor(cmd.id)
			if len(scissor) > 0 {
				top := scissor[len(scissor) - 1]
				append(&scissor, Scissor_Frame{box = meet(top.box, b), hscroll = top.hscroll || hs})
			} else {
				append(&scissor, Scissor_Frame{box = b, hscroll = hs})
			}
		case .ScissorEnd:
			if len(scissor) > 0 do pop(&scissor)
		case .Text, .Custom:
			p := Piece{box = b, raw_box = b, z = cmd.zIndex}
			if cmd.commandType == .Text {
				t := cmd.renderData.text
				if t.textColor.a == 0 do continue
				p.text = string(t.stringContents.chars[:t.stringContents.length])
				if strings.trim_space(p.text) == "" do continue
			} // icons count even while faded out: they take their room
			if len(scissor) > 0 {
				top := scissor[len(scissor) - 1]
				p.clip = top.box
				p.hscroll = top.hscroll
				p.box = meet(b, top.box)
				if empty(p.box) do continue
			}
			append(&out, p)
		}
	}
	return out
}

// Elements whose content must stay inside them: rows, buttons, tabs, bars and
// columns (by id, with list indices tried until one is missing).
// Overlays (menus, the popover) are a layer of their own: their content is
// checked against their own rows only.
@(private = "file")
containers :: proc(overlay: bool) -> [dynamic]Box {
	out := make([dynamic]Box, context.temp_allocator)
	one :: proc(out: ^[dynamic]Box, name: string, index: u32 = 0) -> bool {
		d := clay.GetElementData(clay.ID(name, index))
		if d.found && d.boundingBox.width > 0 do append(out, box_of(d.boundingBox))
		return d.found
	}
	if overlay {
		for name in ([]string{"settings_pop", "menu", "picker", "picker_search_box", "picker_presets", "picker_list", "picker_custom", "picker_err", "picker_foot", "bell_pop", "bell_head", "bell_markall", "bell_clear", "bell_list", "setup_box", "setup_head", "setup_body", "setup_foot", "act_box", "jobsheet_box", "mod_prompt_overlay", "mod_prompt_filter_box", "mod_prompt_list", "palette_box", "shortcuts_box"}) do one(&out, name)
		for i in u32(0) ..< u32(len(Pop_Item)) do one(&out, "pop", i) // some rows show only at times (Reload pi): every id
		one(&out, "bell_grid_head")
		for i in u32(0) ..< 4 do one(&out, "bell_grid_row", i)
		for name in ([]string{"menurow", "picker_row", "picker_more", "picker_head", "picker_preset", "wtrow", "wtmore", "wthead", "bellrow", "bell_group", "setupopt", "setupbtn", "mod_prompt_item"}) do for i in u32(0) ..< 64 do if !one(&out, name, i) && i > 16 do break
		return out
	}
	for name in ([]string{"sidebar", "sidebar_top", "lefttabs", "filter_box", "quick", "nav", "tabs", "tabs_scroll", "ed_tools", "right", "centre", "files_head", "wt_switch", "files_filter_box", "rename_field", "new", "newchatrow", "waitingfiltered", "search", "homebutton", "confirm_bar", "update_bar", "reload_bar", "restart_bar", "claude_reload_bar", "claude_update_bar", "dead_bar", "holder_bar", "cl_held_bar", "cl_status_bar", "cm_strip", "cm_ask_bar", "modbar", "bell", "bell_badge", "jobs_head", "jobs_list", "jobs_paused", "jobs_limits", "atlas_notes_line", "atlas_health_card", "spage", "spnav", "spbody", "sp_search_box", "sp_edit_box", "upage"}) do one(&out, name)
	cs := core.cur_view()
	scroll_box: Box
	if sb := clay.GetElementData(clay.ID("tabs_scroll")); sb.found && sb.boundingBox.width > 0 do scroll_box = box_of(sb.boundingBox)
	if cs != nil && len(cs.panes) > 1 {
		for &p in cs.panes {
			if sb := clay.GetElementData(pid(&p, "pane_tabs_scroll")); sb.found && sb.boundingBox.width > 0 do append(&out, box_of(sb.boundingBox))
		}
	}
	for name in ([]string{"open", "proj", "sess", "chat", "tab", "ed_tool", "chip", "lefttab", "filestool", "settool", "frow", "fcreate", "fmore", "freset", "freveal", "navhead", "showmore", "panelhead", "jobrow", "jobmore", "jobstool", "jobbtn", "joblimit", "spi", "spfile"}) {
		for i in u32(0) ..< 400 {
			d := clay.GetElementData(clay.ID(name, i))
			if !d.found {
				if i > 2 do break
				continue
			}
			if d.boundingBox.width <= 0 do continue
			b := box_of(d.boundingBox)
			// Tabs clipped inside tabs_scroll / pane_tabs_scroll only exist visually within their clip box.
			if name == "tab" {
				clip_box := scroll_box
				if cs != nil && len(cs.panes) > 1 && int(i) < len(cs.tabs) {
					if p := core.session_pane(cs, cs.tabs[i].pane); p != nil {
						if psb := clay.GetElementData(pid(p, "pane_tabs_scroll")); psb.found && psb.boundingBox.width > 0 do clip_box = box_of(psb.boundingBox)
					}
				}
				if clip_box.x1 > clip_box.x0 && b.y0 >= clip_box.y0 - 2 && b.y1 <= clip_box.y1 + 2 {
					b = meet(b, clip_box)
					if empty(b) do continue
				}
			}
			append(&out, b)
		}
	}
	return out
}

// Problems in the current layout, one line each.
// (Also machine_rows_test.odin's, for the narrowest sidebar.)
// within: only the pieces that start inside this element (the drawer's
// header) on its layer (z), checked against the element and its own
// controls (what lies beneath on another layer does not hold them); "" = all.
audit :: proc(cmds: clay.ClayArray(clay.RenderCommand), where_: string, w: f32, within := "", layer: i16 = 0, own: []string = nil, h: f32 = 0) -> [dynamic]string {
	bad := make([dynamic]string, context.temp_allocator)
	ps := pieces(cmds)
	if within != "" {
		d := clay.GetElementData(clay.ID(within))
		if !d.found {
			append(&bad, fmt.tprintf("%s: no %s", where_, within))
			return bad
		}
		wb := box_of(d.boundingBox)
		kept := make([dynamic]Piece, context.temp_allocator)
		for p in ps do if p.z == layer && p.box.x0 + 0.5 >= wb.x0 && p.box.x0 + 0.5 <= wb.x1 && (p.box.y0 + p.box.y1) / 2 >= wb.y0 && (p.box.y0 + p.box.y1) / 2 <= wb.y1 do append(&kept, p)
		ps = kept
	}
	// nothing pushed out of the window (a row too wide for the top bar pushes the columns off)
	win_h := h > 0 ? h : AUDIT_H * max(app.dpi, 1)
	window := Box{0, 0, w, win_h}
	for p in ps do if !inside_box(p.box, window) do append(&bad, fmt.tprintf("%s: %s is outside the window (%.0f..%.0f, y %.0f..%.0f of %.0fx%.0f)", where_, p.text != "" ? fmt.tprintf("%q", p.text) : "an icon", p.box.x0, p.box.x1, p.box.y0, p.box.y1, w, win_h))
	base, over := containers(false), containers(true)
	if within != "" {
		mine := make([dynamic]Box, context.temp_allocator)
		append(&mine, box_of(clay.GetElementData(clay.ID(within)).boundingBox))
		for name in own do if d := clay.GetElementData(clay.ID(name)); d.found && d.boundingBox.width > 0 do append(&mine, box_of(d.boundingBox))
		base, over = mine, mine
	}
	name :: proc(p: Piece) -> string {return p.text != "" ? fmt.tprintf("%q", p.text) : "an icon"}
	for p, i in ps {
		// Horizontally scissored text (except intentional horizontal-scroll strips/fields).
		// Fail even if text ends with "…" because the ellipsis itself was scissored off.
		if p.text != "" && !p.hscroll {
			if cl, has_clip := p.clip.?; has_clip {
				if p.raw_box.x0 < cl.x0 - 0.5 || p.raw_box.x1 > cl.x1 + 0.5 {
					append(&bad, fmt.tprintf("%s: %q is horizontally scissored (raw %.0f..%.0f, clip %.0f..%.0f)", where_, p.text, p.raw_box.x0, p.raw_box.x1, cl.x0, cl.x1))
				}
			}
			// Blank/vanished primary label clipped down to bare "…" outside an explicit overflow/more button.
			if strings.trim_space(p.text) == "…" && !is_ellipsis_control(p.box) {
				append(&bad, fmt.tprintf("%s: primary label vanished to bare ellipsis at (%.0f, %.0f)", where_, p.box.x0, p.box.y0))
			}
		}
		// overlaps between pieces drawn on the same layer
		for q in ps[i + 1:] {
			if p.z != q.z do continue
			m := meet(p.box, q.box)
			if !empty(m) && m.x1 - m.x0 > 1 && m.y1 - m.y0 > 1 {
				append(&bad, fmt.tprintf("%s: %s overlaps %s", where_, name(p), name(q)))
			}
		}
		// inside its row, button or column (in a list: where it shows)
		// inside every row, button, bar and column that holds its start (in a list: where it shows)
		x, y := p.box.x0 + 0.5, (p.box.y0 + p.box.y1) / 2
		for c0 in (p.z >= 8 ? over[:] : base[:]) {
			if x < c0.x0 || x > c0.x1 || y < c0.y0 || y > c0.y1 do continue
			c := c0
			if cl, in_list := p.clip.?; in_list do c = meet(c, cl)
			if !inside_box(p.box, c) {
				append(&bad, fmt.tprintf("%s: %s leaves its container (%.0f..%.0f, container %.0f..%.0f)", where_, name(p), p.box.x0, p.box.x1, c.x0, c.x1))
				break
			}
		}
	}
	// Audit registered interactive hit-table ids: non-zero box, inside window horizontally,
	// and pane-scoped hits must not bleed under left/right columns.
	if within == "" {
		sb_d := clay.GetElementData(clay.ID("sidebar"))
		rb_d := clay.GetElementData(clay.ID("right"))
		sb_x1 := sb_d.found && state.layout.left_open ? sb_d.boundingBox.x + sb_d.boundingBox.width : 0
		rb_x0 := rb_d.found && right_column_shown() ? rb_d.boundingBox.x : w
		for e in ui_hits {
			d := clay.GetElementData(e.id)
			if !d.found || d.boundingBox.width <= 0.5 || d.boundingBox.height <= 0.5 {
				append(&bad, fmt.tprintf("%s: registered hit %v has empty or missing box", where_, e.hit))
				continue
			}
			eb := box_of(d.boundingBox)
			if eb.x0 < -0.5 || eb.x1 > w + 0.5 {
				append(&bad, fmt.tprintf("%s: registered hit %v leaves window horizontally (%.0f..%.0f of %.0f)", where_, e.hit, eb.x0, eb.x1, w))
			}
			if e.pane_id != 0 {
				if sb_x1 > 0 && eb.x0 < sb_x1 - 1.0 {
					append(&bad, fmt.tprintf("%s: pane hit %v bleeds into left sidebar (%.0f < %.0f)", where_, e.hit, eb.x0, sb_x1))
				}
				if rb_x0 < w && eb.x1 > rb_x0 + 1.0 {
					append(&bad, fmt.tprintf("%s: pane hit %v bleeds into right sidebar (%.0f > %.0f)", where_, e.hit, eb.x1, rb_x0))
				}
			}
		}
	}
	// the settings popover (and the bell's): opaque, and nothing in the right
	// column beneath it peeks out beside it (over the centre it covers like any menu)
	for pop_name in ([]string{"settings_pop", "bell_pop"}) {
		d := clay.GetElementData(clay.ID(pop_name))
		if !d.found do continue
		pop := box_of(d.boundingBox)
		right: Box
		if r := clay.GetElementData(clay.ID("right")); r.found && right_column_shown() do right = box_of(r.boundingBox)
		for i in 0 ..< cmds.length {
			cmd := &cmds.internalArray[i]
			if cmd.id == clay.ID(pop_name).id && cmd.commandType == .Rectangle && cmd.renderData.rectangle.backgroundColor.a < 255 {
				append(&bad, fmt.tprintf("%s: %s is not opaque", where_, pop_name))
			}
		}
		for p in ps {
			if p.z >= 8 || p.box.x0 < right.x0 || right.x1 == 0 do continue // the popover's own content; outside the right column
			m := meet(p.box, pop)
			if !empty(m) && !inside_box(p.box, pop) do append(&bad, fmt.tprintf("%s: %s peeks out from under %s", where_, name(p), pop_name))
		}
	}
	return bad
}

// Fonts and Clay once, at 1x, without a window (layout only, no drawing).
audit_ui :: proc() -> bool {
	@(static) ready: bool
	if ready do return true
	core.app_context = context // text measuring (Clay's callback) runs in it
	app.dpi = 1
	font.size = ATLAS_MIN
	font.pixels = make([]u8, ATLAS_MIN * ATLAS_MIN * 4)
	if !fonts_apply(theme_font_config(theme()), 1) do return false
	if ui_memory == nil do ui_init()
	ready = true
	return true
}

@(private = "file")
AU_Cleanup :: struct {
	saved_root:    string,
	saved_replica: bool,
	saved_win:     core.Window_Hooks,
}

// Composable LIFO fixture: registers temp_allocator cleanup FIRST (runs last), resets DPI/fonts/
// Clay/overlays/editors/sessions cleanly so every audit test is order-independent and leak-free.
@(private = "file")
au_begin :: proc(t: ^testing.T, data_dir := "") -> (alloc: runtime.Allocator, ok: bool) {
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
	heap := runtime.heap_allocator()
	context.allocator = heap
	if !testing.expect(t, audit_ui(), "fonts") do return heap, false
	cl := new(AU_Cleanup, heap)
	cl.saved_root = core.home_root
	cl.saved_replica = core.replica_process
	cl.saved_win = core.window
	_ = tk_window_reset()
	state.layout.left_open = true
	state.layout.right_open = true
	menu = {}
	core.home_root = data_dir
	core.tk_env(t, "SHELL", "/bin/sh")
	core.tk_env(t, "DECKHAND_CMD", "sleep 30")
	testing.cleanup(t, proc(raw: rawptr) {
		heap := runtime.heap_allocator()
		context.allocator = heap
		c := (^AU_Cleanup)(raw)
		for _, ed in editors do if ed != nil do editor_free(ed)
		clear(&editors)
		for _, x in core.terms do core.reader_stop_and_close(x)
		if picker_open() do picker_close()
		picker_destroy()
		if menu.open do menu_close()
		toast_clear()
		panel_prompt_close()
		jobs_ui_set("", false)
		files_cancel_edit()
		if job_sheet_open() do _, _ = job_sheet_apply(core.Job_Sheet{open = false}, {kind = .UI})
		if action_item_open() do action_item_close(save_draft = false)
		delete(mod_prompt_ui.field.buf)
		delete(mod_prompt_ui.filter.buf)
		mod_prompt_ui = {}
		setup_ui.edit = SETUP_EDIT_NONE
		setup_ui.step = 0
		setup_ui.acct_show = false
		spage.on = false
		spage.edit.kind = .None
		upage.on = false
		upage.period = .Today
		atlas_page_cleanup()
		atlas_page.tab = .Chat
		atlas_page.mem_mode = .Browse
		atlas_page.inbox_selected = 0
		atlas_page.inbox_expanded = -1
		tf_set(&atlas_page.sr_field, "")
		ui_hover = nil
		core.notice_test_now = {}
		core.replica_process = c.saved_replica
		core.window = c.saved_win
		core.home_root = c.saved_root
		state.usage = nil
		state.usage_subagents = {}
		state.home_open = false
		state.focus_widget = ""
		state.live = {}
		state.reload = {}
		clear(&state.jobs)
		clear(&state.mod_bars)
		clear(&state.mod_panels)
		clear(&state.pending_confirmations)
		clear(&state.settings.claude_accounts)
		state.settings.text_size = .Default
		state.settings.theme = .Graphite
		state.settings.appearance = .Dark
		app.dpi = 1
		fonts_apply(theme_font_config(theme()), 1)
		_ = tk_window_reset()
		free(c, heap)
	}, cl)
	return heap, true
}

@(private = "file")
au_report :: proc(t: ^testing.T, bad: []string, problems: ^int, cap_n := 80, loc := #caller_location) {
	for b in bad {
		problems^ += 1
		if problems^ <= cap_n do testing.expectf(t, false, "%v text: %s", state.settings.text_size, b, loc = loc)
	}
}

@(private = "file")
au_expect_el :: proc(t: ^testing.T, id: clay.ElementId, label: string, loc := #caller_location) {
	d := clay.GetElementData(id)
	testing.expectf(t, d.found && d.boundingBox.width > 0.5 && d.boundingBox.height > 0.5, "%s: expected non-zero box (found=%v w=%.1f h=%.1f)", label, d.found, d.boundingBox.width, d.boundingBox.height, loc = loc)
}

@(private = "file")
au_has_text :: proc(cmds: clay.ClayArray(clay.RenderCommand), needle: string) -> bool {
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType != .Text do continue
		if strings.contains(string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length]), needle) do return true
	}
	return false
}

@(private = "file")
au_session :: proc(home, cwd, id, title: string, minute: int) {
	name, _ := strings.replace_all(strings.trim_prefix(cwd, "/"), "/", "-", context.temp_allocator)
	dir := fmt.tprintf("%s/.pi/agent/sessions/--%s--", home, name)
	os.make_directory_all(dir)
	os.make_directory_all(cwd)
	path := fmt.tprintf("%s/2026-10-30T10-%02d-00-000Z_%s.jsonl", dir, minute, id)
	text := fmt.tprintf(`{{"type":"session","version":3,"id":"%s","cwd":"%s"}}`+"\n", id, cwd)
	if title != "" do text = fmt.tprintf(`%s{{"type":"message","message":{{"role":"user","content":"%s"}}}}`+"\n", text, title)
	_ = os.write_entire_file(path, transmute([]u8)text)
}

// The full chrome sweep in four parts (every fourth width/look/appearance) so tests/unit.py runs
// them in parallel (`ALONE`): together they cover the entire matrix.
@(private = "file")
LAYOUT_PARTS :: 4
@(test)
layout_no_overlap_1 :: proc(t: ^testing.T) {layout_no_overlap(t, 0)}
@(test)
layout_no_overlap_2 :: proc(t: ^testing.T) {layout_no_overlap(t, 1)}
@(test)
layout_no_overlap_3 :: proc(t: ^testing.T) {layout_no_overlap(t, 2)}
@(test)
layout_no_overlap_4 :: proc(t: ^testing.T) {layout_no_overlap(t, 3)}

@(private = "file")
layout_no_overlap :: proc(t: ^testing.T, part: int) {
	root := core.tk_dir(t, "pd-audit")
	buf: [posix.PATH_MAX]u8
	if r := posix.realpath(strings.clone_to_cstring(root, context.temp_allocator), raw_data(buf[:])); r != nil do root = strings.clone(string(r), context.temp_allocator)
	home := fmt.tprintf("%s/home", root)
	core.tk_env(t, "HOME", home)
	core.tk_env(t, "GIT_CONFIG_NOSYSTEM", "1")
	core.tk_env_unset(t, "PI_CODING_AGENT_DIR")
	core.tk_env_unset(t, "XDG_CONFIG_HOME")
	alloc, ok := au_begin(t, fmt.tprintf("%s/data", root))
	if !ok do return
	context.allocator = alloc

	alpha := fmt.tprintf("%s/code/recipe-box", home)
	long := fmt.tprintf("%s/code/garden-planner-with-a-rather-long-folder-name-that-keeps-going", home)
	chats := fmt.tprintf("%s/Chats", home)
	au_session(home, alpha, "r1", "Import recipes from a CSV export", 1)
	au_session(home, alpha, "r2", "Why does the search index miss accents in titles and ingredient names and units?", 2)
	au_session(home, alpha, "r3", "", 3)
	for i in 4 ..< 14 do au_session(home, alpha, fmt.tprintf("r%d", i), fmt.tprintf("Session number %d with a fairly long title", i), i)
	au_session(home, alpha, "r14", strings.repeat("Averyveryverylongtitlewithoutanyspaces", 8, context.temp_allocator), 14)
	au_session(home, long, "g1", "Frost dates per planting zone", 5)
	au_session(home, chats, "c1", "What is the difference between a mutex and a semaphore, in practice?", 6)
	au_session(home, chats, "c2", "", 7)
	_ = os.write_entire_file(fmt.tprintf("%s/main.c", alpha), transmute([]u8)string("int main(void) {\n    return 0;\n}\n"))

	au_git :: proc(dir: string, args: ..string) {
		full := make([dynamic]string, context.temp_allocator)
		append(&full, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main")
		append(&full, ..args)
		core.git_run(dir, ..full[:])
	}
	au_git(alpha, "init", "-q")
	au_git(alpha, "add", "main.c")
	au_git(alpha, "commit", "-qm", "init")
	au_git(alpha, "branch", "-M", "main")
	wt_long := fmt.tprintf("%s/code/recipe-box-worktrees/import-recipes-from-a-csv-export-with-a-long-branch-name", home)
	au_git(alpha, "worktree", "add", "-q", "-b", "import-recipes-from-a-csv-export-with-a-long-branch-name", wt_long)
	_ = os.write_entire_file(fmt.tprintf("%s/main.c", wt_long), transmute([]u8)string("int main(void) { return 1; }\n"))
	au_git(alpha, "worktree", "add", "-q", "-b", "fix", fmt.tprintf("%s/code/recipe-box-fix", home))
	au_git(alpha, "worktree", "add", "-q", "--detach", fmt.tprintf("%s/code/recipe-box-detached", home), "HEAD")
	au_git(alpha, "branch", "search-accents-in-titles-and-ingredient-names-and-units")
	au_git(alpha, "branch", "topic")

	os.make_directory_all(fmt.tprintf("%s/.pi/agent/prompts", home))
	os.make_directory_all(fmt.tprintf("%s/.pi/agent/skills/a-skill-with-a-rather-long-name-that-keeps-going-on", home))
	os.make_directory_all(fmt.tprintf("%s/.pi/agent/extensions/an-extension-with-a-long-folder-name", home))
	_ = os.write_entire_file(fmt.tprintf("%s/.pi/agent/extensions/an-extension-with-a-long-folder-name/config.json", home), transmute([]u8)string("{}"))
	_ = os.write_entire_file(fmt.tprintf("%s/.pi/agent/skills/a-skill-with-a-rather-long-name-that-keeps-going-on/SKILL.md", home), transmute([]u8)string("# s"))
	_ = os.write_entire_file(fmt.tprintf("%s/.pi/agent/APPEND_SYSTEM.md", home), transmute([]u8)string("x"))
	for f in ([]string{"settings.json", "models.json", "keybindings.json", "mcp.json", "AGENTS.md", "SYSTEM.md"}) do _ = os.write_entire_file(fmt.tprintf("%s/.pi/agent/%s", home, f), transmute([]u8)string("{}"))

	core.rescan_now()
	pa, pl: u64
	for p in state.projects {
		if p.cwd == alpha do pa = p.id
		if p.cwd == long do pl = p.id
	}
	c := core.chats_project()
	if !testing.expect(t, pa != 0 && pl != 0 && c != nil, "projects and Chats scanned") do return
	ui := core.Caller{kind = .UI}
	core.run_command(core.Select_Project{pa}, ui)
	core.run_command(core.Open_Session_Cmd{project_id = pl, pi_session_id = "g1"}, ui)
	core.run_command(core.Open_Session_Cmd{project_id = c.id, pi_session_id = "c1"}, ui)
	core.run_command(core.New_Chat{project_id = pa}, ui)
	core.run_command(core.Open_Session_Cmd{project_id = pa, pi_session_id = "r2"}, ui)
	core.run_command(core.New_Shell_Tab{session = core.cur().id}, ui)
	if wr := core.wt_repo_for(alpha); wr != nil {
		for _ in 0 ..< 1000 {
			core.inbox_drain()
			if wr.loaded && !wr.loading do break
			time.sleep(10 * time.Millisecond)
		}
		testing.expect(t, len(wr.checkouts) == 4, "worktrees scanned")
	}

	_ = os.write_entire_file(fmt.tprintf("%s/added-in-the-branch.c", wt_long), transmute([]u8)string("int x;\n"))
	au_git(wt_long, "add", "added-in-the-branch.c")
	au_git(wt_long, "commit", "-qm", "branch work")
	os.make_directory_all(fmt.tprintf("%s/src/importers/csv-with-a-rather-long-folder-name", wt_long))
	_ = os.write_entire_file(fmt.tprintf("%s/src/importers/csv-with-a-rather-long-folder-name/parse-the-recipe-rows-and-units.c", wt_long), transmute([]u8)string("int y;\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/staged.c", wt_long), transmute([]u8)string("int z;\n"))
	au_git(wt_long, "add", "staged.c")
	ch_session := open_session_of(pl, "g1")
	r := core.run_command(core.Changes_Open{session = ch_session, path = wt_long}, ui)
	testing.expect(t, r.ok, r.error)
	ch_tab := r.created_id
	if cr := core.changes_repo(wt_long); cr != nil {
		for _ in 0 ..< 1000 {
			core.changes_ask(cr)
			core.changes_tick()
			core.inbox_drain()
			if v := core.changes_view(ch_tab); cr.loaded && !cr.loading && v != nil && !v.diff_loading do break
			time.sleep(10 * time.Millisecond)
		}
		testing.expect(t, cr.loaded && len(cr.files) >= 4, "changes scanned")
	}
	if v := core.changes_view(ch_tab); v != nil {
		v.notice = strings.clone("git commit failed: pre-commit: lint found 3 problems in src/importers/csv-with-a-rather-long-folder-name/parse.c and more")
		v.notice_err = true
		v.diff_lines = 12000
	}
	md_file := fmt.tprintf("%s/NOTES.md", alpha)
	_ = os.write_entire_file(md_file, transmute([]u8)string(MD_AUDIT_DOC))
	r = core.run_command(core.Markdown_Open{path = md_file, session = ch_session}, ui)
	testing.expect(t, r.ok, r.error)
	md_tab := r.created_id
	core.run_command(core.Focus_Session{session = open_session_of(pa, "r2")}, ui)
	testing.expect(t, core.run_command(core.Open_File{path = fmt.tprintf("%s/main.c", alpha)}, ui).ok)
	testing.expect(t, core.run_command(core.Set_Home{open = true}, ui).ok)
	core.run_command(core.Set_Home{open = false}, ui)
	state.focus_widget = ""
	core.run_command(core.Set_Agent_Model{model = "opencode-go/muse-spark-1.2-contributor-with-a-rather-long-model-id"}, ui)
	for d in ([]string{"skills", "skills/a-skill-with-a-rather-long-name-that-keeps-going-on", "extensions"}) {
		testing.expect(t, core.run_command(core.Files_Expand{path = fmt.tprintf("%s/.pi/agent/%s", home, d), expanded = true}, ui).ok)
	}

	if rs := core.find_session(open_session_of(pa, "r2")); rs != nil {
		for &tb in rs.tabs do if _, is := tb.kind.(core.Shell_Tab); is {
			tb.prog = {state = .Blocked, kind = .Permission, progress = -1, app = strings.clone("claude-code"), msg = strings.clone("Apply these edits to every file under src/importers and the folders with long names?")}
			tb.status_key = core.status_key(core.tab_status_view(tb))
			tb.status_since = time.time_add(time.now(), -3 * time.Minute)
		}
	}
	if gs := core.find_session(open_session_of(pl, "g1")); gs != nil {
		gs.tabs[0].prog = {state = .Working, progress = 40}
		gs.tabs[0].status_key = core.status_key(core.tab_status_view(gs.tabs[0]))
		gs.tabs[0].status_since = time.time_add(time.now(), -75 * time.Minute)
		core.notice_test_now = time.now()
		for k in ([]core.Notice_Kind{.Error, .Exited, .Waiting, .Finished}) {
			core.notice_test_now._nsec += i64(11 * time.Second)
			core.notify_session(gs, &gs.tabs[0], k)
		}
		for st in core.Job_Status {
			core.run_command(core.Notify_Post{job = {job_id = fmt.tprintf("nightly-%v", st), title = "Nightly dependency audit across every project with a long name", status = st, summary = "3 advisories, 1 needs a decision about the lockfile and the pinned versions", run_dir = "/tmp/x"}})
			core.inbox_drain()
		}
		state.notices.items[0].at._nsec -= i64(36 * time.Hour)
		state.notices.items[1].read = true
		core.notice_test_now = {}
	}
	testing.expect(t, core.notices_unread() >= 6, "bell entries for the audit")

	state.settings.home_dir = strings.clone(fmt.tprintf("%s/notes-in-a-folder-with-a-long-name", root))
	os.make_directory_all(fmt.tprintf("%s/memory", state.settings.home_dir))
	os.make_directory_all(fmt.tprintf("%s/memory-elsewhere-with-a-long-name", root))
	state.settings.folders[.Memory] = strings.clone(fmt.tprintf("%s/memory-elsewhere-with-a-long-name", root))
	state.home_dir_prev = strings.clone(fmt.tprintf("%s/memory", state.settings.home_dir))
	core.settings_gen += 1
	state.settings.jobs_paused = true
	mk :: proc(id, name, project: string) -> core.Job_Row {
		return core.Job_Row{id = id, name = name, project = project, schedule = "0 7 * * 1-5", path = "/tmp/pd-audit-notes/jobs/x.md", enabled = true}
	}
	j1 := mk("a1", "Morning triage of every open pull request across all of my repositories", "pi-kit")
	j1.last_status, j1.last_headline, j1.unread, j1.last_run, j1.next_due = "ok", "3 PRs wait on you (oldest: pi-kit#9) and a very long headline that keeps on going", 2, "20261101T070000Z-1", core.jobs_now() + 3600
	append(&j1.recent, "- 2026-11-01 07:00 ✅ ok 1m12s $0.08 — 3 PRs wait on you (oldest: pi-kit#9) with more text · [run](file:///x/summary.md)", "- 2026-10-31 07:00 ⏭ skipped (asleep) ×3")
	append(&j1.needs_you, "blocked: bash `git push origin main --force-with-lease` in ~/workspace/pi-kit")
	j2 := mk("b2", "Heartbeat", ""); append(&j2.warnings, "runs more often than every 30 minutes (cost)")
	j3 := mk("c3", "broken", ""); j3.err = "frontmatter line 4: indented lines are not supported (flat key: value only)"
	j4 := mk("d4", "Paused one", ""); j4.paused, j4.paused_why = true, "3 failures in a row"
	append(&state.jobs, j1, j2, j3, j4)
	state.jobs_unread = 2

	problems := 0
	widths, sizes := AUDIT_WIDTHS, TEXT_SIZE_ORDER
	combo := 0
	for run in 0 ..< len(core.Text_Size) * len(widths) {
		w := widths[run % len(widths)]
		if size := sizes[run / len(widths)]; size != state.settings.text_size {
			state.settings.text_size = size
			fonts_apply(theme_font_config(theme()), 1)
		}
		for look in core.Theme_Id {
			for light in ([]bool{false, true}) {
				if state.settings.text_size != .Default && (look != .Graphite || light) do continue
				combo += 1
				if (combo - 1) % LAYOUT_PARTS != part do continue
				state.settings.theme = look
				state.settings.appearance = light ? .Light : .Dark
				for cols in 0 ..< 4 {
					state.layout.left_open = cols & 1 == 0
					state.layout.right_open = cols & 2 == 0
					pfx := fmt.tprintf("w=%.0f %v %s cols=%d", w, look, light ? "light" : "dark", cols)
					for tab in core.Left_Tab {
						state.layout.left_tab = tab
						au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s %v", pfx, tab), w)[:], &problems, 400)
						if tab == .Jobs && state.layout.left_open {
							for open in ([]string{"a1", "b2"}) {
								jobs_ui_set(open, open == "b2")
								au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s Jobs open %s", pfx, open), w)[:], &problems, 400)
							}
							jobs_ui_set("", false)
							menu_open(Menu_Job{id = "a1"}, {w - 40, 40})
							au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s job menu", pfx), w)[:], &problems, 400)
							menu_close()
						}
					}
					if state.layout.left_open {
						first_open := core.sidebar_open()[0].id
						for h in ([]Hit{Hit_Open_Row(first_open), Hit_Project(pl), Hit_Project(pa), Hit_Session("r2"), Hit_Chat("c1")}) {
							ui_hover = h
							au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s hover %v", pfx, h), w)[:], &problems, 400)
						}
						ui_hover = nil
					}
					for target in ([]Menu_Target{Menu_New{}, Menu_Project(pl), Menu_Sort(.Projects)}) {
						menu_open(target, {w - 40, 40})
						au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s menu %v", pfx, target), w)[:], &problems, 400)
						menu_close()
					}
					// Fleet pill + empty centre summary
					{
						prev := state.current_session
						for hv in ([]Hit{Hit_Button(.Fleet), nil, Hit_Fleet_Row(open_session_of(pl, "g1"))}) {
							if hv == nil do state.current_session = 0
							ui_hover = hv
							au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s fleet %v", pfx, hv), w)[:], &problems, 400)
						}
						testing.expectf(t, clay.GetElementData(clay.ID("fleetrow", 1)).found && clay.GetElementData(clay.ID("fleetpill")).found, "%s: fleet rows & pill", pfx)
						ui_hover = nil
						state.current_session = prev
					}
					// Unified Atlas session (idle & working)
					prev_atlas_cur := state.current_session
					_ = core.run_command(core.Set_Home{open = true}, ui)
					state.settings.reduce_motion = true
					for working in ([]bool{false, true}) {
						if ht := core.home_tab(); ht != nil do ht.agent = working ? .Working : .Idle
						au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s atlas working=%v", pfx, working), w)[:], &problems, 400)
					}
					_, _, _, _, shown := ui_terminal_rect()
					testing.expectf(t, shown, "w=%.0f: Atlas Chat terminal rect", w)
					if ht := core.home_tab(); ht != nil do ht.agent = .Idle
					_ = core.run_command(core.Set_Home{open = false}, ui)
					if state.current_session == 0 do state.current_session = prev_atlas_cur
					_ = ui_layout(w, AUDIT_H)
					state.settings.reduce_motion = false
					// Files checkout switcher & worktree menu
					if state.layout.left_open {
						state.layout.left_tab = .Files
						_ = ui_layout(w, AUDIT_H)
						wt_menu_toggle()
						for hv in ([]Hit{nil, Hit_Files{what = .Switcher}, Hit_Picker{what = .Row, index = 1}, Hit_Picker{what = .Row_More, index = 1}, Hit_Picker{what = .Row, index = 6}}) {
							ui_hover = hv
							au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s switcher %v", pfx, hv), w)[:], &problems, 400)
						}
						ui_hover = nil
						testing.expect(t, clay.GetElementData(clay.ID("wtrow", 5)).found, "switcher lists branches")
						wt_menu_close()
						menu_open(Menu_Worktree{path = alpha, branch = "main"}, {40, 160})
						au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s worktree menu", pfx), w)[:], &problems, 400)
						menu_close()
					}
					// Changes & Markdown tabs in g1's session
					if cs := core.find_session(ch_session); cs != nil {
						prev := state.current_session
						state.current_session = cs.id
						if ch_tab != 0 {
							cs.active_tab = ch_tab
							for hv in ([]Hit{nil, Hit_Changes{what = .Row, index = 2}, Hit_Changes{what = .Tool, index = int(Changes_Tool.Stage)}, Hit_Changes{what = .Tool, index = int(Changes_Tool.Discard)}, Hit_Changes{what = .Button}}) {
								ui_hover = hv
								_ = ui_layout(w, AUDIT_H)
								au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s changes %v", pfx, hv), w)[:], &problems, 400)
							}
							state.focus_widget = "changes_message"
							au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s changes message", pfx), w)[:], &problems, 400)
							state.focus_widget = ""
							ui_hover = nil
						}
						if md_tab != 0 {
							cs.active_tab = md_tab
							for source in ([]bool{false, true}) {
								core.run_command(core.Markdown_Set_View{tab_id = md_tab, source = source}, ui)
								au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s markdown src=%v", pfx, source), w)[:], &problems, 400)
							}
							core.run_command(core.Markdown_Set_View{tab_id = md_tab, source = false}, ui)
						}
						state.current_session = prev
					}
					// Settings popover
					state.layout.left_tab = .Sessions
					state.focus_widget = "settings"
					_ = ui_layout(w, AUDIT_H)
					au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s settings", pfx), w)[:], &problems, 400)
					state.focus_widget = ""
					// First-run setup sheet (every step, both variants, hovers)
					if cols == 0 {
						setup_begin()
						delete(setup_ui.detected)
						setup_ui.detected = strings.clone("/Users/someone/Documents/notes/agents-with-a-rather-long-folder-name/and-deeper")
						delete(setup_ui.why)
						setup_ui.why = strings.clone("named in ~/.pi/agent/AGENTS.md; it has a sessions/ folder")
						state.focus_widget = "setup"
						for d, k in ([]string{"/Users/someone/.claude", "/Users/someone/.claude-work", "/Volumes/External/a-very-long-folder-name-for-claude/config-of-the-team"}) {
							append(&setup_ui.accounts, core.Setup_Account{dir = strings.clone(d), label = strings.clone(k == 2 ? "A rather long account name for here" : core.claude_account_label_of(d, .Claude)), orig_label = strings.clone(""), keep = k != 1, fixed = k == 0, hand = k == 2, marked = k != 2})
						}
						setup_ui.acct_show = true
						setup_ui.acct_default = 2
						delete(setup_ui.acct_msg)
						setup_ui.acct_msg = strings.clone("It has no Claude Code files yet (.claude.json, .credentials.json): added anyway; Claude Code makes them when you sign in there.")
						for step in 0 ..< setup_steps() {
							setup_ui.step = step
							for variant in 0 ..< 2 {
								setup_ui.main = variant == 0 ? .Detected : .Other
								delete(setup_ui.other)
								setup_ui.other = strings.clone(variant == 0 ? "" : "/Volumes/External/a-very-long-folder-name-for-all-of-my-notes-and-more")
								setup_ui.separate = variant == 1
								for hv in ([]Hit{nil, Hit_Setup{what = .Option, index = 1}, Hit_Setup{what = .Next}}) {
									ui_hover = hv
									au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s setup s=%d v=%d %v", pfx, step + 1, variant, hv), w)[:], &problems, 400)
									testing.expectf(t, clay.GetElementData(clay.ID("setupbtn", u32(Setup_Hit_Kind.Next))).found, "w=%.0f: setup Next/Done", w)
								}
							}
						}
						ui_hover = nil
						state.focus_widget = ""
						setup_ui.acct_show = false
					}
					// Bell popover
					state.focus_widget = "notifications"
					_ = ui_layout(w, AUDIT_H)
					for hv in ([]Hit{nil, Hit_Bell{what = .Row, id = state.notices.items[2].id}, Hit_Bell{what = .Mark_All}}) {
						ui_hover = hv
						au_report(t, audit(ui_layout(w, AUDIT_H), fmt.tprintf("%s bell %v", pfx, hv), w)[:], &problems, 400)
						testing.expectf(t, clay.GetElementData(clay.ID("bellrow", 6)).found, "w=%.0f: bell entries", w)
					}
					ui_hover = nil
					state.focus_widget = ""
				}
			}
		}
	}
	testing.expectf(t, problems == 0, "%d layout problems", problems)
}

@(private = "file")
MD_AUDIT_DOC :: "# A heading long enough to wrap across more than one line at the narrowest widths we lay out\n\n" +
	"Body text with *emphasis*, **strong**, ~~struck~~, `code spans`, a [link](https://example.com), an autolink www.example.com and an ![image of a bowl of soup](soup.png). " +
	"A very long word: Averyveryverylongwordwithoutanyspacesthatmustbecutbetweencharacters. Glued runs: a built-in assistant, **Atlas**, in a drawer; [x](#y), `z`; (**bold**).\n\n" +
	"- [ ] an open task\n- [x] a done task\n  1. nested ordered with a long line of text that wraps at narrow widths and keeps going\n  2. second\n     - deeper\n       - deeper still with `code`\n\n" +
	"> A quote with a [link inside](#a-heading) and enough text to wrap onto a second line at most widths.\n>\n> > A nested quote.\n\n" +
	"| Name | Minutes | A long header for a column that has long notes | Right |\n|:-----|:-:|---|--:|\n| Soup | 30 | *hot*, with a long note that wraps inside its cell at narrow widths | 1 |\n| Salad | 5 | `cold` | 22 |\n| Averyveryverylongcellwithoutspaces | 1 | x | 333 |\n\n" +
	"```go\nfunc main() {\n\tfmt.Println(\"a long line of code that goes on and on past the right edge of the pane at narrow widths\")\n}\n```\n\n" +
	"```mermaid\ngraph TD\n  A --> B\n```\n\n    indented code\n\n<div>an html block</div>\n\n---\n\n###### A small heading\n\nThe end.\n"

@(private = "file")
MD_GUIDE :: #load("../docs/GUIDE.md", string)

// Preview layout (md_draw, not Clay): across pane widths, text sizes & 1x/2x, no overlaps, stays
// inside pane, shaped run widths match, and glued punctuation never starts a line alone.
@(test)
markdown_preview_audit :: proc(t: ^testing.T) {
	alloc, ok := au_begin(t)
	if !ok do return
	context.allocator = alloc
	problems := 0
	bad :: proc(t: ^testing.T, problems: ^int, format: string, args: ..any) {
		problems^ += 1
		if problems^ <= 60 do testing.expectf(t, false, format, ..args)
	}
	for text in ([]string{MD_AUDIT_DOC, MD_GUIDE}) {
		v := new(Md_View)
		v.doc = md_parse(text)
		defer { md_free(v.doc); lay_free(&v.lay); free(v) }
		for size in core.Text_Size do for dpi in ([]f32{1, 2}) {
			state.settings.text_size = size
			app.dpi = dpi
			fonts_apply(theme_font_config(theme()), dpi)
			for pane in ([]f32{320, 480, 700, 1000, 1400}) {
				w := pane * dpi
				md_layout(v, w)
				where_ := fmt.tprintf("%v %vx pane=%v", size, dpi, pane)
				ps := v.lay.pieces[:]
				line_x0: map[f32]f32
				defer delete(line_x0)
				for p in ps do if p.kind == .Text {
					if p.x < -0.5 || p.x + p.w > w + 0.5 do bad(t, &problems, "%s: %q outside pane (%.1f..%.1f of %.1f)", where_, p.text, p.x, p.x + p.w, w)
					if !(p.font == .Mono && p.scale == 1 && !p.code) {
						real := md_measure(p.text, {font = p.font, bold = p.bold, italic = p.italic, scale = p.scale})
						if abs(real - p.w) > 0.5 && p.find >= 0 do bad(t, &problems, "%s: %q is %.1f wide, run %.1f", where_, p.text, p.w, real)
					}
					if x, has := line_x0[p.y]; !has || p.x < x do line_x0[p.y] = p.x
				}
				for p, i in ps do if p.kind == .Text && p.find >= 0 && !p.code && p.font != .Mono && len(p.text) > 0 && strings.index_byte(",.;)", p.text[0]) >= 0 {
					if line_x0[p.y] != p.x || p.x <= 0 do continue
					k := i - 1
					for k >= 0 && (ps[k].kind != .Text || ps[k].y >= p.y) do k -= 1
					if k >= 0 && line_x0[ps[k].y] == ps[k].x do continue
					bad(t, &problems, "%s: line starts with %q (after %q)", where_, p.text, k >= 0 ? ps[k].text : "")
				}
				for a, i in ps do if a.kind == .Text {
					for j := i + 1; j < len(ps) && ps[j].y < a.y + a.h - 0.5; j += 1 {
						b := ps[j]
						if b.kind != .Text do continue
						if b.x < a.x + a.w - 0.5 && a.x < b.x + b.w - 0.5 && b.y < a.y + a.h - 0.5 && a.y < b.y + b.h - 0.5 {
							bad(t, &problems, "%s: %q overlaps %q", where_, a.text, b.text)
						}
					}
				}
			}
		}
	}
}

// TIMING: linear-time layout on pathological 16 KB and 200 KB words, code spans, URLs, links.
@(test)
markdown_layout_pathological :: proc(t: ^testing.T) {
	alloc, ok := au_begin(t)
	if !ok do return
	context.allocator = alloc
	rep :: proc(s: string, n: int) -> string {return strings.repeat(s, n, context.temp_allocator)}
	cases :: proc(k: int) -> [4][2]string {
		return {
			{"a word", rep("abcdefghij", k)},
			{"a code span", strings.concatenate({"`", rep("x=1;", k * 10 / 4), "`"}, context.temp_allocator)},
			{"a URL", strings.concatenate({"https://example.com/", rep("a1b2c3d4e5", k)}, context.temp_allocator)},
			{"link text", strings.concatenate({"[", rep("q", k * 10), "](x.md)"}, context.temp_allocator)},
		}
	}
	run :: proc(t: ^testing.T, name, text: string, limit: time.Duration) -> (gate_ok, budget_ok: bool) {
		v := new(Md_View)
		v.doc = md_parse(text)
		t0 := core.thread_cpu_now()
		for w in ([]f32{700, 1300}) do md_layout(v, w)
		d := core.thread_cpu_since(t0)
		fmt.printfln("markdown layout: %s (%d KB) in %.1f ms", name, len(text) / 1000, f64(d) / f64(time.Millisecond))
		md_free(v.doc); lay_free(&v.lay); free(v)
		free_all(context.temp_allocator)
		return core.perf_expect(t, fmt.tprintf("markdown layout: %s (%d KB)", name, len(text) / 1000), d, limit), d <= limit
	}
	small_gate, small_budget := true, true
	for c in cases(1_600) {
		g, b := run(t, c[0], c[1], 50 * time.Millisecond)
		small_gate &= g; small_budget &= b
	}
	if !small_gate do return
	big := cases(20_000)
	n := len(big)
	if !small_budget {
		fmt.printfln("PERF OVER BUDGET markdown layout: a 16 KB case was over budget: only one 200 KB case runs")
		n = 1
	}
	for c in big[:n] do run(t, c[0], c[1], time.Second)
}

// TIMING: linear-time layout on 1 MB HTML block with unclosed '<'.
@(test)
markdown_html_pathological :: proc(t: ^testing.T) {
	alloc, ok := au_begin(t)
	if !ok do return
	context.allocator = alloc
	v := new(Md_View)
	v.doc = md_parse(strings.concatenate({"<div>\n", strings.repeat("<a ", 350_000, context.temp_allocator), "\n"}, context.temp_allocator))
	t0 := core.thread_cpu_now()
	md_layout(v, 700)
	d := core.thread_cpu_since(t0)
	fmt.printfln("markdown layout: an unclosed '<' in HTML, 1 MB, in %.1f ms", f64(d) / f64(time.Millisecond))
	core.perf_expect(t, "markdown_html_pathological: an unclosed '<' in HTML, 1 MB", d, time.Second)
	md_free(v.doc); lay_free(&v.lay); free(v)
}

// Consolidated chrome geometry laws: rename field visibility, confirm bar button containment &
// wrapping, short-window settings popover scrolling, error vs info toast wrapping, and editor
// changed-on-disk banner button containment.
@(test)
layout_bars_overlays_and_banners_audit :: proc(t: ^testing.T) {
	root := core.tk_dir(t, "pd-bars")
	alloc, ok := au_begin(t)
	if !ok do return
	context.allocator = alloc
	ui := core.Caller{kind = .UI}
	testing.expect(t, core.run_command(core.Add_Project{cwd = root}, ui).ok)

	// 1. Rename field always shows: normal, Projects folded, and filtered out.
	state.focus_widget = "rename_project"
	for tc in ([]struct{ label: string, folded: bool, filter: string }{
		{"row", false, ""},
		{"folded", true, ""},
		{"filtered", false, "zzzz"},
	}) {
		state.sidebar.folded[.Projects] = tc.folded
		core.run_command(core.Set_Filter{text = tc.filter}, ui)
		_ = ui_layout(1400, AUDIT_H)
		testing.expectf(t, clay.GetElementData(clay.ID("rename_field")).found, "rename_field shown (%s)", tc.label)
	}
	state.sidebar.folded[.Projects] = false
	core.run_command(core.Set_Filter{text = ""}, ui)
	state.focus_widget = ""

	// 2. Confirm bar keeps Cancel & Confirm inside bar & window, wraps <= CONFIRM_LINES, ellipsis on overflow.
	long_sum := "Reload 3 pi tabs? Background work that a reload would stop: ~/code/garden-planner-with-a-rather-long-folder-name-that-keeps-going (shell sh1: npm test -- --watch --coverage --reporter=verbose; shell sh2: cargo build --release; +4). Those tabs wait until it ends, then reload on their own. " +
		"Unsaved comments stay where they are and go with the next message typed into each pi tab, so nothing is lost by reloading now rather than later on."
	path_sum := fmt.tprintf("Delete %s?", strings.repeat("/averyveryverylongfoldernamewithoutanyspaces", 12, context.temp_allocator))
	for summary in ([]string{"Close this session?", long_sum, path_sum}) {
		clear(&state.pending_confirmations)
		append(&state.pending_confirmations, core.Pending_Confirmation{token = "tok", summary = summary, command = core.Quit{}, class = .App_Quit, caller = ui})
		for left_open in ([]bool{true, false}) {
			state.layout.left_open = left_open
			for w in ([]f32{WINDOW_MIN_W, 1280}) {
				cmds := ui_layout(w, AUDIT_H)
				bar := clay.GetElementData(clay.ID("confirm_bar"))
				if !testing.expectf(t, bar.found, "w=%v: no confirm_bar", w) do continue
				bb, win := box_of(bar.boundingBox), Box{0, 0, w, AUDIT_H}
				for btn in ([]string{"confirm_no", "confirm_yes"}) {
					d := clay.GetElementData(clay.ID(btn))
					b := box_of(d.boundingBox)
					testing.expectf(t, d.found && inside_box(b, win) && inside_box(b, bb), "w=%v left=%v: %s %v outside %v", w, left_open, btn, b, bb)
				}
				cancel := box_of(clay.GetElementData(clay.ID("confirm_no")).boundingBox)
				lines, last_txt := 0, ""
				for p in pieces(cmds) {
					mid := (p.box.y0 + p.box.y1) / 2
					if p.text == "" || p.text == "Cancel" || p.text == "Confirm" || p.text == "Esc" || p.text == "Enter" || mid < bb.y0 || mid > bb.y1 || p.box.x1 <= bb.x0 + 0.5 do continue
					testing.expectf(t, inside_box(p.box, bb) && p.box.x1 <= cancel.x0 + 0.5, "w=%v: %q outside bar or under Cancel", w, p.text)
					lines += 1; last_txt = p.text
				}
				testing.expectf(t, lines >= 1 && lines <= CONFIRM_LINES, "w=%v left=%v: %d lines", w, left_open, lines)
				if summary == long_sum && w == WINDOW_MIN_W do testing.expectf(t, strings.has_suffix(last_txt, "…"), "ellipsis: %q", last_txt)
				if summary == "Close this session?" do testing.expectf(t, abs(bar.boundingBox.height - px(BAR_H)) < 0.5, "short 1-line bar, got %v", bar.boundingBox.height)
			}
		}
	}
	clear(&state.pending_confirmations)
	state.layout.left_open = true

	// 3. Settings popover in short window (1280x600): inside window, group headers, keyboard scroll-into-view.
	state.focus_widget = "settings"
	_ = ui_layout(1280, 600); _ = ui_layout(1280, 600)
	pop, list := clay.GetElementData(clay.ID("settings_pop")), clay.GetElementData(clay.ID("settings_list"))
	if testing.expect(t, pop.found && list.found, "settings popover & list") {
		testing.expect(t, inside_box(box_of(pop.boundingBox), Box{0, 0, 1280, 600}), "popover inside 1280x600")
		for g in 0 ..< len(POP_GROUPS) do testing.expectf(t, clay.GetElementData(clay.ID("pop_head", u32(g))).found, "group header %d", g)
		popover.selected = int(Pop_Item.Settings_Files)
		_ = ui_layout(1280, 600); _ = ui_layout(1280, 600)
		row := clay.GetElementData(clay.ID("pop", u32(Pop_Item.Settings_Files)))
		list = clay.GetElementData(clay.ID("settings_list"))
		testing.expect(t, row.found && inside_box(box_of(row.boundingBox), box_of(list.boundingBox)), "last row scrolled into view")
	}
	state.focus_widget = ""

	// 4. Error toast wraps to 2 lines; info toast stays 1 line, both inside toast box & window.
	long_toast := "No coding agent is installed on that machine: Settings › Machines lists what it needs, and a little more so it is surely longer than one line of the toast"
	for err in ([]bool{true, false}) {
		toast_show(long_toast, err)
		cmds := ui_layout(WINDOW_MIN_W, AUDIT_H)
		d := clay.GetElementData(clay.ID("toast"))
		if !testing.expect(t, d.found, "toast drawn") do continue
		box, lines := box_of(d.boundingBox), 0
		for p in pieces(cmds) do if p.z == Z_TOAST && p.text != "" {
			lines += 1
			testing.expectf(t, inside_box(p.box, box), "err=%v: %q outside toast", err, p.text)
		}
		testing.expectf(t, lines == (err ? 2 : 1), "err=%v: %d lines", err, lines)
		testing.expect(t, inside_box(box, Box{0, 0, WINDOW_MIN_W, AUDIT_H}), "toast inside window")
	}
	toast_clear()

	// 5. Editor changed-on-disk banner keeps Compare/Keep/Reload inside banner & window for long filenames.
	core.run_command(core.New_Chat{project_id = state.selected_project}, ui)
	file := fmt.tprintf("%s/%s.txt", root, strings.repeat("a-file-with-a-long-name-", 8, context.temp_allocator))
	_ = os.write_entire_file(file, transmute([]u8)string("hello\n"))
	if testing.expect(t, core.run_command(core.Open_File{path = file}, ui).ok, "open long file") {
		if e := tab_editor(); testing.expect(t, e != nil, "editor tab") {
			e.disk_changed = true
			for w in ([]f32{WINDOW_MIN_W, 1280}) {
				_ = ui_layout(w, AUDIT_H)
				banner := clay.GetElementData(clay.ID("ed_banner"))
				if !testing.expect(t, banner.found, "ed_banner") do continue
				bb := box_of(banner.boundingBox)
				for btn in ([]string{"ed_compare", "ed_keep", "ed_reload"}) {
					b := box_of(clay.GetElementData(clay.ID(btn)).boundingBox)
					testing.expectf(t, inside_box(b, Box{0, 0, w, AUDIT_H}) && inside_box(b, bb), "w=%v: %s outside banner", w, btn)
				}
			}
			e.disk_changed = false
		}
	}
}

// Usage sidebar layout sweep + exhaustive 16-state usage_visible_now() truth-table + full Usage page
// audit (populated, empty, and period-empty no-30d-leak contract).
@(test)
layout_usage_sidebar_visibility_and_page_audit :: proc(t: ^testing.T) {
	alloc, ok := au_begin(t)
	if !ok do return
	context.allocator = alloc
	now := core.usage_now()
	claude_ws := []core.Usage_Window{
		{used_percent = 42, window_mins = 300, resets_at = now + 3 * 3600},
		{used_percent = 18, window_mins = 10080, resets_at = now + 4 * 86400},
		{name = "Opus", used_percent = 72, window_mins = 10080, resets_at = now + 4 * 86400},
		{name = "Sonnet", used_percent = 12, window_mins = 10080, resets_at = now + 4 * 86400},
	}
	hot_ws := []core.Usage_Window{{used_percent = 100, window_mins = 300, resets_at = now + 600}, {used_percent = 85, window_mins = 10080, resets_at = now + 6 * 86400}}
	old_ws := []core.Usage_Window{{used_percent = 64, window_mins = 300, resets_at = now - 1800}, {used_percent = 30, window_mins = 10080, resets_at = now + 86400}}
	oa_models := []core.Usage_Model_Totals{
		{model = "gpt-6-astra", today = {turns = 2, input = 100_000, output = 20_000, cache_read = 180_000, cost = 1.00}, week = {turns = 8, input = 400_000, output = 80_000, cache_read = 800_000, cost = 5.10}, month = {turns = 20, input = 1_000_000, output = 200_000, cache_read = 2_000_000, cost = 12.93}},
		{model = "gpt-6.1-sol", today = {turns = 1, input = 50_000, output = 10_000, cache_read = 60_000, cost = 0.24}, week = {turns = 4, input = 200_000, output = 40_000, cache_read = 400_000, cost = 1.61}, month = {turns = 10, input = 500_000, output = 100_000, cache_read = 1_000_000, cost = 5.47}},
	}
	entries := []core.Usage_Account{
		{key = "claude:/c", source = .Claude, home = "/c", label = "Claude Code", status = .Ok, plan = "max", via = .Background, credits = "$12 / $50", windows = claude_ws, read_at = now - 120},
		{key = "codex:/b", home = "/b", label = "A rather long account name that keeps going", status = .Ok, plan = "pro", windows = hot_ws, limit_hit = true, read_at = now - 30},
		{key = "codex:/c", home = "/c", label = "Old", status = .Ok, windows = old_ws, read_at = now - 2 * 3600},
		{key = "codex:/d", home = "/d", label = "Key", status = .No_Limits, read_at = now - 60},
		{key = "codex:/e", home = "/e", label = "Out", status = .Signed_Out},
		{key = "codex:/f", home = "/f", label = "Broken", status = .Error, error = "codex app-server ended without an answer (is Codex installed and new enough?)"},
		{key = "antigravity:antigravity", source = .Antigravity, home = "/sessions", label = "Antigravity", provider = "antigravity", status = .Ok, read_at = now - 30, today = {turns = 4, input = 200_000, output = 40_000, cache_read = 1_200_000}, week = {turns = 18, input = 900_000, output = 180_000, cache_read = 8_000_000}, month = {turns = 50, input = 2_000_000, output = 400_000, cache_read = 20_000_000}},
		{key = "pi:openai", source = .Pi, home = "/sessions", label = "OpenAI (pi)", provider = "openai", status = .Ok, read_at = now - 30, today = {turns = 3, input = 150_000, output = 30_000, cache_read = 240_000, cost = 1.24}, week = {turns = 12, input = 600_000, output = 120_000, cache_read = 1_200_000, cost = 6.71}, month = {turns = 30, input = 1_500_000, output = 300_000, cache_read = 3_000_000, cost = 18.40}, models = oa_models},
	}

	// 1. Sidebar USAGE section sweep (folded/unfolded x narrow/default right width x every theme).
	state.usage = entries
	state.layout.right_open = true
	problems := 0
	for folded in ([]bool{false, true}) {
		state.sidebar.folded[.Usage] = folded
		for rw in ([]f32{200, core.RIGHT_WIDTH_DEFAULT}) {
			state.layout.right_width = rw
			for look in core.Theme_Id {
				state.settings.theme = look
				where_ := fmt.tprintf("usage folded=%v rw=%v %v", folded, rw, look)
				cmds := ui_layout(1280, AUDIT_H)
				au_report(t, audit(cmds, where_, 1280)[:], &problems)
				for _, i in entries do testing.expectf(t, clay.GetElementData(clay.ID("usagerow", u32(i))).found, "%s: row %d", where_, i)
				if !folded {
					texts := make(map[string]bool, context.temp_allocator)
					for p in pieces(cmds) do texts[p.text] = true
					for want in ([]string{"42%", "18%", "100%", "85%", "30%"}) do testing.expectf(t, texts[want], "%s: %s missing", where_, want)
				}
			}
		}
	}
	state.settings.theme = .Graphite
	state.layout.right_width = core.RIGHT_WIDTH_DEFAULT

	// 2. Exhaustive 16-state truth-table + stale-frame guards for usage_visible_now() with paired sometimes witnesses.
	Vis_Witness :: enum { Visible_Sidebar, Visible_Page_Only, Hidden_Folded, Hidden_Right_Closed, Stale_Frame_Folded, Stale_Frame_Right_Closed }
	vw: bit_set[Vis_Witness]
	for right_open in ([2]bool{false, true}) {
		for folded in ([2]bool{false, true}) {
			for left_mode in 0 ..< 2 { // 0 = left open Files, 1 = left closed
				for page_on in ([2]bool{false, true}) {
					state.layout.right_open = right_open
					state.sidebar.folded[.Usage] = folded
					state.layout.left_open = left_mode == 0
					state.layout.left_tab = .Files
					upage.on = page_on
					_ = ui_layout(1280, AUDIT_H)
					got := usage_visible_now()
					want := page_on || (right_open && !folded)
					testing.expectf(t, got == want, "usage_visible_now(r=%v fold=%v l=%d page=%v)=%v want %v", right_open, folded, left_mode, page_on, got, want)
					if right_open && !folded && !page_on do vw += {.Visible_Sidebar}
					if !right_open && page_on do vw += {.Visible_Page_Only}
					if right_open && folded && !page_on do vw += {.Hidden_Folded}
					if !right_open && !folded && !page_on do vw += {.Hidden_Right_Closed}
				}
			}
		}
	}
	// Stale-frame transitions: unfolded layout followed by fold or closing right column BEFORE next ui_layout.
	state.layout.right_open, state.sidebar.folded[.Usage], upage.on = true, false, false
	_ = ui_layout(1280, AUDIT_H)
	testing.expect(t, usage_visible_now(), "visible before stale-frame fold")
	state.sidebar.folded[.Usage] = true
	testing.expect(t, !usage_visible_now(), "stale frame after fold must not report visible")
	vw += {.Stale_Frame_Folded}
	state.sidebar.folded[.Usage] = false
	state.layout.right_open = false
	testing.expect(t, !usage_visible_now(), "stale frame after right_open=false must not report visible")
	vw += {.Stale_Frame_Right_Closed}
	for w in Vis_Witness do testing.expectf(t, w in vw, "usage visibility witness %v reached", w)

	// 3. Full Usage page: populated (with subagent breakdown) & empty x periods x widths x themes.
	sub_roles := []core.Usage_Subagent_Role{
		{role = "deckhand.worker", runs = 6, today_runs = 2, week_runs = 4, avg_duration_ms = 42_000, today = {turns = 6, input = 80_000, output = 18_000, cache_read = 120_000, cost = 0.62}, week = {turns = 16, input = 240_000, output = 52_000, cache_read = 420_000, cost = 2.15}, month = {turns = 28, input = 450_000, output = 90_000, cache_read = 800_000, cost = 4.20}},
		{role = "deckhand.reviewer", runs = 4, today_runs = 1, week_runs = 3, avg_duration_ms = 19_000, today = {turns = 3, input = 40_000, output = 8_000, cache_read = 60_000, cost = 0.31}, week = {turns = 9, input = 120_000, output = 24_000, cache_read = 180_000, cost = 0.98}, month = {turns = 14, input = 200_000, output = 40_000, cache_read = 320_000, cost = 1.65}},
		{role = "custom-very-long-subagent-role-name-for-clipping-test", runs = 2, today_runs = 1, week_runs = 2, avg_duration_ms = 75_000, today = {turns = 2, input = 20_000, output = 5_000, cost = 0.14}, week = {turns = 4, input = 50_000, output = 12_000, cost = 0.35}, month = {turns = 4, input = 50_000, output = 12_000, cost = 0.35}},
	}
	sub_summary := core.Usage_Subagent_Summary{
		parent_today = {turns = 4, input = 210_000, output = 39_000, cache_read = 1_260_000, cost = 0.80},
		parent_week = {turns = 14, input = 1_090_000, output = 212_000, cache_read = 8_600_000, cost = 3.23},
		parent_month = {turns = 34, input = 2_800_000, output = 558_000, cache_read = 21_880_000, cost = 12.20},
		subagent_today = {turns = 11, input = 140_000, output = 31_000, cache_read = 180_000, cost = 1.07},
		subagent_week = {turns = 29, input = 410_000, output = 88_000, cache_read = 600_000, cost = 3.48},
		subagent_month = {turns = 46, input = 700_000, output = 142_000, cache_read = 1_120_000, cost = 6.20},
		subagent_runs = 12, roles = sub_roles,
	}
	page_entries := []core.Usage_Account{entries[0], entries[6], entries[7]}
	state.layout.left_open, state.layout.right_open, upage.on = true, true, true
	for empty in ([]bool{false, true}) {
		state.usage = empty ? nil : page_entries
		state.usage_subagents = empty ? {} : sub_summary
		for p in Usage_Page_Period {
			upage.period = p
			for w in ([]f32{900, 1280}) {
				for look in core.Theme_Id {
					state.settings.theme = look
					where_ := fmt.tprintf("upage empty=%v %v w=%.0f %v", empty, p, w, look)
					au_report(t, audit(ui_layout(w, AUDIT_H), where_, w)[:], &problems)
					testing.expectf(t, clay.GetElementData(clay.ID("upage")).found, "%s: upage", where_)
					testing.expectf(t, clay.GetElementData(clay.ID("up_subagents")).found == !empty, "%s: up_subagents", where_)
				}
			}
		}
	}
	// Period-empty Today view with month-only subagent spend: muted note, zero 30d fallback leak.
	month_only := []core.Usage_Subagent_Role{{role = "deckhand.worker", runs = 2, avg_duration_ms = 30_000, month = {turns = 6, input = 50_000, output = 10_000, cost = 0.85}}}
	state.usage = page_entries
	state.usage_subagents = {parent_today = {turns = 2, input = 50_000, output = 10_000, cost = 0.30}, parent_month = {turns = 10, input = 200_000, output = 40_000, cost = 1.20}, subagent_month = {turns = 6, input = 50_000, output = 10_000, cost = 0.85}, subagent_runs = 2, roles = month_only}
	upage.period = .Today
	cmds := ui_layout(1024, AUDIT_H)
	au_report(t, audit(cmds, "upage month-only Today", 1024)[:], &problems)
	testing.expect(t, au_has_text(cmds, "No subagent activity in period"), "Today muted empty note")
	testing.expect(t, !au_has_text(cmds, "$0.85"), "Today must not leak 30d numbers")
	testing.expect_value(t, problems, 0)
}

// Atlas Control Center + 4 pinned views + Inbox v2 memory/policy cards + file tab + Right Sidebar v2
// subagent execution cards & inline reply prompt (zero leaks).
@(test)
layout_atlas_and_right_sidebar_audit :: proc(t: ^testing.T) {
	dir := core.tk_dir(t, "pd-audit-atlas")
	alloc, ok := au_begin(t, dir)
	if !ok do return
	context.allocator = alloc
	state.settings.home_dir = strings.clone(dir)
	tmp_path := fmt.tprintf("%s/MEMORY.md", dir)
	_ = os.write_entire_file(tmp_path, transmute([]u8)string("# Memory\n- line 1\n"))
	ui := core.Caller{kind = .UI}
	problems := 0

	// 1. Unified Atlas Chat + right sidebar health card + all 4 pinned views + right_open toggle.
	testing.expect(t, core.run_command(core.Set_Home{open = true}, ui).ok)
	_, right_w := column_widths()
	testing.expect(t, right_column_shown() && right_w > 0, "right sidebar active on Atlas")
	au_report(t, audit(ui_layout(1280, AUDIT_H), "atlas unified chat", 1280)[:], &problems)
	for id in ([]string{"tabs", "terminal", "right", "atlas_health_card", "atlas_model"}) {
		testing.expectf(t, clay.GetElementData(clay.ID(id)).found, "Atlas chat has %s", id)
	}
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_page")).found && !clay.GetElementData(clay.ID("atlas_inspector")).found, "no legacy atlas overlay/inspector")
	_, _, _, _, chat_term_ok := ui_terminal_rect()
	testing.expect(t, chat_term_ok, "ui_terminal_rect ok on Chat tab")

	for v in core.ATLAS_PINNED_VIEWS {
		tab := atlas_view_to_tab(v)
		atlas_page_open(tab)
		core.inbox_drain()
		atlas_page_sync()
		au_report(t, audit(ui_layout(1280, AUDIT_H), fmt.tprintf("atlas tab %v", tab), 1280)[:], &problems)
		tv, tok := atlas_tab_to_view(tab)
		testing.expectf(t, tok && clay.GetElementData(clay.ID("atlas_view_pane", u32(tv))).found && !clay.GetElementData(clay.ID("terminal")).found, "pinned view %v without terminal", tab)
	}
	atlas_page_open(.Chat); core.inbox_drain()
	state.layout.right_open = false
	_ = ui_layout(1280, AUDIT_H)
	testing.expect(t, !right_column_shown() && !clay.GetElementData(clay.ID("right")).found, "right_open=false hides right sidebar")
	state.layout.right_open = true

	// 2. Inbox v2 memory (supersede/capacity/conflict) + policy cards (collapsed & expanded) + file tab.
	atlas_page_open(.Inbox); core.inbox_drain(); atlas_page_sync()
	atlas_page.res[.Overview].loaded = true
	a := atlas_prop_reset_arena()
	append(&atlas_page.proposals, core.Atlas_Wire_Proposal{
		id = strings.clone("p-audit-mem", a), kind = strings.clone("memory", a), scope_projects = strings.clone("/Users/me/deckhand", a),
		summary = strings.clone("Prefer 2-space indentation", a), why = strings.clone("You corrected indentation twice.", a),
		mem_text = strings.clone("Prefer 2-space indentation", a), mem_kind = strings.clone("preference", a), mem_target = strings.clone("user", a),
		supersedes_id = strings.clone("mem_11223344", a), suggested_scope = strings.clone("global", a), seen_sessions = 3,
		conflict_note = strings.clone("Conflicts with an existing formatting note.", a),
		delivery = strings.clone("If you turn this on: replaces an existing note in USER.md so every agent reads this version at the start of each session, in deckhand.", a),
		target_file = strings.clone("USER.md", a), preview = strings.clone("- Prefer tabs over spaces\n+ Prefer 2-space indentation", a),
		capacity_note = strings.clone("USER.md: 180 → 210 of 1,500 characters", a),
	})
	append(&atlas_page.proposals, core.Atlas_Wire_Proposal{
		id = strings.clone("p-audit-1", a), kind = strings.clone("policy", a), policy_kind = strings.clone(core.POLICY_KIND_EXACT_RETRY, a),
		policy_threshold = 3, scope_projects = strings.clone("/Users/me/deckhand", a), scope_harnesses = strings.clone("pi", a), scope_models = strings.clone("qwen", a),
		summary = strings.clone("Break identical retry loops", a), why = strings.clone("In 4 sessions this week, Qwen repeated the exact same failing command 5 to 8 times in a row.", a),
		delivery = strings.clone("If you turn this on: adds a pi safety check for qwen in deckhand.", a), target_file = strings.clone("pi policy", a),
		preview = strings.clone("+ After 3 identical tool calls in a row, remind pi to inspect the error before retrying.", a),
		check_summary = strings.clone("Would have stepped in during 4 of 5 sessions; would not have fired in 26 other recent Qwen sessions.", a),
	})
	au_report(t, audit(ui_layout(1280, AUDIT_H), "atlas v2.1 inbox collapsed", 1280)[:], &problems)
	testing.expect(t, clay.GetElementData(clay.ID("atlas_prop", 0)).found && clay.GetElementData(clay.ID("atlas_prop", 1)).found, "proposal cards drawn")
	// Retired memory card (0) is dismiss-only (no Approve button); active policy card (1) expands scope + action controls cleanly.
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_prop_ok", 0)).found && clay.GetElementData(clay.ID("atlas_prop_dismiss", 0)).found, "retired card is dismiss-only")
	atlas_page.inbox_expanded = 1
	au_report(t, audit(ui_layout(1280, AUDIT_H), "atlas v2.1 inbox expanded", 1280)[:], &problems)
	for id in ([]string{"atlas_prop_sc_proj", "atlas_prop_sc_all", "atlas_prop_ok", "atlas_prop_dismiss", "atlas_prop_not_now"}) {
		testing.expectf(t, clay.GetElementData(clay.ID(id, 1)).found, "expanded control %s", id)
	}
	atlas_page.inbox_expanded = -1

	core.window = window_hooks_app()
	testing.expect(t, core.run_command(core.Open_File{path = tmp_path, session = state.home}, ui).ok)
	au_report(t, audit(ui_layout(1280, AUDIT_H), "atlas v2 file tab", 1280)[:], &problems)
	testing.expect(t, clay.GetElementData(clay.ID("ed_tools")).found && clay.GetElementData(clay.ID("tab_pin_div")).found, "editor toolbar & divider in Atlas")

	// 3. Right sidebar v2 subagent cards + inline panel_prompt across narrow/default/wide right column.
	state.home_open = false
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("pi-v2-aud"), cwd = strings.clone("/pd-test")}
	pi := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = strings.clone("pi"), status = .Running}
	p := core.Panel{id = strings.clone("subagents"), title = strings.clone("Subagents")}
	now_ms := time.to_unix_nanoseconds(time.now()) / 1_000_000
	chips := make([]core.Panel_Chip, 3)
	chips[0] = {label = strings.clone("claude-sonnet-4-5"), tone = .Muted}
	chips[1] = {label = strings.clone("176k/200k"), tone = .Error}
	chips[2] = {label = strings.clone("run_command"), tone = .Accent}
	acts := make([]core.Panel_Row_Action, 1)
	acts[0] = {id = strings.clone("reply"), label = strings.clone("Reply to supervisor…"), tone = .Warning, prompt = strings.clone("Reply to supervisor…")}
	append(&p.rows,
		core.Panel_Row{text = strings.clone("Subagents · 2 running"), head = true},
		core.Panel_Row{text = strings.clone("● workflow · 2 agents"), title = strings.clone("workflow · 2 agents"), tone = .Accent, id = strings.clone("wf-aud:group"), group_id = strings.clone("wf-aud"), badge = strings.clone("Running"), cost_text = strings.clone("$0.32"), started_ms = now_ms - 95_000, clickable = true},
		core.Panel_Row{text = strings.clone("● deckhand.worker"), title = strings.clone("deckhand.worker"), subtitle = strings.clone("Implement live execution right-sidebar cards and verify zero overlap"), tone = .Warning, id = strings.clone("wf-aud:task-1"), group_id = strings.clone("wf-aud"), indent = 1, badge = strings.clone("Waiting on supervisor"), cost_text = strings.clone("$0.18"), chips = chips, progress = 0.88, progress_tone = .Error, started_ms = now_ms - 45_000, clickable = true, actions = acts},
	)
	append(&pi.panels, p); append(&s.tabs, pi); s.active_tab = pi.id
	append(&state.open_sessions, s); state.current_session = s.id
	panel_prompt_open(pi.id, "subagents", "wf-aud:task-1", "reply", "Reply to supervisor…", "Reply to supervisor…")
	for rw in ([]f32{200, core.RIGHT_WIDTH_DEFAULT, 360}) {
		state.layout.right_width = rw
		au_report(t, audit(ui_layout(1280, AUDIT_H), fmt.tprintf("v2 subagent cards rw=%.0f", rw), 1280)[:], &problems)
	}
	testing.expect_value(t, problems, 0)
}

// Hardened adversarial layout sweep (narrow centres 360..660, heights 480/860, DPI 1/2) covering
// banners, 8-col mod tables, depth-10 trees, 160-char unbroken tokens, long focused fields, settings
// sp_edit_row, usage empty, job sheet preview, action item multiline, shortcuts, setup, Atlas memory,
// Changes, split panes, PLUS narrow & DPI=2 single/multi Pickers and Mod .Pick prompts.
@(test)
layout_hardened_adversarial_and_picker_audit :: proc(t: ^testing.T) {
	root := core.tk_dir(t, "pd-hard-audit")
	alloc, ok := au_begin(t, fmt.tprintf("%s/data", root))
	if !ok do return
	context.allocator = alloc
	ui := core.Caller{kind = .UI}
	state.settings.home_dir = strings.clone(root)
	state.settings.remote_machines = true

	// Depth-10 project tree + minimal .git so Changes tab opens cleanly.
	proj_dir := fmt.tprintf("%s/deep-proj", root)
	deep := proj_dir
	for d in 1 ..= 10 do deep = fmt.tprintf("%s/level-%02d-segment", deep, d)
	os.make_directory_all(deep)
	os.make_directory_all(fmt.tprintf("%s/.git/objects", proj_dir))
	os.make_directory_all(fmt.tprintf("%s/.git/refs", proj_dir))
	_ = os.write_entire_file(fmt.tprintf("%s/.git/HEAD", proj_dir), transmute([]u8)string("ref: refs/heads/main\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/very-long-leaf-filename-for-depth-ten-tree.odin", deep), transmute([]u8)string("package p\n"))
	testing.expect(t, core.run_command(core.Add_Project{cwd = proj_dir}, ui).ok)
	pid_val := state.selected_project
	cur_dir := proj_dir
	for d in 1 ..= 10 {
		cur_dir = fmt.tprintf("%s/level-%02d-segment", cur_dir, d)
		_ = core.run_command(core.Files_Expand{path = cur_dir, expanded = true}, ui)
	}

	append(&state.settings.claude_accounts,
		core.Claude_Account_Setting{dir = strings.clone("/Users/me/.claude-a"), label = strings.clone("enterprise-production-account-alpha")},
		core.Claude_Account_Setting{dir = strings.clone("/Users/me/.claude-b"), label = strings.clone("enterprise-staging-account-bravo-35")},
	)
	s := core.Open_Session{id = core.new_id(), project_id = pid_val, agent = .Claude, pi_session_id = strings.clone("hard-sess-1"), cwd = strings.clone(proj_dir), title = strings.clone("Production cluster migration and database pool audit")}
	t_pi := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = strings.clone("pi"), status = .Running, agent = .Idle, waiting = true}
	t_dead := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = strings.clone("dead-pi"), status = .Exited, exit = {known = true, code = 137}}
	t_away := core.Tab{id = core.new_id(), kind = core.Shell_Tab{}, title = strings.clone("held"), status = .Running, held_away = 99999}
	t_cl := core.Tab{id = core.new_id(), kind = core.Claude_Tab{account = strings.clone("/Users/me/.claude-a")}, title = strings.clone("claude"), status = .Running, agent = .Working, waiting = true}
	append(&s.tabs, t_pi, t_dead, t_away, t_cl); s.active_tab = t_pi.id
	append(&state.open_sessions, s); state.current_session = s.id

	tok160 := strings.repeat("abcdefghij0123456789", 8, context.temp_allocator)
	j_adv := core.Job_Row{id = "j-tok", name = "Long token job", schedule = "0 7 * * *", path = "/tmp/jobs/j-tok.md", enabled = true, last_status = "ok", last_headline = fmt.tprintf("https://example.com/%s", tok160)}
	append(&j_adv.recent, fmt.tprintf("- 2026-11-01 07:00 ok https://example.com/%s", tok160))
	append(&j_adv.needs_you, fmt.tprintf("token:%s", tok160))
	append(&state.jobs, j_adv)

	mod_id_28 := "mod-twenty-eight-char-id-001"
	cols8 := make([dynamic]string, 0, 8, context.temp_allocator)
	row8 := make([dynamic]string, 0, 8, context.temp_allocator)
	for ci in 1 ..= 8 { append(&cols8, fmt.tprintf("Col%d", ci)); append(&row8, fmt.tprintf("ValueLong%d", ci)) }
	rows_tbl := make([dynamic][dynamic]string, 0, 1, context.temp_allocator); append(&rows_tbl, row8)
	append(&state.mod_panels, core.Mod_Panel{mod_id = mod_id_28, session_id = s.id, panel_id = "tbl1", kind = "table", title = "Eight column metrics table with long header", columns = cols8, rows = rows_tbl})
	append(&state.mod_bars, core.Mod_Bar{mod_id = mod_id_28, session_id = s.id, bar_id = "bar1", text = fmt.tprintf("See https://example.com/%s for details", tok160), tone = "waiting", action_id = "open_url"})

	long_input := strings.repeat("segment_0123456789_", 8, context.temp_allocator)
	rename_target := fmt.tprintf("%s/level-01-segment", core.files_root())
	problems := 0

	for dpi in ([2]f32{1, 2}) {
		app.dpi = dpi
		fonts_apply(theme_font_config(theme()), dpi)
		for log_h in ([2]f32{480, 860}) {
			h := log_h * dpi
			for centre_w in ([4]f32{360, 450, 540, 660}) {
				state.current_session = s.id
				state.layout.left_open, state.layout.right_open = true, true
				state.layout.left_width, state.layout.right_width = 240, 240
				w := (240 + centre_w + 240) * dpi
				tag := fmt.tprintf("dpi=%.0f c=%.0f h=%.0f", dpi, centre_w, log_h)

				// 1. Banners + Mod panel/bar + active sidebar filter + 35-char Claude tags.
				_ = core.run_command(core.Set_Filter{text = "nomatch-filter-xyz"}, ui); tf_set(&filter_field, "nomatch-filter-xyz")
				core.replica_process = true
				state.live.update = {offered = true, release = {version = "0.99.0"}, phase = .None}
				state.live.holder_lost = {lost = true, alive = true, sessions = 3, stop = true}
				state.reload.from_save, state.reload.claude.from_save = true, true
				if cs := core.find_session(s.id); cs != nil do append(&cs.comments, core.Pending_Comment{id = core.new_id(), tab_id = t_pi.id, what = "src/main.odin:12", text = "Please verify overflow behavior"})
				state.layout.left_tab = .Sessions
				c1 := ui_layout(w, h)
				for id in ([]string{"update_bar", "holder_bar", "reload_bar", "claude_reload_bar", "cm_strip"}) do au_expect_el(t, clay.ID(id), fmt.tprintf("%s %s", tag, id))
				testing.expectf(t, au_has_text(c1, "[mod:") && au_has_text(c1, "mod: "), "%s: mod bar & panel", tag)
				au_report(t, audit(c1, fmt.tprintf("%s banners+mod", tag), w, h = h)[:], &problems)
				if cs := core.find_session(s.id); cs != nil do clear(&cs.comments)
				state.reload, state.live.update, state.live.holder_lost, core.replica_process = {}, {}, {}, false
				_ = core.run_command(core.Set_Filter{text = ""}, ui); tf_set(&filter_field, "")

				// 2. Depth-10 file tree + focused long rename.
				state.layout.left_tab = .Files
				_ = ui_layout(w, h)
				files_begin_edit(.Rename, rename_target, long_input); core.inbox_drain(); state.focus_widget = "files_name"
				c2 := ui_layout(w, h)
				au_expect_el(t, clay.ID("files_name_box"), fmt.tprintf("%s files_name_box", tag))
				au_report(t, audit(c2, fmt.tprintf("%s files-depth10", tag), w, h = h)[:], &problems)
				files_cancel_edit(); core.inbox_drain(); state.focus_widget = ""; tf_set(&files_name_field, "")

				// 3. Jobs 160-char unbroken token expanded.
				state.layout.left_tab = .Jobs; jobs_ui_set("j-tok", false)
				c3 := ui_layout(w, h)
				au_expect_el(t, clay.ID("jobs_list"), fmt.tprintf("%s jobs_list", tag))
				testing.expectf(t, au_has_text(c3, "Long token job"), "%s: job row", tag)
				au_report(t, audit(c3, fmt.tprintf("%s jobs-160tok", tag), w, h = h)[:], &problems)
				jobs_ui_set("", false); state.layout.left_tab = .Sessions

				// 4. Held-away placeholder & dead tab banner.
				if cs := core.find_session(s.id); cs != nil {
					cs.active_tab = t_away.id
					c4a := ui_layout(w, h)
					testing.expectf(t, au_has_text(c4a, "session holder"), "%s: HELD_AWAY", tag)
					au_report(t, audit(c4a, fmt.tprintf("%s held-away", tag), w, h = h)[:], &problems)
					cs.active_tab = t_dead.id
					c4b := ui_layout(w, h)
					au_expect_el(t, pid(core.focused_pane(), "dead_bar"), fmt.tprintf("%s dead_bar", tag))
					au_report(t, audit(c4b, fmt.tprintf("%s dead-tab", tag), w, h = h)[:], &problems)
					cs.active_tab = t_pi.id
				}

				// 5. Focused long sidebar rename field.
				state.focus_widget = "rename_session"; rename_session = s.pi_session_id; tf_set(&rename_field, long_input)
				c5 := ui_layout(w, h)
				au_expect_el(t, clay.ID("rename_field"), fmt.tprintf("%s rename_field", tag))
				au_report(t, audit(c5, fmt.tprintf("%s sidebar-rename", tag), w, h = h)[:], &problems)
				state.focus_widget = ""; tf_set(&rename_field, "")

				// 6 & 7. Settings sp_edit_row + Usage empty state (at h=860).
				if log_h == 860 {
					settings_page_open(.Machines); core.inbox_drain()
					sp_edit_begin(.Add_Machine, core.MACHINE_ADD_ROW, long_input); core.inbox_drain()
					_ = ui_layout(w, h); c6 := ui_layout(w, h)
					au_expect_el(t, clay.ID("spage"), fmt.tprintf("%s spage", tag))
					au_expect_el(t, clay.ID("sp_edit_box"), fmt.tprintf("%s sp_edit_box", tag))
					au_report(t, audit(c6, fmt.tprintf("%s sp_edit_row", tag), w, h = h)[:], &problems)
					spage.edit.kind, spage.on, state.focus_widget, state.current_session = .None, false, "", s.id

					state.usage = nil; usage_page_open(); core.inbox_drain()
					c7 := ui_layout(w, h)
					au_expect_el(t, clay.ID("upage"), fmt.tprintf("%s upage", tag))
					au_report(t, audit(c7, fmt.tprintf("%s usage-empty", tag), w, h = h)[:], &problems)
					upage.on, state.current_session = false, s.id
				}

				// 8 & 9. Job Sheet preview + Action Item multiline (at h=860, c in {360, 660}).
				if log_h == 860 && (centre_w == 360 || centre_w == 660) {
					_, _ = job_sheet_apply(core.Job_Sheet{open = true}, ui)
					job_sheet.show_note = true; job_sheet.focus = .Name
					tf_set(&job_sheet.fields[.Name], long_input); tf_set(&job_sheet.fields[.Model], "anthropic/claude-opus-4-6:high")
					c8 := ui_layout(w, h)
					au_expect_el(t, clay.ID("jobsheet_head"), fmt.tprintf("%s jobsheet_head", tag))
					au_expect_el(t, clay.ID("jsfield", u32(Sheet_Field.Name)), fmt.tprintf("%s jsfield", tag))
					au_report(t, audit(c8, fmt.tprintf("%s job-sheet", tag), w, h = h)[:], &problems)
					_, _ = job_sheet_apply(core.Job_Sheet{open = false}, ui)

					_ = core.run_command(core.Action_Items_Set{tab_id = t_pi.id, items = []core.Action_Item_In{{
						id = "hard-action-item-id-32-chars-001", rev = 1, title = "Verify unbroken token wrap",
						body = fmt.tprintf("Token: %s and trailing context sentence.", tok160), default_plan = fmt.tprintf("Plan with %s", tok160),
						mode = .Single, options = []core.Action_Item_Option_In{{label = "Approve rollout across all regions immediately", description = "Verify health checks before cutover."}},
						allow_free_text = true, status = .Open,
					}}}, core.Caller{kind = .Panel, tab_id = t_pi.id})
					if testing.expectf(t, action_item_open_for(t_pi.id, "hard-action-item-id-32-chars-001"), "%s: action item", tag) {
						action_item_ui.focus = .Field; tf_set(&action_item_ui.field, long_input)
						c9 := ui_layout(w, h)
						au_expect_el(t, clay.ID("act_body"), fmt.tprintf("%s act_body", tag))
						au_expect_el(t, clay.ID("actfield"), fmt.tprintf("%s actfield", tag))
						au_report(t, audit(c9, fmt.tprintf("%s action-item", tag), w, h = h)[:], &problems)
						action_item_close(save_draft = false)
					}
				}

				// 10. Shortcuts sheet.
				if centre_w == 360 || centre_w == 660 {
					state.focus_widget = "shortcuts"
					c10 := ui_layout(w, h)
					au_expect_el(t, clay.ID("sheet_box"), fmt.tprintf("%s sheet_box", tag))
					au_report(t, audit(c10, fmt.tprintf("%s shortcuts", tag), w, h = h)[:], &problems)
					state.focus_widget = ""
				}
			}
		}
	}

	// 11. Setup field, Atlas Memory Browse/Search, Changes commit field, and Split panes (1x).
	app.dpi = 1; fonts_apply(theme_font_config(theme()), 1)
	state.current_session, state.layout.left_open, state.layout.right_open, state.layout.left_width, state.layout.right_width = s.id, true, true, 240, 240
	w_mid := f32(240 + 450 + 240)
	setup_ui.acct_show, setup_ui.step, setup_ui.edit, state.focus_widget = true, 3, SETUP_EDIT_PATH, "setup"
	tf_set(&setup_ui.field, long_input)
	c_su := ui_layout(w_mid, 860)
	au_expect_el(t, clay.ID("setup_field_box"), "setup_field_box")
	au_report(t, audit(c_su, "setup-sheet-field", w_mid, h = 860)[:], &problems)
	state.focus_widget, setup_ui.edit, setup_ui.acct_show, setup_ui.step = "", SETUP_EDIT_NONE, false, 0

	_ = core.run_command(core.Set_Home{open = true}, ui)
	atlas_page_open(.Memory); core.inbox_drain(); atlas_page_sync(); atlas_page.res[.Overview].loaded = true
	atlas_page.mem_mode = .Browse
	c_ab := ui_layout(w_mid, 860)
	au_expect_el(t, clay.ID("atlas_mem_browse_wrap"), "atlas_mem_browse_wrap")
	au_report(t, audit(c_ab, "atlas-memory-browse", w_mid, h = 860)[:], &problems)
	atlas_page.mem_mode, state.focus_widget = .Search, "atlas_memory_search"
	tf_set(&atlas_page.mem_field, long_input)
	c_as := ui_layout(w_mid, 860)
	au_expect_el(t, clay.ID("atlas_mem_box"), "atlas_mem_box")
	au_report(t, audit(c_as, "atlas-memory-search", w_mid, h = 860)[:], &problems)
	state.focus_widget, state.home_open, atlas_page.tab, atlas_page.mem_mode, state.current_session = "", false, .Chat, .Browse, s.id

	if cs := core.find_session(s.id); cs != nil {
		testing.expect(t, core.run_command(core.Changes_Open{}, ui).ok)
		state.focus_widget = "changes_message"; tf_set(&changes_message_field, long_input)
		c_ch := ui_layout(w_mid, 860)
		au_expect_el(t, pid(core.focused_pane(), "ch_field"), "changes ch_field")
		au_report(t, audit(c_ch, "changes-tab-field", w_mid, h = 860)[:], &problems)
		state.focus_widget = ""; tf_set(&changes_message_field, ""); cs.active_tab = t_pi.id
		_ = core.run_command(core.Split_Pane{direction = .Right}, ui)
		for cw_ in ([2]f32{450, 660}) {
			testing.expect(t, len(cs.panes) >= 2, "split panes active")
			au_report(t, audit(ui_layout(240 + cw_ + 240, 860), fmt.tprintf("split-panes c=%.0f", cw_), 240 + cw_ + 240, h = 860)[:], &problems)
		}
	}

	// 12. Narrow & DPI=2 Pickers (260-model single w/ custom footer, 40-item bottom-edge multi flip) + Mod .Pick.
	// Reset split-pane session so narrow WINDOW_MIN_W (800px) audits overlay pickers cleanly.
	core.close_all()
	clear(&state.mod_bars); clear(&state.mod_panels); clear(&state.jobs); clear(&state.settings.claude_accounts)
	state.current_session = 0
	state.layout.left_width, state.layout.right_width = core.LEFT_WIDTH_DEFAULT, core.RIGHT_WIDTH_DEFAULT
	provs := [4]string{"anthropic", "antigravity", "claude-bridge", "openai-codex"}
	model_opts := make([dynamic]Picker_Option, 0, 260, context.temp_allocator)
	for i in 0 ..< 260 {
		pr := provs[i % 4]
		append(&model_opts, Picker_Option{id = fmt.tprintf("%s/very-long-model-identifier-preview-2026-%03d", pr, i), label = fmt.tprintf("very-long-model-identifier-preview-2026-%03d", i), group = pr, detail = i % 2 == 0 ? "thinking" : "", search_extra = fmt.tprintf("%s/very-long-model-identifier-preview-2026-%03d", pr, i), checked = i == 3})
	}
	multi_opts := make([dynamic]Picker_Option, 0, 40, context.temp_allocator)
	for i in 0 ..< 40 {
		append(&multi_opts, Picker_Option{id = fmt.tprintf("/Users/developer/workspace/organization-monorepo/service-component-%02d", i), label = fmt.tprintf("service-component-with-long-name-%02d", i), detail = fmt.tprintf("~/workspace/organization-monorepo/service-component-%02d", i), badge = i == 0 ? "focused" : (i == 1 ? "open" : ""), checked = i < 3})
	}
	multi_presets := [?]Picker_Preset{{id = "global", label = "Global (all)"}, {id = "only_focused", label = "Only service-component-with-long-name-00"}, {id = "all", label = "All"}}
	mod_items := make([dynamic]string, 0, 40, context.temp_allocator)
	for i in 0 ..< 40 do append(&mod_items, fmt.tprintf("very-long-mod-pick-option-for-narrow-window-verification-%02d", i))

	for dpi in ([2]f32{1, 2}) {
		app.dpi = dpi; fonts_apply(theme_font_config(theme()), dpi)
		for log_w in ([2]f32{WINDOW_MIN_W, 1024}) {
			for log_h in ([2]f32{540, 860}) {
				w, h := log_w * dpi, log_h * dpi
				picker_open_with({mode = .Single, anchor = {w - px(140), px(90), px(120), px(28)}, searchable = true, allow_custom = true, placeholder = "Search models (provider/id)…"}, model_opts[:])
				tf_set(&picker.search, "claude"); picker_rebuild_rows()
				c_ps := ui_layout(w, h)
				testing.expect(t, clay.GetElementData(clay.ID("picker")).found && clay.GetElementData(clay.ID("picker_custom")).found, "single picker + custom")
				au_report(t, audit(c_ps, fmt.tprintf("picker-single dpi=%.0f %.0fx%.0f", dpi, log_w, log_h), w, h = h)[:], &problems)
				picker_close()

				picker_open_with({mode = .Multi, anchor = {px(40), h - px(48), px(180), px(28)}, searchable = true, empty_means_all = true, empty_all_label = "All projects (Global)", apply_label = "Apply", presets = multi_presets[:]}, multi_opts[:])
				c_pm := ui_layout(w, h)
				testing.expect(t, clay.GetElementData(clay.ID("picker")).found && clay.GetElementData(clay.ID("picker_foot")).found && picker.box_rect[1] + picker.box_rect[3] <= h - px(SP_2) + 1, "multi picker flip")
				au_report(t, audit(c_pm, fmt.tprintf("picker-multi-flip dpi=%.0f %.0fx%.0f", dpi, log_w, log_h), w, h = h)[:], &problems)
				picker_close()

				state.mod_prompt = {request_id = u64(1000 + int(dpi) * 100 + int(log_w)), kind = .Pick, mod_id = "audit-mod", prompt = "Select one of many long options without overflowing narrow viewports", items = mod_items}
				mod_prompt_ui = {}
				c_mp := ui_layout(w, h)
				testing.expect(t, clay.GetElementData(clay.ID("mod_prompt_filter_box")).found && clay.GetElementData(clay.ID("mod_prompt_thumb")).found, "mod_prompt filter & thumb")
				au_report(t, audit(c_mp, fmt.tprintf("mod-prompt-pick dpi=%.0f %.0fx%.0f", dpi, log_w, log_h), w, h = h)[:], &problems)
				state.mod_prompt = {}; mod_prompt_ui = {}
			}
		}
	}
	testing.expectf(t, problems == 0, "%d hardened/picker layout problems", problems)
}
