package main

// Saved and restored panes (persist.odin write_panes/panes_parse, panes_restore.odin;
// docs/PERSISTENCE.md "Panes"). Same rules as persist_test.odin: shared global State, one
// thread, harmless processes. Fixtures only, never a real workspace.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
pp_reset :: proc() -> runtime.Allocator {
	context.allocator = tk_window_reset()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	return runtime.heap_allocator()
}

@(private = "file")
pp_dir :: proc(tag: string) -> string {return core.tk_temp("deckhand-pp", tag)}

// A fake pi store under a temp HOME with the given sessions in a new project folder; the folder.
@(private = "file")
pp_home :: proc(ids: []string = {"aaaa-1"}) -> string {
	home, a := pp_dir("home"), pp_dir("a")
	name, _ := strings.replace_all(strings.trim_prefix(a, "/"), "/", "-", context.temp_allocator)
	dir := fmt.tprintf("%s/.pi/agent/sessions/--%s--", home, name)
	os.make_directory_all(dir)
	for id in ids {
		header := fmt.tprintf(`{{"type":"session","version":3,"id":"%s","cwd":"%s"}}`+"\n", id, a)
		_ = os.write_entire_file(fmt.tprintf("%s/2026-10-30T10-00-00-000Z_%s.jsonl", dir, id), transmute([]u8)header)
	}
	os.set_env("HOME", home)
	return a
}

// A session's panes as text: a split is dir(ratio a b), a pane [its tabs' titles], * on the
// tab it shows, @ before the focused pane. "!" + the problem when session_check finds one.
@(private = "file")
pp_desc :: proc(s: ^core.Open_Session) -> string {
	if err := core.session_check(s); err != "" do return fmt.tprintf("!%s", err)
	b := strings.builder_make(context.temp_allocator)
	walk :: proc(b: ^strings.Builder, s: ^core.Open_Session, n: int) {
		x := s.nodes[n]
		if !x.leaf {
			fmt.sbprintf(b, "%s(%.3f ", x.dir == .Right ? "right" : "down", x.ratio)
			walk(b, s, x.a)
			strings.write_byte(b, ' ')
			walk(b, s, x.b)
			strings.write_byte(b, ')')
			return
		}
		p := core.session_pane(s, x.pane)
		if p.id == s.focused_pane do strings.write_byte(b, '@')
		strings.write_byte(b, '[')
		first := true
		for t in s.tabs do if t.pane == p.id {
			if !first do strings.write_byte(b, ',')
			first = false
			strings.write_string(b, t.title)
			if t.id == p.active do strings.write_byte(b, '*')
		}
		strings.write_byte(b, ']')
	}
	walk(&b, s, s.root)
	return strings.to_string(b)
}

// A workspace with one open session of project `a`: its saved tabs (after the pi tab), active
// tab and "panes" ("" = none). Not current: nothing starts.
@(private = "file")
pp_file :: proc(a, tabs: string, active: int, panes: string) -> string {
	p := panes != "" ? fmt.tprintf(`,"panes":%s`, panes) : ""
	return fmt.tprintf(`{{"v":1,"projects":[],"open_sessions":[{{"pi_session_id":"aaaa-1","cwd":%q,"session_dir":"","project":%q,"tabs":[{{"kind":"pi"}}%s],"active_tab":%d%s}}]}}`, a, a, tabs, active, p)
}

@(private = "file")
pp_restore :: proc(t: ^testing.T, text: string, loc := #caller_location) -> ^core.Open_Session {
	pp_reset()
	core.rescan_now()
	testing.expect_value(t, core.workspace_restore(text), "", loc)
	testing.expect_value(t, len(state.open_sessions), 1, loc)
	if len(state.open_sessions) != 1 do return nil
	return &state.open_sessions[0]
}

// Three shells after the pi tab: A, B, C.
@(private = "file")
pp_shells :: proc(a: string) -> string {
	return fmt.tprintf(`,{{"kind":"shell","title":"A","cwd":%q}},{{"kind":"shell","title":"B","cwd":%q}},{{"kind":"shell","title":"C","cwd":%q}}`, a, a, a)
}

// A file from before panes, and a file whose panes are not readable, restore as one pane with
// every tab, showing the saved active tab (today's behaviour); the restore never fails.
@(test)
panes_saved_old_and_corrupt_files :: proc(t: ^testing.T) {
	context.allocator = pp_reset()
	a := pp_home()
	one := "@[pi,A,B*,C]"
	s := pp_restore(t, pp_file(a, pp_shells(a), 2, ""))
	if s != nil do testing.expect_value(t, pp_desc(s), one)
	two := `{"split":"right","ratio":0.5,"a":{"pane":0},"b":{"pane":1}}`
	nine := `{"pane":0}`
	for i in 1 ..< 9 do nine = fmt.tprintf(`{{"split":"down","ratio":0.5,"a":%s,"b":{{"pane":%d}}}}`, nine, i)
	corrupt := []string {
		`7`,
		`[]`,
		`{}`, // no tree
		`{"tree":{"pane":0},"tab_pane":[0,0,0,0],"active":[2],"focused":0}`, // one pane
		`{"tree":[0,1],"tab_pane":[0,0,1,1],"active":[0,2],"focused":0}`,
		`{"tree":{"split":"right","ratio":0.5,"a":{"pane":0},"b":{"pane":0}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":0}`, // a pane twice
		`{"tree":{"split":"right","ratio":0.5,"a":{"pane":0},"b":{"pane":2}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":0}`, // pane 2 of 2
		`{"tree":{"split":"right","ratio":0.5,"a":{"pane":0},"b":{"pane":-1}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":0}`,
		`{"tree":{"split":"right","ratio":0.5,"a":{"pane":0}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":0}`, // no b
		`{"tree":{"split":"sideways","ratio":0.5,"a":{"pane":0},"b":{"pane":1}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":0}`,
		`{"tree":{"split":"right","ratio":"0.5","a":{"pane":0},"b":{"pane":1}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":0}`,
		`{"tree":{"split":"right","a":{"pane":0},"b":{"pane":1}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":0}`, // no ratio
		`{"tree":{"split":"right","ratio":0.5,"a":{"pane":"0"},"b":{"pane":1}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":0}`,
		`{"tree":{"split":"right","ratio":0.5,"a":{"pane":0.0},"b":{"pane":1}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":0}`,
		`{"tree":{"split":"right","ratio":0.5,"pane":0,"a":{"pane":0},"b":{"pane":1}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":0}`, // a leaf and a split
		`{"tree":{"split":"right","ratio":0.5,"a":"x","b":{"pane":1}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":0}`,
		fmt.tprintf(`{{"tree":%s,"tab_pane":[0,1,2,3],"active":[0,1,2,3,0,0,0,0,0],"focused":0}}`, nine), // 9 panes: over PANES_MAX
	}
	_ = two
	for c in corrupt {
		s = pp_restore(t, pp_file(a, pp_shells(a), 2, c))
		if s != nil do testing.expectf(t, pp_desc(s) == one, "%s: %s", c, pp_desc(s))
		// and the next save has no panes
		testing.expectf(t, !strings.contains(core.workspace_json(), `"panes"`), "%s: saved again", c)
	}
}

// The repair rules, each on its own fixture.
@(test)
panes_saved_repairs :: proc(t: ^testing.T) {
	context.allocator = pp_reset()
	a := pp_home()
	right := `{"split":"right","ratio":0.5,"a":{"pane":0},"b":{"pane":1}}`
	Case :: struct {
		what, tabs: string,
		active:     int,
		panes, want: string,
	}
	cases := []Case {
		// the pi tab in pane 1, not the first leaf; the focused pane's shown tab is active_tab
		{"pi in pane 1", pp_shells(a), 2, `{"tree":{"split":"right","ratio":0.55,"a":{"pane":0},"b":{"pane":1}},"tab_pane":[1,0,0,1],"active":[2,0],"focused":0}`, "right(0.550 @[A,B*] [pi*,C])"},
		{"pi in pane 1, focused", pp_shells(a), 0, `{"tree":{"split":"right","ratio":0.55,"a":{"pane":0},"b":{"pane":1}},"tab_pane":[1,0,0,1],"active":[2,0],"focused":1}`, "right(0.550 [A,B*] @[pi*,C])"},
		// a pane's shown tab did not come back (a diff view is saved without a path): its first tab
		{"active dropped", fmt.tprintf(`,{{"kind":"shell","title":"A","cwd":%q}},{{"kind":"editor"}},{{"kind":"shell","title":"B","cwd":%q}}`, a, a), 2, fmt.tprintf(`{{"tree":%s,"tab_pane":[0,1,1,1],"active":[0,2],"focused":1}}`, right), "right(0.500 [pi*] @[A*,B])"},
		// a pane whose only tab did not come back (an app tab, never restored): it goes, one pane is left
		{"only tab dropped", fmt.tprintf(`,{{"kind":"shell","title":"A","cwd":%q}},{{"kind":"app","app":"game"}}`, a), 2, fmt.tprintf(`{{"tree":%s,"tab_pane":[0,0,1],"active":[1,2],"focused":1}}`, right), "@[pi,A*]"},
		// three panes, the middle one's only tab a URL that does not load: the tree closes over it
		{"nested, middle dropped", fmt.tprintf(`,{{"kind":"shell","title":"A","cwd":%q}},{{"kind":"browser","url":"javascript:alert(1)","title":"bad"}},{{"kind":"shell","title":"B","cwd":%q}}`, a, a), 3, `{"tree":{"split":"right","ratio":0.3,"a":{"pane":0},"b":{"split":"down","ratio":0.6,"a":{"pane":1},"b":{"pane":2}}},"tab_pane":[0,0,1,2],"active":[1,2,3],"focused":2}`, "right(0.300 [pi,A*] @[B*])"},
		{"nested, kept", pp_shells(a), 3, `{"tree":{"split":"right","ratio":0.3,"a":{"pane":0},"b":{"split":"down","ratio":0.6,"a":{"pane":1},"b":{"pane":2}}},"tab_pane":[0,0,1,2],"active":[1,2,3],"focused":2}`, "right(0.300 [pi,A*] down(0.600 [B*] @[C*]))"},
		// tabs whose pane is not a pane (or not a number) go to the focused pane
		{"unknown pane", pp_shells(a), 2, fmt.tprintf(`{{"tree":%s,"tab_pane":[0,7,1,"x"],"active":[0,2],"focused":1}}`, right), "right(0.500 [pi*] @[A,B*,C])"},
		{"short tab_pane", pp_shells(a), 0, fmt.tprintf(`{{"tree":%s,"tab_pane":[0,1],"active":[0,1],"focused":0}}`, right), "right(0.500 @[pi*,B,C] [A*])"},
		{"no tab_pane", pp_shells(a), 2, fmt.tprintf(`{{"tree":%s,"active":[0,2],"focused":0}}`, right), "@[pi,A,B*,C]"},
		// ratios out of range are clamped
		{"ratio high", pp_shells(a), 2, `{"tree":{"split":"right","ratio":1.7,"a":{"pane":0},"b":{"pane":1}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":1}`, "right(0.950 [pi*,A] @[B*,C])"},
		{"ratio low", pp_shells(a), 2, `{"tree":{"split":"down","ratio":-3,"a":{"pane":0},"b":{"pane":1}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":1}`, "down(0.050 [pi*,A] @[B*,C])"},
		{"ratio 1", pp_shells(a), 2, `{"tree":{"split":"right","ratio":1,"a":{"pane":0},"b":{"pane":1}},"tab_pane":[0,0,1,1],"active":[0,2],"focused":1}`, "right(0.950 [pi*,A] @[B*,C])"},
		// a focused pane that is not one: the first pane
		{"focused out of range", pp_shells(a), 2, fmt.tprintf(`{{"tree":%s,"tab_pane":[0,0,1,1],"active":[1,2],"focused":5}}`, right), "right(0.500 @[pi,A*] [B*,C])"},
		{"no focused", pp_shells(a), 2, fmt.tprintf(`{{"tree":%s,"tab_pane":[0,0,1,1],"active":[1,2]}}`, right), "right(0.500 @[pi,A*] [B*,C])"},
		{"first leaf is pane 1", pp_shells(a), 2, `{"tree":{"split":"right","ratio":0.5,"a":{"pane":1},"b":{"pane":0}},"tab_pane":[0,0,1,1],"active":[1,2]}`, "right(0.500 @[B*,C] [pi,A*])"},
		// a shown tab that is not one of the pane's tabs, or not a tab: the pane's first tab
		{"active in another pane", pp_shells(a), 2, fmt.tprintf(`{{"tree":%s,"tab_pane":[0,0,1,1],"active":[2,2],"focused":1}}`, right), "right(0.500 [pi*,A] @[B*,C])"},
		{"active not a tab", pp_shells(a), 2, fmt.tprintf(`{{"tree":%s,"tab_pane":[0,0,1,1],"active":[-1,9],"focused":1}}`, right), "right(0.500 [pi*,A] @[B*,C])"},
		{"no active", pp_shells(a), 2, fmt.tprintf(`{{"tree":%s,"tab_pane":[0,0,1,1],"focused":1}}`, right), "right(0.500 [pi*,A] @[B*,C])"},
		// every tab in one pane: the other, empty, goes
		{"a pane with no tabs", pp_shells(a), 2, fmt.tprintf(`{{"tree":%s,"tab_pane":[0,0,0,0],"active":[2,0],"focused":1}}`, right), "@[pi,A,B*,C]"},
	}
	for c in cases {
		s := pp_restore(t, pp_file(a, c.tabs, c.active, c.panes))
		if s == nil do continue
		testing.expectf(t, pp_desc(s) == c.want, "%s: got %s, want %s", c.what, pp_desc(s), c.want)
		testing.expectf(t, s.tabs[0].title == "pi", "%s: the pi tab is not first", c.what)
	}
}

// A live layout saved and read back: tree, ratios, each tab's pane, each pane's shown tab and
// the focused pane, the pi tab in the second pane; the file the same after a second save; one
// pane saves no "panes" key.
@(test)
panes_saved_round_trip :: proc(t: ^testing.T) {
	context.allocator = pp_reset()
	a := pp_home()
	core.rescan_now()
	r := core.run_command(core.Open_Session_Cmd{project_id = state.projects[0].id, pi_session_id = "aaaa-1"})
	testing.expect(t, r.ok, r.error)
	sid := r.created_id
	for _ in 0 ..< 3 do core.run_command(core.New_Shell_Tab{session = sid})
	s := core.find_session(sid)
	sh1, sh2, sh3 := s.tabs[1].id, s.tabs[2].id, s.tabs[3].id
	single := strings.clone(core.workspace_json(), context.temp_allocator)
	testing.expect(t, !strings.contains(single, `"panes"`), single)
	// shell 1 splits off to the left: the pi tab's pane is the second leaf; shell 3 splits below it
	r = core.run_command(core.Split_Pane{pane = s.focused_pane, direction = .Left, tab_id = sh1})
	testing.expect(t, r.ok, r.error)
	left := r.created_id
	pi_pane := s.tabs[0].pane
	r = core.run_command(core.Split_Pane{pane = pi_pane, direction = .Down, tab_id = sh3})
	testing.expect(t, r.ok, r.error)
	// set_split before Clay ever ran in this process (no layout to keep the ratio at)
	for n in s.nodes do if !n.leaf && n.dir == .Right do testing.expect(t, core.run_command(core.Set_Split{split = n.id, ratio = 0.3472}).ok)
	for n in s.nodes do if !n.leaf && n.dir == .Down do testing.expect(t, core.run_command(core.Set_Split{split = n.id, ratio = 0.62}).ok)
	core.run_command(core.Focus_Tab{tab_id = sh2}) // pi's pane shows shell 2
	gen := core.persist.gen
	core.run_command(core.Focus_Pane{pane = left}) // the left pane has the keyboard
	testing.expect(t, core.persist.gen > gen, "a pane's focus is saved data")
	want := "right(0.347 @[shell 1*] down(0.620 [pi,shell 2*] [shell 3*]))"
	testing.expect_value(t, pp_desc(s), want)
	testing.expect_value(t, core.session_focused_tab(s).title, "shell 1")
	saved := strings.clone(core.workspace_json(), context.temp_allocator)
	// a zoom is not saved: it follows the session while Deckhand runs
	testing.expect(t, core.run_command(core.Zoom_Pane{pane = left}).ok, "zoom")
	testing.expect_value(t, core.session_zoomed(s), left)
	testing.expect(t, core.workspace_json() == saved, "a zoom is not in the file")
	testing.expectf(t, strings.contains(saved, `"tabs":[{"kind":"pi"},{"kind":"shell","title":"shell 2"`) && strings.contains(saved, `"active_tab":2,"panes":{"tree":{"split":"right","ratio":0.347,"a":{"pane":0},"b":{"split":"down","ratio":0.620,"a":{"pane":1},"b":{"pane":2}}},"tab_pane":[1,1,0,2],"active":[2,1,3],"focused":0}}`), "%s", saved)

	// after a restart: the same layout, the current session started in its focused pane
	pp_reset()
	core.rescan_now()
	testing.expect_value(t, core.workspace_restore(saved), "")
	core.persist_after_layout(skip = false)
	testing.expect_value(t, len(state.open_sessions), 1)
	if len(state.open_sessions) != 1 do return
	s = &state.open_sessions[0]
	testing.expect_value(t, pp_desc(s), want)
	testing.expect_value(t, core.session_zoomed(s), u64(0)) // restored unzoomed
	testing.expect_value(t, core.session_focused_tab(s).title, "shell 1")
	testing.expect(t, s.tabs[0].title == "pi")
	testing.expect_value(t, state.current_session, s.id)
	for tab in s.tabs do testing.expect_value(t, tab.status, core.Tab_Status.Running)
	again := core.workspace_json()
	testing.expectf(t, again == saved, "second save differs:\n%s\n---\n%s", saved, again)
}

// A Claude-only session (its main Claude tab is tabs[0], with its own saved pane) and a chat
// keep their panes.
@(test)
panes_saved_claude_and_chat :: proc(t: ^testing.T) {
	context.allocator = pp_reset()
	a := pp_home()
	sid := "c4c4c4c4-0000-4000-8000-000000000001"
	text := fmt.tprintf(`{{"v":1,"projects":[],"open_sessions":[{{"agent":"claude","claude_session_id":%q,"pi_session_id":"","cwd":%q,"session_dir":"","project":%q,"tabs":[{{"kind":"claude","claude_session_id":%q,"cwd":%q}},{{"kind":"shell","title":"A","cwd":%q}}],"active_tab":0,"panes":{{"tree":{{"split":"right","ratio":0.4,"a":{{"pane":0}},"b":{{"pane":1}}}},"tab_pane":[1,0],"active":[1,0],"focused":1}}}}]}}`, sid, a, a, sid, a, a)
	s := pp_restore(t, text)
	if s != nil {
		testing.expect_value(t, pp_desc(s), "right(0.400 [A*] @[Claude*])")
		testing.expect_value(t, s.agent, core.Session_Agent.Claude)
		testing.expect(t, strings.contains(core.workspace_json(), `"tab_pane":[1,0],"active":[1,0],"focused":1`), core.workspace_json())
	}

	// a chat (in Chats): its panes come back with it
	old_root := core.home_root
	defer core.home_root = old_root
	core.home_root = pp_dir("chat-data")
	pp_reset()
	core.rescan_now()
	c := core.chats_project()
	if c == nil {
		testing.fail_now(t, "no Chats")
	}
	os.make_directory_all(c.cwd)
	text = fmt.tprintf(`{{"v":1,"open_sessions":[{{"pi_session_id":"chat-pi-1","cwd":%q,"session_dir":"","project":%q,"chat":true,"tabs":[{{"kind":"pi"}},{{"kind":"shell","title":"A","cwd":%q}}],"active_tab":1,"panes":{{"tree":{{"split":"down","ratio":0.5,"a":{{"pane":0}},"b":{{"pane":1}}}},"tab_pane":[0,1],"active":[0,1],"focused":1}}}}]}}`, c.cwd, c.cwd, c.cwd)
	testing.expect_value(t, core.workspace_restore(text), "")
	testing.expect_value(t, len(state.open_sessions), 1)
	if len(state.open_sessions) != 1 do return
	s = &state.open_sessions[0]
	testing.expect_value(t, s.project_id, c.id)
	testing.expect_value(t, pp_desc(s), "down(0.500 [pi*] @[A*])")
}

// A Restore_Session built without pane fields (no saved pane: the zero value) puts those tabs,
// the pi tab too, in the focused pane, not in pane 0.
@(test)
panes_saved_unset_pane_is_focused :: proc(t: ^testing.T) {
	context.allocator = pp_reset()
	pp_home()
	core.rescan_now()
	nodes := []core.Restore_Node{{dir = .Right, ratio = 0.5, a = 1, b = 2}, {leaf = true, pane = 0}, {leaf = true, pane = 1}}
	tabs := []core.Restore_Tab{{kind = .Shell, title = "A"}, {kind = .Shell, title = "B", pane = 0}}
	r := core.run_command(core.Restore_Session{project_id = state.projects[0].id, pi_session_id = "aaaa-1", tabs = tabs, layout = {nodes = nodes, panes = 2, focused = 1}})
	testing.expect(t, r.ok, r.error)
	if s := core.find_session(r.created_id); s != nil do testing.expect_value(t, pp_desc(s), "right(0.500 [B*] @[pi*,A])")
}

// The empty-pane sweep ends even when a pane cannot be removed (a pane the tree does not hold):
// the session check then refuses the session (the restore falls back to one pane).
@(test)
panes_saved_drop_empty_ends :: proc(t: ^testing.T) {
	context.allocator = pp_reset()
	s := core.Open_Session{id = 1}
	defer {
		delete(s.tabs)
		core.session_panes_free(&s)
	}
	append(&s.tabs, core.Tab{id = 10, kind = core.Pi_Tab{}, title = "pi", pane = 100})
	append(&s.panes, core.Pane{id = 100, active = 10}, core.Pane{id = 200, slot = 1})
	append(&s.nodes, core.Layout_Node{id = 100, leaf = true, pane = 100, parent = -1}) // pane 200 in no leaf
	s.focused_pane = 100
	core.panes_drop_empty(&s)
	testing.expect_value(t, len(s.panes), 2)
	testing.expect(t, core.session_check(&s) != "", "refused")
}

// A two-strip model, not a second layout tree. Splitting off the last tab, moving the
// boundary tab to the front of the right strip and closing from the end keep the global
// order pi, 1, 2, 3. So a single cut (left) gives every tab's pane, even after a restart.
@(test)
panes_saved_model :: proc(t: ^testing.T) {
	context.allocator = pp_reset()
	defer pp_reset()
	ids := []string{"aaaa-1", "bbbb-2"}
	pp_home(ids)
	core.rescan_now()
	Model :: struct {
		n, left, focus: int,
		shown:          [2]int,
		ratio:          f32,
		zoom:           bool,
	}
	// pp_desc observes the tree in leaf order at the file's three-decimal precision.
	// Also compare the flat tab order: equal strips alone can hide a reordering.
	check :: proc(model: []Model, ids: []string, current: int) -> string {
		if why := core.workspace_panes_check(); why != "" do return why
		if len(state.open_sessions) != len(model) do return fmt.tprintf("want %d sessions, got %d", len(model), len(state.open_sessions))
		for &s, i in state.open_sessions {
			x := model[i]
			titles := [4]string{"pi", "shell 1", "shell 2", "shell 3"}
			if len(s.tabs) != x.n do return fmt.tprintf("session %d: want %d tabs, got %d", i, x.n, len(s.tabs))
			for tab, j in s.tabs do if tab.title != titles[j] do return fmt.tprintf("session %d tab %d: want %s, got %s", i, j, titles[j], tab.title)
			for j in 0 ..< (x.left == x.n ? 1 : 2) do titles[x.shown[j]] = fmt.tprintf("%s*", titles[x.shown[j]])
			layout := fmt.tprintf("%s[%s]", x.focus == 0 ? "@" : "", strings.join(titles[:x.left], ",", context.temp_allocator))
			if x.left < x.n {
				right := strings.join(titles[x.left:x.n], ",", context.temp_allocator)
				layout = fmt.tprintf("right(%.3f %s %s[%s])", x.ratio, layout, x.focus == 1 ? "@" : "", right)
			}
			want := fmt.tprintf("%s current=%v zoom=%d %s", ids[i], current == i, x.zoom ? s.focused_pane : 0, layout)
			got := fmt.tprintf("%s current=%v zoom=%d %s", s.pi_session_id, state.current_session == s.id, s.zoomed_pane, pp_desc(&s))
			if want != got do return fmt.tprintf("want %s, got %s", want, got)
		}
		return ""
	}
	model: [2]Model
	current, opened := 0, 0
	seed :: 31
	setup :: 8 // open two sessions with three shells each
	steps :: setup + 24
	rng := u32(seed)
	trace := strings.builder_make(context.temp_allocator)
	Op :: enum {Switch, Focus, Tab, Zoom, Ratio, Move, Close, Refuse, Split, Open, Shell}
	reached: bit_set[Op]
	collapsed, stripped := false, false
	for step in 0 ..< steps {
		m := &model[current]
		s := core.cur()
		op: Op
		if step < setup {
			op = step % 4 == 0 ? .Open : .Shell
		} else {
			rng = 1664525 * rng + 1013904223
			op = Op((rng >> 16) % u32(Op.Split)) // Switch through Refuse
			if m.left == m.n && m.n > 1 do op = .Split
			else if m.n == 1 || (op == .Move && m.left == 1) do op = .Refuse
		}
		cmd: core.Command
		old_focus := m.focus
		switch op {
		case .Open:
			current = opened
			opened += 1
			cmd = core.Open_Session_Cmd{project_id = state.projects[0].id, pi_session_id = ids[current]}
			model[current] = {n = 1, left = 1}
		case .Shell:
			cmd = core.New_Shell_Tab{session = s.id}
			m.n += 1
			m.left, m.shown[0] = m.n, m.n - 1
		case .Switch:
			current = 1 - current
			cmd = core.Focus_Session{session = state.open_sessions[current].id}
		case .Split, .Move:
			m.left -= 1
			tab := s.tabs[m.left].id
			if op == .Split {
				cmd = core.Split_Pane{direction = .Right, tab_id = tab}
				m.focus, m.ratio = 1, 0.5
			} else {
				cmd = core.Move_Tab{tab_id = tab, pane = s.panes[1].id, index = 0}
				if m.shown[m.focus] == m.left do m.focus = 1 // keyboard follows the tab
			}
			m.shown = {min(m.shown[0], m.left - 1), m.left}
		case .Focus:
			cmd = core.Focus_Pane{direction = "next"}
			m.focus = 1 - m.focus
		case .Tab:
			i := int(rng >> 19) % m.n
			cmd = core.Focus_Tab{tab_id = s.tabs[i].id}
			m.focus = i < m.left ? 0 : 1
			m.shown[m.focus] = i
		case .Zoom:
			cmd = core.Zoom_Pane{}
			m.zoom = !m.zoom
		case .Ratio:
			m.ratio = 0.2 + f32(rng % 6000) / 10000
			cmd = core.Set_Split{split = s.nodes[s.root].id, ratio = m.ratio}
		case .Close:
			m.n -= 1
			cmd = core.Close_Tab{tab_id = s.tabs[m.n].id}
			m.shown[1] = min(m.shown[1], m.n - 1)
			if m.n == m.left do m.focus, m.zoom = 0, false
		case .Refuse:
			cmd = core.Close_Tab{tab_id = s.tabs[0].id} // cannot close the main tab
		}
		if old_focus != m.focus do m.zoom = false
		fmt.sbprintf(&trace, "\n%d: %s", step, core.command_wire_json(cmd))
		where_ := fmt.tprintf("seed %d step %d%s", seed, step, strings.to_string(trace))
		result := core.run_command(cmd)
		if !testing.expectf(t, result.ok == (op != .Refuse), "%s: want ok=%v, got %v (%s)", where_, op != .Refuse, result.ok, result.error) do return
		if why := check(model[:opened], ids, current); !testing.expectf(t, why == "", "%s: %s", where_, why) do return

		if step >= setup && (step + 1 - setup) % 12 == 0 {
			strings.write_string(&trace, " -> reload")
			saved := strings.clone(core.workspace_json(), context.temp_allocator)
			pp_reset()
			core.rescan_now()
			err := core.workspace_restore(saved)
			if !testing.expectf(t, err == "", "%s: restore failed: %s", where_, err) do return
			core.persist_after_layout(skip = false)
			for &x in model {
				if x.zoom do stripped = true
				x.zoom = false // transient, unlike the focused pane
			}
			if why := check(model[:opened], ids, current); !testing.expectf(t, why == "", "%s -> reload: %s", where_, why) do return
		}
		reached += {op}
		if op == .Close && m.left == m.n do collapsed = true
	}
	testing.expectf(t, reached == bit_set[Op]{.Open, .Shell, .Split, .Move, .Focus, .Tab, .Ratio, .Close, .Refuse, .Switch, .Zoom} && collapsed && stripped,
		"seed %d through step %d%s: want all operations, collapse and unzoom on reload; got %v collapse=%v stripped=%v", seed, steps - 1, strings.to_string(trace), reached, collapsed, stripped)
}
