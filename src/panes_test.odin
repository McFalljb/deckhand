package main

// Panes (panes.odin; docs/plans/split-panes.md): small-scope exhaustive DFS + reference twin,
// geometry/limit/Clay-ID properties, focused vs on-screen accessor & action matrices, agent-open
// placement, pointer/drag/leave routing, and narrow-pane layout/bar containment invariants.
// Every command any unit test runs is followed by workspace_panes_check (after_command_check).

import "base:runtime"
import "core:fmt"
import "core:log"
import "core:mem"
import "core:os"
import "core:reflect"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

// ---- Shared cross-file test helpers (used by pane_motion_test, panes_drag_test, atlas_unified_ui_test) ----

@(init)
pt_check_every_command :: proc "contextless" () {
	when !core.TEST_HOOKS || !ODIN_TEST do return
	core.after_command_check = proc(cmd: core.Command) {
		if !pt_on_heap(context.allocator) do log.errorf("%v ran on the test runner's allocator (freed when the test ends): set context.allocator = runtime.heap_allocator() first", reflect.union_variant_typeid(cmd))
		if why := core.workspace_panes_check(); why != "" do log.errorf("panes broken after %v: %s", reflect.union_variant_typeid(cmd), why)
	}
}

pt_on_heap :: proc(a: runtime.Allocator) -> bool {
	a := a
	for a.procedure == mem.tracking_allocator_proc do a = (^mem.Tracking_Allocator)(a.data).backing
	return a.procedure == runtime.heap_allocator_proc
}

pt_one :: proc(n: int) -> ^core.Open_Session {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	state^ = core.State{}
	app.window_active = true
	core.platform, win_os = {}, {}
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("pi-pt"), cwd = "/tmp/pt"}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running})
	for i in 0 ..< n do append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Shell_Tab{}, title = fmt.aprintf("shell %d", i + 1), status = .Running})
	s.active_tab = s.tabs[0].id
	core.session_panes_init(&s)
	append(&state.open_sessions, s)
	state.current_session = s.id
	return &state.open_sessions[0]
}

Two :: struct {
	s:                                  ^core.Open_Session,
	a, b:                               u64,
	pi, shell, editor, browser, app_id: u64,
	term:                               ^core.Term,
	view:                               ^Term_View,
}

pt_two :: proc() -> Two {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	state^ = core.State{}
	app.window_active = true
	core.platform, win_os = {}, {}
	x: Two
	x.a, x.b = core.new_id(), core.new_id()
	split := core.new_id()
	x.pi, x.shell, x.editor, x.browser, x.app_id = core.new_id(), core.new_id(), core.new_id(), core.new_id(), core.new_id()
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("pi-two"), cwd = "/tmp/pt"}
	append(&s.tabs, core.Tab{id = x.pi, kind = core.Pi_Tab{}, title = "pi", status = .Running, agent = .Idle, pane = x.a})
	append(&s.tabs, core.Tab{id = x.shell, kind = core.Shell_Tab{}, title = "shell 1", status = .Running, pane = x.a})
	append(&s.tabs, core.Tab{id = x.editor, kind = core.Editor_Tab{path = "/tmp/pt/a.txt"}, title = "a.txt", status = .Running, pane = x.b})
	append(&s.tabs, core.Tab{id = x.browser, kind = core.Browser_Tab{url = "about:blank"}, title = "Browser", status = .Running, pane = x.b})
	append(&s.tabs, core.Tab{id = x.app_id, kind = core.App_Tab{}, title = "app", status = .Running, pane = x.b})
	append(&s.panes, core.Pane{id = x.a, active = x.shell, slot = 0}, core.Pane{id = x.b, active = x.browser, slot = 1})
	append(&s.nodes, core.Layout_Node{id = split, dir = .Right, ratio = 0.5, a = 1, b = 2, parent = -1})
	append(&s.nodes, core.Layout_Node{id = x.a, leaf = true, pane = x.a, parent = 0}, core.Layout_Node{id = x.b, leaf = true, pane = x.b, parent = 0})
	s.root = 0
	s.focused_pane = x.b
	append(&s.pane_mru, x.a, x.b)
	s.active_tab = x.browser
	append(&state.open_sessions, s)
	state.current_session = s.id
	x.s = &state.open_sessions[0]
	x.term = new(core.Term)
	core.terms[x.shell] = x.term
	x.view = new(Term_View)
	x.view.tab_id = x.shell
	term_views[x.shell] = x.view
	ed := new(Editor)
	ed.tab_id = x.editor
	editors[x.editor] = ed
	br := new(Browser)
	br.tab_id = x.browser
	browsers[x.browser] = br
	ap := new(App_Proc)
	ap.tab_id, ap.pid = x.app_id, 1
	apps[x.app_id] = ap
	app.window_active = true
	return x
}

pt_two_done :: proc(x: Two) {
	delete_key(&core.terms, x.shell)
	delete_key(&term_views, x.shell)
	free(x.view)
	delete_key(&editors, x.editor)
	delete_key(&browsers, x.browser)
	delete_key(&apps, x.app_id)
	core.platform, win_os = {}, {}
}

pt_strip_titles :: proc(s: ^core.Open_Session, pane: u64) -> string {
	b := strings.builder_make(context.temp_allocator)
	for t in s.tabs do if t.pane == pane {
		if strings.builder_len(b) > 0 do strings.write_string(&b, ",")
		strings.write_string(&b, t.title)
	}
	return strings.to_string(b)
}

PT_UI :: core.Caller{kind = .UI}

centre_reset :: proc() {
	app.centre = {}
	core.pane_centre = {}
}

// ---- File-private LIFO fixtures & helpers ----

@(private = "file")
pn_reset_ui :: proc() {
	core.inbox_drain()
	menu_close()
	centre_reset()
	state.focus_widget = ""
	browser_url_tab = 0
	page_prompt_tab = 0
	pointer_capture = {}
	pointer_pane = 0
}

// Registers free_all(context.temp_allocator) FIRST so it runs LAST in LIFO cleanup order.
@(private = "file")
pn_begin :: proc(t: ^testing.T) -> runtime.Allocator {
	testing.cleanup(t, proc(_: rawptr) { free_all(context.temp_allocator) }, nil)
	return runtime.heap_allocator()
}

@(private = "file")
pn_one :: proc(t: ^testing.T, n: int) -> ^core.Open_Session {
	s := pt_one(n)
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		pn_reset_ui()
	}, nil)
	return s
}

@(private = "file")
pn_two :: proc(t: ^testing.T) -> Two {
	x := pt_two()
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		xp := (^Two)(p)
		pn_reset_ui()
		pt_two_done(xp^)
		free(xp, runtime.heap_allocator())
	}, new_clone(x, runtime.heap_allocator()))
	return x
}

@(private = "file")
pn_check :: proc(t: ^testing.T, s: ^core.Open_Session, loc := #caller_location) {
	when ODIN_TEST do testing.expect_value(t, core.panes_tree_check(s), "", loc = loc)
	testing.expect_value(t, core.workspace_panes_check(), "", loc = loc)
}

@(private = "file")
pn_focus_id :: proc(cmd: core.Command, ok: bool) -> u64 {
	if !ok do return 0
	f, is := cmd.(core.Focus_Tab)
	return is ? f.tab_id : 0
}

@(private = "file")
pn_action_offered :: proc(id: string) -> bool {
	for a in ACTIONS do if a.id == id {
		_, ok := a.make()
		return ok
	}
	return false
}

@(private = "file")
pn_layout_passes :: proc(s: ^core.Open_Session, w, h: f32, passes := 3) {
	for _ in 0 ..< passes {
		_ = ui_layout(w, h)
		ui_pane_rects(s)
	}
}

// ---- 1. Small-scope exhaustive DFS + reference twin (Rules 1, 2, 5, 6) ----

@(test)
panes_tree_dfs_reference_model :: proc(t: ^testing.T) {
	context.allocator = pn_begin(t)
	along :: proc(s: ^core.Open_Session, idx: int, dir: core.Split_Dir) -> int {
		node := s.nodes[idx]
		if node.leaf || node.dir != dir do return 1
		return along(s, node.a, dir) + along(s, node.b, dir)
	}
	Op :: enum { Split_Right, Split_Down_First, Move_Shell_0, Move_Pi, Focus_Next, Close_Focused, Ratio_Clamp, Equalize, Zoom_Toggle, Tab_Gone }
	Witness :: enum { Two_Panes, Three_Panes, Empty_Collapse, Pi_Non_Zero_Slot, Close_Merged, Zoom_On, Zoom_Auto_Ended, Tab_Handover, Ratio_Clamped, Equalized, Last_Pane_Refused }
	hits: bit_set[Witness]
	steps := 0

	for depth in 1 ..= 3 do for o0 in Op do for o1 in Op do for o2 in Op {
		if depth < 3 && o2 != .Split_Right || depth < 2 && o1 != .Split_Right do continue
		free_all(context.temp_allocator)
		s := pt_one(2)
		ids := [3]u64{s.tabs[0].id, s.tabs[1].id, s.tabs[2].id} // pi, sh1, sh2
		alive := [3]bool{true, true, true}
		zoomed: u64 = 0
		seq := [3]Op{o0, o1, o2}
		path := seq[:depth]

		for op in path {
			was_zoom := zoomed != 0
			switch op {
			case .Split_Right, .Split_Down_First:
				fp := s.focused_pane
				mover: u64
				for id, idx in ids do if alive[idx] && (op == .Split_Right || idx > 0) && core.pane_of_tab(s, id).id == fp && core.pane_tab_count(s, fp) > 1 {
					mover = id
					if op == .Split_Down_First do break
				}
				if mover != 0 {
					np := core.pane_split(s, fp, op == .Split_Right ? .Right : .Down, first = op == .Split_Down_First)
					if np != 0 {
						testing.expect(t, core.pane_move_tab(s, mover, np))
						zoomed = 0
						if was_zoom do hits += {.Zoom_Auto_Ended}
					}
				}
			case .Move_Shell_0, .Move_Pi:
				if len(s.panes) >= 2 {
					target_id: u64
					if op == .Move_Pi do target_id = ids[0]
					else do for id, idx in ids do if idx > 0 && alive[idx] { target_id = id; break }
					if target_id != 0 {
						from := core.pane_of_tab(s, target_id).id
						to := s.panes[0].id == from ? s.panes[len(s.panes) - 1].id : s.panes[0].id
						before := len(s.panes)
						testing.expect(t, core.pane_move_tab(s, target_id, to, op == .Move_Pi ? 1 : 0))
						if len(s.panes) < before {
							hits += {.Empty_Collapse}
							zoomed = 0
							if was_zoom do hits += {.Zoom_Auto_Ended}
						}
					}
				}
			case .Focus_Next:
				if len(s.panes) >= 2 {
					order := core.pane_leaf_order(s)
					for pid_cur, i in order do if pid_cur == s.focused_pane {
						nxt := order[(i + 1) % len(order)]
						core.pane_focus(s, nxt)
						if zoomed != nxt {
							if was_zoom do hits += {.Zoom_Auto_Ended}
							zoomed = 0
						}
						break
					}
				}
			case .Close_Focused:
				before := len(s.panes)
				r := core.run_command(core.Close_Pane{pane = s.focused_pane}, PT_UI)
				if before == 1 {
					testing.expect_value(t, r.error, "a session's last pane cannot close")
					hits += {.Last_Pane_Refused}
				} else {
					testing.expect(t, r.ok, r.error)
					hits += {.Close_Merged}
					zoomed = 0
					if was_zoom do hits += {.Zoom_Auto_Ended}
				}
			case .Ratio_Clamp:
				for n in s.nodes do if !n.leaf {
					testing.expect(t, core.pane_set_ratio(s, n.id, 0.001))
					hits += {.Ratio_Clamped}
					break
				}
			case .Equalize:
				if len(s.panes) >= 2 {
					was_skewed := false
					for n in s.nodes do if !n.leaf {
						a, b := along(s, n.a, n.dir), along(s, n.b, n.dir)
						want := clamp(f32(a) / f32(a + b), core.RATIO_MIN, 1 - core.RATIO_MIN)
						if abs(n.ratio - want) > 1e-4 do was_skewed = true
					}
					core.panes_equalize(s)
					for n in s.nodes do if !n.leaf {
						a, b := along(s, n.a, n.dir), along(s, n.b, n.dir)
						want := clamp(f32(a) / f32(a + b), core.RATIO_MIN, 1 - core.RATIO_MIN)
						if abs(n.ratio - want) > 1e-5 {
							testing.fail_now(t, fmt.tprintf("%v: equalize left node %d ratio=%v, want %v", path, n.id, n.ratio, want))
						}
					}
					if was_skewed do hits += {.Equalized}
				}
			case .Zoom_Toggle:
				r := core.run_command(core.Zoom_Pane{}, PT_UI)
				if len(s.panes) <= 1 do testing.expect_value(t, r.error, "one pane: nothing to zoom")
				else {
					testing.expect(t, r.ok, r.error)
					zoomed = zoomed == s.focused_pane ? 0 : s.focused_pane
					if zoomed != 0 do hits += {.Zoom_On}
				}
			case .Tab_Gone:
				for id, idx in ids do if idx > 0 && alive[idx] {
					before := len(s.panes)
					core.pane_tab_gone(s, id)
					for tab, ti in s.tabs do if tab.id == id { ordered_remove(&s.tabs, ti); break }
					alive[idx] = false
					hits += {.Tab_Handover}
					if len(s.panes) < before {
						hits += {.Empty_Collapse}
						zoomed = 0
						if was_zoom do hits += {.Zoom_Auto_Ended}
					}
					break
				}
			}

			steps += 1
			if len(s.panes) == 2 do hits += {.Two_Panes}
			if len(s.panes) == 3 do hits += {.Three_Panes}
			if core.pane_of_tab(s, ids[0]).slot != 0 do hits += {.Pi_Non_Zero_Slot}

			// Structural invariants + reference twin + area conservation + visibility law + 0 PTYs.
			when ODIN_TEST {
				if why := core.panes_tree_check(s); why != "" do testing.fail_now(t, fmt.tprintf("%v: %s", path, why))
			}
			if why := core.workspace_panes_check(); why != "" do testing.fail_now(t, fmt.tprintf("%v: %s", path, why))
			if s.tabs[0].id != ids[0] || s.active_tab != core.session_focused_id(s) || core.session_zoomed(s) != zoomed || len(core.terms) != 0 {
				testing.fail_now(t, fmt.tprintf("%v: twin mismatch zoom=%d/%d active=%d", path, core.session_zoomed(s), zoomed, s.active_tab))
			}
			live_n := 0
			for ok, idx in alive {
				if ok do live_n += 1
				_, ft, _ := core.find_tab(ids[idx])
				if (ft != nil) != ok do testing.fail_now(t, fmt.tprintf("%v: tab[%d] presence mismatch", path, idx))
				if ok {
					p := core.pane_of_tab(s, ids[idx])
					want_shown := p.active == ids[idx] && (zoomed == 0 || zoomed == p.id)
					if core.tab_on_screen(ids[idx]) != want_shown || core.tab_focused(ids[idx]) != (ids[idx] == s.active_tab) {
						testing.fail_now(t, fmt.tprintf("%v: visibility law failed for tab[%d]", path, idx))
					}
				}
			}
			if len(s.tabs) != live_n do testing.fail_now(t, fmt.tprintf("%v: tab count %d != %d", path, len(s.tabs), live_n))
			rs := core.pane_rects(s, {0, 0, 1000, 600}, 0, 0, 0)
			area: f32
			for pr in rs {
				if pr.rect.x < -0.5 || pr.rect.y < -0.5 || pr.rect.x + pr.rect.z > 1000.5 || pr.rect.y + pr.rect.w > 600.5 {
					testing.fail_now(t, fmt.tprintf("%v: rect out of bounds %v", path, pr.rect))
				}
				area += pr.rect.z * pr.rect.w
			}
			if len(rs) != len(s.panes) || abs(area - 600_000) > 1.0 do testing.fail_now(t, fmt.tprintf("%v: area=%v", path, area))
		}
		core.session_panes_free(s)
		for tab in s.tabs do if tab.title != "pi" do delete(tab.title)
		delete(s.tabs)
		delete(s.pi_session_id)
		state.current_session = 0
		delete(state.open_sessions)
		state.open_sessions = nil
	}
	testing.expect(t, steps > 500)
	for w in Witness do testing.expectf(t, w in hits, "witness %v never reached", w)
}

// ---- 2. Geometry, limits, bare-session materialization, strip order, and Clay ID bijectivity ----

@(test)
panes_geometry_limits_and_ids_properties :: proc(t: ^testing.T) {
	context.allocator = pn_begin(t)

	// pidi bijectivity & slot-0 backward compatibility across slots 0..3 and boundary indices.
	seen_ids := make(map[u32]string, context.temp_allocator)
	for slot in 0 ..< 4 {
		p := core.Pane{slot = slot}
		for i in ([]int{0, 1, 65535, 65536, 65537, 1 << 20}) {
			id := pidi(&p, "chrow", i)
			if slot == 0 do testing.expect_value(t, id, clay.ID("chrow", u32(i)))
			key := fmt.tprintf("slot %d row %d", slot, i)
			if other, dup := seen_ids[id.id]; dup do testing.expectf(t, false, "%s collides with %s", key, other)
			seen_ids[id.id] = key
		}
		testing.expect_value(t, pid(&p, "chrow").id, pidi(&p, "chrow", 0).id)
	}
	p0, p2 := core.Pane{slot = 0}, core.Pane{slot = 2}
	testing.expect(t, pid(&p0, "terminal") == clay.ID("terminal") && pid(&p2, "terminal") != pid(&p0, "terminal"))

	// Bare session reads as implicit pane; first write materializes it.
	bare := core.Open_Session{id = core.new_id()}
	append(&bare.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}}, core.Tab{id = core.new_id(), kind = core.Shell_Tab{}})
	bare.active_tab = bare.tabs[1].id
	testing.expect(t, core.session_focused_id(&bare) == bare.tabs[1].id && core.session_tab_shown(&bare, bare.tabs[1].id) && !core.session_tab_shown(&bare, bare.tabs[0].id))
	testing.expect_value(t, len(core.pane_strip(&bare, core.session_focused_pane(&bare))), 2)
	core.session_show_tab(&bare, bare.tabs[0].id)
	testing.expect(t, len(bare.panes) == 1 && bare.active_tab == bare.tabs[0].id)
	when ODIN_TEST do testing.expect_value(t, core.panes_tree_check(&bare), "")
	core.session_panes_free(&bare)
	delete(bare.tabs)

	// 4-pane leaf order, 4-way pane_neighbour symmetry, MRU collapse & close target activation.
	s := pn_one(t, 3)
	a := s.panes[0].id
	sh1, sh2, sh3 := s.tabs[1].id, s.tabs[2].id, s.tabs[3].id
	b := core.pane_split(s, a, .Right); core.pane_move_tab(s, sh3, b)
	c := core.pane_split(s, b, .Down); core.pane_move_tab(s, sh2, c)
	d := core.pane_split(s, a, .Right, first = true); core.pane_move_tab(s, sh1, d)
	order := core.pane_leaf_order(s)
	testing.expect(t, len(order) == 4 && order[0] == d && order[1] == a && order[2] == b && order[3] == c)
	for nc in ([]struct { from: u64, dir: core.Pane_Dir, want: u64 }{ {a, .Left, d}, {a, .Right, b}, {c, .Up, b}, {b, .Down, c}, {d, .Left, 0} }) {
		testing.expect_value(t, core.pane_neighbour(s, nc.from, nc.dir), nc.want)
	}
	core.pane_focus(s, c); core.pane_focus(s, b)
	core.pane_move_tab(s, sh3, a)
	testing.expect(t, core.session_pane(s, b) == nil && s.focused_pane == c && len(s.nodes) == 5)
	dt := core.session_pane(s, d).active
	core.pane_close(s, d)
	testing.expect(t, core.pane_of_tab(s, dt).id == a && core.session_pane(s, a).active == dt)
	pn_check(t, s)

	// PANES_MAX cap, Home split, exact divider/min/ratio/squeeze rects, and pinned-first strip ordering.
	s = pt_one(core.PANES_MAX + 1)
	shells := make([]u64, len(s.tabs), context.temp_allocator)
	for tab, i in s.tabs do shells[i] = tab.id
	for i in 1 ..< core.PANES_MAX {
		np := core.pane_split(s, s.panes[len(s.panes) - 1].id, i % 2 == 0 ? .Right : .Down)
		testing.expect(t, np != 0)
		core.pane_move_tab(s, shells[i], np)
	}
	testing.expect(t, len(s.panes) == core.PANES_MAX && core.pane_split(s, s.panes[0].id, .Right) == 0)
	pn_check(t, s)

	h := core.Open_Session{id = core.new_id(), home = true}
	append(&h.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, pinned = true})
	core.home_ensure_pinned_tabs(&h)
	core.session_panes_init(&h)
	hp2 := core.pane_split(&h, h.panes[0].id, .Right)
	testing.expect(t, hp2 != 0 && core.pane_move_tab(&h, h.tabs[1].id, hp2) && len(h.panes) == 2)
	when ODIN_TEST do testing.expect_value(t, core.panes_tree_check(&h), "")
	core.session_panes_free(&h); delete(h.tabs)

	s2 := pt_one(3)
	pi, pa, t1, t2, t3 := s2.tabs[0].id, s2.panes[0].id, s2.tabs[1].id, s2.tabs[2].id, s2.tabs[3].id
	testing.expect(t, core.pane_move_tab(s2, t3, pa, 0) && pt_strip_titles(s2, pa) == "pi,shell 3,shell 1,shell 2")
	pb := core.pane_split(s2, pa, .Right)
	core.pane_move_tab(s2, t1, pb); core.pane_move_tab(s2, t2, pb); core.pane_move_tab(s2, t1, pa, 0)
	testing.expect(t, s2.tabs[0].id == pi && pt_strip_titles(s2, pa) == "pi,shell 1,shell 3")
	testing.expect(t, core.pane_add_tab(s2, core.Tab{id = core.new_id(), kind = core.Shell_Tab{}, title = "late"}, pane = pb, after = 0) != nil && s2.tabs[0].id == pi)
	split := s2.nodes[s2.root].id
	rs := core.pane_rects(s2, {10, 20, 1000, 600}, 2, 240, 140)
	testing.expect(t, len(rs) == 2 && rs[0].rect == [4]f32{10, 20, 499, 600} && rs[1].rect == [4]f32{511, 20, 499, 600})
	testing.expect(t, core.pane_set_ratio(s2, split, 0.1) && !core.pane_set_ratio(s2, 12345, 0.5))
	rs = core.pane_rects(s2, {0, 0, 1000, 600}, 2, 240, 140)
	testing.expect(t, rs[0].rect.z == 240 && rs[1].rect.z == 758)
	core.pane_set_ratio(s2, split, 2)
	testing.expect_value(t, s2.nodes[s2.root].ratio, 1 - core.RATIO_MIN)
	core.pane_set_ratio(s2, split, 0.5)
	rs = core.pane_rects(s2, {0, 0, 300, 600}, 0, 240, 140)
	testing.expect(t, rs[0].rect.z == 150 && rs[1].rect.z == 150)
	pn_check(t, s2)
}

// ---- 3. Accessors, bell/seen, snapshot, keyboard routing, pane actions, and menus ----

@(test)
panes_accessors_visibility_and_keys_matrix :: proc(t: ^testing.T) {
	context.allocator = pn_begin(t)
	x := pn_two(t)
	br, ap := browsers[x.browser], apps[x.app_id]

	// Snapshot contract.
	js := core.state_json()
	split := x.s.nodes[x.s.root].id
	for w in ([]string{
		fmt.tprintf(`"focused_pane":%d`, x.b),
		fmt.tprintf(`"panes":[{{"id":%d,"slot":0,"active_tab":%d,"tabs":[%d,%d]}},{{"id":%d,"slot":1,"active_tab":%d,"tabs":[%d,%d,%d]}}]`, x.a, x.shell, x.pi, x.shell, x.b, x.browser, x.editor, x.browser, x.app_id),
		fmt.tprintf(`"layout":{{"split":%d,"dir":"right","ratio":0.500,"a":{{"pane":%d}},"b":{{"pane":%d}}}}`, split, x.a, x.b),
		fmt.tprintf(`"id":%d,"kind":"shell","title":"shell 1","status":"running","pane":%d,"on_screen":true`, x.shell, x.a),
		fmt.tprintf(`"id":%d,"kind":"pi","title":"pi","status":"running","pane":%d,"on_screen":false`, x.pi, x.a),
	}) {
		testing.expectf(t, strings.contains(js, w), "snapshot missing %s", w)
	}

	// Focused vs explicit-pane accessors + keyboard target ownership across B (browser/editor/app) & A (shell).
	testing.expect(t, core.active_tab().id == x.browser && core.key_tab().id == x.browser && core.key_term() == nil && tab_browser() == br && browser_wants_keys(br) && !app_wants_keys(ap))
	core.session_show_tab(x.s, x.editor)
	testing.expect(t, tab_editor() == editors[x.editor] && active_editor() == editors[x.editor] && tab_browser() == nil)
	core.session_show_tab(x.s, x.app_id)
	testing.expect(t, tab_app() == ap && app_wants_keys(ap) && !browser_wants_keys(br) && core.tab_on_screen(x.shell) && !core.tab_focused(x.shell))
	state.focus_widget = "palette"
	testing.expect(t, !app_wants_keys(ap))
	state.focus_widget = ""
	state.current_session = 0
	testing.expect(t, !core.tab_on_screen(x.shell) && !core.tab_focused(x.app_id))
	state.current_session = x.s.id
	core.session_show_tab(x.s, x.browser)
	state.focus_widget = "browser_url"; browser_url_tab = x.browser
	testing.expect(t, !browser_url_check())
	core.session_show_tab(x.s, x.shell)
	testing.expect(t, browser_url_check() && core.key_term() == x.term && core.active_term() == x.term && pane_app(core.session_pane(x.s, x.b)) == nil && core.pane_term(core.session_pane(x.s, x.a)) == x.term)
	core.inbox_drain(); state.focus_widget = ""; browser_url_tab = 0

	// Bell, seen, and live unfocused texture tabs (browser/app + Browser_Tabs on_screen).
	core.session_show_tab(x.s, x.pi, focus = false)
	core.session_show_tab(x.s, x.editor)
	testing.expect(t, core.status_on_screen(x.s, x.pi) && core.status_on_screen(x.s, x.editor) && !core.status_on_screen(x.s, x.browser) && core.notify_on_screen(x.s.id))
	app.window_active = false; client_test_facts()
	testing.expect(t, !core.status_on_screen(x.s, x.pi) && !core.notify_on_screen(x.s.id))
	app.window_active = true; client_test_facts()
	for &tab in x.s.tabs do tab.unseen = true
	testing.expect_value(t, len(core.status_wants_seen()), 2)
	core.status_seen(x.s)
	for tab in x.s.tabs do testing.expect(t, tab.unseen != (tab.id == x.pi || tab.id == x.editor))
	core.session_show_tab(x.s, x.shell, focus = false)
	testing.expect(t, !core.notify_on_screen(x.s.id))
	core.session_show_tab(x.s, x.pi, focus = false)
	core.run_command(core.Pi_Status_Update{tab_id = x.pi, agent = .Working}, {kind = .Panel, tab_id = x.pi})
	core.run_command(core.Pi_Status_Update{tab_id = x.pi, agent = .Idle}, {kind = .Panel, tab_id = x.pi})
	_, pt, _ := core.find_tab(x.pi)
	testing.expect(t, !pt.unseen && len(state.notices.items) == 0)

	core.session_show_tab(x.s, x.browser, focus = false)
	core.run_command(core.Focus_Pane{pane = x.a}, PT_UI)
	testing.expect(t, core.tab_on_screen(x.browser) && !browser_wants_keys(br))
	bt_res := core.run_command(core.Browser_Tabs{session = x.s.id}, {kind = .Control})
	testing.expectf(t, strings.contains(bt_res.data, `"on_screen":true`), "%s", bt_res.data)
	core.session_show_tab(x.s, x.app_id, focus = false)
	testing.expect(t, core.tab_on_screen(x.app_id) && !app_wants_keys(ap) && pane_app(core.session_pane(x.s, x.b)) == ap)

	// Per-pane tab keys, pane actions (2-pane & 1-pane), key fallthrough, and Markdown preview pane routing.
	_, ed, _ := core.find_tab(x.editor)
	ed.kind = core.Markdown_Tab{path = "/tmp/pt/a.md"}
	mv_md := new(Md_View)
	md_views[x.editor] = mv_md
	Md_Clean :: struct { id: u64, v: ^Md_View }
	testing.cleanup(t, proc(p: rawptr) {
		c := (^Md_Clean)(p); delete_key(&md_views, c.id); free(c.v, runtime.heap_allocator()); free(c, runtime.heap_allocator())
	}, new_clone(Md_Clean{x.editor, mv_md}, runtime.heap_allocator()))
	core.session_show_tab(x.s, x.editor, focus = false)
	testing.expect(t, md_preview_shown(core.session_pane(x.s, x.b)) && !md_preview_shown(core.session_pane(x.s, x.a)))

	core.session_show_tab(x.s, x.browser)
	testing.expect(t, pn_focus_id(tab_nth(0)) == x.editor && pn_focus_id(tab_nth(2)) == x.app_id && pn_focus_id(tab_step(1)) == x.app_id && pn_focus_id(tab_step(-1)) == x.editor)
	_, ok3 := tab_nth(3)
	testing.expect(t, !ok3)
	core.session_show_tab(x.s, x.app_id)
	testing.expect_value(t, pn_focus_id(tab_step(1)), x.editor)
	for a in ACTIONS do if a.id == "close_tab" {
		cmd, ok2 := a.make()
		ct, is := cmd.(core.Close_Tab)
		testing.expect(t, ok2 && is && ct.tab_id == x.app_id)
	}
	core.session_show_tab(x.s, x.shell)
	testing.expect(t, pn_focus_id(tab_nth(0)) == x.pi && pn_focus_id(tab_step(1)) == x.pi)

	core.session_show_tab(x.s, x.browser)
	c1, ok1 := pane_split_action(.Right); c2, ok2 := pane_move_action(.Left); c3, ok3b := pane_move_action(.Down); c4, ok4 := pane_focus_action(.Left); _, ok_r := pane_focus_action(.Right)
	testing.expect(t, ok1 && c1.(core.Split_Pane).direction == .Right && c1.(core.Split_Pane).tab_id == 0)
	testing.expect(t, ok2 && c2.(core.Move_Tab).tab_id == x.browser && c2.(core.Move_Tab).pane == x.a)
	testing.expect(t, ok3b && c3.(core.Split_Pane).direction == .Down && c3.(core.Split_Pane).pane == x.b)
	testing.expect(t, ok4 && c4.(core.Focus_Pane).direction == "left" && !ok_r)
	k, kok := parse_keys("⌃⇧⌘←")
	testing.expect(t, kok && k.code == .LEFT && k.mods == sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT | sapp.MODIFIER_CTRL)

	core.run_command(core.Close_Pane{pane = x.b}, PT_UI)
	_, ok_f := pane_focus_action(.Left)
	c5, ok5 := pane_move_action(.Right)
	testing.expect(t, !ok_f && ok5 && c5.(core.Split_Pane).tab_id == x.browser && !pn_action_offered("close_pane"))
	w_ev := sapp.Event{type = .KEY_DOWN, key_code = .W, modifiers = sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT}
	d_ev := sapp.Event{type = .KEY_DOWN, key_code = .D, modifiers = sapp.MODIFIER_SUPER}
	core.pane_centre_set(300, 300, 1)
	testing.expect(t, !pane_key(&w_ev) && pane_key(&d_ev))
	core.inbox_drain()
	testing.expect_value(t, len(core.terms), 1)

	// Menu_New & Menu_Tab items.
	s := pt_one(1)
	labels :: proc() -> string {
		b := strings.builder_make(context.temp_allocator)
		for it in menu_items() do if !it.sep do fmt.sbprintf(&b, "%s|", it.label)
		return strings.to_string(b)
	}
	menu.target = Menu_New{}
	testing.expect(t, strings.has_suffix(labels(), "Split pane right|Split pane down|"))
	core.run_command(core.Focus_Tab{s.tabs[1].id}, PT_UI); menu.target = Menu_Tab(s.tabs[1].id)
	testing.expect_value(t, labels(), "Split pane right|Split pane down|Move tab to the pane left|Move tab to the pane right|Move tab to the pane above|Move tab to the pane below|Close tab|")
	core.run_command(core.Focus_Tab{s.tabs[0].id}, PT_UI); menu.target = Menu_Tab(s.tabs[0].id)
	items := menu_items()
	cs, is_cs := items[len(items) - 1].cmd.(core.Close_Session)
	testing.expect(t, strings.has_prefix(labels(), "Split pane right|Split pane down|") && strings.has_suffix(labels(), "|Close session|") && is_cs && cs.ask)
	menu_close()
}

// ---- 4. Agent opens land behind in agent's pane (name referenced in docs/plans/split-panes.md:19) ----

@(test)
panes_agent_opens_land_in_its_pane :: proc(t: ^testing.T) {
	context.allocator = pn_begin(t)
	x := pn_two(t)
	frames_ok = -1
	dir := core.tk_dir(t, "pt-agent")
	testing.expect_value(t, os.make_directory_all(fmt.tprintf("%s/.deckhand", dir)), nil)
	testing.expect(t, core.tk_write(fmt.tprintf("%s/notes.txt", dir), "one\ntwo\n"))
	testing.expect(t, core.tk_write(fmt.tprintf("%s/.deckhand/apps.json", dir), `{"apps":[{"name":"fake","argv":["/nonexistent/deckhand-test-app"]}]}`))
	append(&state.projects, core.Project{id = core.new_id(), cwd = core.fs_real(dir)})
	x.s.cwd, x.s.project_id = core.fs_real(dir), state.projects[0].id

	opened := new([dynamic]u64, runtime.heap_allocator())
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		op := (^[dynamic]u64)(p)
		for id in op^ do core.run_command(core.Close_Tab{tab_id = id}, {kind = .Internal})
		delete(op^); free(op, runtime.heap_allocator()); browser_act_reset()
	}, opened)

	lands :: proc(t: ^testing.T, x: Two, opened: ^[dynamic]u64, r: core.Result, want_pane: u64, what: string, loc := #caller_location) -> u64 {
		testing.expectf(t, r.ok && r.created_id != 0, "%s: %s", what, r.error, loc = loc)
		if r.created_id == 0 do return 0
		append(opened, r.created_id)
		p := core.pane_of_tab(x.s, r.created_id)
		testing.expectf(t, p != nil && p.id == want_pane, "%s: want pane %d, got %v", what, want_pane, p != nil ? p.id : 0, loc = loc)
		for pn in x.s.panes do testing.expectf(t, pn.active != r.created_id, "%s: not behind", what, loc = loc)
		pn_check(t, x.s, loc = loc)
		return r.created_id
	}

	pi := core.Caller{kind = .Panel, tab_id = x.pi}
	sf_id := lands(t, x, opened, core.run_command(core.Show_File{path = "notes.txt"}, pi), x.a, "show_file")
	_, _, sf_idx := core.find_tab(sf_id)
	testing.expect_value(t, sf_idx, 1)
	lands(t, x, opened, core.run_command(core.Browser_Open{url = "https://a.example"}, pi), x.a, "browser_open")
	app_in_a := lands(t, x, opened, core.run_command(core.New_App_Tab{name = "fake"}, pi), x.a, "new_app_tab")
	testing.expect(t, core.session_pane(x.s, x.a).active == x.shell && core.session_pane(x.s, x.b).active == x.browser && x.s.focused_pane == x.b)

	// User Open_File lands front in focused pane B.
	core.run_command(core.Close_Tab{tab_id = sf_id}, {kind = .Internal})
	uf := core.run_command(core.Open_File{path = fmt.tprintf("%s/notes.txt", dir), session = x.s.id}, PT_UI)
	testing.expect(t, uf.ok && core.pane_of_tab(x.s, uf.created_id).id == x.b && x.s.active_tab == uf.created_id)
	core.run_command(core.Close_Tab{tab_id = uf.created_id}, {kind = .Internal})
	core.session_show_tab(x.s, x.browser)

	// Popup routing, Claude move tracking, App_Restart retention, pane-close handover, and foreign Control fallback.
	op := new(Act_Op); op.tab_id, op.who, op.who_tab = x.browser, .Panel, x.pi; append(&act_ops, op)
	testing.expect_value(t, browser_popup_pane(x.s, x.browser), x.a)
	browser_act_reset()
	testing.expect_value(t, browser_popup_pane(x.s, x.browser), u64(0))

	cl := core.new_id()
	append(&x.s.tabs, core.Tab{id = cl, kind = core.Claude_Tab{harness = .Claude}, title = "claude", status = .Running, pane = x.b})
	claude := core.Caller{kind = .Panel, tab_id = cl, claude = true}
	testing.expect(t, core.run_command(core.Focus_Pane{pane = x.a}, PT_UI).ok)
	lands(t, x, opened, core.run_command(core.Browser_Open{url = "https://b.example"}, claude), x.b, "claude open")
	testing.expect(t, core.run_command(core.Move_Tab{tab_id = cl, pane = x.a, index = -1}, PT_UI).ok && core.run_command(core.Focus_Pane{pane = x.b}, PT_UI).ok)
	lands(t, x, opened, core.run_command(core.Browser_Open{url = "https://c.example"}, claude), x.a, "after move")
	testing.expect(t, core.run_command(core.Move_Tab{tab_id = cl, pane = x.b, index = -1}, PT_UI).ok)
	testing.expect_value(t, core.run_command(core.App_Restart{tab_id = app_in_a}, claude).error, "could not start the app")
	testing.expect_value(t, core.pane_of_tab(x.s, app_in_a).id, x.a)
	testing.expect(t, core.run_command(core.Close_Pane{pane = x.a}, PT_UI).ok && core.pane_of_tab(x.s, x.pi).id == x.b)
	lands(t, x, opened, core.run_command(core.Browser_Open{url = "https://d.example"}, pi), x.b, "after pane close")
	np := core.run_command(core.Split_Pane{pane = x.b, direction = .Right, tab_id = x.editor}, PT_UI).created_id
	u := core.run_command(core.Browser_Open{url = "https://e.example"}, PT_UI)
	append(opened, u.created_id)
	testing.expect(t, u.ok && core.pane_of_tab(x.s, u.created_id).id == np && x.s.active_tab == u.created_id)
	lands(t, x, opened, core.run_command(core.Browser_Open{session = x.s.id, url = "https://f.example"}, {kind = .Control, tab_id = 999_999}), np, "foreign control")
	testing.expect(t, x.s.active_tab == u.created_id && core.open_pane(x.s, {kind = .UI, tab_id = x.pi}) == 0)
}

// ---- 5. Tab & terminal target rects (name referenced in src/app_call_test.odin:312) ----

@(test)
panes_tab_rect :: proc(t: ^testing.T) {
	context.allocator = pn_begin(t)
	x := pn_two(t)
	testing.cleanup(t, proc(p: rawptr) { app.pane = (^[4]f32)(p)^; free(p, runtime.heap_allocator()) }, new_clone(app.pane, runtime.heap_allocator()))
	app.pane, app.dpi = {100, 50, 1000, 600}, 1
	testing.expect_value(t, tab_rect(x.shell), [4]f32{100, 50 + TAB_STRIP_H, 499.5, 600 - TAB_STRIP_H})
	testing.expect_value(t, tab_rect(x.app_id), [4]f32{600.5, 50 + TAB_STRIP_H, 499.5, 600 - TAB_STRIP_H})
	core.session_pane(x.s, x.b).rect = {610, 52, 480, 590}
	testing.expect(t, tab_rect(x.browser) == {610, 52, 480, 590} && pane_rect(core.session_pane(x.s, x.b)) == {610, 52, 480, 590})
	state.current_session = 0
	testing.expect_value(t, tab_rect(x.browser), [4]f32{600.5, 50 + TAB_STRIP_H, 499.5, 600 - TAB_STRIP_H})
	state.current_session = x.s.id
	testing.expect_value(t, tab_rect(987654), app.pane)
	pa := core.session_pane(x.s, x.a)
	pa.frame, pa.rect = {0, 0, 500, 600}, {0, 140, 500, 460}
	core.session_show_tab(x.s, x.pi, focus = false)
	testing.expect_value(t, term_target_rect(x.shell), [4]f32{0, TAB_STRIP_H, 500, 600 - TAB_STRIP_H})
	s := pt_one(1)
	testing.expect_value(t, tab_rect(s.tabs[1].id), app.pane)
}

// ---- 6. Pointer press/capture, terminal drags, leave events, and editor hit/paging ----

@(test)
panes_pointer_capture_drag_and_leave :: proc(t: ^testing.T) {
	context.allocator = pn_begin(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	x := pn_two(t)
	testing.cleanup(t, proc(p: rawptr) { app.pane = (^[4]f32)(p)^; free(p, runtime.heap_allocator()) }, new_clone(app.pane, runtime.heap_allocator()))

	// Drags survive focus switch while on screen, end when leaving screen.
	core.session_pane(x.s, x.a).rect = {0, 0, 100, 100}
	core.session_pane(x.s, x.b).rect = {101, 0, 100, 100}
	core.session_show_tab(x.s, x.shell); drags_follow_focus(); x.view.mouse_down = true
	core.session_show_tab(x.s, x.browser); drags_follow_focus()
	testing.expect(t, x.view.mouse_down)
	core.session_show_tab(x.s, x.pi); drags_follow_focus()
	testing.expect(t, !x.view.mouse_down)

	// H3 press click-through, capture, overlay refusal, and editor find-bar non-interference.
	core.session_show_tab(x.s, x.shell, focus = false); core.session_show_tab(x.s, x.browser); drags_follow_focus()
	e_a := sapp.Event{type = .MOUSE_DOWN, mouse_x = 50, mouse_y = 50, mouse_button = .LEFT}
	e_b := sapp.Event{type = .MOUSE_DOWN, mouse_x = 150, mouse_y = 50, mouse_button = .LEFT}
	mv := sapp.Event{type = .MOUSE_MOVE, mouse_x = 150, mouse_y = 50}
	k_ev := sapp.Event{type = .KEY_DOWN}
	pane_press(&e_a); x.view.mouse_down = true; drags_follow_focus()
	testing.expect(t, x.view.mouse_down && x.s.focused_pane == x.a && pointer_capture.pane == x.a && event_pane(&mv).id == x.a)
	pane_release()
	testing.expect(t, pointer_capture.pane == 0 && event_pane(&mv).id == x.b && event_pane(&k_ev).id == x.a)
	pane_press(&e_b)
	testing.expect(t, x.s.focused_pane == x.b && browser_wants_keys(browsers[x.browser]))
	pane_release()
	core.run_command(core.Focus_Pane{pane = x.a}, PT_UI)
	state.focus_widget = "palette"; pane_press(&e_b); state.focus_widget = ""; core.inbox_drain()
	testing.expect(t, x.s.focused_pane == x.a && pointer_capture.pane == 0)
	core.session_show_tab(x.s, x.editor); state.focus_widget = "editor_find"
	mv_a := sapp.Event{type = .MOUSE_MOVE, mouse_x = 10, mouse_y = 10}
	testing.expect(t, !editor_bar_event(core.session_pane(x.s, x.a), &mv_a))
	core.inbox_drain(); testing.expect_value(t, state.focus_widget, "editor_find"); state.focus_widget = ""

	// Layout-driven pointer leave across panes & left column (suppressed while capture held).
	state.layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}
	core.session_show_tab(x.s, x.app_id)
	ap := apps[x.app_id]; ap.inspect = true
	pn_layout_passes(x.s, 1400, 860)
	pa, pb := core.session_pane(x.s, x.a), core.session_pane(x.s, x.b)
	e := sapp.Event{type = .MOUSE_MOVE, mouse_x = pb.rect.x + pb.rect.z / 2, mouse_y = pb.rect.y + pb.rect.w / 2}
	event(&e); testing.expect(t, ap.hin)
	e = {type = .MOUSE_MOVE, mouse_x = pa.rect.x + pa.rect.z / 2, mouse_y = pa.rect.y + pa.rect.w / 2}
	event(&e); testing.expect(t, !ap.hin)
	e = {type = .MOUSE_MOVE, mouse_x = pb.rect.x + pb.rect.z / 2, mouse_y = pb.rect.y + pb.rect.w / 2}
	event(&e); testing.expect(t, ap.hin)
	e = {type = .MOUSE_MOVE, mouse_x = px(40), mouse_y = pb.rect.y + pb.rect.w / 2}
	event(&e); testing.expect(t, !ap.hin && pointer_pane == 0)
	e = {type = .MOUSE_MOVE, mouse_x = pb.rect.x + pb.rect.z / 2, mouse_y = pb.rect.y + pb.rect.w / 2}
	event(&e); pointer_capture = {pane = x.b}
	e = {type = .MOUSE_MOVE, mouse_x = px(40), mouse_y = pb.rect.y + pb.rect.w / 2}
	event(&e); testing.expect_value(t, pointer_pane, x.b)
	pointer_capture = {}; core.inbox_drain()

	// Editor frame hit-test & pre-first-draw PageUp/PageDown.
	s := pt_one(2)
	state.layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT}
	_ = ui_layout(1400, 860)
	d := clay.GetElementData(clay.ID("terminal"))
	if !testing.expect(t, d.found) do return
	cx, cy := d.boundingBox.x + d.boundingBox.width / 2, d.boundingBox.y + d.boundingBox.height / 2
	m, ed := new(Editor), new(Editor)
	m.tab_id, ed.tab_id = s.tabs[1].id, s.tabs[2].id
	editors[m.tab_id], editors[ed.tab_id] = m, ed
	testing.cleanup(t, proc(p: rawptr) {
		ep := (^[2]u64)(p); delete_key(&editors, ep[0]); delete_key(&editors, ep[1]); free(ep, runtime.heap_allocator())
	}, new_clone([2]u64{m.tab_id, ed.tab_id}, runtime.heap_allocator()))
	editors_frame_begin(); m.area, m.area_drawn = {lh = 20, cw = 8, rows = 10, cols = 40}, true
	testing.expect(t, editor_text_hit(m, cx, cy))
	editors_frame_begin(); ed.area, ed.area_drawn = {lh = 20, cw = 8, rows = 10, cols = 40}, true
	editors_frame_begin()
	testing.expect(t, !editor_text_hit(m, cx, cy) && !editor_text_hit(ed, cx, cy))
	app.pane = {0, 0, 800, 600}
	buf := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 500 do fmt.sbprintf(&buf, "line %d\n", i)
	ed.goal_col, ed.readonly, ed.eol, ed.indent_w, ed.area, ed.area_drawn = -1, true, "\n", 4, {}, false
	tb_init(&ed.buf, transmute([]u8)strings.clone(strings.to_string(buf)))
	up, down := sapp.Event{type = .KEY_DOWN, key_code = .PAGE_UP}, sapp.Event{type = .KEY_DOWN, key_code = .PAGE_DOWN}
	editor_event(ed, &up); testing.expect_value(t, ed.top, 0)
	editor_event(ed, &down); testing.expect(t, ed.top > 0 && ed.top < 100)
}

// ---- 7. Split layout, divider drag, room minimums, narrow-pane bar/field bounds, and browser page plan ----

@(test)
panes_layout_divider_room_and_narrow_bars :: proc(t: ^testing.T) {
	context.allocator = pn_begin(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return

	// Part A: Split layout, strips, tab/"+" hits, divider drag + clamp + double-click, room check, and Changes stability.
	s := pn_one(t, 3)
	state.layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}
	ids := [4]u64{s.tabs[0].id, s.tabs[1].id, s.tabs[2].id, s.tabs[3].id}
	a := s.focused_pane
	b := core.run_command(core.Split_Pane{direction = .Right, tab_id = ids[3]}, PT_UI).created_id
	split := s.nodes[s.root].id
	_ = ui_layout(1400, 860); ui_pane_rects(s)
	pa, pb := core.session_pane(s, a), core.session_pane(s, b)
	testing.expect(t, pa.rect.z > 0 && abs(pb.rect.x - (pa.rect.x + pa.rect.z + core.BORDER_W)) < 1 && abs(pa.rect.z - pb.rect.z) <= 1)
	strip := clay.GetElementData(pid(pb, "pane_strip")).boundingBox
	testing.expect(t, clay.GetElementData(pid(pa, "pane_strip")).found && pb.frame.y == strip.y && pb.rect.y >= strip.y + strip.height)
	nb := clay.GetElementData(pid(pb, "pane_new")).boundingBox
	app.pointer = {nb.x + nb.width / 2, nb.y + nb.height / 2}; clay.SetPointerState(app.pointer, false); _ = ui_layout(1400, 860)
	testing.expect_value(t, ui_hit(), Hit(Hit_Pane_New(b)))
	pane_click(Hit_Pane_New(b))
	nm, is_new := menu.target.(Menu_New)
	testing.expect(t, menu.open && is_new && nm.pane == b && len(menu_items()) > 0 && menu_items()[0].label == "New shell tab")
	for it in menu_items() do testing.expect(t, it.label != "New chat" && !strings.has_prefix(it.label, "New session"))
	menu_close()

	div := clay.GetElementData(clay.ID("pane_div", u32(split))).boundingBox
	dx, dy := div.x, div.y + 100
	testing.expect(t, pane_divider_at(dx + DIVIDER_HIT / 2 - 0.5, dy) == split && pane_divider_at(dx + DIVIDER_HIT, dy) == 0)
	pane_divider_press(split, 1); pane_divider_move(dx - 100, dy)
	testing.expect(t, pane_drag.active && pane_drag.ratio < 0.5 && s.nodes[s.root].ratio == 0.5)
	pane_divider_move(0, dy); pane_divider_release(); core.inbox_drain()
	_ = ui_layout(1400, 860); ui_pane_rects(s)
	testing.expect(t, abs(s.panes[0].rect.z - core.PANE_MIN_W) < 1)
	pane_divider_press(split, 2); core.inbox_drain()
	testing.expect(t, s.nodes[s.root].ratio == 0.5 && !pane_drag.active)

	_ = ui_layout(1000, 860); ui_pane_rects(s)
	testing.expect(t, core.run_command(core.Set_Split{split = split, ratio = 0.95}, PT_UI).ok)
	_ = ui_layout(1000, 860); ui_pane_rects(s)
	testing.expect(t, core.session_pane(s, b).rect.z >= core.PANE_MIN_W - 1)
	testing.expect_value(t, core.run_command(core.Split_Pane{pane = a, direction = .Right, tab_id = ids[1]}, PT_UI).error, "not enough room")
	testing.expect(t, s.nodes[s.root].ratio > 0.55)
	testing.expect(t, core.run_command(core.Equalize_Panes{}, PT_UI).ok)
	testing.expect_value(t, s.nodes[s.root].ratio, f32(0.5))
	_ = ui_layout(1400, 860); ui_pane_rects(s)
	testing.expect(t, core.run_command(core.Split_Pane{pane = b, direction = .Down, tab_id = ids[2]}, PT_UI).ok)
	_ = ui_layout(1400, 860); ui_pane_rects(s)
	for p in s.panes do testing.expect(t, p.rect.z >= core.PANE_MIN_W && p.rect.w >= core.PANE_MIN_H - TAB_STRIP_H)
	_ = ui_layout(1000, 860); ui_pane_rects(s)
	testing.expect_value(t, core.run_command(core.Split_Pane{pane = b, direction = .Right}, PT_UI).error, "not enough room")
	pn_check(t, s)

	// Changes tab does not refresh on repeated layouts.
	sc := pt_one(1)
	state.layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}
	repo := new(core.Changes_Repo); repo.root = "/tmp/pt-changes"; append(&core.changes_repos, repo)
	cid := core.pane_add_tab(sc, core.Tab{id = core.new_id(), kind = core.Changes_Tab{root = repo.root}, title = "Changes", status = .Running}).id
	cv := new(core.Changes_View); cv.tab_id, cv.root = cid, repo.root; core.changes_views[cid] = cv
	Ch_Clean :: struct { r: ^core.Changes_Repo, id: u64, v: ^core.Changes_View }
	testing.cleanup(t, proc(p: rawptr) {
		c := (^Ch_Clean)(p)
		for it, i in core.changes_repos do if it == c.r { ordered_remove(&core.changes_repos, i); break }
		free(c.r, runtime.heap_allocator()); delete_key(&core.changes_views, c.id); free(c.v, runtime.heap_allocator()); free(c, runtime.heap_allocator())
	}, new_clone(Ch_Clean{repo, cid, cv}, runtime.heap_allocator()))
	testing.expect(t, core.run_command(core.Split_Pane{direction = .Right, tab_id = sc.tabs[1].id}, PT_UI).ok)
	core.session_show_tab(sc, cid, focus = false); _ = ui_layout(1400, 860); gen := repo.gen
	_ = ui_layout(1400, 860); _ = ui_layout(1400, 860)
	testing.expect_value(t, repo.gen, gen)

	// Part B: Narrow-pane URL/prompt fields, clipped bar hit bounds, and agent strip buttons.
	x := pn_two(t)
	testing.cleanup(t, proc(p: rawptr) {
		id := (^u64)(p)^
		delete_key(&page_extras, id)
		if at, ok := agent_tabs[id]; ok { delete_key(&agent_tabs, id); free(at, runtime.heap_allocator()) }
		free(p, runtime.heap_allocator())
	}, new_clone(x.browser, runtime.heap_allocator()))
	state.layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}
	state.focus_widget = "browser_url"; browser_url_tab = x.browser; _ = ui_layout(1400, 860)
	pb = core.session_pane(x.s, x.b)
	f, tid, bid := focused_field()
	testing.expect(t, f == &browser_url_field && clay.GetElementData(bid).found && clay.GetElementData(tid).found && bid.id == pid(pb, "br_url_box").id)
	state.focus_widget = ""; browser_url_tab = 0

	pn_layout_passes(x.s, 800, 860)
	pb = core.session_pane(x.s, x.b)
	share: f32
	for r in core.pane_rects(x.s, app.centre, px(core.BORDER_W), px(core.PANE_MIN_W), px(core.PANE_MIN_H)) do if r.pane == x.b do share = r.rect.z
	testing.expect(t, clay.GetElementData(pid(pb, "browser_bar")).found && abs(pb.rect.z - share) < 1 && pb.frame.x + pb.frame.z <= 800.5)

	state.layout.right_open = true
	pe := page_extra(x.browser); pe.perm = PERM_NOTIFICATIONS; pe.dialog, pe.dialog_kind = true, .Prompt
	pn_layout_passes(x.s, 1180, 860); pb = core.session_pane(x.s, x.b); right := pb.frame.x + pb.frame.z
	testing.expectf(t, right < 1180 - px(100), "the right column is beside B: %v", pb.frame)
	old_p := ids_pane_begin(pb)
	outside_clicks := 0
	for name in ([]string{"browser_bar", "pg_perm", "pg_dialog"}) {
		d := clay.GetElementData(pid(pb, name))
		testing.expect(t, d.found && d.boundingBox.x + d.boundingBox.width <= right + 0.5)
		y := d.boundingBox.y + d.boundingBox.height / 2
		for xx := right + 2; xx < 1178; xx += 16 {
			outside_clicks += 1
			e := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = xx, mouse_y = y}
			testing.expect(t, !browser_polish_event(pb, &e) && !browser_bar_click(pb, &e) && !annot_event(pb, &e))
		}
	}
	testing.expect(t, outside_clicks > 0)
	ids_pane_end(old_p); core.inbox_drain()

	pe.perm = 0; page_prompt_tab = x.browser; state.focus_widget = "browser_prompt"
	pn_layout_passes(x.s, 1180, 860); pb = core.session_pane(x.s, x.b); right = pb.frame.x + pb.frame.z
	pd := clay.GetElementData(pid(pb, "pg_prompt_box"))
	if testing.expect(t, pd.found && pd.boundingBox.x + pd.boundingBox.width > right + 4) {
		ep := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = right + 2, mouse_y = pd.boundingBox.y + pd.boundingBox.height / 2}
		testing.expect(t, !widget_event(&ep)); core.inbox_drain()
		testing.expect_value(t, state.focus_widget, "")
	}
	page_prompt_tab = 0; pe.dialog = false

	state.layout.right_open = false
	_, bt, _ := core.find_tab(x.browser)
	bt.kind = core.Browser_Tab{url = "https://a-rather-long-host-name.example.com/and/a/long/path?with=a&query=too"}
	x.s.nodes[0].ratio = 0.95
	at := agent_tab(x.browser); at.want_console, at.want_net = true, true
	for handback in ([]bool{false, true}) {
		at.user_control = handback; pn_layout_passes(x.s, 1100, 860); pb = core.session_pane(x.s, x.b)
		testing.expect(t, abs(pb.frame.z - px(core.PANE_MIN_W)) < 2)
		r_edge := pb.frame.x + pb.frame.z
		for name in ([]string{handback ? "br_agent_handback" : "br_agent_takeover", "br_agent_stop"}) {
			d := clay.GetElementData(pid(pb, name))
			testing.expect(t, d.found && d.boundingBox.x >= pb.frame.x && d.boundingBox.x + d.boundingBox.width <= r_edge + 0.5)
			op := ids_pane_begin(pb)
			ec := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = d.boundingBox.x + d.boundingBox.width / 2, mouse_y = d.boundingBox.y + d.boundingBox.height / 2}
			testing.expect(t, browser_bar_click(pb, &ec))
			ids_pane_end(op)
		}
	}
	at.user_control = true; testing.expect(t, pn_action_offered("browser_agent_handback") && pn_action_offered("browser_agent_stop"))
	at.user_control = false; testing.expect(t, !pn_action_offered("browser_agent_handback") && pn_action_offered("browser_agent_takeover"))
	core.inbox_drain()

	// Part C: Browser page plan & per-tab bars click guard.
	p1 := browser_page_plan({{session = 1, wants = true, visible = true, shown = 10}, {session = 1, wants = true, visible = true, shown = 11}, {session = 1, live = true, shown = 5}, {session = 1, live = true, visible = true, shown = 12}}, 0)
	p2 := browser_page_plan({{session = 1, wants = true, visible = true, shown = 10}, {session = 1, live = true, visible = true, shown = 12}}, 0)
	testing.expect(t, len(p1.unload) == 1 && p1.unload[0] == 2 && len(p1.load) == 1 && len(p1.wait) == 1 && len(p2.unload) == 0 && len(p2.wait) == 1)

	other := core.new_id()
	core.pane_add_tab(x.s, core.Tab{id = other, kind = core.Browser_Tab{url = "about:blank"}, title = "Other", status = .Running}, pane = x.a)
	br := new(Browser); br.tab_id = other; browsers[other] = br
	Br_Clean :: struct { id: u64, br: ^Browser }
	testing.cleanup(t, proc(p: rawptr) { c := (^Br_Clean)(p); delete_key(&browsers, c.id); free(c.br, runtime.heap_allocator()); free(c, runtime.heap_allocator()) }, new_clone(Br_Clean{other, br}, runtime.heap_allocator()))
	core.session_show_tab(x.s, other, focus = false)
	t0 := time.tick_now(); bars_note(x.browser, t0); bars_note(other, t0)
	later := time.tick_add(t0, BARS_GUARD + time.Millisecond); bars_note(other, later)
	testing.expect(t, bars_click_ok(x.browser, later) && bars_click_ok(other, later))
	core.session_show_tab(x.s, x.shell, focus = false); browser_polish_pending_tick(); core.session_show_tab(x.s, other, focus = false)
	testing.expect(t, !bars_click_ok(other, time.tick_add(later, time.Millisecond)))
}
