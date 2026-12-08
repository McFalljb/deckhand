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

@(private = "file")
au_reset :: proc(data_dir: string) -> runtime.Allocator {
	context.allocator = runtime.heap_allocator()
	for _, t in core.terms {
		core.term_free(t)
		free(t)
	}
	clear(&core.terms)
	core.inbox_drain()
	state^ = core.State {
		layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, right_open = true},
	}
	core.persist = {}
	menu = {}
	core.home_root = data_dir
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}}
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	return runtime.heap_allocator()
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

// The sweep below in four parts (every fourth width/look/appearance), each a test of its own, so
// tests/unit.py runs them in parallel: together they are the whole sweep.
LAYOUT_PARTS :: 4
@(test)
layout_no_overlap_1 :: proc(t: ^testing.T) {layout_no_overlap(t, 0)}
@(test)
layout_no_overlap_2 :: proc(t: ^testing.T) {layout_no_overlap(t, 1)}
@(test)
layout_no_overlap_3 :: proc(t: ^testing.T) {layout_no_overlap(t, 2)}
@(test)
layout_no_overlap_4 :: proc(t: ^testing.T) {layout_no_overlap(t, 3)}

layout_no_overlap :: proc(t: ^testing.T, part: int) {
	root := fmt.tprintf("%s/pd-audit-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	os.make_directory_all(root)
	buf: [posix.PATH_MAX]u8
	if r := posix.realpath(strings.clone_to_cstring(root, context.temp_allocator), raw_data(buf[:])); r != nil do root = strings.clone(string(r), context.temp_allocator)
	home := fmt.tprintf("%s/home", root)
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator), context.temp_allocator)
	os.set_env("HOME", home)
	defer os.set_env("HOME", old_home)
	context.allocator = au_reset(fmt.tprintf("%s/data", root))
	if !testing.expect(t, audit_ui(), "fonts") do return

	alpha := fmt.tprintf("%s/code/recipe-box", home)
	long := fmt.tprintf("%s/code/garden-planner-with-a-rather-long-folder-name-that-keeps-going", home)
	chats := fmt.tprintf("%s/Chats", home)
	au_session(home, alpha, "r1", "Import recipes from a CSV export", 1)
	au_session(home, alpha, "r2", "Why does the search index miss accents in titles and ingredient names and units?", 2)
	au_session(home, alpha, "r3", "", 3)
	for i in 4 ..< 14 do au_session(home, alpha, fmt.tprintf("r%d", i), fmt.tprintf("Session number %d with a fairly long title", i), i)
	// a title as long as titles.odin keeps (TITLE_MAX), with no spaces to break at
	au_session(home, alpha, "r14", strings.repeat("Averyveryverylongtitlewithoutanyspaces", 8, context.temp_allocator), 14)
	au_session(home, long, "g1", "Frost dates per planting zone", 5)
	au_session(home, chats, "c1", "What is the difference between a mutex and a semaphore, in practice?", 6)
	au_session(home, chats, "c2", "", 7)
	_ = os.write_entire_file(fmt.tprintf("%s/main.c", alpha), transmute([]u8)string("int main(void) {\n    return 0;\n}\n"))
	// alpha is a git repository with worktrees (the Files tab's checkout switcher)
	os.set_env("GIT_CONFIG_NOSYSTEM", "1")
	defer os.unset_env("GIT_CONFIG_NOSYSTEM")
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
	// pi's settings files for the Settings tab (a fake agent dir under the fake HOME)
	os.unset_env("PI_CODING_AGENT_DIR")
	os.unset_env("XDG_CONFIG_HOME")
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
	core.run_command(core.Select_Project{pa}, {kind = .UI})
	core.run_command(core.Open_Session_Cmd{project_id = pl, pi_session_id = "g1"}, {kind = .UI})
	core.run_command(core.Open_Session_Cmd{project_id = c.id, pi_session_id = "c1"}, {kind = .UI})
	core.run_command(core.New_Chat{project_id = pa}, {kind = .UI})
	core.run_command(core.Open_Session_Cmd{project_id = pa, pi_session_id = "r2"}, {kind = .UI})
	core.run_command(core.New_Shell_Tab{session = core.cur().id}, {kind = .UI})
	if wr := core.wt_repo_for(alpha); wr != nil {
		for _ in 0 ..< 1000 {
			core.inbox_drain()
			if wr.loaded && !wr.loading do break
			time.sleep(10 * time.Millisecond)
		}
		testing.expect(t, len(wr.checkouts) == 4, "worktrees scanned")
	}
	// the Changes tab of the long-named worktree (ui_changes.odin): a commit ahead of
	// main, uncommitted changes with long names, a staged file, an untracked one
	_ = os.write_entire_file(fmt.tprintf("%s/added-in-the-branch.c", wt_long), transmute([]u8)string("int x;\n"))
	au_git(wt_long, "add", "added-in-the-branch.c")
	au_git(wt_long, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "branch work")
	os.make_directory_all(fmt.tprintf("%s/src/importers/csv-with-a-rather-long-folder-name", wt_long))
	_ = os.write_entire_file(fmt.tprintf("%s/src/importers/csv-with-a-rather-long-folder-name/parse-the-recipe-rows-and-units.c", wt_long), transmute([]u8)string("int y;\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/staged.c", wt_long), transmute([]u8)string("int z;\n"))
	au_git(wt_long, "add", "staged.c")
	// in g1's session (its own tabs: the pi tab only), so r2's tab strip stays as it was
	ch_session := open_session_of(pl, "g1")
	r := core.run_command(core.Changes_Open{session = ch_session, path = wt_long}, {kind = .UI})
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
		testing.expect(t, cr.loaded && len(cr.files) >= 4, "the changes scanned")
	}
	if v := core.changes_view(ch_tab); v != nil {
		v.notice = strings.clone("git commit failed: pre-commit: lint found 3 problems in src/importers/csv-with-a-rather-long-folder-name/parse.c and more")
		v.notice_err = true
		v.diff_lines = 12000 // "Show more" shows
	}
	// a Markdown tab in g1's session too (its toolbar, preview and source)
	md_file := fmt.tprintf("%s/NOTES.md", alpha)
	_ = os.write_entire_file(md_file, transmute([]u8)string(MD_AUDIT_DOC))
	r = core.run_command(core.Markdown_Open{path = md_file, session = ch_session}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	md_tab := r.created_id
	core.run_command(core.Focus_Session{session = open_session_of(pa, "r2")}, {kind = .UI})
	r = core.run_command(core.Open_File{path = fmt.tprintf("%s/main.c", alpha)}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	// Atlas's drawer (shown below): a long model id, a working status
	r = core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	core.run_command(core.Set_Home{open = false}, {kind = .UI})
	state.focus_widget = ""
	core.run_command(core.Set_Agent_Model{model = "opencode-go/muse-spark-1.2-contributor-with-a-rather-long-model-id"}, {kind = .UI})
	for d in ([]string{"skills", "skills/a-skill-with-a-rather-long-name-that-keeps-going-on", "extensions"}) {
		r = core.run_command(core.Files_Expand{path = fmt.tprintf("%s/.pi/agent/%s", home, d), expanded = true}, {kind = .UI})
		testing.expect(t, r.ok, r.error)
	}

	// status marks (status_marks_test.odin): r2's shell waits for a yes or no with a long
	// question for 3 minutes (its tab's mark, its open row's "3m · …"), g1's pi works at 40%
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
	}
	// the bell: entries of every kind (unread ones: the button's count), one
	// from yesterday (the Earlier group), long titles
	{
		gs := core.find_session(open_session_of(pl, "g1"))
		testing.expect(t, gs != nil, "g1 is open")
		if gs != nil {
			core.notice_test_now = time.now()
			defer core.notice_test_now = {}
			for k in ([]core.Notice_Kind{.Error, .Exited, .Waiting, .Finished}) {
				core.notice_test_now._nsec += i64(11 * time.Second) // past coalescing: each its own entry
				core.notify_session(gs, &gs.tabs[0], k)
			}
			for st in core.Job_Status {
				core.run_command(core.Notify_Post{job = {job_id = fmt.tprintf("nightly-%v", st), title = "Nightly dependency audit across every project with a long name", status = st, summary = "3 advisories, 1 needs a decision about the lockfile and the pinned versions", run_dir = "/tmp/x"}})
				core.inbox_drain()
			}
			state.notices.items[0].at._nsec -= i64(36 * time.Hour)
			state.notices.items[1].read = true
		}
	}
	testing.expect(t, core.notices_unread() >= 6, "bell entries for the audit")
	// the Jobs tab: a notes folder and rows of every kind (long names, an
	// error, a change to review, needs you, unread, run lines)
	saved_notes := state.settings.home_dir
	state.settings.home_dir = strings.clone(fmt.tprintf("%s/notes-in-a-folder-with-a-long-name", root))
	os.make_directory_all(fmt.tprintf("%s/memory", state.settings.home_dir))
	// a custom subfolder (the Folders group's Reset and Reveal), an old main folder
	os.make_directory_all(fmt.tprintf("%s/memory-elsewhere-with-a-long-name", root))
	state.settings.folders[.Memory] = strings.clone(fmt.tprintf("%s/memory-elsewhere-with-a-long-name", root))
	state.home_dir_prev = strings.clone(fmt.tprintf("%s/memory", state.settings.home_dir))
	core.settings_gen += 1
	state.settings.jobs_paused = true
	mk :: proc(id, name, project: string) -> core.Job_Row {
		r := core.Job_Row{id = id, name = name, project = project, schedule = "0 7 * * 1-5", path = "/tmp/pd-audit-notes/jobs/x.md", enabled = true}
		return r
	}
	j1 := mk("a1", "Morning triage of every open pull request across all of my repositories", "pi-kit")
	j1.last_status, j1.last_headline, j1.unread, j1.last_run, j1.next_due = "ok", "3 PRs wait on you (oldest: pi-kit#9) and a very long headline that keeps on going", 2, "20261101T070000Z-1", core.jobs_now() + 3600
	append(&j1.recent, "- 2026-11-01 07:00 ✅ ok 1m12s $0.08 — 3 PRs wait on you (oldest: pi-kit#9) with more text · [run](file:///x/summary.md)", "- 2026-10-31 07:00 ⏭ skipped (asleep) ×3")
	append(&j1.needs_you, "blocked: bash `git push origin main --force-with-lease` in ~/workspace/pi-kit")
	j2 := mk("b2", "Heartbeat", "")
	append(&j2.warnings, "runs more often than every 30 minutes (cost)")
	j3 := mk("c3", "broken", "")
	j3.err = "frontmatter line 4: indented lines are not supported (flat key: value only)"
	j4 := mk("d4", "Paused one", "")
	j4.paused, j4.paused_why = true, "3 failures in a row"
	append(&state.jobs, j1, j2, j3, j4)
	state.jobs_unread = 2
	defer {
		clear(&state.jobs) // literals: not freed
		state.jobs_unread = 0
		state.settings.home_dir = saved_notes
		state.settings.folders = {}
		state.home_dir_prev = ""
		state.settings.jobs_paused = false
		jobs_ui_set("", false)
	}

	problems := 0
	report :: proc(t: ^testing.T, bad: []string, problems: ^int) {
		for b in bad {
			problems^ += 1
			if problems^ <= 400 do testing.expectf(t, false, "%v text: %s", state.settings.text_size, b)
		}
	}
	// every width at every text size; the looks, light and dark at the default size
	widths, sizes := AUDIT_WIDTHS, TEXT_SIZE_ORDER
	combo := 0 // the width/look/appearance combinations so far: this part takes every LAYOUT_PARTS-th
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
				if (combo - 1) % LAYOUT_PARTS != part do continue // another part's
				state.settings.theme = look
				state.settings.appearance = light ? .Light : .Dark
				for cols in 0 ..< 4 {
					state.layout.left_open = cols & 1 == 0
					state.layout.right_open = cols & 2 == 0
					for tab in core.Left_Tab {
						state.layout.left_tab = tab
						where_ := fmt.tprintf("w=%.0f %v %s left=%v right=%v %v", w, look, light ? "light" : "dark", state.layout.left_open, state.layout.right_open, tab)
						cmds := ui_layout(w, AUDIT_H)
						report(t, audit(cmds, where_, w)[:], &problems)
						if tab == .Jobs && state.layout.left_open {
							for open in ([]string{"a1", "b2"}) {
								jobs_ui_set(open, open == "b2")
								cmds = ui_layout(w, AUDIT_H)
								report(t, audit(cmds, fmt.tprintf("%s open %s", where_, open), w)[:], &problems)
							}
							jobs_ui_set("", false)
							menu_open(Menu_Job{id = "a1"}, {w - 40, 40})
							cmds = ui_layout(w, AUDIT_H)
							report(t, audit(cmds, fmt.tprintf("%s job menu", where_), w)[:], &problems)
							menu_close()
						}
					}
					// hovered rows (their buttons instead of the time) and open menus
					if state.layout.left_open {
						first_open := core.sidebar_open()[0].id
						for h in ([]Hit{Hit_Open_Row(first_open), Hit_Project(pl), Hit_Project(pa), Hit_Session("r2"), Hit_Chat("c1")}) {
							ui_hover = h
							cmds := ui_layout(w, AUDIT_H)
							report(t, audit(cmds, fmt.tprintf("w=%.0f %v %s cols=%d hover %v", w, look, light ? "light" : "dark", cols, h), w)[:], &problems)
						}
						ui_hover = nil
					}
					for target in ([]Menu_Target{Menu_New{}, Menu_Project(pl), Menu_Sort(.Projects)}) {
						menu_open(target, {w - 40, 40})
						cmds := ui_layout(w, AUDIT_H)
						report(t, audit(cmds, fmt.tprintf("w=%.0f %v %s cols=%d menu %v", w, look, light ? "light" : "dark", cols, target), w)[:], &problems)
						menu_close()
					}
					// the fleet (ui_fleet.odin): the pill hovered; no session on screen: the empty
					// centre's summary (r2 waits, g1 works), a row hovered
					{
						prev := state.current_session
						for hv in ([]Hit{Hit_Button(.Fleet), nil, Hit_Fleet_Row(open_session_of(pl, "g1"))}) {
							if hv == nil do state.current_session = 0
							ui_hover = hv
							cmds := ui_layout(w, AUDIT_H)
							report(t, audit(cmds, fmt.tprintf("w=%.0f %v %s cols=%d fleet hover %v session %d", w, look, light ? "light" : "dark", cols, hv, state.current_session), w)[:], &problems)
						}
						if !clay.GetElementData(clay.ID("fleetrow", 1)).found do testing.expectf(t, false, "w=%.0f cols=%d: the empty centre lists what runs", w, cols)
						if !clay.GetElementData(clay.ID("fleetpill")).found do testing.expectf(t, false, "w=%.0f cols=%d: the pill", w, cols)
						ui_hover = nil
						state.current_session = prev
					}
					// Unified Atlas session: top tab strip + right sidebar health card, idle and working
					prev_atlas_cur := state.current_session
					_ = core.run_command(core.Set_Home{open = true}, {kind = .UI})
					state.settings.reduce_motion = true
					for working in ([]bool{false, true}) {
						if ht := core.home_tab(); ht != nil do ht.agent = working ? .Working : .Idle
						cmds := ui_layout(w, AUDIT_H)
						report(t, audit(cmds, fmt.tprintf("w=%.0f %v %s cols=%d atlas working=%v", w, look, light ? "light" : "dark", cols, working), w)[:], &problems)
					}
					_, _, _, _, shown := ui_terminal_rect()
					testing.expectf(t, shown, "w=%.0f: Atlas Chat terminal has a rect while Atlas is active", w)
					if ht := core.home_tab(); ht != nil do ht.agent = .Idle
					_ = core.run_command(core.Set_Home{open = false}, {kind = .UI})
					if state.current_session == 0 do state.current_session = prev_atlas_cur
					_ = ui_layout(w, AUDIT_H)
					state.settings.reduce_motion = false
					// the Files tab's checkout switcher open (rows hovered), and a worktree's actions
					if state.layout.left_open {
						state.layout.left_tab = .Files
						_ = ui_layout(w, AUDIT_H) // the menu anchors to the switcher's last box
						wt_menu_toggle()
						for hv in ([]Hit{nil, Hit_Files{what = .Switcher}, Hit_Picker{what = .Row, index = 1}, Hit_Picker{what = .Row_More, index = 1}, Hit_Picker{what = .Row, index = 6}}) {
							ui_hover = hv
							cmds := ui_layout(w, AUDIT_H)
							report(t, audit(cmds, fmt.tprintf("w=%.0f %v %s cols=%d switcher hover %v", w, look, light ? "light" : "dark", cols, hv), w)[:], &problems)
						}
						ui_hover = nil
						if !clay.GetElementData(clay.ID("wtrow", 5)).found do testing.expect(t, false, "the switcher's menu lists the branches")
						wt_menu_close()
						menu_open(Menu_Worktree{path = alpha, branch = "main"}, {40, 160})
						cmds := ui_layout(w, AUDIT_H)
						report(t, audit(cmds, fmt.tprintf("w=%.0f %v %s cols=%d worktree menu", w, look, light ? "light" : "dark", cols), w)[:], &problems)
						menu_close()
					}
					// the Changes tab: header, commit row, notice, list, file bar, Show more; hovered
					if cs := core.find_session(ch_session); cs != nil && ch_tab != 0 {
						prev := state.current_session
						state.current_session = cs.id
						cs.active_tab = ch_tab
						for hv in ([]Hit{nil, Hit_Changes{what = .Row, index = 2}, Hit_Changes{what = .Tool, index = int(Changes_Tool.Stage)}, Hit_Changes{what = .Tool, index = int(Changes_Tool.Discard)}, Hit_Changes{what = .Button}}) {
							ui_hover = hv
							_ = ui_layout(w, AUDIT_H) // the list's height
							cmds := ui_layout(w, AUDIT_H)
							report(t, audit(cmds, fmt.tprintf("w=%.0f %v %s cols=%d changes hover %v", w, look, light ? "light" : "dark", cols, hv), w)[:], &problems)
						}
						state.focus_widget = "changes_message"
						cmds := ui_layout(w, AUDIT_H)
						report(t, audit(cmds, fmt.tprintf("w=%.0f %v %s cols=%d changes message", w, look, light ? "light" : "dark", cols), w)[:], &problems)
						state.focus_widget = ""
						ui_hover = nil
						state.current_session = prev
					}
					// the Markdown tab's toolbar: preview and source
					if cs := core.find_session(ch_session); cs != nil && md_tab != 0 {
						prev := state.current_session
						state.current_session = cs.id
						cs.active_tab = md_tab
						for source in ([]bool{false, true}) {
							core.run_command(core.Markdown_Set_View{tab_id = md_tab, source = source}, {kind = .UI})
							cmds := ui_layout(w, AUDIT_H)
							report(t, audit(cmds, fmt.tprintf("w=%.0f %v %s cols=%d markdown source=%v", w, look, light ? "light" : "dark", cols, source), w)[:], &problems)
						}
						core.run_command(core.Markdown_Set_View{tab_id = md_tab, source = false}, {kind = .UI})
						state.current_session = prev
					}
					// the settings popover over it all
					state.layout.left_tab = .Sessions
					state.focus_widget = "settings"
					_ = ui_layout(w, AUDIT_H) // the popover anchors to the button's last box
					cmds := ui_layout(w, AUDIT_H)
					report(t, audit(cmds, fmt.tprintf("w=%.0f %v %s cols=%d settings", w, look, light ? "light" : "dark", cols), w)[:], &problems)
					state.focus_widget = ""
					// the first-run sheet (ui_setup.odin): every step, a long found
					// path, a picked folder, a separate chats folder, hovered
					if cols == 0 {
						setup_begin()
						delete(setup_ui.detected)
						setup_ui.detected = strings.clone("/Users/someone/Documents/notes/agents-with-a-rather-long-folder-name/and-deeper")
						delete(setup_ui.why)
						setup_ui.why = strings.clone("named in ~/.pi/agent/AGENTS.md; it has a sessions/ folder")
						state.focus_widget = "setup"
						// the accounts step: found ones, one typed in without Claude Code's files, a long label, a warning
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
									cmds = ui_layout(w, AUDIT_H)
									report(t, audit(cmds, fmt.tprintf("w=%.0f %v %s setup step %d variant %d hover %v", w, look, light ? "light" : "dark", step + 1, variant, hv), w)[:], &problems)
									if !clay.GetElementData(clay.ID("setupbtn", u32(Setup_Hit_Kind.Next))).found do testing.expectf(t, false, "w=%.0f: the sheet has its Next/Done", w)
								}
							}
						}
						ui_hover = nil
						state.focus_widget = ""
						setup_ui.acct_show = false
					}
					// the bell's popover over it all, a row hovered
					state.focus_widget = "notifications"
					_ = ui_layout(w, AUDIT_H) // anchors to the bell's last box
					for hv in ([]Hit{nil, Hit_Bell{what = .Row, id = state.notices.items[2].id}, Hit_Bell{what = .Mark_All}}) {
						ui_hover = hv
						cmds = ui_layout(w, AUDIT_H)
						report(t, audit(cmds, fmt.tprintf("w=%.0f %v %s cols=%d bell hover %v", w, look, light ? "light" : "dark", cols, hv), w)[:], &problems)
						if !clay.GetElementData(clay.ID("bellrow", 6)).found do testing.expectf(t, false, "w=%.0f: the bell lists its entries", w)
					}
					ui_hover = nil
					state.focus_widget = ""
					// (Settings: the page's own audit, settings_page_test.odin)
				}
			}
		}
	}
	state.settings.text_size = .Default
	fonts_apply(theme_font_config(theme()), 1)
	testing.expectf(t, problems == 0, "%d layout problems", problems)
	state.layout.left_open, state.layout.right_open = true, true
	core.close_all()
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


// Rename (palette, menu) always has a field to type into: also while
// Projects is folded or the filter leaves the selected project out.
@(test)
rename_field_always_shows :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-rename-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	os.make_directory_all(root)
	context.allocator = au_reset("")
	if !testing.expect(t, audit_ui(), "fonts") do return
	r := core.run_command(core.Add_Project{cwd = root}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	shown :: proc() -> bool {
		_ = ui_layout(1400, AUDIT_H)
		return clay.GetElementData(clay.ID("rename_field")).found
	}
	state.focus_widget = "rename_project"
	testing.expect(t, shown(), "the row's field")
	state.sidebar.folded[.Projects] = true
	testing.expect(t, shown(), "Projects folded")
	state.sidebar.folded[.Projects] = false
	core.run_command(core.Set_Filter{text = "zzzz"}, {kind = .UI})
	testing.expect(t, shown(), "filtered out")
	core.run_command(core.Set_Filter{text = ""}, {kind = .UI})
	state.focus_widget = ""
}

// Every construct, long words, wide tables, deep lists, long code lines.
MD_AUDIT_DOC :: "# A heading long enough to wrap across more than one line at the narrowest widths we lay out\n\n" +
	"Body text with *emphasis*, **strong**, ~~struck~~, `code spans`, a [link](https://example.com), an autolink www.example.com and an ![image of a bowl of soup](soup.png). " +
	"A very long word: Averyveryverylongwordwithoutanyspacesthatmustbecutbetweencharacters. Glued runs: a built-in assistant, **Atlas**, in a drawer; [x](#y), `z`; (**bold**).\n\n" +
	"- [ ] an open task\n- [x] a done task\n  1. nested ordered with a long line of text that wraps at narrow widths and keeps going\n  2. second\n     - deeper\n       - deeper still with `code`\n\n" +
	"> A quote with a [link inside](#a-heading) and enough text to wrap onto a second line at most widths.\n>\n> > A nested quote.\n\n" +
	"| Name | Minutes | A long header for a column that has long notes | Right |\n|:-----|:-:|---|--:|\n| Soup | 30 | *hot*, with a long note that wraps inside its cell at narrow widths | 1 |\n| Salad | 5 | `cold` | 22 |\n| Averyveryverylongcellwithoutspaces | 1 | x | 333 |\n\n" +
	"```go\nfunc main() {\n\tfmt.Println(\"a long line of code that goes on and on past the right edge of the pane at narrow widths\")\n}\n```\n\n" +
	"```mermaid\ngraph TD\n  A --> B\n```\n\n    indented code\n\n<div>an html block</div>\n\n---\n\n###### A small heading\n\nThe end.\n"

MD_GUIDE :: #load("../docs/GUIDE.md", string)

// The preview's own layout (drawn by md_draw, not Clay): at pane widths from
// narrow to wide, every text size and 1x/2x, no text overlaps other text, all
// of it stays inside the pane, each piece is as wide as its shaped run (words
// measured one by one add up to more at 2x), and punctuation glued to a styled
// run never starts a line on its own.
@(test)
markdown_preview_audit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	saved_size := state.settings.text_size
	defer {
		state.settings.text_size = saved_size
		app.dpi = 1
		fonts_apply(theme_font_config(theme()), 1)
	}
	problems := 0
	bad :: proc(t: ^testing.T, problems: ^int, format: string, args: ..any) {
		problems^ += 1
		if problems^ <= 60 do testing.expectf(t, false, format, ..args)
	}
	for text in ([]string{MD_AUDIT_DOC, MD_GUIDE}) {
		v := new(Md_View)
		v.doc = md_parse(text)
		defer {
			md_free(v.doc)
			lay_free(&v.lay)
			free(v)
		}
		for size in core.Text_Size do for dpi in ([]f32{1, 2}) {
			state.settings.text_size = size
			app.dpi = dpi
			fonts_apply(theme_font_config(theme()), dpi)
			for pane in ([]f32{320, 480, 700, 1000, 1400}) {
				w := pane * dpi
				md_layout(v, w)
				where_ := fmt.tprintf("%v %vx pane=%v", size, dpi, pane)
				ps := v.lay.pieces[:]
				line_x0: map[f32]f32 // each line's leftmost text
				defer delete(line_x0)
				for p in ps do if p.kind == .Text {
					if p.x < -0.5 || p.x + p.w > w + 0.5 do bad(t, &problems, "%s: %q outside the pane (x %.1f..%.1f of %.1f)", where_, p.text, p.x, p.x + p.w, w)
					if !(p.font == .Mono && p.scale == 1 && !p.code) {
						real := md_measure(p.text, {font = p.font, bold = p.bold, italic = p.italic, scale = p.scale})
						if abs(real - p.w) > 0.5 && p.find >= 0 do bad(t, &problems, "%s: %q is %.1f wide, its run %.1f", where_, p.text, p.w, real)
					}
					if x, ok := line_x0[p.y]; !ok || p.x < x do line_x0[p.y] = p.x
				}
				for p, i in ps do if p.kind == .Text && p.find >= 0 && !p.code && p.font != .Mono && len(p.text) > 0 && strings.index_byte(",.;)", p.text[0]) >= 0 {
					if line_x0[p.y] != p.x || p.x <= 0 do continue
					// unavoidable only when the run before it already starts its line (a narrow table column)
					k := i - 1
					for k >= 0 && (ps[k].kind != .Text || ps[k].y >= p.y) do k -= 1
					if k >= 0 && line_x0[ps[k].y] == ps[k].x do continue
					bad(t, &problems, "%s: a line starts with %q (after %q)", where_, p.text, k >= 0 ? ps[k].text : "")
				}
				// overlap: pieces sorted by y; compare each with the following ones on overlapping lines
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

// Layout of inputs that are slow for a naive line breaker: a long word, a
// long inline code span, a long URL and long link text. 16 KB versions first
// (a quadratic layout shows there, in tenths of a second and a few hundred
// MB); only if they are fast, the 200 KB versions (quadratic: minutes and
// tens of GB, so never run them on a layout that failed the small ones).
@(test)
markdown_layout_pathological :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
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
		t0 := core.thread_cpu_now() // CPU time: a busy machine does not fail it
		for w in ([]f32{700, 1300}) do md_layout(v, w)
		d := core.thread_cpu_since(t0)
		fmt.printfln("markdown layout: %s (%d KB) in %.1f ms", name, len(text) / 1000, f64(d) / f64(time.Millisecond))
		md_free(v.doc)
		lay_free(&v.lay)
		free(v)
		free_all(context.temp_allocator)
		gate_ok = core.perf_expect(t, fmt.tprintf("markdown layout: %s (%d KB)", name, len(text) / 1000), d, limit)
		return gate_ok, d <= limit
	}
	small_gate, small_budget := true, true
	for c in cases(1_600) {
		g, b := run(t, c[0], c[1], 50 * time.Millisecond)
		small_gate &= g
		small_budget &= b
	}
	if !small_gate do return // failed: not linear, and the 200 KB cases would take minutes and tens of GB
	big := cases(20_000)
	n := len(big)
	if !small_budget {
		// over the budget but within the gate (a busy machine, most likely): one 200 KB case still
		// runs, so the large size is never silently left out
		fmt.printfln("PERF OVER BUDGET markdown layout: a 16 KB case was over budget: only one 200 KB case runs")
		n = 1
	}
	for c in big[:n] do run(t, c[0], c[1], time.Second)
	for c in cases(20_000) do run(t, c[0], c[1], time.Second)
}

// An HTML block whose '<'s never close (each scanned to the end: quadratic).
@(test)
markdown_html_pathological :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	v := new(Md_View)
	v.doc = md_parse(strings.concatenate({"<div>\n", strings.repeat("<a ", 350_000, context.temp_allocator), "\n"}, context.temp_allocator))
	t0 := core.thread_cpu_now() // CPU time: a busy machine does not fail it
	md_layout(v, 700)
	d := core.thread_cpu_since(t0)
	fmt.printfln("markdown layout: an unclosed '<' in HTML, 1 MB, in %.1f ms", f64(d) / f64(time.Millisecond))
	core.perf_expect(t, "markdown_html_pathological: an unclosed '<' in HTML, 1 MB", d, time.Second)
	md_free(v.doc)
	lay_free(&v.lay)
	free(v)
}

// The confirmation bar keeps Cancel and Confirm inside the window however long
// its summary is: the summary wraps (at most CONFIRM_LINES lines, the last cut
// with an ellipsis) and the bar grows to hold it, at the narrowest window, with
// the left column open or closed; a short summary keeps the one-line bar.
@(test)
confirm_bar_keeps_its_buttons :: proc(t: ^testing.T) {
	context.allocator = au_reset("")
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer clear(&state.pending_confirmations)
	long := "Reload 3 pi tabs? Background work that a reload would stop: ~/code/garden-planner-with-a-rather-long-folder-name-that-keeps-going (shell sh1: npm test -- --watch --coverage --reporter=verbose; shell sh2: cargo build --release; +4). Those tabs wait until it ends, then reload on their own. " +
		"Unsaved comments stay where they are and go with the next message typed into each pi tab, so nothing is lost by reloading now rather than later on."
	path := fmt.tprintf("Delete %s?", strings.repeat("/averyveryverylongfoldernamewithoutanyspaces", 12, context.temp_allocator))
	for summary in ([]string{"Close this session?", long, path}) {
		clear(&state.pending_confirmations)
		append(&state.pending_confirmations, core.Pending_Confirmation{token = "tok", summary = summary, command = core.Quit{}, class = .App_Quit, caller = {kind = .UI}})
		for left_open in ([]bool{true, false}) {
			state.layout.left_open = left_open
			for w in ([]f32{WINDOW_MIN_W, 1280}) {
				cmds := ui_layout(w, AUDIT_H)
				bar := clay.GetElementData(clay.ID("confirm_bar"))
				if !testing.expectf(t, bar.found, "%v: no confirm_bar", w) do continue
				bb := box_of(bar.boundingBox)
				win := Box{0, 0, w, AUDIT_H}
				for name in ([]string{"confirm_no", "confirm_yes"}) {
					d := clay.GetElementData(clay.ID(name))
					b := box_of(d.boundingBox)
					testing.expectf(t, d.found && inside_box(b, win) && inside_box(b, bb), "w=%v left=%v %q: %s at %v, bar %v", w, left_open, summary[:12], name, b, bb)
				}
				// the summary's text: inside the bar, clear of the buttons, at most CONFIRM_LINES lines
				cancel := box_of(clay.GetElementData(clay.ID("confirm_no")).boundingBox)
				lines := 0
				text := ""
				for p in pieces(cmds) {
					mid := (p.box.y0 + p.box.y1) / 2
					if p.text == "" || p.text == "Cancel" || p.text == "Confirm" || p.text == "Esc" || p.text == "Enter" || mid < bb.y0 || mid > bb.y1 do continue
					if p.box.x1 <= bb.x0 + 0.5 do continue // the sidebar's own text beside the bar
					testing.expectf(t, inside_box(p.box, bb) && p.box.x1 <= cancel.x0 + 0.5, "w=%v left=%v: text %q at %v outside the bar %v or under Cancel %v", w, left_open, p.text, p.box, bb, cancel)
					lines += 1
					text = p.text
				}
				testing.expectf(t, lines >= 1 && lines <= CONFIRM_LINES, "w=%v left=%v: %d lines", w, left_open, lines)
				if summary == long && w == WINDOW_MIN_W do testing.expectf(t, strings.has_suffix(text, "…"), "cut with an ellipsis: %q", text)
				if summary == "Close this session?" do testing.expectf(t, abs(bar.boundingBox.height - px(BAR_H)) < 0.5, "short: one-line bar, got %v", bar.boundingBox.height)
			}
		}
	}
	state.layout.left_open = true
}

// Quick settings (the gear) in a short window: it stays inside the window and its rows scroll,
// the keyboard's row kept in view; its groups have headers.
@(test)
settings_popover_short_window :: proc(t: ^testing.T) {
	context.allocator = au_reset("")
	if !testing.expect(t, audit_ui(), "fonts") do return
	W, H :: 1280, 600
	state.focus_widget = "settings"
	defer state.focus_widget = ""
	_ = ui_layout(W, H) // anchors to the gear's last box
	_ = ui_layout(W, H)
	pop := clay.GetElementData(clay.ID("settings_pop"))
	list := clay.GetElementData(clay.ID("settings_list"))
	if !testing.expect(t, pop.found && list.found, "the popover and its list") do return
	testing.expectf(t, inside_box(box_of(pop.boundingBox), Box{0, 0, W, H}), "the popover %v leaves the %vx%v window", pop.boundingBox, W, H)
	for g in 0 ..< len(POP_GROUPS) do testing.expectf(t, clay.GetElementData(clay.ID("pop_head", u32(g))).found, "group header %d", g)
	// the last row, picked with the keyboard, scrolls into the list's view
	popover.selected = int(Pop_Item.Settings_Files)
	_ = ui_layout(W, H)
	_ = ui_layout(W, H)
	row := clay.GetElementData(clay.ID("pop", u32(Pop_Item.Settings_Files)))
	list = clay.GetElementData(clay.ID("settings_list"))
	testing.expectf(t, row.found && inside_box(box_of(row.boundingBox), box_of(list.boundingBox)), "the selected last row %v shows in the list %v", row.boundingBox, list.boundingBox)
}

// An error toast wraps to two lines inside its box; an info toast stays one line.
@(test)
toast_error_wraps :: proc(t: ^testing.T) {
	context.allocator = au_reset("")
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer toast_clear()
	long := "No coding agent is installed on that machine: Settings › Machines lists what it needs, and a little more so it is surely longer than one line of the toast"
	for err in ([]bool{true, false}) {
		toast_show(long, err)
		cmds := ui_layout(WINDOW_MIN_W, AUDIT_H)
		d := clay.GetElementData(clay.ID("toast"))
		if !testing.expect(t, d.found, "the toast") do continue
		box := box_of(d.boundingBox)
		lines := 0
		for p in pieces(cmds) do if p.z == Z_TOAST && p.text != "" {
			lines += 1
			testing.expectf(t, inside_box(p.box, box), "err=%v: %q outside the toast %v", err, p.text, box)
		}
		testing.expectf(t, lines == (err ? 2 : 1), "err=%v: %d lines", err, lines)
		testing.expect(t, inside_box(box, Box{0, 0, WINDOW_MIN_W, AUDIT_H}), "the toast is inside the window")
	}
}

// The editor's changed-on-disk banner keeps its buttons inside the window
// for a long file name (its message is cut with an ellipsis).
@(test)
disk_banner_keeps_its_buttons :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-banner-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	os.make_directory_all(root)
	context.allocator = au_reset("")
	if !testing.expect(t, audit_ui(), "fonts") do return
	ui := core.Caller{kind = .UI}
	core.run_command(core.Add_Project{cwd = root}, ui)
	core.run_command(core.New_Chat{project_id = state.selected_project}, ui)
	file := fmt.tprintf("%s/%s.txt", root, strings.repeat("a-file-with-a-long-name-", 8, context.temp_allocator))
	_ = os.write_entire_file(file, transmute([]u8)string("hello\n"))
	r := core.run_command(core.Open_File{path = file}, ui)
	if !testing.expect(t, r.ok, r.error) do return
	e := tab_editor()
	if !testing.expect(t, e != nil, "an editor tab") do return
	e.disk_changed = true
	defer e.disk_changed = false
	for w in ([]f32{WINDOW_MIN_W, 1280}) {
		_ = ui_layout(w, AUDIT_H)
		banner := clay.GetElementData(clay.ID("ed_banner"))
		if !testing.expect(t, banner.found, "the banner") do continue
		bb := box_of(banner.boundingBox)
		for name in ([]string{"ed_compare", "ed_keep", "ed_reload"}) {
			b := box_of(clay.GetElementData(clay.ID(name)).boundingBox)
			testing.expectf(t, inside_box(b, Box{0, 0, w, AUDIT_H}) && inside_box(b, bb), "w=%v: %s at %v, banner %v", w, name, b, bb)
		}
	}
	if cs := core.cur(); cs != nil do core.run_command(core.Close_Session{session = cs.id}, ui)
	for p in state.pending_confirmations do core.run_command(core.Cancel_Confirmation{token = p.token}, ui)
}

// The USAGE section (ui_usage.odin): every kind of row (bars near and at their limits, a reset
// Usage rows (ui_usage.odin): every state (fresh, warm, full/limit reached, reset time
// passed, faded, no plan limits, signed out, a long error, a long name), unfolded and folded, in
// a narrow right sidebar and the default one, every look: no text or icon overlaps another or
// leaves the column, and every bar's percent is drawn.
@(test)
usage_section_layout :: proc(t: ^testing.T) {
	context.allocator = au_reset("")
	if !testing.expect(t, audit_ui(), "fonts") do return
	now := core.usage_now()
	main_ws := []core.Usage_Window{{used_percent = 42, window_mins = 300, resets_at = now + 3 * 3600}, {used_percent = 18, window_mins = 10080, resets_at = now + 4 * 86400}}
	hot_ws := []core.Usage_Window{{used_percent = 100, window_mins = 300, resets_at = now + 600}, {used_percent = 85, window_mins = 10080, resets_at = now + 6 * 86400}}
	old_ws := []core.Usage_Window{{used_percent = 64, window_mins = 300, resets_at = now - 1800}, {used_percent = 30, window_mins = 10080, resets_at = now + 86400}}
	entries := []core.Usage_Account {
		{key = "codex:/a", home = "/a", label = "Codex", status = .Ok, plan = "plus", windows = main_ws, read_at = now - 240},
		{key = "codex:/b", home = "/b", label = "A rather long account name that keeps going", status = .Ok, plan = "pro", windows = hot_ws, limit_hit = true, read_at = now - 30},
		{key = "codex:/c", home = "/c", label = "Old", status = .Ok, windows = old_ws, read_at = now - 2 * 3600},
		{key = "codex:/d", home = "/d", label = "Key", status = .No_Limits, read_at = now - 60},
		{key = "codex:/e", home = "/e", label = "Out", status = .Signed_Out},
		{key = "codex:/f", home = "/f", label = "Broken", status = .Error, error = "codex app-server ended without an answer (is Codex installed and new enough?)"},
		{key = "antigravity:antigravity", source = .Antigravity, home = "/sessions", label = "Antigravity", provider = "antigravity", status = .Ok, read_at = now - 30, today = {turns = 4, input = 200_000, output = 40_000, cache_read = 1_200_000}, week = {turns = 18, input = 900_000, output = 180_000, cache_read = 8_000_000}, month = {turns = 50, input = 2_000_000, output = 400_000, cache_read = 20_000_000}},
		{key = "pi:openai", source = .Pi, home = "/sessions", label = "OpenAI (pi)", provider = "openai", status = .Ok, read_at = now - 30, today = {turns = 3, input = 150_000, output = 30_000, cache_read = 240_000, cost = 1.24}, week = {turns = 12, input = 600_000, output = 120_000, cache_read = 1_200_000, cost = 6.71}, month = {turns = 30, input = 1_500_000, output = 300_000, cache_read = 3_000_000, cost = 18.40}},
	}
	saved := state.usage
	defer {
		state.usage = saved
		state.sidebar.folded[.Usage] = false
		state.layout.right_width = core.RIGHT_WIDTH_DEFAULT
		state.layout.right_open = true
	}
	state.usage = entries
	state.layout.right_open = true
	for folded in ([]bool{false, true}) {
		state.sidebar.folded[.Usage] = folded
		for rw in ([]f32{200, core.RIGHT_WIDTH_DEFAULT}) {
			state.layout.right_width = rw
			for look in core.Theme_Id {
				state.settings.theme = look
				where_ := fmt.tprintf("usage folded=%v right=%v %v", folded, rw, look)
				cmds := ui_layout(1280, AUDIT_H)
				for b in audit(cmds, where_, 1280) do testing.expectf(t, false, "%s", b)
				// every row drawn, and each bar's percent (a narrow column drops the reset time first)
				for _, i in entries do testing.expectf(t, clay.GetElementData(clay.ID("usagerow", u32(i))).found, "%s: row %d", where_, i)
				if !folded {
					texts := make(map[string]bool, context.temp_allocator)
					for p in pieces(cmds) do texts[p.text] = true
					for want in ([]string{"42%", "18%", "100%", "85%", "30%"}) do testing.expectf(t, texts[want], "%s: %s not drawn", where_, want)
				}
			}
		}
	}
	state.settings.theme = .Graphite
}

// Review #1: the window tells the core the USAGE section can be seen (usage_visible) only when it
// was drawn unfolded in the open right sidebar: not folded or with the right sidebar closed.
// Switching or closing the left sidebar does not hide it.
@(test)
usage_visible_only_when_drawn :: proc(t: ^testing.T) {
	context.allocator = au_reset("")
	if !testing.expect(t, audit_ui(), "fonts") do return
	now := core.usage_now()
	saved := state.usage
	defer {
		state.usage = saved
		state.sidebar.folded[.Usage] = false
		state.sidebar.view = .Projects
		state.layout.left_open, state.layout.left_tab = true, .Sessions
		state.layout.right_open = true
	}
	state.usage = []core.Usage_Account{{key = "codex:/a", home = "/a", label = "Codex", status = .Ok, read_at = now - 60, windows = []core.Usage_Window{{used_percent = 42, window_mins = 300}}}}
	shown :: proc() -> bool {
		ui_layout(1280, AUDIT_H)
		return usage_visible_now()
	}
	state.layout.right_open, state.sidebar.folded[.Usage] = true, false
	testing.expect(t, shown(), "drawn: visible")
	state.sidebar.folded[.Usage] = true
	testing.expect(t, !shown(), "folded")
	state.sidebar.folded[.Usage] = false
	state.layout.left_tab = .Files
	testing.expect(t, shown(), "left column on Files tab: right sidebar still shows usage")
	state.layout.left_open = false
	testing.expect(t, shown(), "left column closed: right sidebar still shows usage")
	state.layout.left_open, state.layout.left_tab = true, .Sessions
	state.layout.right_open = false
	testing.expect(t, !shown(), "right column closed")
	state.layout.right_open = true
	testing.expect(t, shown(), "back")
	// Opening the full Usage page keeps usage_visible true even when the right sidebar is closed.
	state.layout.right_open = false
	upage.on = true
	defer { upage.on = false }
	testing.expect(t, shown(), "full Usage page visible with right sidebar closed")
}

@(test)
usage_page_layout_audit :: proc(t: ^testing.T) {
	context.allocator = au_reset("")
	if !testing.expect(t, audit_ui(), "fonts") do return
	now := core.usage_now()
	claude_ws := []core.Usage_Window {
		{used_percent = 42, window_mins = 300, resets_at = now + 3 * 3600},
		{used_percent = 18, window_mins = 10080, resets_at = now + 4 * 86400},
		{name = "Opus", used_percent = 72, window_mins = 10080, resets_at = now + 4 * 86400},
		{name = "Sonnet", used_percent = 12, window_mins = 10080, resets_at = now + 4 * 86400},
	}
	oa_models := []core.Usage_Model_Totals {
		{model = "gpt-6-astra", today = {turns = 2, input = 100_000, output = 20_000, cache_read = 180_000, cost = 1.00}, week = {turns = 8, input = 400_000, output = 80_000, cache_read = 800_000, cost = 5.10}, month = {turns = 20, input = 1_000_000, output = 200_000, cache_read = 2_000_000, cost = 12.93}},
		{model = "gpt-6.1-sol", today = {turns = 1, input = 50_000, output = 10_000, cache_read = 60_000, cost = 0.24}, week = {turns = 4, input = 200_000, output = 40_000, cache_read = 400_000, cost = 1.61}, month = {turns = 10, input = 500_000, output = 100_000, cache_read = 1_000_000, cost = 5.47}},
	}
	entries := []core.Usage_Account {
		{key = "claude:/c", source = .Claude, home = "/c", label = "Claude Code", status = .Ok, plan = "max", via = .Background, credits = "$12 / $50", windows = claude_ws, read_at = now - 120},
		{key = "antigravity:antigravity", source = .Antigravity, home = "/sessions", label = "Antigravity", provider = "antigravity", status = .Ok, read_at = now - 30, today = {turns = 4, input = 200_000, output = 40_000, cache_read = 1_200_000}, week = {turns = 18, input = 900_000, output = 180_000, cache_read = 8_000_000}, month = {turns = 50, input = 2_000_000, output = 400_000, cache_read = 20_000_000}},
		{key = "pi:openai", source = .Pi, home = "/sessions", label = "OpenAI (pi)", provider = "openai", status = .Ok, read_at = now - 30, today = {turns = 3, input = 150_000, output = 30_000, cache_read = 240_000, cost = 1.24}, week = {turns = 12, input = 600_000, output = 120_000, cache_read = 1_200_000, cost = 6.71}, month = {turns = 30, input = 1_500_000, output = 300_000, cache_read = 3_000_000, cost = 18.40}, models = oa_models},
	}
	sub_roles := []core.Usage_Subagent_Role {
		{role = "deckhand.worker", runs = 6, today_runs = 2, week_runs = 4, avg_duration_ms = 42_000, today = {turns = 6, input = 80_000, output = 18_000, cache_read = 120_000, cost = 0.62}, week = {turns = 16, input = 240_000, output = 52_000, cache_read = 420_000, cost = 2.15}, month = {turns = 28, input = 450_000, output = 90_000, cache_read = 800_000, cost = 4.20}},
		{role = "deckhand.reviewer", runs = 4, today_runs = 1, week_runs = 3, avg_duration_ms = 19_000, today = {turns = 3, input = 40_000, output = 8_000, cache_read = 60_000, cost = 0.31}, week = {turns = 9, input = 120_000, output = 24_000, cache_read = 180_000, cost = 0.98}, month = {turns = 14, input = 200_000, output = 40_000, cache_read = 320_000, cost = 1.65}},
		{role = "custom-very-long-subagent-role-name-for-clipping-test", runs = 2, today_runs = 1, week_runs = 2, avg_duration_ms = 75_000, today = {turns = 2, input = 20_000, output = 5_000, cost = 0.14}, week = {turns = 4, input = 50_000, output = 12_000, cost = 0.35}, month = {turns = 4, input = 50_000, output = 12_000, cost = 0.35}},
	}
	sub_summary := core.Usage_Subagent_Summary {
		parent_today   = {turns = 4, input = 210_000, output = 39_000, cache_read = 1_260_000, cost = 0.80},
		parent_week    = {turns = 14, input = 1_090_000, output = 212_000, cache_read = 8_600_000, cost = 3.23},
		parent_month   = {turns = 34, input = 2_800_000, output = 558_000, cache_read = 21_880_000, cost = 12.20},
		subagent_today = {turns = 11, input = 140_000, output = 31_000, cache_read = 180_000, cost = 1.07},
		subagent_week  = {turns = 29, input = 410_000, output = 88_000, cache_read = 600_000, cost = 3.48},
		subagent_month = {turns = 46, input = 700_000, output = 142_000, cache_read = 1_120_000, cost = 6.20},
		subagent_runs  = 12,
		roles          = sub_roles,
	}
	saved := state.usage
	saved_sub := state.usage_subagents
	saved_period := upage.period
	defer {
		state.usage = saved
		state.usage_subagents = saved_sub
		upage.on = false
		upage.period = saved_period
		state.settings.theme = .Graphite
	}
	upage.on = true
	// Test both populated (with subagent breakdown across periods & widths) and empty state
	for empty in ([]bool{false, true}) {
		state.usage = empty ? nil : entries
		state.usage_subagents = empty ? {} : sub_summary
		for p in Usage_Page_Period {
			upage.period = p
			for w in ([]f32{900, 1280}) {
				for look in core.Theme_Id {
					state.settings.theme = look
					where_ := fmt.tprintf("upage empty=%v period=%v w=%.0f %v", empty, p, w, look)
					cmds := ui_layout(w, AUDIT_H)
					for b in audit(cmds, where_, w) do testing.expectf(t, false, "%s", b)
					testing.expectf(t, clay.GetElementData(clay.ID("upage")).found, "%s: upage not drawn", where_)
					testing.expectf(t, clay.GetElementData(clay.ID("up_subagents")).found == !empty, "%s: up_subagents visibility mismatch", where_)
				}
			}
		}
	}
	// Also audit period-empty state (month subagent spend only, Today selected -> shows muted empty note without 30d fallback).
	{
		month_only_roles := []core.Usage_Subagent_Role {
			{role = "deckhand.worker", runs = 2, avg_duration_ms = 30_000, month = {turns = 6, input = 50_000, output = 10_000, cost = 0.85}},
		}
		state.usage = entries
		state.usage_subagents = core.Usage_Subagent_Summary {
			parent_today   = {turns = 2, input = 50_000, output = 10_000, cost = 0.30},
			parent_month   = {turns = 10, input = 200_000, output = 40_000, cost = 1.20},
			subagent_month = {turns = 6, input = 50_000, output = 10_000, cost = 0.85},
			subagent_runs  = 2,
			roles          = month_only_roles,
		}
		upage.period = .Today
		cmds := ui_layout(1024, AUDIT_H)
		for b in audit(cmds, "upage month-only Today", 1024) do testing.expectf(t, false, "%s", b)
		saw_empty_note := false
		saw_30d_leak := false
		for p in pieces(cmds) {
			if strings.contains(p.text, "No subagent activity in period") do saw_empty_note = true
			if strings.contains(p.text, "$0.85") do saw_30d_leak = true
		}
		testing.expect(t, saw_empty_note, "Today view with zero Today subagent activity must show muted empty note")
		testing.expect(t, !saw_30d_leak, "Today view must not fall back to 30d subagent role numbers")
	}
}

@(test)
atlas_control_center_layout_and_right_sidebar :: proc(t: ^testing.T) {
	dir := fmt.aprintf("%s/pd-audit-cc-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(dir)
	context.allocator = au_reset(dir)
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer {
		for _, x in core.terms do core.reader_stop_and_close(x)
		state.home_open = false
		atlas_page.tab = .Chat
		state.layout.right_open = true
		os.remove_all(dir)
	}

	state.layout.left_open = true
	state.layout.right_open = true
	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)

	// Right sidebar follows state.layout.right_open on Atlas, with no duplicate inspector.
	testing.expect(t, right_column_shown(), "right sidebar stays shown while Atlas is active")
	_, right_w := column_widths()
	testing.expect(t, right_w > 0, "right sidebar width is non-zero while Atlas is active")

	cmds := ui_layout(1280, AUDIT_H)
	for b in audit(cmds, "atlas unified chat", 1280) do testing.expectf(t, false, "%s", b)
	testing.expect(t, clay.GetElementData(clay.ID("tabs")).found, "unified top tab strip drawn")
	testing.expect(t, clay.GetElementData(clay.ID("terminal")).found, "Chat terminal drawn in standard pane")
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_page")).found, "legacy atlas_page overlay removed")
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_inspector")).found, "no duplicate internal inspector")
	testing.expect(t, clay.GetElementData(clay.ID("right")).found, "dedicated Atlas right sidebar should be drawn")
	testing.expect(t, clay.GetElementData(clay.ID("atlas_health_card")).found, "Atlas Health card should be drawn in right sidebar")
	testing.expect(t, clay.GetElementData(clay.ID("atlas_model")).found, "Atlas Model button should be drawn in right sidebar health card")
	_, _, _, _, chat_term_ok := ui_terminal_rect()
	testing.expect(t, chat_term_ok, "ui_terminal_rect ok on Chat tab")

	// All 6 pinned Atlas_View_Tabs lay out cleanly in the centre pane with zero terminal element.
	for tab in Atlas_Tab {
		if tab == .Chat do continue
		atlas_page_open(tab)
		core.inbox_drain()
		atlas_page_sync()
		tcmds := ui_layout(1280, AUDIT_H)
		for b in audit(tcmds, fmt.tprintf("atlas tab %v", tab), 1280) do testing.expectf(t, false, "%s", b)
		v, ok := atlas_tab_to_view(tab)
		testing.expect(t, ok && clay.GetElementData(clay.ID("atlas_view_pane", u32(v))).found, "Atlas view pane laid out")
		testing.expectf(t, !clay.GetElementData(clay.ID("terminal")).found, "terminal element must not lay out on tab %v", tab)
	}

	// Toggling right_open hides the right sidebar on Atlas, identical to normal sessions.
	atlas_page_open(.Chat)
	core.inbox_drain()
	state.layout.right_open = false
	testing.expect(t, !right_column_shown(), "right_column_shown follows state.layout.right_open")
	_ = ui_layout(1280, AUDIT_H)
	testing.expect(t, !clay.GetElementData(clay.ID("right")).found, "right sidebar hidden when right_open is false")
}

@(test)
atlas_v2_inbox_policy_card_and_file_tab_audit :: proc(t: ^testing.T) {
	dir := fmt.aprintf("%s/pd-audit-mem-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(dir)
	context.allocator = au_reset(dir)
	if !testing.expect(t, audit_ui(), "fonts") do return
	state.settings.home_dir = dir
	tmp_path := fmt.aprintf("%s/MEMORY.md", dir)
	_ = os.write_entire_file(tmp_path, transmute([]u8)string("# Memory\n- line 1\n"))
	defer {
		for _, ed in editors do if ed != nil do editor_free(ed)
		clear(&editors)
		for _, x in core.terms do core.reader_stop_and_close(x)
		state.home_open = false
		atlas_page.tab = .Chat
		atlas_page.inbox_selected = 0
		atlas_page.inbox_expanded = -1
		tf_set(&atlas_page.sr_field, "")
		_ = atlas_prop_reset_arena()
		os.remove_all(dir)
	}

	state.layout.left_open = true
	state.layout.right_open = true
	_ = core.run_command(core.Set_Home{open = true}, {kind = .UI})
	atlas_page_open(.Inbox)
	core.inbox_drain()
	atlas_page_sync()
	atlas_page.res[.Overview].loaded = true

	// Audit Inbox with populated memory (supersede + capacity + conflict) and pi policy cards, collapsed & expanded
	a := atlas_prop_reset_arena()
	append(&atlas_page.proposals, core.Atlas_Wire_Proposal{
		id              = strings.clone("p-audit-mem", a),
		kind            = strings.clone("memory", a),
		scope_projects  = strings.clone("/Users/me/deckhand", a),
		summary         = strings.clone("Prefer 2-space indentation", a),
		why             = strings.clone("You corrected indentation twice.", a),
		mem_text        = strings.clone("Prefer 2-space indentation", a),
		mem_kind        = strings.clone("preference", a),
		mem_target      = strings.clone("user", a),
		supersedes_id   = strings.clone("mem_11223344", a),
		suggested_scope = strings.clone("global", a),
		seen_sessions   = 3,
		conflict_note   = strings.clone("Conflicts with an existing formatting note.", a),
		delivery        = strings.clone("If you turn this on: replaces an existing note in USER.md so every agent reads this version at the start of each session, in deckhand.", a),
		target_file     = strings.clone("USER.md", a),
		preview         = strings.clone("- Prefer tabs over spaces\n+ Prefer 2-space indentation", a),
		capacity_note   = strings.clone("USER.md: 180 → 210 of 1,500 characters", a),
	})
	append(&atlas_page.proposals, core.Atlas_Wire_Proposal{
		id               = strings.clone("p-audit-1", a),
		kind             = strings.clone("policy", a),
		policy_kind      = strings.clone(core.POLICY_KIND_EXACT_RETRY, a),
		policy_threshold = 3,
		scope_projects   = strings.clone("/Users/me/deckhand", a),
		scope_harnesses  = strings.clone("pi", a),
		scope_models     = strings.clone("qwen", a),
		summary          = strings.clone("Break identical retry loops", a),
		why              = strings.clone("In 4 sessions this week, Qwen repeated the exact same failing command 5 to 8 times in a row.", a),
		delivery         = strings.clone("If you turn this on: adds a pi safety check for qwen in deckhand.", a),
		target_file      = strings.clone("pi policy", a),
		preview          = strings.clone("+ After 3 identical tool calls in a row, remind pi to inspect the error before retrying.", a),
		check_summary    = strings.clone("Would have stepped in during 4 of 5 sessions; would not have fired in 26 other recent Qwen sessions.", a),
	})
	cmds := ui_layout(1280, AUDIT_H)
	for b in audit(cmds, "atlas v2.1 inbox collapsed cards", 1280) do testing.expectf(t, false, "%s", b)
	testing.expect(t, clay.GetElementData(clay.ID("atlas_prop", 0)).found, "memory proposal card laid out")
	testing.expect(t, clay.GetElementData(clay.ID("atlas_prop", 1)).found, "policy proposal card laid out")

	// Expanded memory card with diff preview, capacity note, and When/Where controls
	atlas_page.inbox_expanded = 0
	ecmds := ui_layout(1280, AUDIT_H)
	for b in audit(ecmds, "atlas v2.1 inbox expanded memory card", 1280) do testing.expectf(t, false, "%s", b)
	testing.expect(t, clay.GetElementData(clay.ID("atlas_prop_tgt_loaded", 0)).found, "Every session toggle laid out")
	testing.expect(t, clay.GetElementData(clay.ID("atlas_prop_tgt_recall", 0)).found, "Only when relevant toggle laid out")
	testing.expect(t, clay.GetElementData(clay.ID("atlas_prop_dismiss", 0)).found, "Dismiss X button laid out")
	atlas_page.inbox_expanded = -1

	// Audit real Editor_Tab open inside Atlas's unified top tab bar
	old_win := core.window
	core.window = window_hooks_app()
	defer core.window = old_win
	r := core.run_command(core.Open_File{path = tmp_path, session = state.home}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	fcmds := ui_layout(1280, AUDIT_H)
	for b in audit(fcmds, "atlas v2 file tab", 1280) do testing.expectf(t, false, "%s", b)
	testing.expect(t, clay.GetElementData(clay.ID("ed_tools")).found, "standard editor toolbar laid out")
	testing.expect(t, clay.GetElementData(clay.ID("tab_pin_div")).found, "divider separates pinned Atlas views from file tab")
}

@(test)
atlas_subagent_profiles_card_layout_audit :: proc(t: ^testing.T) {
	dir := fmt.aprintf("%s/pd-audit-subprof-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(dir)
	context.allocator = au_reset(dir)
	if !testing.expect(t, audit_ui(), "fonts") do return
	state.settings.home_dir = dir
	defer {
		for _, x in core.terms do core.reader_stop_and_close(x)
		state.home_open = false
		atlas_page.tab = .Chat
		atlas_page.subprof_preview_open = false
		atlas_page.subprof_preview_idx = 0
		atlas_drawer_clear()
		_ = atlas_subprof_reset_arena()
		os.remove_all(dir)
	}

	state.layout.left_open = true
	state.layout.right_open = true
	_ = core.run_command(core.Set_Home{open = true}, {kind = .UI})
	atlas_page_open(.Skills_Rules)
	core.inbox_drain()
	atlas_page_sync()

	// Populate built-ins + custom global + project-scoped profiles with frontmatter chips,
	// shadowing warning, starter templates, and 5-harness native agents.
	a := atlas_subprof_reset_arena()
	atlas_page.res[.Subagents].loaded = true
	atlas_page.subagent_profiles.agents_dir = strings.clone(fmt.tprintf("%s/instructions/agents", dir), a)

	tpl_specs := [7]struct{ id, title, desc: string }{
		{"blank", "Blank", "Minimal starter subagent profile."},
		{"worker", "Implementation Worker", "Scoped implementation worker."},
		{"security-auditor", "Security Auditor", "Read-only adversarial security auditor."},
		{"test-writer", "Test Writer", "Focused test author."},
		{"blender-artist", "Blender Artist", "3D modeling and lighting specialist."},
		{"docs-writer", "Docs Writer", "Technical documentation specialist."},
		{"migration-worker", "Migration Worker", "Incremental codemod worker."},
	}
	tpls := make([dynamic]core.Atlas_Wire_Subagent_Template, 0, len(tpl_specs), a)
	for ts in tpl_specs {
		append(&tpls, core.Atlas_Wire_Subagent_Template{
			id          = strings.clone(ts.id, a),
			title       = strings.clone(ts.title, a),
			description = strings.clone(ts.desc, a),
		})
	}
	atlas_page.subagent_profiles.templates = tpls[:]

	sh_arr := make([]core.Atlas_Wire_Subagent_Shadow, 1, a)
	sh_arr[0] = core.Atlas_Wire_Subagent_Shadow{
		harness        = strings.clone("pi", a),
		account        = strings.clone("default", a),
		source_path    = strings.clone("/Users/someone/.pi/agent/agents/reviewer.md", a),
		scope_kind     = strings.clone("global", a),
		pi_native_wins = true,
		reason         = strings.clone("shadows_deckhand", a),
	}
	har_arr := make([]string, 2, a)
	har_arr[0] = strings.clone("pi", a)
	har_arr[1] = strings.clone("claude", a)
	sk_arr := make([]string, 1, a)
	sk_arr[0] = strings.clone("worktree-discipline", a)
	mcp_arr := make([]string, 1, a)
	mcp_arr[0] = strings.clone("blender", a)

	roles := [4]struct{ role, title: string, ro: bool }{
		{"worker", "Worker", false},
		{"reviewer", "Reviewer", true},
		{"researcher", "Researcher", true},
		{"simplifier", "Simplifier", true},
	}
	profs := make([dynamic]core.Atlas_Wire_Subagent_Profile, 0, 5, a)
	for r, idx in roles {
		append(&profs, core.Atlas_Wire_Subagent_Profile{
			role             = strings.clone(r.role, a),
			slug             = strings.clone(r.role, a),
			is_builtin       = true,
			scope_kind       = strings.clone("global", a),
			title            = strings.clone(r.title, a),
			read_only        = r.ro,
			mode             = strings.clone(r.ro ? "read-only" : "writer", a),
			model            = strings.clone(idx == 1 ? "antigravity/gemini-4-neon" : "", a),
			thinking         = strings.clone(idx == 1 ? "high" : "medium", a),
			cross_provider   = idx == 1,
			skills           = idx == 0 ? sk_arr : nil,
			mcp_servers      = idx == 0 ? mcp_arr : nil,
			harnesses        = idx == 1 ? har_arr : nil,
			path             = strings.clone(fmt.tprintf("%s/instructions/agents/%s.md", dir, r.role), a),
			exists           = true,
			customized       = true,
			text             = strings.clone("Custom subagent instructions for layout verification.\nRule 1: stay surgical.\n", a),
			bytes            = 3276,
			lines            = 18,
			estimated_tokens = 819,
			shadowed_by      = idx == 1 ? sh_arr : nil,
		})
	}
	append(&profs, core.Atlas_Wire_Subagent_Profile{
		role             = strings.clone("blender-artist", a),
		slug             = strings.clone("blender-artist", a),
		is_builtin       = false,
		scope_kind       = strings.clone("project", a),
		project_path     = strings.clone("/Users/someone/workspace/my-3d-project", a),
		title            = strings.clone("Blender Artist", a),
		read_only        = false,
		mode             = strings.clone("writer", a),
		model            = strings.clone("claude-bridge/claude-opus-5-5", a),
		thinking         = strings.clone("high", a),
		mcp_servers      = mcp_arr,
		path             = strings.clone("/Users/someone/workspace/my-3d-project/.deckhand/agents/blender-artist.md", a),
		exists           = true,
		customized       = true,
		text             = strings.clone("Build 3D scenes.\n", a),
		bytes            = 512,
		lines            = 12,
		estimated_tokens = 128,
	})
	atlas_page.subagent_profiles.profiles = profs[:]

	cfs := make([dynamic]core.Atlas_Wire_Subagent_Custom_File, 0, 2, a)
	append(&cfs, core.Atlas_Wire_Subagent_Custom_File{
		harness          = strings.clone("claude", a),
		name             = strings.clone("blender-stylized-asset-artist", a),
		path             = strings.clone("/Users/someone/.claude/agents/blender-stylized-asset-artist.md", a),
		scope_kind       = strings.clone("global", a),
		format           = strings.clone("md", a),
		can_archive      = true,
		shadows          = sh_arr,
		bytes            = 4096,
		lines            = 42,
		estimated_tokens = 1024,
	})
	append(&cfs, core.Atlas_Wire_Subagent_Custom_File{
		harness          = strings.clone("codex", a),
		name             = strings.clone("sec-auditor", a),
		path             = strings.clone("/Users/someone/.codex/agents/sec-auditor.toml", a),
		scope_kind       = strings.clone("project", a),
		project_path     = strings.clone("/Users/someone/workspace/my-3d-project", a),
		format           = strings.clone("toml", a),
		can_archive      = true,
		bytes            = 2048,
		lines            = 28,
		estimated_tokens = 512,
	})
	atlas_page.subagent_profiles.custom_files = cfs[:]

	// Audit at w=1024, 1280, and 1440 with zero overlaps.
	cases := [3]struct{ w: f32, right_open: bool }{{1024, false}, {1280, true}, {1440, true}}
	for tc in cases {
		state.layout.right_open = tc.right_open
		cmds := ui_layout(tc.w, AUDIT_H)
		for b in audit(cmds, fmt.tprintf("atlas subagent profiles w=%.0f right=%v", tc.w, tc.right_open), tc.w) do testing.expectf(t, false, "%s", b)
		testing.expect(t, clay.GetElementData(clay.ID("atlas_subprof_card")).found, "Subagent Profiles card laid out")
		testing.expect(t, clay.GetElementData(clay.ID("atlas_subprof_new_btn")).found, "+ New Subagent button laid out")
		testing.expect(t, clay.GetElementData(clay.ID("atlas_subprof_mode", 1)).found, "reviewer Mode toggle laid out")
		testing.expect(t, clay.GetElementData(clay.ID("atlas_subprof_reset", 2)).found, "researcher Reset button laid out")
		testing.expect(t, clay.GetElementData(clay.ID("atlas_subprof_custom_adopt", 0)).found, "custom subagent Adopt button laid out")
		testing.expect(t, clay.GetElementData(clay.ID("atlas_subprof_custom_open", 0)).found, "custom subagent Open button laid out")
	}
	state.layout.right_open = true

	// Audit each mutually-exclusive inline drawer (New Subagent with inline error, Clone, Skills/MCP Meta,
	// Reset confirm, Adopt All preview, Native Adopt) + Preview across w=1024, 1280, 1440 with zero overlap!
	atlas_page.subprof_preview_open = true
	atlas_page.subprof_preview_idx = 2
	heap := runtime.heap_allocator()
	drawer_cases := [6]struct{ label: string, el: string }{
		{"new", "atlas_subprof_new_drawer"},
		{"clone", "atlas_subprof_clone_bar"},
		{"meta", "atlas_subprof_meta_drawer"},
		{"reset", "atlas_subprof_reset_confirm"},
		{"adopt_all", "atlas_subprof_adopt_all_card"},
		{"adopt", "atlas_subprof_adopt_drawer"},
	}
	for dc, di in drawer_cases {
		switch di {
		case 0:
			atlas_drawer_set(Atlas_Drawer_Subprof_New{})
			atlas_subprof_new_err_set("No focused local project — focus a project tab or choose Global scope.")
		case 1:
			atlas_drawer_set(Atlas_Drawer_Subprof_Clone{key = strings.clone("worker", heap)})
		case 2:
			atlas_drawer_set(Atlas_Drawer_Subprof_Meta{key = strings.clone("reviewer", heap)})
		case 3:
			atlas_drawer_set(Atlas_Drawer_Subprof_Reset{role_key = strings.clone("researcher", heap)})
		case 4:
			atlas_drawer_set(Atlas_Drawer_Subprof_Adopt_All{archive = true})
		case 5:
			atlas_drawer_set(Atlas_Drawer_Subprof_Adopt{
				source_path = strings.clone("/Users/someone/.claude/agents/blender-stylized-asset-artist.md", heap),
			})
		}
		for tc in cases {
			state.layout.right_open = tc.right_open
			ocmds := ui_layout(tc.w, AUDIT_H)
			for b in audit(ocmds, fmt.tprintf("atlas subagent profiles %s w=%.0f", dc.label, tc.w), tc.w) do testing.expectf(t, false, "%s", b)
			testing.expectf(t, clay.GetElementData(clay.ID(dc.el)).found, "%s drawer element %s laid out", dc.label, dc.el)
		}
	}
	state.layout.right_open = true
}

@(test)
layout_audit_right_sidebar_v2_cards_and_prompt :: proc(t: ^testing.T) {
	context.allocator = au_reset("")
	if !testing.expect(t, audit_ui(), "fonts") do return
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("pi-v2-aud"), cwd = strings.clone("/pd-test")}
	pi := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = strings.clone("pi"), status = .Running}
	p := core.Panel{id = strings.clone("subagents"), title = strings.clone("Subagents")}
	now_ms := time.to_unix_nanoseconds(time.now()) / 1_000_000
	chips := make([]core.Panel_Chip, 3)
	chips[0] = core.Panel_Chip{label = strings.clone("claude-sonnet-4-5"), tone = .Muted}
	chips[1] = core.Panel_Chip{label = strings.clone("176k/200k"), tone = .Error}
	chips[2] = core.Panel_Chip{label = strings.clone("run_command"), tone = .Accent}
	acts := make([]core.Panel_Row_Action, 1)
	acts[0] = core.Panel_Row_Action{id = strings.clone("reply"), label = strings.clone("Reply to supervisor…"), tone = .Warning, prompt = strings.clone("Reply to supervisor…")}
	append(&p.rows,
		core.Panel_Row{text = strings.clone("Subagents · 2 running"), head = true},
		core.Panel_Row{
			text = strings.clone("● workflow · 2 agents"), title = strings.clone("workflow · 2 agents"),
			tone = .Accent, id = strings.clone("wf-aud:group"), group_id = strings.clone("wf-aud"),
			badge = strings.clone("Running"), cost_text = strings.clone("$0.32"),
			started_ms = now_ms - 95_000, clickable = true,
		},
		core.Panel_Row{
			text = strings.clone("● deckhand.worker"), title = strings.clone("deckhand.worker"),
			subtitle = strings.clone("Implement live execution right-sidebar cards and verify zero overlap"),
			tone = .Warning, id = strings.clone("wf-aud:task-1"), group_id = strings.clone("wf-aud"),
			indent = 1, badge = strings.clone("Waiting on supervisor"), cost_text = strings.clone("$0.18"),
			chips = chips, progress = 0.88, progress_tone = .Error,
			started_ms = now_ms - 45_000, clickable = true, actions = acts,
		},
	)
	append(&pi.panels, p)
	append(&s.tabs, pi)
	s.active_tab = pi.id
	append(&state.open_sessions, s)
	saved_cur := state.current_session
	saved_rw := state.layout.right_width
	saved_ro := state.layout.right_open
	state.current_session = s.id
	defer {
		panel_prompt_close()
		state.current_session = saved_cur
		state.layout.right_width = saved_rw
		state.layout.right_open = saved_ro
	}
	state.layout.right_open = true
	panel_prompt_open(pi.id, "subagents", "wf-aud:task-1", "reply", "Reply to supervisor…", "Reply to supervisor…")
	for rw in ([]f32{200, core.RIGHT_WIDTH_DEFAULT, 360}) {
		state.layout.right_width = rw
		cmds := ui_layout(1280, AUDIT_H)
		for b in audit(cmds, fmt.tprintf("v2 subagent cards rw=%.0f", rw), 1280) do testing.expectf(t, false, "%s", b)
	}
}

// Hardened layout audit across narrow centres (360, 450, 540, 660), heights (480, 860),
// and DPI (1, 2) covering every verified P1/Critical overflow & layout fixture:
//   - Banners (update, reload, claude_reload, dead_tab, holder_bar, claude held/status, comments, mod hint bar)
//   - Mod panels (28-char mod id + 8-column table)
//   - Placeholders (HELD_AWAY_TEXT, remote machine, missing session, Atlas chat empty)
//   - Focused long-text fields (140-char text across sidebar rename/filter, files rename, panel prompt, Changes, Setup, Job Sheet, Atlas)
//   - Active sidebar filter with waiting sessions
//   - 35-char Claude account tags (2 accounts)
//   - Depth-10 file trees
//   - 160-char unbroken tokens in Jobs expanded rows & Action Item
//   - Settings sp_edit_row (narrow & card_w >= 520pt)
//   - Usage empty state (116-char description)
//   - Job Sheet with Preview open + long path + Thinking/Access/Notify chips
//   - Action Item multiline
//   - Split panes (ordinary + Changes + Atlas views)
//   - Shortcuts sheet (⌘/)
@(test)
layout_hardened_adversarial_audit :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-hard-audit-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(root)
	defer os.remove_all(root)
	context.allocator = au_reset(fmt.tprintf("%s/data", root))
	if !testing.expect(t, audit_ui(), "fonts") do return

	saved_dpi := app.dpi
	saved_replica := core.replica_process
	saved_home_dir := state.settings.home_dir
	saved_remote := state.settings.remote_machines
	state.settings.home_dir = root
	state.settings.remote_machines = true
	defer {
		app.dpi = saved_dpi
		fonts_apply(theme_font_config(theme()), app.dpi)
		core.replica_process = saved_replica
		state.settings.home_dir = saved_home_dir
		state.settings.remote_machines = saved_remote
		state.live = {}
		state.reload = {}
		clear(&state.mod_bars)
		clear(&state.mod_panels)
		clear(&state.jobs)
		clear(&state.settings.claude_accounts)
		state.focus_widget = ""
		files_cancel_edit()
		setup_ui.edit = SETUP_EDIT_NONE
		setup_ui.step = 0
		setup_ui.acct_show = false
		_ = core.run_command(core.Set_Filter{text = ""}, {kind = .UI})
		spage.on = false
		spage.edit.kind = .None
		upage.on = false
		state.home_open = false
		if job_sheet_open() do _, _ = job_sheet_apply(core.Job_Sheet{open = false}, {kind = .UI})
		if action_item_open() do action_item_close(save_draft = false)
		panel_prompt_close()
		core.close_all()
	}

	// Build a depth-10 file tree project (with a minimal .git dir so Changes tab opens cleanly).
	proj_dir := fmt.tprintf("%s/deep-proj", root)
	deep := proj_dir
	for d in 1 ..= 10 {
		deep = fmt.tprintf("%s/level-%02d-segment", deep, d)
	}
	os.make_directory_all(deep)
	os.make_directory_all(fmt.tprintf("%s/.git/objects", proj_dir))
	os.make_directory_all(fmt.tprintf("%s/.git/refs", proj_dir))
	_ = os.write_entire_file(fmt.tprintf("%s/.git/HEAD", proj_dir), transmute([]u8)string("ref: refs/heads/main\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/very-long-leaf-filename-for-depth-ten-tree.odin", deep), transmute([]u8)string("package p\n"))
	r := core.run_command(core.Add_Project{cwd = proj_dir}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	pid_val := state.selected_project

	// Expand all 10 levels in the file tree.
	cur_dir := proj_dir
	for d in 1 ..= 10 {
		cur_dir = fmt.tprintf("%s/level-%02d-segment", cur_dir, d)
		_ = core.run_command(core.Files_Expand{path = cur_dir, expanded = true}, {kind = .UI})
	}

	// Two 35-char Claude accounts so Claude account tags are active in sidebar rows.
	append(&state.settings.claude_accounts,
		core.Claude_Account_Setting{dir = strings.clone("/Users/me/.claude-a"), label = strings.clone("enterprise-production-account-alpha")},
		core.Claude_Account_Setting{dir = strings.clone("/Users/me/.claude-b"), label = strings.clone("enterprise-staging-account-bravo-35")},
	)

	// Create ordinary session with a Pi tab + Dead Pi tab + Held-away tab + Claude tab + Changes tab.
	s := core.Open_Session{
		id            = core.new_id(),
		project_id    = pid_val,
		agent         = .Claude,
		pi_session_id = strings.clone("hard-sess-1"),
		cwd           = strings.clone(proj_dir),
		title         = strings.clone("Production cluster migration and database pool audit"),
	}
	t_pi := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = strings.clone("pi"), status = .Running, agent = .Idle, waiting = true}
	t_dead := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = strings.clone("dead-pi"), status = .Exited, exit = {known = true, code = 137}}
	t_away := core.Tab{id = core.new_id(), kind = core.Shell_Tab{}, title = strings.clone("held"), status = .Running, held_away = 99999}
	t_cl := core.Tab{id = core.new_id(), kind = core.Claude_Tab{account = strings.clone("/Users/me/.claude-a")}, title = strings.clone("claude"), status = .Running, agent = .Working, waiting = true}
	append(&s.tabs, t_pi, t_dead, t_away, t_cl)
	s.active_tab = t_pi.id
	append(&state.open_sessions, s)
	state.current_session = s.id

	// 160-char unbroken token in Jobs expanded row.
	tok160 := strings.repeat("abcdefghij0123456789", 8, context.temp_allocator)
	j_adv := core.Job_Row{
		id            = "j-tok",
		name          = "Long token job",
		schedule      = "0 7 * * *",
		path          = "/tmp/jobs/j-tok.md",
		enabled       = true,
		last_status   = "ok",
		last_headline = fmt.tprintf("https://example.com/%s", tok160),
	}
	append(&j_adv.recent, fmt.tprintf("- 2026-11-01 07:00 ok https://example.com/%s", tok160))
	append(&j_adv.needs_you, fmt.tprintf("token:%s", tok160))
	append(&state.jobs, j_adv)

	// Mod panel (28-char mod id + 8-column table) and Mod hint bar (160-char unbroken URL).
	mod_id_28 := "mod-twenty-eight-char-id-001"
	cols8 := make([dynamic]string, 0, 8, context.temp_allocator)
	row8 := make([dynamic]string, 0, 8, context.temp_allocator)
	for ci in 1 ..= 8 {
		append(&cols8, fmt.tprintf("Col%d", ci))
		append(&row8, fmt.tprintf("ValueLong%d", ci))
	}
	rows_tbl := make([dynamic][dynamic]string, 0, 1, context.temp_allocator)
	append(&rows_tbl, row8)
	append(&state.mod_panels, core.Mod_Panel{
		mod_id     = mod_id_28,
		session_id = s.id,
		panel_id   = "tbl1",
		kind       = "table",
		title      = "Eight column metrics table with long header",
		columns    = cols8,
		rows       = rows_tbl,
	})
	append(&state.mod_bars, core.Mod_Bar{
		mod_id     = mod_id_28,
		session_id = s.id,
		bar_id     = "bar1",
		text       = fmt.tprintf("See https://example.com/%s for details", tok160),
		tone       = "waiting",
		action_id  = "open_url",
	})

	long_input := strings.repeat("segment_0123456789_", 8, context.temp_allocator)
	rename_target := fmt.tprintf("%s/level-01-segment", core.files_root())

	expect_el :: proc(t: ^testing.T, id: clay.ElementId, label: string) {
		d := clay.GetElementData(id)
		testing.expectf(t, d.found && d.boundingBox.width > 0.5 && d.boundingBox.height > 0.5, "%s: expected non-zero box (found=%v w=%.1f h=%.1f)", label, d.found, d.boundingBox.width, d.boundingBox.height)
	}
	has_text_cmd :: proc(cmds: clay.ClayArray(clay.RenderCommand), needle: string) -> bool {
		for i in 0 ..< cmds.length {
			c := &cmds.internalArray[i]
			if c.commandType != .Text do continue
			txt := string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length])
			if strings.contains(txt, needle) do return true
		}
		return false
	}

	problems := 0
	check :: proc(t: ^testing.T, cmds: clay.ClayArray(clay.RenderCommand), label: string, w, h: f32, problems: ^int) {
		for b in audit(cmds, label, w, h = h) {
			problems^ += 1
			if problems^ <= 80 do testing.expectf(t, false, "%s", b)
		}
	}

	// Sweep narrow centres {360, 450, 540, 660}, heights {480, 860}, DPI {1, 2}.
	for dpi in ([]f32{1, 2}) {
		app.dpi = dpi
		fonts_apply(theme_font_config(theme()), dpi)
		for log_h in ([]f32{480, 860}) {
			h := log_h * dpi
			for centre_w in ([]f32{360, 450, 540, 660}) {
				state.current_session = s.id
				state.layout.left_open = true
				state.layout.right_open = true
				state.layout.left_width = 240
				state.layout.right_width = 240
				w := (240 + centre_w + 240) * dpi
				tag := fmt.tprintf("dpi=%.0f c=%.0f h=%.0f", dpi, centre_w, log_h)

				// 1. Banners (update, holder, reload, claude_reload, comments, mod bar) + Mod panel + 35-char Claude account tag + active sidebar filter.
				_ = core.run_command(core.Set_Filter{text = "nomatch-filter-xyz"}, {kind = .UI})
				tf_set(&filter_field, "nomatch-filter-xyz")
				core.replica_process = true
				state.live.update = {offered = true, release = {version = "0.99.0"}, phase = .None}
				state.live.holder_lost = {lost = true, alive = true, sessions = 3, stop = true}
				state.reload.from_save = true
				state.reload.claude.from_save = true
				if cs := core.find_session(s.id); cs != nil {
					append(&cs.comments, core.Pending_Comment{id = core.new_id(), tab_id = t_pi.id, what = "src/main.odin:12", text = "Please verify overflow behavior"})
				}
				state.layout.left_tab = .Sessions
				cmds1 := ui_layout(w, h)
				expect_el(t, clay.ID("update_bar"), fmt.tprintf("%s update_bar", tag))
				expect_el(t, clay.ID("holder_bar"), fmt.tprintf("%s holder_bar", tag))
				expect_el(t, clay.ID("reload_bar"), fmt.tprintf("%s reload_bar", tag))
				expect_el(t, clay.ID("claude_reload_bar"), fmt.tprintf("%s claude_reload_bar", tag))
				expect_el(t, clay.ID("cm_strip"), fmt.tprintf("%s cm_strip", tag))
				testing.expectf(t, has_text_cmd(cmds1, "[mod:"), "%s: mod bar rendered", tag)
				testing.expectf(t, has_text_cmd(cmds1, "mod: "), "%s: mod panel rendered", tag)
				check(t, cmds1, fmt.tprintf("%s banners+mod+filter", tag), w, h, &problems)
				if cs := core.find_session(s.id); cs != nil do clear(&cs.comments)
				state.reload = {}
				state.live.update = {}
				state.live.holder_lost = {}
				core.replica_process = false
				_ = core.run_command(core.Set_Filter{text = ""}, {kind = .UI})
				tf_set(&filter_field, "")

				// 2. Depth-10 file tree + focused long-text file rename.
				state.layout.left_tab = .Files
				_ = ui_layout(w, h) // ensure tree_view has scanned proj_dir
				files_begin_edit(.Rename, rename_target, long_input)
				core.inbox_drain()
				state.focus_widget = "files_name"
				cmds2 := ui_layout(w, h)
				expect_el(t, clay.ID("files_name_box"), fmt.tprintf("%s files_name_box", tag))
				check(t, cmds2, fmt.tprintf("%s files-depth10+rename", tag), w, h, &problems)
				files_cancel_edit()
				core.inbox_drain()
				state.focus_widget = ""
				tf_set(&files_name_field, "")

				// 3. Jobs tab with 160-char unbroken token expanded.
				state.layout.left_tab = .Jobs
				jobs_ui_set("j-tok", false)
				cmds3 := ui_layout(w, h)
				expect_el(t, clay.ID("jobs_list"), fmt.tprintf("%s jobs_list", tag))
				testing.expectf(t, has_text_cmd(cmds3, "Long token job"), "%s: job row rendered", tag)
				check(t, cmds3, fmt.tprintf("%s jobs-160tok", tag), w, h, &problems)
				jobs_ui_set("", false)
				state.layout.left_tab = .Sessions

				// 4. Placeholders: HELD_AWAY_TEXT & dead tab banner.
				if cs := core.find_session(s.id); cs != nil {
					cs.active_tab = t_away.id
					cmds4a := ui_layout(w, h)
					testing.expectf(t, has_text_cmd(cmds4a, "session holder"), "%s: HELD_AWAY_TEXT rendered", tag)
					check(t, cmds4a, fmt.tprintf("%s held-away-placeholder", tag), w, h, &problems)
					cs.active_tab = t_dead.id
					cmds4b := ui_layout(w, h)
					expect_el(t, pid(core.focused_pane(), "dead_bar"), fmt.tprintf("%s dead_bar", tag))
					check(t, cmds4b, fmt.tprintf("%s dead-tab-banner", tag), w, h, &problems)
					cs.active_tab = t_pi.id
				}

				// 5. Focused long-text sidebar rename field.
				state.focus_widget = "rename_session"
				rename_session = s.pi_session_id
				tf_set(&rename_field, long_input)
				cmds5 := ui_layout(w, h)
				expect_el(t, clay.ID("rename_field"), fmt.tprintf("%s rename_field", tag))
				check(t, cmds5, fmt.tprintf("%s sidebar-rename-long", tag), w, h, &problems)
				state.focus_widget = ""
				tf_set(&rename_field, "")

				// 6. Settings page with sp_edit_row open (both narrow centre and wide card_w >= 520pt).
				if log_h == 860 {
					settings_page_open(.Machines)
					core.inbox_drain()
					sp_edit_begin(.Add_Machine, core.MACHINE_ADD_ROW, long_input)
					core.inbox_drain()
					_ = ui_layout(w, h)
					cmds6 := ui_layout(w, h)
					expect_el(t, clay.ID("spage"), fmt.tprintf("%s spage", tag))
					expect_el(t, clay.ID("sp_edit_box"), fmt.tprintf("%s sp_edit_box", tag))
					check(t, cmds6, fmt.tprintf("%s settings-sp_edit_row", tag), w, h, &problems)
					spage.edit.kind = .None
					spage.on = false
					state.focus_widget = ""
					state.current_session = s.id // restore session cleared by settings_page_open
				}

				// 7. Usage empty state (116-char description).
				if log_h == 860 {
					saved_u := state.usage
					state.usage = nil
					usage_page_open()
					core.inbox_drain()
					cmds7 := ui_layout(w, h)
					expect_el(t, clay.ID("upage"), fmt.tprintf("%s upage", tag))
					testing.expectf(t, has_text_cmd(cmds7, "Usage"), "%s: usage page rendered", tag)
					check(t, cmds7, fmt.tprintf("%s usage-empty", tag), w, h, &problems)
					upage.on = false
					state.usage = saved_u
					state.current_session = s.id
				}

				// 8. Job Sheet with Preview open + long path + Thinking/Access/Notify chips + long field.
				if log_h == 860 && (centre_w == 360 || centre_w == 660) {
					_, _ = job_sheet_apply(core.Job_Sheet{open = true}, {kind = .UI})
					job_sheet.show_note = true
					tf_set(&job_sheet.fields[.Name], long_input)
					tf_set(&job_sheet.fields[.Model], "anthropic/claude-opus-4-6:high")
					job_sheet.focus = .Name
					cmds8 := ui_layout(w, h)
					expect_el(t, clay.ID("jobsheet_head"), fmt.tprintf("%s jobsheet_head", tag))
					expect_el(t, clay.ID("jsfield", u32(Sheet_Field.Name)), fmt.tprintf("%s jsfield", tag))
					check(t, cmds8, fmt.tprintf("%s job-sheet-preview", tag), w, h, &problems)
					_, _ = job_sheet_apply(core.Job_Sheet{open = false}, {kind = .UI})
				}

				// 9. Action Item multiline modal with 160-char unbroken token.
				if log_h == 860 && (centre_w == 360 || centre_w == 660) {
					bridge := core.Caller{kind = .Panel, tab_id = t_pi.id}
					_ = core.run_command(core.Action_Items_Set{
						tab_id = t_pi.id,
						items  = []core.Action_Item_In{{
							id              = "hard-action-item-id-32-chars-001",
							rev             = 1,
							title           = "Verify unbroken token wrap",
							body            = fmt.tprintf("Token: %s and trailing context sentence.", tok160),
							default_plan    = fmt.tprintf("Plan with %s", tok160),
							mode            = .Single,
							options         = []core.Action_Item_Option_In{{label = "Approve rollout across all regions immediately", description = "Verify health checks before cutover."}},
							allow_free_text = true,
							status          = .Open,
						}},
					}, bridge)
					opened := action_item_open_for(t_pi.id, "hard-action-item-id-32-chars-001")
					testing.expectf(t, opened, "%s: action item opened", tag)
					if opened {
						action_item_ui.focus = .Field
						tf_set(&action_item_ui.field, long_input)
						cmds9 := ui_layout(w, h)
						expect_el(t, clay.ID("act_body"), fmt.tprintf("%s act_body", tag))
						expect_el(t, clay.ID("actfield"), fmt.tprintf("%s actfield", tag))
						check(t, cmds9, fmt.tprintf("%s action-item-multiline", tag), w, h, &problems)
						action_item_close(save_draft = false)
					}
				}

				// 10. Shortcuts sheet (⌘/).
				if centre_w == 360 || centre_w == 660 {
					state.focus_widget = "shortcuts"
					cmds10 := ui_layout(w, h)
					expect_el(t, clay.ID("sheet_box"), fmt.tprintf("%s shortcuts sheet", tag))
					check(t, cmds10, fmt.tprintf("%s shortcuts-sheet", tag), w, h, &problems)
					state.focus_widget = ""
				}
			}
		}
	}

	// 11. Setup sheet (accounts step + long-text setup_field_box), Changes tab, Atlas page, and Split panes (1x, 860h).
	app.dpi = 1
	fonts_apply(theme_font_config(theme()), 1)
	state.current_session = s.id
	state.layout.left_open = true
	state.layout.right_open = true
	state.layout.left_width = 240
	state.layout.right_width = 240
	{
		w := f32(240 + 450 + 240)
		// Setup sheet with path input active (step 3 = Accounts when acct_show is true).
		setup_ui.acct_show = true
		setup_ui.step = 3
		setup_ui.edit = SETUP_EDIT_PATH
		tf_set(&setup_ui.field, long_input)
		state.focus_widget = "setup"
		cmds_setup := ui_layout(w, 860)
		expect_el(t, clay.ID("setup_field_box"), "setup_field_box")
		check(t, cmds_setup, "setup-sheet-field", w, 860, &problems)
		state.focus_widget = ""
		setup_ui.edit = SETUP_EDIT_NONE
		setup_ui.acct_show = false
		setup_ui.step = 0

		// Atlas page (Memory Browse + Memory Search with atlas_mem_box).
		_ = core.run_command(core.Set_Home{open = true}, {kind = .UI})
		atlas_page_open(.Memory)
		core.inbox_drain()
		atlas_page_sync()
		atlas_page.res[.Overview].loaded = true
		atlas_page.mem_mode = .Browse
		cmds_atlas_b := ui_layout(w, 860)
		expect_el(t, clay.ID("atlas_mem_browse_wrap"), "atlas_mem_browse_wrap")
		check(t, cmds_atlas_b, "atlas-memory-browse", w, 860, &problems)
		atlas_page.mem_mode = .Search
		state.focus_widget = "atlas_memory_search"
		tf_set(&atlas_page.mem_field, long_input)
		cmds_atlas := ui_layout(w, 860)
		expect_el(t, clay.ID("atlas_mem_box"), "atlas_mem_box")
		check(t, cmds_atlas, "atlas-memory-search", w, 860, &problems)
		state.focus_widget = ""
		state.home_open = false
		atlas_page.tab = .Chat
		atlas_page.mem_mode = .Browse
		state.current_session = s.id
	}
	if cs := core.find_session(s.id); cs != nil {
		// Changes tab with long commit message field (opened via core.Changes_Open so Changes_View exists).
		r_ch := core.run_command(core.Changes_Open{}, {kind = .UI})
		testing.expect(t, r_ch.ok, r_ch.error)
		state.focus_widget = "changes_message"
		tf_set(&changes_message_field, long_input)
		cmds_ch := ui_layout(240 + 450 + 240, 860)
		expect_el(t, pid(core.focused_pane(), "ch_field"), "changes ch_field")
		check(t, cmds_ch, "changes-tab-field", 240 + 450 + 240, 860, &problems)
		state.focus_widget = ""
		tf_set(&changes_message_field, "")
		cs.active_tab = t_pi.id

		// Split panes (ordinary + Changes).
		_ = core.run_command(core.Split_Pane{direction = .Right}, {kind = .UI})
		for centre_w in ([]f32{450, 660}) {
			w := 240 + centre_w + 240
			cmds_sp := ui_layout(w, 860)
			testing.expectf(t, len(cs.panes) >= 2, "split panes active (got %d)", len(cs.panes))
			check(t, cmds_sp, fmt.tprintf("split-panes c=%.0f", centre_w), w, 860, &problems)
		}
	}

	testing.expectf(t, problems == 0, "%d hardened adversarial layout problems", problems)
}

@(test)
layout_audit_ui_picker_narrow_and_dpi2 :: proc(t: ^testing.T) {
	context.allocator = au_reset("")
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer {
		if picker_open() do picker_close()
		picker_destroy()
		state.mod_prompt = {}
		delete(mod_prompt_ui.field.buf)
		delete(mod_prompt_ui.filter.buf)
		mod_prompt_ui = {}
		app.dpi = 1
		fonts_apply(theme_font_config(theme()), 1)
	}

	problems := 0
	check :: proc(t: ^testing.T, cmds: clay.ClayArray(clay.RenderCommand), tag: string, w, h: f32, problems: ^int) {
		for b in audit(cmds, tag, w, h = h) {
			testing.expectf(t, false, "%s", b)
			problems^ += 1
		}
	}

	// Build 260 provider-grouped model options with long realistic IDs.
	provs := [4]string{"anthropic", "antigravity", "claude-bridge", "openai-codex"}
	model_opts := make([dynamic]Picker_Option, 0, 260, context.temp_allocator)
	for i in 0 ..< 260 {
		p := provs[i % 4]
		append(&model_opts, Picker_Option{
			id           = fmt.tprintf("%s/very-long-model-identifier-preview-2026-%03d", p, i),
			label        = fmt.tprintf("very-long-model-identifier-preview-2026-%03d", i),
			group        = p,
			detail       = i % 2 == 0 ? "thinking" : "",
			search_extra = fmt.tprintf("%s/very-long-model-identifier-preview-2026-%03d", p, i),
			checked      = i == 3,
		})
	}

	// Build 40 multi-select project options with long paths and badges.
	multi_opts := make([dynamic]Picker_Option, 0, 40, context.temp_allocator)
	for i in 0 ..< 40 {
		append(&multi_opts, Picker_Option{
			id      = fmt.tprintf("/Users/developer/workspace/organization-monorepo/service-component-%02d", i),
			label   = fmt.tprintf("service-component-with-long-name-%02d", i),
			detail  = fmt.tprintf("~/workspace/organization-monorepo/service-component-%02d", i),
			badge   = i == 0 ? "focused" : (i == 1 ? "open" : ""),
			checked = i < 3,
		})
	}
	multi_presets := [?]Picker_Preset{
		{id = "global", label = "Global (all)", active = false},
		{id = "only_focused", label = "Only service-component-with-long-name-00", active = false},
		{id = "all", label = "All"},
	}

	for dpi in ([2]f32{1, 2}) {
		app.dpi = dpi
		fonts_apply(theme_font_config(theme()), dpi)
		for log_w in ([2]f32{WINDOW_MIN_W, 1024}) {
			for log_h in ([2]f32{540, 860}) {
				w := log_w * dpi
				h := log_h * dpi

				// 1. Single-select 260-model picker anchored near top-right (tests horizontal clamp + scroll_thumb + custom footer).
				picker_open_with({
					mode         = .Single,
					anchor       = {w - px(140), px(90), px(120), px(28)},
					searchable   = true,
					allow_custom = true,
					placeholder  = "Search models (provider/id)…",
				}, model_opts[:])
				tf_set(&picker.search, "claude")
				picker_rebuild_rows()
				cmds1 := ui_layout(w, h)
				testing.expect(t, clay.GetElementData(clay.ID("picker")).found, "single picker laid out")
				testing.expect(t, clay.GetElementData(clay.ID("picker_custom")).found, "custom footer laid out")
				check(t, cmds1, fmt.tprintf("picker-single dpi=%.0f %.0fx%.0f", dpi, log_w, log_h), w, h, &problems)
				picker_close()

				// 2. Multi-select 40-item picker anchored near bottom edge (tests flip-above + presets + footer + scroll_thumb).
				picker_open_with({
					mode            = .Multi,
					anchor          = {px(40), h - px(48), px(180), px(28)},
					searchable      = true,
					empty_means_all = true,
					empty_all_label = "All projects (Global)",
					apply_label     = "Apply",
					presets         = multi_presets[:],
				}, multi_opts[:])
				cmds2 := ui_layout(w, h)
				testing.expect(t, clay.GetElementData(clay.ID("picker")).found, "multi picker laid out")
				testing.expect(t, clay.GetElementData(clay.ID("picker_foot")).found, "multi picker footer laid out")
				testing.expect(t, picker.box_rect[1] + picker.box_rect[3] <= h - px(SP_2) + 1, "flipped picker stays inside viewport")
				check(t, cmds2, fmt.tprintf("picker-multi-flip dpi=%.0f %.0fx%.0f", dpi, log_w, log_h), w, h, &problems)
				picker_close()

				// 3. Mod .Pick prompt with 40 long options + search filter + scroll_thumb.
				mod_items := make([dynamic]string, 0, 40, context.temp_allocator)
				for i in 0 ..< 40 {
					append(&mod_items, fmt.tprintf("very-long-mod-pick-option-for-narrow-window-verification-%02d", i))
				}
				state.mod_prompt = {
					request_id = u64(1000 + int(dpi) * 100 + int(log_w)),
					kind       = .Pick,
					mod_id     = "audit-mod",
					prompt     = "Select one of many long options without overflowing narrow viewports",
					items      = mod_items,
				}
				mod_prompt_ui = {}
				cmds3 := ui_layout(w, h)
				testing.expect(t, clay.GetElementData(clay.ID("mod_prompt_filter_box")).found, "mod_prompt filter laid out")
				testing.expect(t, clay.GetElementData(clay.ID("mod_prompt_thumb")).found, "mod_prompt thumb laid out")
				check(t, cmds3, fmt.tprintf("mod-prompt-pick dpi=%.0f %.0fx%.0f", dpi, log_w, log_h), w, h, &problems)
				state.mod_prompt = {}
				mod_prompt_ui = {}
			}
		}
	}

	testing.expectf(t, problems == 0, "%d picker layout audit problems", problems)
}
