package uilua

// The UI runtime's contracts (W02, W03), through the host's own entry points and the headless
// line protocol, over the bundled ui/ package:
// - render() and select() are pure: every side effect raises there (and at load), works in an intent;
// - a selector change re-renders exactly the units that read it (terminal output is none);
// - a failed load, render or validation keeps the last good tree (its terminal surface too) and
//   says which file and line; a late failure quarantines its provider; three in a row: safe mode;
//   100 mixed reloads leave nothing behind (the tracking allocator, the VM counter);
// - the window's path and the headless host (in process and the real binary) make the same bytes;
// - every Lua theme passes theme_check in both appearances; ui/api.lua agrees with the Odin.

import "core:fmt"
import "core:math/rand"
import "core:os"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import lua "../lua_sandbox"
import "../uiir"

UI_DIR :: #directory + "/../../ui"

@(private = "file")
bundled :: proc(t: ^testing.T) -> Package {
	p: Package
	err := package_read_bundled(&p, UI_DIR)
	testing.expectf(t, err == "", "the bundled package reads: %s", err)
	return p
}

// The bundled package plus extra files (provider "user" unless the path says another).
@(private = "file")
with_files :: proc(t: ^testing.T, files: ..[2]string) -> Package {
	p := bundled(t)
	for f in files {
		provider := USER_PROVIDER
		trust := uiir.Trust.User
		if strings.has_prefix(f[0], "modx/") {provider, trust = "modx", .Mod}
		replaced := false
		for &x in p.files do if x.path == f[0] {
			delete(x.source, p.files.allocator)
			x.source = strings.clone(f[1], p.files.allocator)
			replaced = true
		}
		if !replaced do testing.expect_value(t, package_add(&p, f[0], provider, trust, f[1]), "")
	}
	package_seal(&p)
	return p
}

// A small desk: two sessions, the second current, its terminal tab 7 focused.
FIXTURE_SMALL := [?][2]string {
	{"workspaces", `{"selected":1,"items":[{"id":1,"label":"deckhand","name":"","missing":false}]}`},
	{"sessions", `{"current":5,"open":[{"id":4,"project":1,"title":"Fix the build","home":false},{"id":5,"project":1,"title":"Ship it","home":false},{"id":9,"project":0,"title":"Atlas","home":true}]}`},
	{"status", `{"version":12,"current_session":5,"active_tab":7,"focus_widget":""}`},
	{"attention", `{"confirmations":[],"waiting":0}`},
	{"notifications", `{"unread":1,"items":[{"id":3,"kind":"finished","title":"Fix the build","read":false}]}`},
	{"jobs", `{"items":[],"unread":0}`},
	{"tabs", `{"items":[{"id":7,"session":5,"kind":"shell","title":"zsh"}]}`},
}

@(private = "file")
set_views :: proc(h: ^Host, views: [][2]string, rev: u64 = 1) {
	h.view_rev = rev
	for v in views do assert(host_set_view(h, v[0], v[1]), v[0])
}

@(private = "file")
start :: proc(t: ^testing.T, h: ^Host, pkg: ^Package) -> bool {
	host_init(h)
	set_views(h, FIXTURE_SMALL[:])
	ok := host_reload(h, pkg)
	testing.expectf(t, ok, "the package loads: %v", h.diags[:])
	return ok
}

// The node index of key in t, 0 if none.
@(private = "file")
find_key :: proc(t: ^uiir.Tree, key: string) -> u32 {
	for i in 1 ..< len(t.nodes) do if uiir.str_get(t, t.nodes[i].key) == key do return u32(i)
	return 0
}

@(private = "file")
terminal_ok :: proc(t: ^testing.T, tree: ^uiir.Tree, tab: u64, what: string) {
	i := find_key(tree, "terminal")
	if i == 0 do i = find_key(tree, "recovery.terminal")
	testing.expectf(t, i != 0, "%s: the terminal surface is in the tree", what)
	if i == 0 do return
	n := tree.nodes[i]
	testing.expectf(t, n.kind == .Surface && n.surface.kind == .Terminal && n.surface.view == tab && .Mirror not_in n.flags, "%s: an interactive terminal surface for tab %d (%v)", what, tab, n.surface)
}

@(private = "file")
has_diag :: proc(h: ^Host, file: string, line: u32, text: string) -> bool {
	for d in h.diags do if d.file == file && (line == 0 || d.line == line) && strings.contains(d.text, text) do return true
	return false
}

@(test)
bundled_package_composes :: proc(t: ^testing.T) {
	pkg := bundled(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	tree := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.uiir_check(tree), "")
	terminal_ok(t, tree, 7, "desktop")
	testing.expect_value(t, uiir.str_get(tree, tree.nodes[find_key(tree, "navigator")].text), "workspace.navigator")
	for p := tree.nodes[find_key(tree, "terminal")].parent; p != 0; p = tree.nodes[p].parent {
		testing.expect(t, uiir.str_get(tree, tree.nodes[p].key) != "deckhand.work", "the root, not the work bar, owns the panes")
	}
	for key in ([]string{"navigator", "deckhand.sidebar", "session:4", "session:5", "deckhand.inspector", "sections"}) {
		testing.expectf(t, find_key(tree, key) != 0, "%s is placed", key)
	}
	testing.expect(t, find_key(tree, "session:9") == 0, "Atlas's home session is not listed")
	sel := tree.nodes[find_key(tree, "session:5")]
	testing.expect(t, .Selected in sel.flags, "the current session is selected")
	testing.expect_value(t, len(h.diags), 0)
	// the compact profile: the same package, its compact renders
	host_activate(&h, PROFILE_COMPACT)
	ct := &h.profiles[PROFILE_COMPACT].tree
	testing.expect_value(t, uiir.uiir_check(ct), "")
	terminal_ok(t, ct, 7, "compact")
	testing.expect(t, find_key(ct, "session_head") != 0 && find_key(ct, "navigator") == 0)
	host_set_view(&h, "status", `{"current_session":0}`)
	host_update(&h)
	testing.expect_value(t, uiir.uiir_check(ct), "")
	testing.expect(t, find_key(ct, "deckhand.compact_home") != 0 && find_key(ct, "deckhand.sidebar") == 0, "compact: home mounts compact_home without desktop sidebar")
	testing.expect_value(t, ui_count_kind(ct, .Tree_Item), 0)
	testing.expect_value(t, len(h.diags), 0)
}

@(private = "file")
ui_count_kind :: proc(t: ^uiir.Tree, k: uiir.Node_Kind) -> int {
	n := 0
	for x in t.nodes[1:] do if x.kind == k do n += 1
	return n
}

ROOT_WITH :: `return ui.component{id = "deckhand.root", select = function(v) $SELECT return {} end, render = function(p, st, ctx) $RENDER return ui.column{key = "r", ui.surface{key = "terminal", kind = "terminal", view = "tab:7"}} end}`
ROOT_INTENT :: `return ui.component{id = "deckhand.root", render = function(p, st, ctx) return ui.column{key = "r", ui.button{key = "b", label = "Go", on_press = ui.intent("go")}, ui.surface{key = "terminal", kind = "terminal", view = "tab:7"}} end, intents = {go = function(st, a) $INTENT end}}`

@(private = "file")
fill :: proc(template: string, pairs: ..[2]string) -> string {
	s := template
	for p in pairs do s, _ = strings.replace_all(s, p[0], p[1], context.temp_allocator)
	return s
}

// Side effects raise in render(), select() and at load, and work in an intent.
@(test)
render_and_select_are_pure :: proc(t: ^testing.T) {
	calls := [?]string{`deck.actions.dispatch(deck.act("focus_tab", {tab_id = 1}))`, `deck.exec({argv = {"true"}})`, `deck.timer.after(10, "go")`, `deck.ui.restore("deckhand.sidebar")`}
	for call in calls {
		for where_ in ([]string{"select", "render", "load"}) {
			src := fill(ROOT_WITH, {"$SELECT", where_ == "select" ? call : ""}, {"$RENDER", where_ == "render" ? call : ""})
			if where_ == "load" do src = strings.concatenate({call, "\n", src}, context.temp_allocator)
			pkg := with_files(t, {"deckhand/root.lua", src})
			h: Host
			host_init(&h)
			set_views(&h, FIXTURE_SMALL[:])
			testing.expectf(t, !host_reload(&h, &pkg), "%s in %s is refused", call, where_)
			phase := where_ == "load" ? "load" : fmt.tprintf("%s()", where_)
			testing.expectf(t, has_diag(&h, "deckhand/root.lua", 0, fmt.tprintf("side effects are disabled in %s", phase)), "%s in %s: the diagnostic says so: %v", call, where_, h.diags[:])
			testing.expect_value(t, len(h.effects), 0)
			// never a good generation: the recovery tree, and the terminal still reachable
			testing.expect(t, h.profiles[PROFILE_DESKTOP].recovery, "recovery tree")
			terminal_ok(t, &h.profiles[PROFILE_DESKTOP].tree, 7, "recovery")
			host_destroy(&h)
			package_destroy(&pkg)
		}
		// an intent may act
		src := fill(ROOT_INTENT, {"$INTENT", call})
		pkg := with_files(t, {"deckhand/root.lua", src})
		h: Host
		if start(t, &h, &pkg) {
			tree := &h.profiles[PROFILE_DESKTOP].tree
			ok, err := host_event(&h, PROFILE_DESKTOP, tree.nodes[find_key(tree, "b")].id, "press")
			testing.expectf(t, ok, "%s in an intent: %s", call, err)
			if !strings.contains(call, "restore") do testing.expectf(t, len(h.effects) == 1, "%s: one effect (%d)", call, len(h.effects))
		}
		host_destroy(&h)
		package_destroy(&pkg)
	}
}

// Only the units whose selectors changed re-render.
@(test)
invalidation_follows_selectors :: proc(t: ^testing.T) {
	pkg := bundled(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	// Desktop mounts root + sidebar + inspector; compact mounts root + compact_home when no tab is focused.
	host_init(&h)
	set_views(&h, FIXTURE_SMALL[:])
	host_set_view(&h, "status", `{"current_session":5}`)
	if !testing.expect(t, host_reload(&h, &pkg)) do return
	host_activate(&h, PROFILE_COMPACT)
	testing.expect_value(t, uiir.uiir_check(&h.profiles[PROFILE_COMPACT].tree), "")
	testing.expect(t, find_key(&h.profiles[PROFILE_COMPACT].tree, "deckhand.compact_home") != 0, "compact mounts compact_home")
	counts :: proc(h: ^Host) -> [3]int {
		return {
			host_renders(h, PROFILE_DESKTOP, "deckhand.root"),
			host_renders(h, PROFILE_DESKTOP, "deckhand.sidebar"),
			host_renders(h, PROFILE_DESKTOP, "deckhand.inspector"),
		}
	}
	compact_counts :: proc(h: ^Host) -> [2]int {
		return {
			host_renders(h, PROFILE_COMPACT, "deckhand.root"),
			host_renders(h, PROFILE_COMPACT, "deckhand.compact_home@deckhand.root/compact_home"),
		}
	}
	c0 := counts(&h)
	cc0 := compact_counts(&h)
	for u in 0 ..< 3 do testing.expectf(t, c0[u] == 1, "desktop unit %d rendered once (%d)", u, c0[u])
	for u in 0 ..< 2 do testing.expectf(t, cc0[u] == 1, "compact unit %d rendered once (%d)", u, cc0[u])
	gen0 := h.profiles[0].gen

	// a terminal printing changes no selector; a job finishing changes no desktop selector
	host_update(&h)
	h.view_rev += 1
	host_set_view(&h, "jobs", `{"items":[{"id":"j1","name":"nightly","running":true}],"unread":1}`)
	changed := host_update(&h)
	testing.expect_value(t, counts(&h), c0)
	testing.expect(t, !changed[0], "no new desktop tree")
	testing.expect_value(t, h.profiles[0].gen, gen0)
	testing.expect_value(t, uiir.uiir_check(&h.profiles[PROFILE_COMPACT].tree), "")

	// Notifications don't invalidate desktop root/sidebar/inspector or compact root.
	cc_pre_notif := compact_counts(&h)
	host_set_view(&h, "notifications", `{"unread":2,"items":[{"id":3,"kind":"finished","title":"Fix the build","read":false},{"id":4,"kind":"waiting","title":"Ship it","read":false}]}`)
	host_update(&h)
	c1 := counts(&h)
	cc1 := compact_counts(&h)
	testing.expectf(t, c1 == c0, "desktop: root, sidebar and inspector not re-evaluated (%v -> %v)", c0, c1)
	testing.expectf(t, cc1[0] == cc_pre_notif[0], "compact: root not re-evaluated on notifications (%v -> %v)", cc_pre_notif, cc1)
	// the same JSON again (keys in another order): no revision, nothing re-renders
	host_set_view(&h, "notifications", `{"items":[{"title":"Fix the build","id":3,"kind":"finished","read":false},{"id":4,"kind":"waiting","title":"Ship it","read":false}],"unread":2}`)
	host_update(&h)
	testing.expect_value(t, counts(&h), c1)
	testing.expect_value(t, compact_counts(&h), cc1)

	// a session opens: desktop sidebar only; compact_home only (not root)
	host_set_view(&h, "sessions", `{"current":5,"open":[{"id":4,"project":1,"title":"Fix the build","home":false},{"id":5,"project":1,"title":"Ship it","home":false},{"id":6,"project":1,"title":"New","home":false}]}`)
	host_update(&h)
	c2 := counts(&h)
	cc2 := compact_counts(&h)
	testing.expectf(t, c2[1] == c1[1] + 1 && c2[0] == c1[0] && c2[2] == c1[2], "desktop: the sidebar alone (%v -> %v)", c1, c2)
	testing.expectf(t, cc2[1] == cc1[1] + 1 && cc2[0] == cc1[0], "compact: compact_home alone (%v -> %v)", cc1, cc2)
	testing.expect(t, find_key(&h.profiles[0].tree, "session:6") != 0, "the new session is listed")
	// the patch from the last tree to this one: the new row and its parent's children
	ops := make([dynamic]uiir.Patch_Op, context.temp_allocator)
	testing.expect(t, uiir.tree_diff(&h.profiles[0].prev, &h.profiles[0].tree, &ops), "a patch says it")
	// The new row is composite; the only replacements outside it are its two counts.
	rows := 0
	added := make(map[uiir.Node_Id]bool, context.temp_allocator)
	for op in ops do if put, is := op.(uiir.Put); is {
		if put.s.key == "row:6" do rows += 1
		if put.s.key == "row:6" || added[put.parent] {
			added[put.id] = true
		} else {
			testing.expectf(t, put.s.key == "view:all" || put.s.key == "fold", "only counts outside the new row: %s", put.s.key)
		}
	}
	testing.expect_value(t, rows, 1)
	host_set_view(&h, "status", `{"current_session":5,"focus_widget":"settings"}`)
	host_update(&h)
	c3 := counts(&h)
	cc3 := compact_counts(&h)
	testing.expect_value(t, c3[1], c2[1]) // focus changes don't rebuild the session list
	host_set_view(&h, "workspaces", `{"items":[],"selected":0}`)
	host_update(&h)
	testing.expect_value(t, counts(&h)[0], c3[0]) // a link update doesn't rebuild the root
	testing.expect_value(t, compact_counts(&h)[0], cc3[0])
	testing.expect_value(t, uiir.uiir_check(&h.profiles[PROFILE_COMPACT].tree), "")
	testing.expect_value(t, len(h.diags), 0)
}

// W03: failures keep the last good tree (and the terminal) and name the file and line.
@(test)
failures_keep_the_last_good_tree :: proc(t: ^testing.T) {
	pkg := bundled(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	good := uiir.tree_clone(&h.profiles[0].tree)
	defer uiir.tree_destroy(&good)
	OV :: "user/overrides/deckhand.sidebar.lua"
	MOD_OV :: "modx/native.lua"
	cases := [?]struct {
		what, path, src, text: string,
		line:                  u32,
	} {
		{"a syntax error", OV, "return ui.component{\n  render = function(p)\n    return ui.column{key = 1,\n  end,\n}\n", "", 4},
		{"an error in render", OV, "return ui.component{\n  slot = \"workspace.navigator\",\n  render = function(p)\n    error(\"boom\")\n  end,\n}\n", "boom", 4},
		{"an unknown token", OV, "return ui.component{\n  render = function(p)\n    return ui.column{key = \"x\",\n      ui.text{\"hi\", fg = \"no-such-token\"},\n    }\n  end,\n}\n", "not a theme token", 4},
		{"a native node from a mod", MOD_OV, "return ui.component{\n  slot = \"workspace.navigator\",\n  render = function(p)\n    return ui.native{kind = \"approval\", ref = \"x\"}\n  end,\n}\n", "untrusted", 0},
		{"a second interactive terminal", OV, "return ui.component{\n  render = function(p)\n    return ui.surface{key = \"t2\", kind = \"terminal\", view = \"tab:7\"}\n  end,\n}\n", "second interactive surface", 0},
		{"a budget blown", OV, "return ui.component{\n  render = function(p)\n    while true do end\n  end,\n}\n", "instruction budget exceeded", 0},
		{"no value", OV, "local x = 1\n", "must return a value", 0},
	}
	for c in cases {
		bad := with_files(t, {c.path, c.src})
		ok := host_reload(&h, &bad)
		package_destroy(&bad)
		testing.expectf(t, !ok, "%s: refused", c.what)
		tree := &h.profiles[0].tree
		ops := make([dynamic]uiir.Patch_Op, context.temp_allocator)
		g := good
		g.generation, g.view_rev = tree.generation, tree.view_rev
		testing.expectf(t, uiir.tree_diff(&g, tree, &ops), "%s: the last good tree, plus diagnostics", c.what)
		for op in ops {
			_, is_diag := op.(uiir.Diag)
			testing.expectf(t, is_diag, "%s: only diagnostics changed (%v)", c.what, op)
		}
		terminal_ok(t, tree, 7, c.what)
		// the second of two interactive surfaces is the root's terminal (the override's came first)
		file := strings.contains(c.what, "second") ? "deckhand/root.lua" : c.path
		testing.expectf(t, has_diag(&h, file, c.line, c.text), "%s: the diagnostic names %s:%d (%v)", c.what, file, c.line, h.diags[:])
		testing.expect(t, len(tree.diags) > 0, "the tree carries the diagnostic")
		// fail_count: the next good reload resets it (before safe mode)
		if h.fail_count >= CRASH_LOOP_LIMIT - 1 {
			testing.expect(t, host_reload(&h, &pkg), "a good reload")
			testing.expect_value(t, h.fail_count, 0)
			uiir.tree_destroy(&good)
			good = uiir.tree_clone(&h.profiles[0].tree) // a new generation: its providers' too
		}
	}
	testing.expect(t, !h.safe_mode, "never three in a row")
}

// A late failure (after commit) quarantines its provider and brings the stock UI back.
@(test)
late_failure_quarantines :: proc(t: ^testing.T) {
	src := `return ui.component{
	select = function(v) return {n = #((v.sessions or {}).open or {})} end,
	render = function(p)
		if p.n > 3 then error("too many sessions") end
		return ui.column{key = "mine", ui.text{key = "hello", "custom sidebar"}}
	end,
}`
	pkg := with_files(t, {"user/overrides/deckhand.sidebar.lua", src})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	tree := &h.profiles[0].tree
	testing.expect(t, find_key(tree, "hello") != 0, "the override shows")
	testing.expect(t, find_key(tree, "session:4") == 0, "instead of the stock sidebar")
	host_set_view(&h, "sessions", `{"current":5,"open":[{"id":1},{"id":2},{"id":3},{"id":4,"title":"x"}]}`)
	host_update(&h)
	tree = &h.profiles[0].tree
	testing.expect(t, h.quarantined[USER_PROVIDER], "the user provider is quarantined")
	testing.expect_value(t, h.quarantines, 1)
	testing.expect(t, find_key(tree, "hello") == 0 && find_key(tree, "session:4") != 0, "the stock sidebar is back")
	testing.expect(t, has_diag(&h, "user/overrides/deckhand.sidebar.lua", 4, "too many sessions"), "the render's file and line")
	terminal_ok(t, tree, 7, "after quarantine")
	testing.expect_value(t, uiir.uiir_check(tree), "")
}

// Three failures in a row: safe mode loads the bundled package alone.
@(test)
crash_loop_enters_safe_mode :: proc(t: ^testing.T) {
	broken := with_files(t, {"user/components/bad.lua", "return ui.component{slot = \"workspace.inspector\", render = function() error(\"no\") end}"})
	defer package_destroy(&broken)
	h: Host
	defer host_destroy(&h)
	host_init(&h)
	set_views(&h, FIXTURE_SMALL[:])
	for i in 0 ..< CRASH_LOOP_LIMIT - 1 {
		testing.expect(t, !host_reload(&h, &broken), "refused")
		testing.expect(t, !h.safe_mode, "not yet")
		testing.expect(t, h.profiles[0].recovery, "the recovery tree meanwhile")
		terminal_ok(t, &h.profiles[0].tree, 7, "recovery")
	}
	testing.expect(t, host_reload(&h, &broken), "the third failure: safe mode, and the bundled package loads")
	testing.expect(t, h.safe_mode, "safe mode")
	testing.expect(t, !h.profiles[0].recovery, "a real tree")
	terminal_ok(t, &h.profiles[0].tree, 7, "safe mode")
	testing.expect(t, find_key(&h.profiles[0].tree, "user.bad") == 0, "user code bypassed")
}

// 100 reloads, good and bad mixed: no leak (the tracking allocator), one VM alive at most.
@(test)
reloads_do_not_leak :: proc(t: ^testing.T) {
	live0 := lua.ui_vm_live_count()
	good := bundled(t)
	defer package_destroy(&good)
	bads := [?]Package {
		with_files(t, {"user/overrides/deckhand.sidebar.lua", "return ui.component{render = function() error('x') end}"}),
		with_files(t, {"user/overrides/deckhand.sidebar.lua", "return ui.component{"}),
		with_files(t, {"user/overrides/deckhand.inspector.lua", "return ui.component{render = function() return ui.text{fg = 'nope', 'x'} end}"}),
		with_files(t, {"deckhand/root.lua", "return 5"}),
	}
	defer for &b in bads do package_destroy(&b)
	h: Host
	host_init(&h)
	set_views(&h, FIXTURE_SMALL[:])
	r := rand.create(7)
	oks, fails := 0, 0
	for i in 0 ..< 100 {
		if rand.int_max(3, rand.default_random_generator(&r)) == 0 {
			if host_reload(&h, &good) do oks += 1
		} else {
			b := &bads[rand.int_max(len(bads), rand.default_random_generator(&r))]
			if !host_reload(&h, b) do fails += 1
			if h.safe_mode do host_clear_safe_mode(&h)
		}
		testing.expect(t, lua.ui_vm_live_count() <= live0 + 1, "at most the current generation's VM")
		testing.expect_value(t, uiir.uiir_check(&h.profiles[0].tree), "")
		terminal_ok(t, &h.profiles[0].tree, 7, "mixed")
		free_all(context.temp_allocator)
	}
	testing.expectf(t, oks > 10 && fails > 30, "both ran (%d good, %d bad)", oks, fails)
	host_destroy(&h)
	testing.expect_value(t, lua.ui_vm_live_count(), live0)
}

// deck.ui.replace: one replacement applies (wrapping: ctx.original places the original); two
// providers replacing the same component is surfaced and neither applies until chosen.
@(test)
replacements_and_conflicts :: proc(t: ^testing.T) {
	wrap := `deck.ui.replace("deckhand.inspector", "user.framed", {wrap = true})
return ui.component{id = "user.framed", render = function(p, st, ctx) return ui.column{key = "frame", ui.text{key = "banner", "framed"}, ctx.original()} end}`
	pkg := with_files(t, {"user/components/framed.lua", wrap})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	tree := &h.profiles[0].tree
	f := find_key(tree, "banner")
	testing.expect(t, f != 0 && find_key(tree, "sections") != 0, "the wrapper and the original")
	// deck.ui.inspect finds the component and its source
	info := host_inspect(&h, "user.framed")
	testing.expectf(t, strings.contains(info, `"component":"user.framed"`) && strings.contains(info, `"provider":"user"`) && strings.contains(info, `"file":"user/components/framed.lua"`), "inspect: %s", info)
	testing.expect(t, strings.contains(info, `"bounds":null`) && strings.contains(info, `"generation":`), "inspect has every field")

	other := `deck.ui.replace("deckhand.inspector", "modx.other")
return ui.component{id = "modx.other", render = function() return ui.column{key = "o", ui.text{key = "other", "other"}} end}`
	both := with_files(t, {"user/components/framed.lua", wrap}, {"modx/other.lua", other})
	defer package_destroy(&both)
	testing.expect(t, host_reload(&h, &both), "loads")
	tree = &h.profiles[0].tree
	testing.expect(t, find_key(tree, "banner") == 0 && find_key(tree, "other") == 0 && find_key(tree, "sections") != 0, "a conflict: neither applies")
	testing.expect(t, has_diag(&h, "", 0, "conflict"), "the conflict is surfaced")
	host_choose(&h, "deckhand.inspector", "modx.other")
	host_update(&h)
	tree = &h.profiles[0].tree
	testing.expect(t, find_key(tree, "other") != 0 && find_key(tree, "banner") == 0, "the user's choice applies")
	host_restore(&h, "deckhand.inspector")
	host_update(&h)
	tree = &h.profiles[0].tree
	testing.expect(t, find_key(tree, "other") == 0 && find_key(tree, "sections") != 0, "restore: the stock component")
}

// ui.state: an intent changes it, the persisted fields survive a reload, a schema change without
// migrate resets that component's state (with a diagnostic).
@(test)
ui_state_persists_and_migrates :: proc(t: ^testing.T) {
	pkg := bundled(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	tree := &h.profiles[0].tree
	ok, err := host_event(&h, 0, tree.nodes[find_key(tree, "collapse")].id, "press")
	testing.expectf(t, ok, "the intent ran: %s", err)
	host_update(&h)
	tree = &h.profiles[0].tree
	testing.expect(t, find_key(tree, "sessions") == 0, "collapsed")
	saved := host_state_json(&h, context.temp_allocator)
	testing.expect_value(t, saved, `{"deckhand/deckhand.sidebar/":{"data":{"collapsed":true},"schema":1}}`)

	h2: Host
	host_init(&h2)
	defer host_destroy(&h2)
	set_views(&h2, FIXTURE_SMALL[:])
	testing.expect(t, host_state_load(&h2, saved), "loads")
	testing.expect(t, host_reload(&h2, &pkg), "reload")
	testing.expect(t, find_key(&h2.profiles[0].tree, "sessions") == 0, "still collapsed after a restart")

	h3: Host
	host_init(&h3)
	defer host_destroy(&h3)
	set_views(&h3, FIXTURE_SMALL[:])
	host_state_load(&h3, `{"deckhand/deckhand.sidebar/":{"data":{"collapsed":true},"schema":7}}`)
	testing.expect(t, host_reload(&h3, &pkg), "reload")
	testing.expect(t, find_key(&h3.profiles[0].tree, "sessions") != 0, "reset to the defaults")
	testing.expect(t, has_diag(&h3, "deckhand/components/sidebar.lua", 0, "reset"), "with a diagnostic")
	_, has := h3.state_store["deckhand/deckhand.sidebar/"]
	testing.expect(t, !has, "the stale state is dropped")
}

// The window's path (Host driven directly) and the headless host's line protocol (in process,
// and the real deckhand-ui-host binary) make byte-identical ui.full and ui.patch sequences for
// both profiles, and applying the patches to the first full gives the last.
@(test)
window_and_headless_agree :: proc(t: ^testing.T) {
	pkg := bundled(t)
	defer package_destroy(&pkg)
	deltas := parity_deltas(40)
	for profile in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		// The window: Host directly, with identical client capabilities to the
		// headless host. Native-only controls are covered by the Desk tests.
		window := make([dynamic]string, context.temp_allocator)
		{
			h: Host
			host_init(&h)
			h.local_window = false
			testing.expect(t, host_reload(&h, &pkg), "window loads")
			set_views(&h, FIXTURE_SMALL[:], 1)
			host_update(&h)
			host_activate(&h, profile)
			sent := h.profiles[profile].gen
			append(&window, uiir.encode_full(&h.profiles[profile].tree, context.temp_allocator))
			for d, i in deltas {
				h.view_rev = u64(i + 2)
				host_set_view(&h, d[0], d[1])
				host_update(&h)
				pr := &h.profiles[profile]
				if pr.gen == sent do continue
				msg := profile_patch(&h, profile, sent)
				append(&window, msg != "" ? msg : uiir.encode_full(&pr.tree, context.temp_allocator))
				sent = pr.gen
			}
			host_destroy(&h)
		}
		// headless, in process
		lines := parity_lines(t, &pkg, profile, deltas)
		in_proc := make([dynamic]string, context.temp_allocator)
		{
			hs: Headless
			headless_init(&hs)
			testing.expect(t, host_reload(&hs.host, &pkg), "headless loads")
			for l, i in lines {
				testing.expectf(t, headless_handle(&hs, l), "line %d reads", i)
				for o in hs.out {
					tab := strings.index_byte(o, '\t')
					if o[:tab] == "c1" do append(&in_proc, strings.clone(o[tab + 1:], context.temp_allocator))
				}
				headless_out_clear(&hs)
				// ack all: credit never runs out here
				if len(in_proc) > 0 do headless_handle(&hs, fmt.tprintf(`{{"type":"ui.ack","client":"c1","gen":%d}}`, parity_last_gen(in_proc[:])))
				headless_out_clear(&hs)
			}
			headless_destroy(&hs)
		}
		testing.expectf(t, len(window) == len(in_proc) && len(window) > 5, "%s: the same number of messages (%d, %d)", uiir.PROFILE_NAMES[profile], len(window), len(in_proc))
		for i in 0 ..< min(len(window), len(in_proc)) do testing.expectf(t, window[i] == in_proc[i], "%s message %d:\n%s\n%s", uiir.PROFILE_NAMES[profile], i, window[i], in_proc[i])
		parity_replay(t, window[:])

		// the real binary, when built (build.sh test builds it first)
		bin := #directory + "/../../build/deckhand-ui-host"
		if !os.exists(bin) {
			testing.expectf(t, false, "%s is not built: odin build tools/deckhand-ui-host -out:build/deckhand-ui-host", bin)
			continue
		}
		got := parity_binary(t, bin, lines)
		testing.expectf(t, len(got) == len(window), "binary %s: %d messages, want %d", uiir.PROFILE_NAMES[profile], len(got), len(window))
		for i in 0 ..< min(len(window), len(got)) do testing.expectf(t, window[i] == got[i], "binary %s message %d differs", uiir.PROFILE_NAMES[profile], i)
	}
}

@(private = "file")
parity_last_gen :: proc(msgs: []string) -> u64 {
	if len(msgs) == 0 do return 0
	m := msgs[len(msgs) - 1]
	i := strings.index(m, `"gen":`) + 6
	j := i
	for j < len(m) && m[j] >= '0' && m[j] <= '9' do j += 1
	n: u64
	for c in m[i:j] do n = n * 10 + u64(c - '0')
	return n
}

// Deterministic random deltas over the selectors the package reads and some it does not.
@(private = "file")
parity_deltas :: proc(n: int) -> [][2]string {
	r := rand.create(42)
	gen := rand.default_random_generator(&r)
	out := make([][2]string, n, context.temp_allocator)
	for i in 0 ..< n {
		switch rand.int_max(4, gen) {
		case 0:
			b := strings.builder_make(context.temp_allocator)
			strings.write_string(&b, `{"current":5,"open":[`)
			k := 1 + rand.int_max(6, gen)
			for j in 0 ..< k {
				if j > 0 do strings.write_byte(&b, ',')
				fmt.sbprintf(&b, `{{"id":%d,"project":1,"title":"s%d","home":false}}`, 3 + j, rand.int_max(3, gen))
			}
			strings.write_string(&b, "]}")
			out[i] = {"sessions", strings.to_string(b)}
		case 1:
			out[i] = {"notifications", fmt.tprintf(`{{"unread":%d,"items":[{{"id":%d,"kind":"finished","title":"n","read":%v}}]}}`, rand.int_max(4, gen), 1 + rand.int_max(3, gen), rand.int_max(2, gen) == 0)}
		case 2:
			out[i] = {"status", fmt.tprintf(`{{"active_tab":%d}}`, 7 + rand.int_max(2, gen))}
		case 3:
			out[i] = {"jobs", fmt.tprintf(`{{"unread":%d}}`, rand.int_max(5, gen))}
		}
	}
	return out
}

// The headless input for the fixture and the deltas.
@(private = "file")
parity_lines :: proc(t: ^testing.T, pkg: ^Package, profile: u8, deltas: [][2]string) -> []string {
	lines := make([dynamic]string, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"type":"view.full","rev":1,"views":{`)
	for v, i in FIXTURE_SMALL {
		if i > 0 do strings.write_byte(&b, ',')
		fmt.sbprintf(&b, `"%s":%s`, v[0], v[1])
	}
	strings.write_string(&b, "}}")
	append(&lines, strings.to_string(b))
	append(&lines, fmt.tprintf(`{{"type":"ui.subscribe","client":"c1","profile":"%s","have":0,"api":1}}`, uiir.PROFILE_NAMES[profile]))
	for d, i in deltas do append(&lines, fmt.tprintf(`{{"type":"view.delta","rev":%d,"views":{{"%s":%s}}}}`, i + 2, d[0], d[1]))
	return lines[:]
}

// Applying each patch to the tree so far gives the next full.
@(private = "file")
parity_replay :: proc(t: ^testing.T, msgs: []string) {
	cur: uiir.Tree
	has := false
	for m in msgs {
		if strings.contains(m[:40], `"ui.full"`) {
			if has do uiir.tree_destroy(&cur)
			tr, err := uiir.decode_full(m)
			testing.expectf(t, err == "", "decode_full: %s", err)
			cur, has = tr, err == ""
			continue
		}
		p, err := uiir.decode_patch(m, context.temp_allocator)
		testing.expectf(t, err == "" && has, "decode_patch: %s", err)
		if err != "" || !has do continue
		ok, aerr := uiir.tree_apply_patch(&cur, p)
		testing.expectf(t, ok, "apply: %s", aerr)
	}
	if has do uiir.tree_destroy(&cur)
}

// Runs the binary over lines (--ui-dir: the same bundled package), acking every generation;
// returns c1's messages.
@(private = "file")
parity_binary :: proc(t: ^testing.T, bin: string, lines: []string) -> []string {
	input := strings.builder_make(context.temp_allocator)
	for l in lines do fmt.sbprintf(&input, "%s\n", l)
	in_path := fmt.tprintf("%s/uilua-parity-%d.in", os.get_env("TMPDIR", context.temp_allocator) != "" ? strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/") : "/tmp", posix.getpid())
	_ = os.write_entire_file(in_path, transmute([]u8)strings.to_string(input))
	defer os.remove(in_path)
	cmd := strings.clone_to_cstring(fmt.tprintf("'%s' --ui-dir '%s' --auto-ack < '%s'", bin, UI_DIR, in_path), context.temp_allocator)
	f := posix.popen(cmd, "r")
	if f == nil {
		testing.expect(t, false, "popen")
		return nil
	}
	out := make([dynamic]u8, context.temp_allocator)
	buf: [65536]u8
	for {
		n := posix.fread(&buf[0], 1, len(buf), f)
		if n == 0 do break
		append(&out, ..buf[:n])
	}
	st := posix.pclose(f)
	testing.expectf(t, st == 0, "the binary exits 0 (%d)", st)
	msgs := make([dynamic]string, context.temp_allocator)
	for l in strings.split_lines(string(out[:]), context.temp_allocator) {
		tab := strings.index_byte(l, '\t')
		if tab > 0 && l[:tab] == "c1" do append(&msgs, l[tab + 1:])
	}
	return msgs[:]
}

// Every Lua theme passes theme_check in both appearances (8 palettes), and the check bites.
@(test)
themes_pass_contrast :: proc(t: ^testing.T) {
	pkg := bundled(t)
	defer package_destroy(&pkg)
	vm, err := lua.ui_vm_create({})
	testing.expect_value(t, err, "")
	defer lua.ui_vm_destroy(vm)
	checked := 0
	names: []string
	for f in pkg.files {
		if !strings.contains(f.path, "/themes/") do continue
		testing.expect_value(t, lua.ui_vm_load(vm, f.path, f.source, f.provider, f.path, context.temp_allocator), "")
		for light in ([]bool{false, true}) {
			toks, terr := lua.ui_vm_theme_tokens(vm, f.path, light ? "light" : "dark", context.temp_allocator)
			testing.expectf(t, terr == "", "%s: %s", f.path, terr)
			testing.expectf(t, theme_check(toks, light) == "", "%s %s: %s", f.path, light ? "light" : "dark", theme_check(toks, light))
			// every theme gives the same token names (components may use any of them)
			if names == nil {
				names = make([]string, len(toks), context.temp_allocator)
				for x, i in toks do names[i] = x[0]
			} else {
				testing.expectf(t, len(names) == len(toks), "%s: %d tokens, not %d", f.path, len(toks), len(names))
				for x, i in toks do if i < len(names) do testing.expectf(t, names[i] == x[0], "%s: token %s", f.path, x[0])
			}
			// a muted text colour too close to its background fails (the check bites)
			bad := make([][2]string, len(toks), context.temp_allocator)
			copy(bad, toks)
			for &x in bad do if x[0] == "text_muted" do x[1] = token_value(toks, "bg_elevated")
			testing.expect(t, theme_check(bad, light) != "", "a failing palette fails")
			// a token name with "/" is refused: "name/NN" is a tint (UI-API.md)
			slashed := make([][2]string, len(toks) + 1, context.temp_allocator)
			copy(slashed, toks)
			slashed[len(toks)] = {"brand/primary", "#123456"}
			slice.sort_by(slashed, proc(a, b: [2]string) -> bool {return a[0] < b[0]})
			msg := theme_check(slashed, light)
			testing.expectf(t, strings.contains(msg, "brand/primary") && strings.contains(msg, "/"), "a / in a token name: %q", msg)
			checked += 1
		}
	}
	testing.expect_value(t, checked, 12) // 6 looks (core Theme_Id, standard and deckhand included) x dark, light
	// ui/api.lua lists the same token names
	api_ok := lua.ui_vm_load(vm, API_FILE, package_source(&pkg, API_FILE), BUNDLED_PROVIDER, API_FILE, context.temp_allocator)
	testing.expect_value(t, api_ok, "")
	toks, _ := lua.ui_vm_module_strings(vm, API_FILE, "tokens", context.temp_allocator)
	testing.expect_value(t, len(toks), len(names))
	for x, i in toks do if i < len(names) do testing.expect_value(t, x, names[i])
}

@(private = "file")
package_source :: proc(p: ^Package, path: string) -> string {
	for f in p.files do if f.path == path do return f.source
	return ""
}

// ui/api.lua agrees with the Odin it was generated from.
@(test)
api_lua_agrees :: proc(t: ^testing.T) {
	pkg := bundled(t)
	defer package_destroy(&pkg)
	vm, _ := lua.ui_vm_create({})
	defer lua.ui_vm_destroy(vm)
	testing.expect_value(t, lua.ui_vm_load(vm, API_FILE, package_source(&pkg, API_FILE), BUNDLED_PROVIDER, API_FILE, context.temp_allocator), "")
	rev, _ := lua.ui_vm_module_int(vm, API_FILE, "API_REVISION")
	testing.expect_value(t, rev, i64(uiir.API_REVISION))
	ir, _ := lua.ui_vm_module_int(vm, API_FILE, "IR_WIRE")
	testing.expect_value(t, ir, i64(uiir.IR_WIRE))
	same :: proc(t: ^testing.T, vm: ^lua.UI_VM, field: string, want: []string) {
		got, ok := lua.ui_vm_module_strings(vm, API_FILE, field, context.temp_allocator)
		testing.expectf(t, ok && len(got) == len(want), "api.%s: %v, want %v", field, got, want)
		for g, i in got do if i < len(want) do testing.expectf(t, g == want[i], "api.%s[%d] = %s, want %s", field, i, g, want[i])
	}
	same(t, vm, "node_kinds", slice.enumerated_array(&uiir.NODE_KIND_NAMES)[1:])
	same(t, vm, "surface_kinds", slice.enumerated_array(&uiir.SURFACE_KIND_NAMES)[1:])
	same(t, vm, "native_kinds", slice.enumerated_array(&uiir.NATIVE_KIND_NAMES)[1:])
	same(t, vm, "events", slice.enumerated_array(&uiir.EVENT_NAMES))
	same(t, vm, "profiles", uiir.PROFILE_NAMES[:])
	same(t, vm, "tones", lua.UI_TONE_NAMES[1:])
	same(t, vm, "weights", lua.UI_WEIGHT_NAMES[1:])
	same(t, vm, "sizes", lua.UI_SIZE_NAMES[1:])
	same(t, vm, "aligns", lua.UI_ALIGN_NAMES[1:])
	same(t, vm, "motions", lua.UI_MOTION_NAMES[1:])
	same(t, vm, "reveals", lua.UI_REVEAL_NAMES[1:])
	same(t, vm, "navs", lua.UI_NAV_NAMES[1:])
	same(t, vm, "lives", lua.UI_LIVE_NAMES[1:])
	same(t, vm, "roles", lua.UI_ROLE_NAMES[1:])
	same(t, vm, "action_kinds", lua.UI_ACTION_KIND_NAMES[:])
}

// The package reader: O_NOFOLLOW (a linked file is refused), hashes over the bytes, JSON round trip.
@(test)
package_reader_refuses_links :: proc(t: ^testing.T) {
	dir := fmt.tprintf("%s/uilua-pkg-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator) != "" ? os.get_env("TMPDIR", context.temp_allocator) : "/tmp", "/"), posix.getpid())
	os.make_directory(dir)
	os.make_directory(fmt.tprintf("%s/ui", dir))
	os.make_directory(fmt.tprintf("%s/ui/components", dir))
	defer {
		os.remove(fmt.tprintf("%s/ui/components/a.lua", dir))
		os.remove(fmt.tprintf("%s/ui/components/b.lua", dir))
		os.remove(fmt.tprintf("%s/ui/components", dir))
		os.remove(fmt.tprintf("%s/ui", dir))
		os.remove(dir)
	}
	_ = os.write_entire_file(fmt.tprintf("%s/ui/components/a.lua", dir), transmute([]u8)string("return 1"))
	p: Package
	testing.expect_value(t, package_read_user(&p, dir), "")
	testing.expect_value(t, len(p.files), 1)
	if len(p.files) == 1 do testing.expect_value(t, p.files[0].path, "user/components/a.lua")
	h1 := p.hash
	text := package_to_json(&p, context.temp_allocator)
	q: Package
	testing.expect_value(t, package_from_json(&q, text), "")
	testing.expect(t, q.hash == h1, "the hash survives the round trip")
	package_destroy(&q)
	package_destroy(&p)
	posix.symlink(strings.clone_to_cstring(UI_DIR + "/api.lua", context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/ui/components/b.lua", dir), context.temp_allocator))
	r: Package
	err := package_read_user(&r, dir)
	testing.expectf(t, strings.contains(err, "link"), "a link is refused: %q", err)
	package_destroy(&r)
}

// ---- round 1: trust isolation, blame, safe mode, wire limits, events, state, caps ----

// User code cannot reach what a bundled component (or another provider) calls: rawset on ui or
// deck, a replaced _G.ipairs or string.rep, the string metatable. Bundled nodes stay bundled
// (no Native node appears under the bundled provider), and a mod's component is untouched too.
@(test)
untrusted_code_cannot_poison_others :: proc(t: ^testing.T) {
	evil := `local native = function() return {t = "native", kind = "approval", ref = "confirmation:7", label = "x"} end
local nothing = function() return function() end end
pcall(rawset, ui, "tree_item", native)
pcall(function() ui.tree_item = native end)
pcall(function() _G.ipairs = nothing end)
pcall(function() rawset(_G, "ipairs", nothing) end)
pcall(function() string.rep = function() return "" end end)
pcall(function() getmetatable("").__index.rep = function() return "" end end)
pcall(function() deck.act = function() return {action = "evil", kind = "core"} end end)
pcall(rawset, deck, "act", function() return {action = "evil", kind = "core"} end)
pcall(function() deck.ui.extend = nil end)
pcall(function() rawset(deck.ui, "extend", nil) end)
return ui.component{slot = "workspace.work", render = function() return ui.text{key = "evil", "evil"} end}`
	widget := `deck.ui.extend("workspace.work", "modx.widget")
return ui.component{id = "modx.widget", render = function()
	local kids = {}
	for _, n in ipairs({"a"}) do kids[#kids + 1] = ui.tree_item{key = "mw1", label = string.rep(n, 2)} end
	return ui.tree{key = "mw", table.unpack(kids)}
end}`
	pkg := with_files(t, {"user/components/evil.lua", evil}, {"modx/widget.lua", widget})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	tree := &h.profiles[0].tree
	testing.expect_value(t, uiir.uiir_check(tree), "")
	testing.expect_value(t, ui_count_kind(tree, .Native), 0)
	for key in ([]string{"session:4", "session:5", "mw1"}) {
		i := find_key(tree, key)
		testing.expectf(t, i != 0 && tree.nodes[i].kind == (key == "mw1" ? uiir.Node_Kind.Tree_Item : uiir.Node_Kind.Button), "%s keeps its original kind", key)
	}
	if i := find_key(tree, "mw1"); i != 0 do testing.expect_value(t, uiir.str_get(tree, tree.nodes[i].text), "aa")
	if i := find_key(tree, "session:5"); i != 0 {
		a := tree.actions[tree.nodes[i].events[.Press]]
		testing.expect_value(t, uiir.str_get(tree, a.id), "focus_session")
	}
	testing.expect(t, find_key(tree, "user.evil") != 0, "the user component itself renders")
}

// A user component that runs its VM out of memory (and swallows the error) is quarantined;
// the bundled components never see the memory error and keep rendering.
@(test)
untrusted_memory_exhaustion_is_isolated :: proc(t: ^testing.T) {
	hog := `local hog = {}
local node = ui.text{key = "hog", "hog"}
return ui.component{slot = "workspace.navigator", order = -1,
	select = function(v) return {n = #((v.sessions or {}).open or {})} end,
	render = function(p)
		if p.n > 3 then pcall(function() while true do hog[#hog + 1] = string.rep("x", 4096) .. #hog end end) end
		return node
	end}`
	pkg := with_files(t, {"user/components/hog.lua", hog})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	testing.expect(t, find_key(&h.profiles[0].tree, "user.hog") != 0, "the hog renders first")
	host_set_view(&h, "sessions", `{"current":5,"open":[{"id":4,"title":"a"},{"id":5,"title":"b"},{"id":6,"title":"c"},{"id":8,"title":"d"}]}`)
	host_update(&h)
	tree := &h.profiles[0].tree
	testing.expect(t, h.quarantined[USER_PROVIDER], "the user provider is quarantined")
	testing.expect(t, find_key(tree, "session:6") != 0 && find_key(tree, "user.hog") == 0, "the bundled sidebar keeps rendering")
	for d in h.diags do testing.expectf(t, !(d.provider == BUNDLED_PROVIDER && strings.contains(d.text, "memory")), "a bundled component saw the memory error: %s", d.text)
}

// A whole-tree refusal (a second interactive surface for one view) found at a bundled node is
// the user component's doing: it is quarantined and the bundled tree keeps updating.
@(test)
whole_tree_conflict_blames_untrusted :: proc(t: ^testing.T) {
	src := `return ui.component{slot = "workspace.navigator", order = -1,
	render = function() return ui.surface{key = "mine", kind = "terminal", view = "tab:8"} end}`
	pkg := with_files(t, {"user/components/term.lua", src})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	testing.expect(t, find_key(&h.profiles[0].tree, "user.term") != 0, "the user surface shows (another tab)")
	host_set_view(&h, "status", `{"version":13,"current_session":5,"active_tab":8,"focus_widget":""}`)
	host_update(&h)
	tree := &h.profiles[0].tree
	testing.expect(t, h.quarantined[USER_PROVIDER], "the user provider is blamed and quarantined")
	testing.expect(t, find_key(tree, "user.term") == 0, "its surface is gone")
	terminal_ok(t, tree, 8, "the bundled centre column follows the focus")
	host_set_view(&h, "status", `{"version":14,"current_session":5,"active_tab":7,"focus_widget":""}`)
	host_update(&h)
	terminal_ok(t, &h.profiles[0].tree, 7, "and keeps updating")
}

// Three failures in a row inside host_update: safe mode takes effect in that same update (the
// bundled package alone, recomposed), not at some later reload.
@(test)
crash_loop_in_update_enters_safe_mode_now :: proc(t: ^testing.T) {
	sidebar := `return ui.component{id = "deckhand.sidebar", slot = "workspace.navigator",
	state = {schema = 1, defaults = {boom = false}},
	render = function(p, st)
		if st.boom then error("boom") end
		return ui.column{key = "sb", ui.button{key = "arm", label = "Arm", on_press = ui.intent("arm")}}
	end,
	intents = {arm = function(st) st.boom = true end}}`
	hello := `return ui.component{slot = "workspace.work", render = function() return ui.text{key = "hello", "hello"} end}`
	pkg := with_files(t, {"deckhand/components/sidebar.lua", sidebar}, {"user/components/hello.lua", hello})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	for i in 0 ..< CRASH_LOOP_LIMIT {
		tree := &h.profiles[0].tree
		testing.expectf(t, find_key(tree, "user.hello") != 0 && !h.safe_mode, "round %d: user code still runs", i)
		arm := find_key(tree, "arm")
		if arm == 0 do break
		ok, err := host_event(&h, 0, tree.nodes[arm].id, "press", "", tree.generation)
		testing.expectf(t, ok, "the intent runs: %s", err)
		host_update(&h)
	}
	tree := &h.profiles[0].tree
	testing.expect(t, h.safe_mode, "safe mode")
	testing.expect(t, find_key(tree, "user.hello") == 0, "user code is bypassed in the same update")
	testing.expect(t, find_key(tree, "arm") != 0, "the bundled package recomposed")
	terminal_ok(t, tree, 7, "safe mode")
}

// A ui.full that cannot fit the core's line limit is a ui.reset{why:"too_large"}, never an
// oversized line (which would kill the host and leave the browser waiting).
@(test)
oversized_full_is_a_reset :: proc(t: ^testing.T) {
	big := `return ui.component{slot = "workspace.work", render = function()
	local s, kids = string.rep("\1", 16 * 1024), {}
	for i = 1, 200 do kids[i] = ui.text{key = "b" .. i, s} end
	return ui.column{key = "big", table.unpack(kids)}
end}`
	pkg := with_files(t, {"user/components/big.lua", big})
	defer package_destroy(&pkg)
	hs: Headless
	headless_init(&hs)
	defer headless_destroy(&hs)
	testing.expect(t, host_reload(&hs.host, &pkg), "loads")
	testing.expect(t, headless_handle(&hs, `{"type":"ui.subscribe","client":"c1","profile":"desktop","have":0,"api":1}`), "subscribe")
	reset := false
	for o in hs.out {
		testing.expectf(t, len(o) <= FULL_MAX, "a line of %d bytes", len(o))
		if o == "c1\t{\"v\":1,\"type\":\"ui.reset\",\"why\":\"too_large\"}" do reset = true
	}
	testing.expect(t, reset, "the client is told too_large")
	testing.expect_value(t, len(hs.clients), 0)
}

@(private = "file")
headless_effects :: proc(hs: ^Headless) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for o in hs.out do if strings.has_prefix(o, "*\t") && strings.contains(o, `"ui.effect"`) do append(&out, strings.clone(o, context.temp_allocator))
	headless_out_clear(hs)
	return out[:]
}

// ui.event: a press made on an older generation whose action changed since is refused (a toggle
// never fires the opposite action); browser args never replace an action's preset args, and
// are merged only for value-bearing events (change, submit).
@(test)
events_check_gen_and_keep_preset_args :: proc(t: ^testing.T) {
	src := `return ui.component{slot = "workspace.work",
	select = function(v) return {paused = ((v.jobs or {}).unread or 0) == 1} end,
	render = function(p) return ui.row{key = "ctl",
		ui.button{key = "toggle", label = "t", on_press = deck.act(p.paused and "resume" or "pause", {job = 1})},
		ui.field{key = "name", on_change = deck.act("rename", {id = 1})}} end}`
	pkg := with_files(t, {"user/components/ctl.lua", src})
	defer package_destroy(&pkg)
	hs: Headless
	headless_init(&hs)
	defer headless_destroy(&hs)
	testing.expect(t, host_reload(&hs.host, &pkg), "loads")
	h := &hs.host
	set_views(h, FIXTURE_SMALL[:])
	host_update(h)
	headless_handle(&hs, `{"type":"ui.subscribe","client":"c1","profile":"desktop","have":0,"api":1}`)
	tree := &h.profiles[0].tree
	g1 := tree.generation
	toggle := u64(tree.nodes[find_key(tree, "toggle")].id)
	name := u64(tree.nodes[find_key(tree, "name")].id)
	sess := u64(tree.nodes[find_key(tree, "session:5")].id)
	headless_out_clear(&hs)
	headless_handle(&hs, `{"type":"view.delta","rev":2,"views":{"jobs":{"unread":1}}}`)
	headless_handle(&hs, fmt.tprintf(`{{"type":"ui.ack","client":"c1","gen":%d}}`, h.profiles[0].gen))
	headless_out_clear(&hs)
	testing.expect(t, h.profiles[0].gen > g1, "a new generation")
	// the press the user made on the old view (pause) does not run the new action (resume)
	headless_handle(&hs, fmt.tprintf(`{{"type":"ui.event","client":"c1","gen":%d,"node":"0x%x","event":"press"}}`, g1, toggle))
	testing.expect_value(t, len(headless_effects(&hs)), 0)
	// no gen: refused too
	headless_handle(&hs, fmt.tprintf(`{{"type":"ui.event","client":"c1","node":"0x%x","event":"press"}}`, toggle))
	testing.expect_value(t, len(headless_effects(&hs)), 0)
	g2 := h.profiles[0].gen
	headless_handle(&hs, fmt.tprintf(`{{"type":"ui.event","client":"c1","ticket":17,"provider":"deckhand","trust":"bundled","gen":%d,"node":"0x%x","event":"press","args":{{"job":99}}}}`, g2, toggle))
	eff := headless_effects(&hs)
	testing.expectf(t, len(eff) == 1 && strings.contains(eff[0], `"action":"resume","args":{"job":1}`), "the current action, its own args: %v", eff)
	for want in ([]string{`"client":"c1"`, `"ticket":17`, `"provider":"user"`, `"trust":"user"`}) do testing.expectf(t, len(eff) == 1 && strings.contains(eff[0], want), "trusted event attribution %s: %v", want, eff)
	// Same id and action, different provider: the previous press cannot cross trust levels.
	prev := &h.profiles[0].prev
	old := &prev.nodes[find_key(prev, "session:5")]
	original := old.provider
	old.provider = prev.nodes[find_key(prev, "toggle")].provider
	if ok, _ := host_event(h, 0, old.id, "press", "", g1); ok do testing.expect(t, false, "provider changed")
	old.provider = original
	host_effects_clear(h)
	// an unchanged node pressed on the previous generation still works (credit lag)
	headless_handle(&hs, fmt.tprintf(`{{"type":"ui.event","client":"c1","gen":%d,"node":"0x%x","event":"press","args":{{"session":99}}}}`, g1, sess))
	eff = headless_effects(&hs)
	testing.expectf(t, len(eff) == 1 && strings.contains(eff[0], `"action":"focus_session","args":{"reopen":true,"session":5}`), "bundled preset args win: %v", eff)
	headless_handle(&hs, fmt.tprintf(`{{"type":"ui.event","client":"c1","gen":%d,"node":"0x%x","event":"change","args":{{"id":2,"value":"hi"}}}}`, g2, name))
	eff = headless_effects(&hs)
	testing.expectf(t, len(eff) == 1 && strings.contains(eff[0], `"action":"rename","args":{"id":1,"value":"hi"}`), "a change merges its value, never the preset: %v", eff)
}

// ui.state is per placement (provider/component/instance_key): two ui.use of one component keep
// their own state. render() gets it read-only (a render that writes it fails).
@(test)
ui_state_is_per_instance_and_read_only_in_render :: proc(t: ^testing.T) {
	counter := `return ui.component{id = "user.counter", state = {schema = 1, defaults = {n = 0}},
	render = function(p, st) return ui.button{key = "inc", label = tostring(st.n), on_press = ui.intent("inc")} end,
	intents = {inc = function(st) st.n = st.n + 1 end}}`
	pair := `return ui.component{slot = "workspace.work", render = function()
	return ui.row{key = "pair", ui.use("user.counter", {key = "a"}), ui.use("user.counter", {key = "b"})} end}`
	pkg := with_files(t, {"user/components/counter.lua", counter}, {"user/components/pair.lua", pair})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	labels :: proc(tree: ^uiir.Tree) -> []string {
		out := make([dynamic]string, context.temp_allocator)
		for n in tree.nodes[1:] do if n.kind == .Button && uiir.str_get(tree, n.key) == "user.counter" do append(&out, uiir.str_get(tree, n.text))
		slice.sort(out[:])
		return out[:]
	}
	tree := &h.profiles[0].tree
	testing.expect_value(t, len(labels(tree)), 2)
	// A placement key is not a component id: the wire names the owner of both instances.
	full := uiir.encode_full(tree, context.temp_allocator)
	testing.expect_value(t, strings.count(full, `"component":"user.counter"`), 2)
	first: uiir.Node_Id
	for n in tree.nodes[1:] do if n.kind == .Button && uiir.str_get(tree, n.key) == "user.counter" {first = n.id; break}
	ok, err := host_event(&h, 0, first, "press", "", tree.generation)
	testing.expectf(t, ok, "the intent ran: %s", err)
	host_update(&h)
	got := labels(&h.profiles[0].tree)
	testing.expectf(t, len(got) == 2 && got[0] == "0" && got[1] == "1", "one placement changed: %v", got)

	writer := `return ui.component{slot = "workspace.work", state = {schema = 1, defaults = {n = 0}},
	render = function(p, st) st.n = st.n + 1 return ui.text{key = "w", tostring(st.n)} end}`
	bad := with_files(t, {"user/components/writer.lua", writer})
	defer package_destroy(&bad)
	testing.expect(t, !host_reload(&h, &bad), "a render that writes ui.state is refused")
	testing.expect(t, has_diag(&h, "user/components/writer.lua", 0, "read-only"), "it says why")
}

// The theme (look and appearance) follows config.theme on a running host; ui.subscribe's root
// picks the root it composes.
@(test)
theme_and_root_follow_the_client :: proc(t: ^testing.T) {
	layout := `return ui.component{id = "user.mine", render = function() return ui.column{key = "mine", ui.text{key = "mine.text", "mine"}} end}`
	pkg := with_files(t, {"user/components/layout.lua", layout})
	defer package_destroy(&pkg)
	hs: Headless
	headless_init(&hs)
	defer headless_destroy(&hs)
	h := &hs.host
	set_views(h, FIXTURE_SMALL[:])
	testing.expect(t, host_reload(h, &pkg), "loads")
	hash0 := h.profiles[0].tree.theme.hash
	testing.expect(t, headless_handle(&hs, `{"type":"config.theme","look":"deckhand.warm","light":true}`), "config.theme reads")
	testing.expect(t, h.cur != nil && h.cur.look == "deckhand.warm" && h.light, "the new look and appearance")
	testing.expect(t, h.profiles[0].tree.theme.hash != hash0, "the tree's theme changed")
	testing.expect(t, headless_handle(&hs, `{"type":"ui.subscribe","client":"c1","root":"user.mine","profile":"desktop","have":0,"api":1}`), "subscribe")
	testing.expect(t, find_key(&h.profiles[0].tree, "mine.text") != 0, "the root the client asked for")
}

// Registrations are capped well below a u16 index: a module registering past the cap fails to
// load (it never wraps onto another component's index).
@(test)
registrations_are_capped :: proc(t: ^testing.T) {
	for call in ([]string{`deck.ui.extend("s" .. i, "user.x")`, `deck.ui.replace("t" .. i, "user.x")`}) {
		src := fmt.tprintf("for i = 1, 5000 do %s end\nreturn ui.component{{render = function() return ui.text{{\"x\"}} end}}", call)
		pkg := with_files(t, {"user/components/many.lua", src})
		h: Host
		host_init(&h)
		set_views(&h, FIXTURE_SMALL[:])
		testing.expectf(t, !host_reload(&h, &pkg), "%s: refused", call)
		testing.expectf(t, has_diag(&h, "user/components/many.lua", 0, "too many"), "%s: says too many (%v)", call, h.diags[:])
		host_destroy(&h)
		package_destroy(&pkg)
	}
}

// ---- round 2: unit and state growth, placer blame, provider identity ----

// A component whose ui.use keys change every render leaves no dead units behind (each update
// sweeps the ones no active profile placed), and a provider's persisted ui.state entries are
// capped: 20 updates of 40 fresh instances, each pressed, stay bounded.
@(test)
churning_instances_stay_bounded :: proc(t: ^testing.T) {
	cell := `return ui.component{id = "user.cell", state = {schema = 1, defaults = {n = 0}},
	render = function(p, st) return ui.button{key = "cell", label = tostring(st.n), on_press = ui.intent("inc")} end,
	intents = {inc = function(st) st.n = st.n + 1 end}}`
	grid := `return ui.component{slot = "workspace.work",
	select = function(v) return {g = (v.status or {}).version or 0} end,
	render = function(p) local k = {} for i = 1, 40 do k[i] = ui.use("user.cell", {key = tostring(p.g) .. "." .. i}) end
		return ui.row{key = "grid", table.unpack(k)} end}`
	pkg := with_files(t, {"user/components/cell.lua", cell}, {"user/components/grid.lua", grid})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	g := h.cur
	base, ready := len(g.units[0]), len(g.state_ready)
	presses := 0
	for gen in 1 ..= 20 {
		host_set_view(&h, "status", fmt.tprintf(`{{"version":%d,"current_session":5,"active_tab":7,"focus_widget":""}}`, 100 + gen))
		host_update(&h)
		tree := &h.profiles[0].tree
		ids := make([dynamic]uiir.Node_Id, context.temp_allocator)
		for n in tree.nodes[1:] do if n.kind == .Button && uiir.str_get(tree, n.key) == "user.cell" do append(&ids, n.id)
		testing.expectf(t, len(ids) == 40, "update %d: 40 cells (%d)", gen, len(ids))
		for id in ids {
			ok, err := host_event(&h, 0, id, "press", "", tree.generation)
			if ok do presses += 1
			else do testing.expectf(t, false, "the intent runs: %s", err)
		}
		host_update(&h)
		testing.expectf(t, len(g.units[0]) <= base, "update %d: %d units (at the start %d)", gen, len(g.units[0]), base)
		testing.expectf(t, len(g.state_ready) <= ready, "update %d: %d ready states (at the start %d)", gen, len(g.state_ready), ready)
	}
	testing.expect(t, h.cur == g && !h.quarantined[USER_PROVIDER], "the same generation all along")
	testing.expect_value(t, presses, 800)
	testing.expectf(t, len(h.state_store) <= MAX_STATE_ENTRIES_PER_PROVIDER, "%d saved states (cap %d)", len(h.state_store), MAX_STATE_ENTRIES_PER_PROVIDER)
	testing.expect(t, len(h.state_store) == MAX_STATE_ENTRIES_PER_PROVIDER, "the cap is reached (sometimes: the refusal ran)")
	// the cap: one provider placing more live instances than MAX_UNITS_PER_PROVIDER fails
	// (quarantined), the bundled tree stays
	many := fmt.tprintf(`return ui.component{{slot = "workspace.work", render = function()
	local k = {{}} for i = 1, %d do k[i] = ui.use("user.cell", {{key = "m" .. i}}) end
	return ui.row{{key = "many", table.unpack(k)}} end}}`, MAX_UNITS_PER_PROVIDER + 1)
	pkg2 := with_files(t, {"user/components/cell.lua", cell}, {"user/components/many.lua", many})
	defer package_destroy(&pkg2)
	testing.expect(t, !host_reload(&h, &pkg2), "a provider over the unit cap is refused")
	testing.expect(t, has_diag(&h, "user/components/cell.lua", 0, "instances"), "it says why")
}

// A mod that places a bundled component twice (deck.ui.extend) and makes no node of its own is
// blamed for the conflict: it is quarantined, never the user's innocent component.
@(test)
placer_is_blamed_for_a_bundled_conflict :: proc(t: ^testing.T) {
	sidebar := `return ui.component{id = "deckhand.sidebar", slot = "workspace.navigator",
	select = function(v) return {tab = (v.status or {}).active_tab or 0} end,
	render = function(p)
		if p.tab == 8 then return ui.column{key = "sb", ui.surface{key = "side", kind = "terminal", view = "tab:99"}} end
		return ui.column{key = "sb", ui.text{key = "sbt", "sb"}}
	end}`
	twice := `deck.ui.extend("workspace.inspector", "deckhand.sidebar")
return ui.component{id = "modx.idle", render = function() return ui.text{key = "idle", "idle"} end}`
	hello := `return ui.component{slot = "workspace.work", render = function()
	return ui.column{key = "hc", ui.text{key = "h1", "a"}, ui.text{key = "h2", "b"}, ui.text{key = "h3", "c"}} end}`
	pkg := with_files(t, {"deckhand/components/sidebar.lua", sidebar}, {"modx/twice.lua", twice}, {"user/components/hello.lua", hello})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	host_set_view(&h, "status", `{"version":13,"current_session":5,"active_tab":8,"focus_widget":""}`)
	host_update(&h)
	testing.expect(t, h.quarantined["modx"], "the mod that placed it twice is quarantined")
	testing.expect(t, !h.quarantined[USER_PROVIDER], "the user's component is not blamed")
	tree := &h.profiles[0].tree
	testing.expect(t, find_key(tree, "user.hello") != 0, "the user's component stays")
	terminal_ok(t, tree, 8, "the tree keeps updating")
}

// A file that is not bundled cannot claim the bundled provider, and one provider cannot mix
// trusts: those files are refused (a diagnostic says so), the rest loads.
@(test)
providers_keep_one_trust :: proc(t: ^testing.T) {
	pkg := bundled(t)
	defer package_destroy(&pkg)
	comp :: `return ui.component{id = "$ID", slot = "workspace.work", render = function() return ui.text{key = "$ID", "x"} end}`
	testing.expect_value(t, package_add(&pkg, "modz/fake.lua", BUNDLED_PROVIDER, .Mod, fill(comp, {"$ID", "deckhand.fake"})), "")
	testing.expect_value(t, package_add(&pkg, "modu/fakeuser.lua", USER_PROVIDER, .Mod, fill(comp, {"$ID", "user.fake"})), "")
	testing.expect_value(t, package_add(&pkg, "mixed/a.lua", "mixed", .Mod, fill(comp, {"$ID", "mixed.a"})), "")
	testing.expect_value(t, package_add(&pkg, "mixed/b.lua", "mixed", .User, fill(comp, {"$ID", "mixed.b"})), "")
	testing.expect_value(t, package_add(&pkg, "modok/c.lua", "modok", .Mod, fill(comp, {"$ID", "modok.c"})), "")
	package_seal(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	tree := &h.profiles[0].tree
	for key in ([]string{"deckhand.fake", "user.fake", "mixed.a", "mixed.b"}) do testing.expectf(t, find_key(tree, key) == 0, "%s is refused", key)
	testing.expect(t, find_key(tree, "modok.c") != 0, "a well-formed mod loads")
	testing.expect(t, has_diag(&h, "modz/fake.lua", 0, "bundled provider"), "the claim on deckhand is named")
	testing.expect(t, has_diag(&h, "modu/fakeuser.lua", 0, "user provider"), "the claim on user is named")
	testing.expect(t, has_diag(&h, "mixed/a.lua", 0, "mixes"), "the mixed provider is named")
	for p in h.cur.providers do if p.id == BUNDLED_PROVIDER do testing.expect(t, p.trust == .Bundled, "deckhand stays bundled")
}

// The bundled VM's decoded-view cache reuses unchanged selectors across components and
// invalidates immediately when host_set_view updates or deletes a selector.
@(test)
bundled_view_cache_invalidates_on_update_and_delete :: proc(t: ^testing.T) {
	reader := `return ui.component{id = "deckhand.cache_probe", slot = "workspace.work",
	select = function(v)
		local ws = v.workspaces or {}
		local st = v.status or {}
		return {label = (ws.items and ws.items[1] and ws.items[1].label) or "none", tab = st.active_tab or 0}
	end,
	render = function(p) return ui.row{key = "row", ui.text{key = "probe", p.label .. ":" .. tostring(p.tab)}} end}`
	pkg := bundled(t)
	// with_files adds a user provider, which cannot register a deckhand.* component.
	testing.expect_value(t, package_add(&pkg, "deckhand/components/cache_probe.lua", BUNDLED_PROVIDER, .Bundled, reader), "")
	package_seal(&pkg)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	host_set_view(&h, "workspaces", `{"selected":1,"items":[{"id":1,"label":"Alpha"}]}`)
	host_set_view(&h, "status", `{"active_tab":7}`)
	host_update(&h)
	tree := &h.profiles[0].tree
	probe := find_key(tree, "probe")
	testing.expectf(t, probe != 0, "probe mounted: %v", h.diags[:])
	testing.expect_value(t, uiir.str_get(tree, tree.nodes[probe].text), "Alpha:7")
	// Status changes while workspaces stays cached: still reads Alpha and sees the new tab.
	host_set_view(&h, "status", `{"active_tab":8}`)
	host_update(&h)
	tree = &h.profiles[0].tree
	probe = find_key(tree, "probe")
	testing.expect_value(t, uiir.str_get(tree, tree.nodes[probe].text), "Alpha:8")
	// Updating workspaces invalidates the cache immediately.
	host_set_view(&h, "workspaces", `{"selected":1,"items":[{"id":1,"label":"Beta"}]}`)
	host_update(&h)
	tree = &h.profiles[0].tree
	probe = find_key(tree, "probe")
	testing.expect_value(t, uiir.str_get(tree, tree.nodes[probe].text), "Beta:8")
	// Deleting workspaces clears the cache immediately.
	host_set_view(&h, "workspaces", "")
	host_update(&h)
	tree = &h.profiles[0].tree
	probe = find_key(tree, "probe")
	testing.expect_value(t, uiir.str_get(tree, tree.nodes[probe].text), "none:8")
}

@(test)
headless_batch_limit :: proc(t: ^testing.T) {
	hs: Headless
	headless_init(&hs)
	defer headless_destroy(&hs)
	body := strings.concatenate({`{"action":"send_text","args":{"text":"`, strings.repeat("x", 240*1024, context.temp_allocator), `"}}`}, context.temp_allocator)
	for _ in 0 ..< 35 do host_effect_fn(&hs.host, "deck.actions.dispatch", body)
	headless_effects_emit(&hs, 7, "w1", "user", "user")
	testing.expect(t, len(hs.out) == 1 && len(hs.out[0]) <= FULL_MAX && strings.contains(hs.out[0], `"overflow":true`) && !strings.contains(hs.out[0], "send_text"), "report overflow; never run a partial batch")
}

// Rebuild the committed action table from the public JSON input path. Copying
// a finished fragment must give exactly these canonical bytes and slots.
@(test)
composed_actions_match_canonical_builder :: proc(t: ^testing.T) {
	source, copied, reference: uiir.Tree_Builder
	for b in ([]^uiir.Tree_Builder{&source, &copied, &reference}) do uiir.builder_init(b)
	defer uiir.builder_destroy(&copied)
	defer uiir.builder_destroy(&reference)
	for i in 0 ..< 500 {
		raw := fmt.tprintf(`{{"row":%d,"args":[true,"a\\b",-0,1.5e3],"id":"🚢"}}`, i)
		uiir.builder_action(&source, "open", raw, 2)
	}
	frag, err := uiir.builder_finish(&source)
	if !testing.expect_value(t, err, "") do return
	defer uiir.tree_destroy(&frag)
	for a, i in frag.actions[1:] {
		ref := uiir.builder_action(&reference, uiir.str_get(&frag, a.id), uiir.str_get(&frag, a.args_json), a.kind)
		got := uiir.builder_copy_action(&copied, &frag, uiir.Action_Ref(i+1))
		testing.expect_value(t, got, ref)
		testing.expect_value(t, copied.tree.actions[got], reference.tree.actions[ref])
	}
	testing.expect_value(t, string(copied.tree.strings[:]), string(reference.tree.strings[:]))
}

// The browser names a live source, never the file, payload, or command to run.
@(test)
input_drag_contract :: proc(t: ^testing.T) {
	pkg := with_files(t, {"deckhand/root.lua", `return ui.component{id="deckhand.root", render=function()
		return ui.column{key="root", ui.use("deckhand.work", {key="work"}),
			ui.surface{key="terminal", kind="terminal", view="tab:7", on_drop=ui.intent("land", {accept_drag=true})}}
	end, intents={land=function(st,a)
		assert(a.payload.kind=="file" and a.payload.handle=="opaque" and not a.payload.path)
		assert(a.zone=="left" and a.alt==true and not a.row and not a.file)
		deck.actions.dispatch(deck.act("open_file", {path=a.payload.handle}))
	end}}`}, {"deckhand/components/work.lua", `return ui.component{id="deckhand.work", render=function()
		return ui.column{key="files",ui.tree_item{key="source", label="file", on_double_click=deck.act("keep_tab", {tab_id=7}), on_drag=ui.intent("file", {kind="file", handle="opaque"})}}
	end}`})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	tr := &h.profiles[0].tree
	src, dst := find_key(tr, "source"), find_key(tr, "terminal")
	if !testing.expect(t, src != 0 && dst != 0, "both components mounted") do return
	id, target, gen := tr.nodes[src].id, tr.nodes[dst].id, tr.generation
	ok, _ := host_event(&h, 0, id, "double_click", "", gen)
	testing.expect(t, ok && len(h.effects) == 1, "double-click runs the declared action")
	host_effects_clear(&h)
	args := fmt.tprintf(`{{"source":"0x%x","zone":"left","alt":true}}`, u64(id))
	padded := fmt.tprintf("%128s", args)
	for bad in ([]string{padded, `{"payload":{"kind":"file","path":"/fake"}}`, `{"source":"0xff","zone":"left","alt":true}`, fill(args, {"left", "unknown"}), fill(args, {"true", `"true"`})}) {
		accepted, _ := host_event(&h, 0, target, "drop", bad, gen)
		testing.expectf(t, !accepted && len(h.effects) == 0, "reject %s", bad)
	}
	ok, _ = host_event(&h, 0, target, "drop", args, gen+1)
	testing.expect(t, !ok && len(h.effects) == 0, "stale source")
	tr.nodes[src].flags += {.Disabled}
	ok, _ = host_event(&h, 0, target, "drop", args, gen)
	testing.expect(t, !ok && len(h.effects) == 0, "disabled source")
	tr.nodes[src].flags -= {.Disabled}
	landed, err := host_event(&h, 0, target, "drop", args, gen)
	testing.expectf(t, landed && len(h.effects) == 1, "the target receives the source preset: %s", err)
}

@(test)
input_shortcut_bytes :: proc(t: ^testing.T) {
	pkg := with_files(t, {"deckhand/root.lua", `return ui.component{id="deckhand.root", render=function()
		return ui.column{key="root", ui.tree{key="files",file_keys=true}, ui.tree{key="plain"},
			ui.surface{key="terminal", kind="terminal", view="tab:7"}}
	end}`})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &pkg) do return
	tr := &h.profiles[0].tree
	testing.expect_value(t, strings.count(uiir.encode_full(tr, context.temp_allocator), `"file_keys"`), 1)
	testing.expect_value(t, uiir.SHORTCUT_NAMES[5], "cmd+z")
	for name, i in ([]string{"cmd+c", "cmd+x", "cmd+v", "cmd+d", "cmd+a", "space"}) {
		testing.expectf(t, len(uiir.SHORTCUT_NAMES) > 24+i && uiir.SHORTCUT_NAMES[24+i] == name, "%s at %d", name, 24+i)
	}
}

// One watched kit in both VMs, never a mod override. A broken update preserves both trees.
@(test)
uilua_kit_reload :: proc(t: ^testing.T) {
	mod :: `local k = ui.kit
	assert(not pcall(function() k.button = nil end))
	return ui.component{slot="workspace.overlay",render=function()
		assert(not pcall(k.icon_button, {icon="more"}))
		return k.card{key="kit-card",
			k.dialog{key="sheet", label="Review", placement="end", ui.text{key="body", "Details"},
				footer=k.button{key="footer", label="Save", on_press=ui.intent("save")}},
			k.dialog{key="protected", label="Edit", dismiss=false, header=k.dialog_header{key="pin", label="Edit", close=ui.intent("cancel")},
				ui.scroll{key="scroll_body", ui.text{key="note", "Note"}}, footer=k.toolbar{key="rail", label="Actions"}},
			k.key_value{key="facts", label="Owner", value="Studio", stacked=true, trailing=ui.badge{key="live", "Live"}},
			ui.text{key="elided", "src/lib/index.ts", elide="middle", code=true},
			ui.text{key="digits", "123", tabular=true},
			ui.text{key="short", "Long title", elide="end"},
			k.icon_button{key="named", label="More actions", icon="more", on_press=ui.intent("more")},
			k.list_row{key="path-row", label="Project", copy_clip=true, title_elide="end", secondary="/code/Harbor", secondary_elide="middle"},
			k.list_row{key="item", label="Reports", secondary="Daily", selected=true, meta="5m", status=k.status{key="pill", state="working"}},
			k.field{key="report", label="Report", value="draft", help="Required", error="Try again"},
			k.feedback{key="message", kind="loading", label="Loading reports…"}}
	end}`
	p := with_files(t, {"modx/report.lua", mod})
	defer package_destroy(&p)
	h: Host
	defer host_destroy(&h)
	if !start(t, &h, &p) do return
	host_set_view(&h, "status", `{"current_session":0}`)
	host_update(&h)
	for profile in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		host_activate(&h, profile)
		tree := &h.profiles[profile].tree
		sheet := tree.nodes[find_key(tree, "sheet")]
		testing.expect(t, .End_Sheet in sheet.flags)
		body := tree.nodes[sheet.first_child]
		testing.expect(t, body.kind == .Scroll && body.next_sibling == find_key(tree, "footer"))
		for key in ([]string{"pin", "scroll_body", "rail"}) do testing.expectf(t, tree.nodes[find_key(tree, key)].parent == find_key(tree, "protected"), "guarded dialog keeps %s outside nested scrolling", key)
		facts := find_key(tree, "facts")
		testing.expect(t, tree.nodes[facts].kind == .Row && tree.nodes[find_key(tree, "live")].parent == facts, "even stacked values keep trailing badges beside the copy")
		path := tree.nodes[find_key(tree, "elided")]
		testing.expect(t, .Code in path.flags && .Tabular in tree.nodes[find_key(tree, "digits")].flags)
		testing.expect(t, .Elide_Middle in path.flags && .Elide_End in tree.nodes[find_key(tree, "short")].flags)
		testing.expect_value(t, uiir.str_get(tree, path.sem.label), "src/lib/index.ts")
		n := tree.nodes[find_key(tree, "named")]
		testing.expect_value(t, uiir.str_get(tree, n.sem.label), "More actions")
		testing.expect_value(t, uiir.str_get(tree, n.text), "")
		testing.expect(t, .Selected in tree.nodes[find_key(tree, "item")].flags)
		for row in ([]string{"item", "path-row"}) {
			copy := tree.nodes[tree.nodes[find_key(tree, row)].first_child]
			title := tree.nodes[copy.first_child]
			secondary := tree.nodes[title.next_sibling]
			testing.expect_value(t, .Clip in copy.flags, row == "path-row")
			testing.expect_value(t, secondary.layout.w.kind, row == "path-row" ? uiir.Size_Kind.Percent : uiir.Size_Kind.Fit)
			testing.expect_value(t, .Elide_End in title.flags, row == "path-row")
			testing.expect_value(t, .Elide_Middle in secondary.flags, row == "path-row")
			if row == "path-row" do testing.expect_value(t, uiir.str_get(tree, secondary.sem.label), "/code/Harbor")
		}
		testing.expect_value(t, uiir.str_get(tree, tree.nodes[find_key(tree, "report")].text), "draft")
	}
	for source in ([]string{"return {}", "return {"}) {
		bad := with_files(t, {"deckhand/kit.lua", source}, {"modx/report.lua", mod})
		defer package_destroy(&bad)
		before := h.cur
		testing.expect(t, !host_load(&h, &bad) && h.cur == before)
		for &profile in h.profiles do testing.expect(t, find_key(&profile.tree, "named") != 0)
	}
	changed, _ := strings.replace_all(package_source(&p, "deckhand/kit.lua"), `"Working"`, `"Working now"`, context.temp_allocator)
	good := with_files(t, {"deckhand/kit.lua", changed}, {"modx/report.lua", mod})
	defer package_destroy(&good)
	testing.expectf(t, host_load(&h, &good), "%v", h.diags[:])
	for &profile in h.profiles {
		tree := &profile.tree
		testing.expect_value(t, uiir.str_get(tree, tree.nodes[find_key(tree, "pill")].text), "Working now")
	}
}

@(test)
client_local_window :: proc(t: ^testing.T) {
	// A windowless host on a Mac is still serving a browser, not a local window.
	hs: Headless
	headless_init(&hs)
	defer headless_destroy(&hs)
	for profile in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		testing.expect(t, strings.contains(client_json(&hs.host, profile), `"local_window":false`))
	}
	window: Host
	host_init(&window)
	defer host_destroy(&window)
	testing.expect(t, strings.contains(client_json(&window, PROFILE_DESKTOP), `"local_window":true`))
	// Profile is presentation: a compact layout in this Mac's own window is still local.
	testing.expect(t, strings.contains(client_json(&window, PROFILE_COMPACT), `"local_window":true`))
	delete(window.platform)
	window.platform = strings.clone("web")
	testing.expect(t, strings.contains(client_json(&window, PROFILE_DESKTOP), `"local_window":false`))
}

@(test)
client_width_class :: proc(t: ^testing.T) {
	// The Inspector moves to a sheet below 1200. Observe width from an always-mounted slot.
	mod :: `return ui.component{slot="workspace.overlay",
		select=function(v) return {size=v.client.width_class} end,
		render=function(p) return ui.column{ui.text{key="size_class",p.size or "missing"}} end}`
	pkg := with_files(t, {"modx/width.lua", mod})
	defer package_destroy(&pkg)
	hs: Headless
	headless_init(&hs)
	defer headless_destroy(&hs)
	h := &hs.host
	set_views(h, FIXTURE_SMALL[:])
	if !testing.expectf(t, host_reload(h, &pkg), "%v", h.diags[:]) do return
	host_activate(h, PROFILE_COMPACT)
	for w, i in ([]int{1440, 1200, 1199, 960, 959, 900, 1200}) {
		prior := host_renders(h, PROFILE_DESKTOP, "modx.width")
		phone := host_renders(h, PROFILE_COMPACT, "modx.width")
		testing.expect(t, headless_handle(&hs, fmt.tprintf(`{{"type":"ui.subscribe","client":"one","profile":"desktop","viewport":{{"w":%d}}}}`, w)))
		for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
			tr := &h.profiles[p].tree
			want := p == PROFILE_COMPACT || w < 960 ? "narrow" : w < 1200 ? "medium" : "wide"
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[find_key(tr, "size_class")].text), want)
		}
		testing.expect_value(t, host_renders(h, PROFILE_DESKTOP, "modx.width") > prior, i == 2 || i == 4 || i == 6)
		testing.expect_value(t, host_renders(h, PROFILE_COMPACT, "modx.width"), phone)
	}
}

@(test)
host_update_skips_clean_compose_and_lazy_view :: proc(t: ^testing.T) {
	p := with_files(t, {
		"deckhand/root.lua", `return ui.component{
			id = "deckhand.root", api = 1,
			state = {schema = 1, defaults = {show = false}},
			select = function(v)
				local s = v.status or {}
				return {n = s.n or 0}
			end,
			render = function(p, st)
				return ui.column{key = "root",
					ui.text{key = "n", tostring(p.n)},
					ui.button{key = "btn", label = "Toggle", on_press = ui.intent("flip")},
					st.show and ui.use("deckhand.lazy", {key = "lazy"}) or false,
				}
			end,
			intents = {flip = function(st) st.show = not st.show end},
		}`,
	}, {
		"deckhand/components/lazy.lua", `return ui.component{
			id = "deckhand.lazy", api = 1,
			select = function(v) return {v = (v.settings or {}).v or "none"} end,
			render = function(p) return ui.text{key = "lazy_val", p.v} end,
		}`,
	})
	defer package_destroy(&p)
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	testing.expect(t, host_set_view(&h, "status", `{"n":1}`, canonical = true))
	testing.expect(t, host_reload(&h, &p))
	c0 := h.composes
	// Unchanged views: host_update must not recompose.
	changed := host_update(&h)
	testing.expect(t, !changed[PROFILE_DESKTOP])
	testing.expect_value(t, h.composes, c0)
	// Unsubscribed selector change: host_update must not recompose.
	testing.expect(t, !host_selector_used(&h, "settings"))
	testing.expect(t, host_selector_used(&h, "status"))
	testing.expect(t, host_set_view(&h, "settings", `{"v":"old"}`, canonical = true))
	changed = host_update(&h)
	testing.expect(t, !changed[PROFILE_DESKTOP])
	testing.expect_value(t, h.composes, c0)
	// Lazy on_view_miss supplies fresh view when the component mounts.
	Miss :: struct {
		h:      ^Host,
		called: int,
	}
	miss := Miss{h = &h}
	h.on_view_miss = proc(ud: rawptr, sel: string) {
		m := (^Miss)(ud)
		if sel == "settings" {
			m.called += 1
			host_set_view(m.h, "settings", `{"v":"fresh"}`, canonical = true)
		}
	}
	h.view_miss_ud = &miss
	btn := h.profiles[PROFILE_DESKTOP].tree.nodes[find_key(&h.profiles[PROFILE_DESKTOP].tree, "btn")].id
	ok, err := host_event(&h, PROFILE_DESKTOP, btn, "press", "", h.profiles[PROFILE_DESKTOP].gen)
	testing.expectf(t, ok, "%s", err)
	changed = host_update(&h)
	testing.expect(t, changed[PROFILE_DESKTOP])
	testing.expect_value(t, h.composes, c0 + 1)
	testing.expect_value(t, miss.called, 1)
	tree := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.str_get(tree, tree.nodes[find_key(tree, "deckhand.lazy")].text), "fresh")
	testing.expect(t, host_selector_used(&h, "settings"))
}

// New session / Choose project picker discards library.history and jobs; it must not subscribe to
// "library" until the user explicitly opens History.
@(test)
picker_new_session_does_not_subscribe_to_library :: proc(t: ^testing.T) {
	pkg := with_files(t)
	defer package_destroy(&pkg)
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	set_views(&h, FIXTURE_SMALL[:])
	host_set_view(&h, "navigation", `{"focus_widget":"picker","focus_target":"new_session","left_tab":"sessions","left_open":true,"home_open":false}`)
	host_set_view(&h, "status", `{"focus_widget":"picker","focus_target":"new_session","current_session":5,"session_project":1,"host_name":"This Mac"}`)
	host_set_view(&h, "workspaces", `{"selected":1,"host":"This Mac","items":[{"id":1,"name":"Alpha","cwd":"/tmp/a","repo":true}]}`)
	host_set_view(&h, "settings", `{"harnesses":[{"id":"pi","name":"pi","installed":true},{"id":"claude","name":"Claude Code","installed":true}]}`)
	host_set_view(&h, "library", `{"branches":{"1":"main"},"history":[{"id":"h1","project_id":1,"title":"Old"}]}`)
	testing.expect(t, host_reload(&h, &pkg), "bundled reloads")
	host_update(&h)
	testing.expect(t, !host_selector_used(&h, "library"), "picker:new_session must not subscribe to library")
	// Clicking History switches out of creating mode and subscribes to library.
	tree := &h.profiles[PROFILE_DESKTOP].tree
	hist := find_key(tree, "history")
	testing.expect(t, hist != 0, "History button rendered")
	ok_ev, err_ev := host_event(&h, PROFILE_DESKTOP, tree.nodes[hist].id, "press", "", h.profiles[PROFILE_DESKTOP].gen)
	testing.expectf(t, ok_ev, "press history: %s", err_ev)
	host_update(&h)
	testing.expect(t, host_selector_used(&h, "library"), "History mode subscribes to library")
}

// A third-party mod must not lock a bundled dialog or capture its Escape key, while a local
// .User override of a bundled component (e.g. deckhand.harness) keeps inline dismiss control.
@(test)
inline_dismiss_trust :: proc(t: ^testing.T) {
	field :: `return ui.component{id="deckhand.harness", render=function()
		return ui.column{ui.field{key="override", dismiss=false, on_toggle=deck.act("rescan")}}
	end}`
	// (a) Third-party .Mod: cannot set .No_Dismiss on Settings or hijack Escape.
	{
		pkg := with_files(t, {"modx/harness.lua", field})
		defer package_destroy(&pkg)
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		h.view_rev = 1
		assert(host_set_view(&h, "status", `{"focus_widget":"settings"}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		p :: PROFILE_DESKTOP
		tr := &h.profiles[p].tree
		waveb_fire(t, &h, p, "section:harnesses")
		waveb_fire(t, &h, p, "sub:pi")
		testing.expect(t, waveb_find(tr, "override") != 0 && .No_Dismiss not_in tr.nodes[waveb_find(tr, "deckhand.settings")].flags)
		waveb_fire(t, &h, p, "deckhand.settings", "toggle")
		testing.expectf(t, len(h.effects) == 1 && strings.contains(h.effects[0].json, `"action":"set_focus"`) && strings.contains(h.effects[0].json, `"widget":""`), "only the close: %v", h.effects[:])
		for e in h.effects do testing.expect(t, !strings.contains(e.json, "rescan"))
	}
	// (b) Local .User override: retains full inline dismiss support inside Settings.
	{
		pkg := with_files(t, {"user/overrides/deckhand.harness.lua", field})
		defer package_destroy(&pkg)
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		h.view_rev = 1
		assert(host_set_view(&h, "status", `{"focus_widget":"settings"}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		p :: PROFILE_DESKTOP
		tr := &h.profiles[p].tree
		waveb_fire(t, &h, p, "section:harnesses")
		waveb_fire(t, &h, p, "sub:pi")
		testing.expect(t, waveb_find(tr, "override") != 0 && .No_Dismiss in tr.nodes[waveb_find(tr, "deckhand.settings")].flags, "user override keeps inline No_Dismiss")
	}
}

// Props-hash memoization oracle property (always + sometimes):
// - always: the composed uiir.Tree with memoization enabled is 100% identical to an unmemoized
//   oracle host across multi-unit selector updates, intents, module-local state, and both profiles.
// - sometimes: unchanged units hit the props-hash memo cache (h.memo_hits > 0) and skip render().
@(test)
props_memo_oracle_and_hits :: proc(t: ^testing.T) {
	check_equal :: proc(t: ^testing.T, a, b: ^Host, label: string) {
		host_units_check(a)
		host_units_check(b)
		for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
			if !a.profiles[p].active do continue
			testing.expect_value(t, a.profiles[p].has, b.profiles[p].has)
			if a.profiles[p].has && b.profiles[p].has {
				ta, tb := a.profiles[p].tree, b.profiles[p].tree
				ta.generation, tb.generation = 0, 0
				ta.view_rev, tb.view_rev = 0, 0
				same, why := uiir.tree_equal(&ta, &tb)
				testing.expectf(t, same, "%s (profile %d): memoized tree diverged from unmemoized oracle: %s", label, p, why)
			}
		}
	}

	// (1) Real bundled multi-unit desk across realistic state updates on both desktop and compact profiles.
	{
		pkg := bundled(t)
		defer package_destroy(&pkg)
		hm, ho: Host
		host_init(&hm)
		host_init(&ho)
		ho.no_memo = true
		defer host_destroy(&hm)
		defer host_destroy(&ho)
		set_views(&hm, FIXTURE_SMALL[:])
		set_views(&ho, FIXTURE_SMALL[:])
		if !testing.expectf(t, host_reload(&hm, &pkg) && host_reload(&ho, &pkg), "reload: %v / %v", hm.diags[:], ho.diags[:]) do return
		host_activate(&hm, PROFILE_COMPACT)
		host_activate(&ho, PROFILE_COMPACT)
		check_equal(t, &hm, &ho, "bundled initial")

		steps := [][2]string{
			{"status", `{"current_session":5,"active_tab":7,"focus_widget":"palette"}`},
			{"status", `{"current_session":5,"active_tab":7,"focus_widget":""}`},
			{"sessions", `{"current":5,"open":[{"id":4,"project":1,"title":"Fix the build","home":false,"agent":"working"},{"id":5,"project":1,"title":"Ship it","home":false,"agent":"idle"}]}`},
			{"tabs", `{"items":[{"session":5,"id":7,"kind":"pi","title":"pi","agent":"working"},{"session":5,"id":8,"kind":"shell","title":"zsh"}]}`},
			{"notifications", `{"unread":1,"items":[{"id":9,"kind":"finished","title":"Done","read":false}]}`},
			{"status", `{"current_session":4,"active_tab":7,"focus_widget":"picker","focus_target":"new_session"}`},
			{"status", `{"current_session":5,"active_tab":7,"focus_widget":""}`},
		}
		for step, i in steps {
			hm.view_rev += 1
			ho.view_rev += 1
			testing.expect(t, host_set_view(&hm, step[0], step[1]))
			testing.expect(t, host_set_view(&ho, step[0], step[1]))
			host_update(&hm)
			host_update(&ho)
			check_equal(t, &hm, &ho, fmt.tprintf("bundled step %d (%s)", i, step[0]))
		}
		testing.expectf(t, hm.memo_hits > 0, "sometimes: bundled desk must record memo hits (got %d)", hm.memo_hits)
		testing.expect_value(t, ho.memo_hits, 0)
		testing.expectf(t, hm.renders < ho.renders, "sometimes: memoization must reduce real renders (memo=%d oracle=%d)", hm.renders, ho.renders)
	}

	// (2) Custom multi-unit desk: shared selector split, ui.state change vs no-op intent, and module-local upvalue mutation.
	{
		pkg := with_files(t,
			{"deckhand/root.lua", `return ui.component{
				id = "deckhand.root", api = 1,
				render = function()
					return ui.column{key = "root",
						ui.use("deckhand.a", {key = "a"}),
						ui.use("deckhand.b", {key = "b"}),
						ui.use("deckhand.c", {key = "c"}),
						ui.use("deckhand.d", {key = "d"}),
					}
				end,
			}`},
			{"deckhand/components/a.lua", `return ui.component{
				id = "deckhand.a", api = 1,
				select = function(v) return {a = (v.status or {}).a or 0} end,
				render = function(p) return ui.text{key = "ta", "a=" .. tostring(p.a)} end,
			}`},
			{"deckhand/components/b.lua", `return ui.component{
				id = "deckhand.b", api = 1,
				select = function(v)
					local s = v.status or {}
					-- Build hash table in alternating key orders to verify order-independence.
					if (s.a or 0) % 2 == 0 then
						return {b = s.b or 0, k1 = "one", k2 = "two", nested = {x = 1, y = 2}}
					end
					return {nested = {y = 2, x = 1}, k2 = "two", k1 = "one", b = s.b or 0}
				end,
				render = function(p) return ui.text{key = "tb", "b=" .. tostring(p.b)} end,
			}`},
			{"deckhand/components/c.lua", `return ui.component{
				id = "deckhand.c", api = 1,
				state = {schema = 1, defaults = {n = 0}},
				select = function(v) return {tag = (v.status or {}).tag or "t"} end,
				render = function(p, st)
					return ui.row{key = "rc",
						ui.text{key = "tc", p.tag .. ":" .. tostring(st.n)},
						ui.button{key = "inc", label = "+", on_press = ui.intent("inc")},
						ui.button{key = "noop", label = "=", on_press = ui.intent("noop")},
					}
				end,
				intents = {
					inc = function(st) st.n = st.n + 1 end,
					noop = function(st) end,
				},
			}`},
			{"deckhand/components/d.lua", `local hidden = 0
			return ui.component{
				id = "deckhand.d", api = 1,
				select = function(v)
					hidden = (v.status or {}).hidden or 0
					return {fixed = true}
				end,
				render = function(p) return ui.text{key = "td", "h=" .. tostring(hidden)} end,
			}`},
		)
		defer package_destroy(&pkg)
		hm, ho: Host
		host_init(&hm)
		host_init(&ho)
		ho.no_memo = true
		defer host_destroy(&hm)
		defer host_destroy(&ho)
		for h in ([]^Host{&hm, &ho}) {
			testing.expect(t, host_set_view(h, "status", `{"a":1,"b":10,"tag":"v","hidden":0}`))
			if !testing.expectf(t, host_reload(h, &pkg), "%v", h.diags[:]) do return
		}
		check_equal(t, &hm, &ho, "custom initial")

		b_key := "deckhand.b@deckhand.root/b"
		a_key := "deckhand.a@deckhand.root/a"
		c_key := "deckhand.c@deckhand.root/c"
		d_key := "deckhand.d@deckhand.root/d"
		b_r0 := host_renders(&hm, PROFILE_DESKTOP, b_key)
		a_r0 := host_renders(&hm, PROFILE_DESKTOP, a_key)

		// Bump status.a only: A must re-render, B must memo-hit (even with reversed table key order!).
		for step in 2 ..= 4 {
			js := fmt.tprintf(`{{"a":%d,"b":10,"tag":"v","hidden":0}}`, step)
			testing.expect(t, host_set_view(&hm, "status", js))
			testing.expect(t, host_set_view(&ho, "status", js))
			host_update(&hm)
			host_update(&ho)
			check_equal(t, &hm, &ho, fmt.tprintf("custom a=%d", step))
		}
		testing.expect_value(t, host_renders(&hm, PROFILE_DESKTOP, a_key), a_r0 + 3)
		testing.expect_value(t, host_renders(&hm, PROFILE_DESKTOP, b_key), b_r0)
		testing.expect_value(t, host_memo_hits(&hm, PROFILE_DESKTOP, b_key), 3)

		// Mutate ui.state via intent: C must miss memo and re-render; no-op intent must hit memo.
		c_r0 := host_renders(&hm, PROFILE_DESKTOP, c_key)
		c_h0 := host_memo_hits(&hm, PROFILE_DESKTOP, c_key)
		for h in ([]^Host{&hm, &ho}) {
			tr := &h.profiles[PROFILE_DESKTOP].tree
			ok, err := host_event(h, PROFILE_DESKTOP, tr.nodes[find_key(tr, "inc")].id, "press")
			testing.expectf(t, ok, "inc: %s", err)
			host_update(h)
		}
		check_equal(t, &hm, &ho, "after inc intent")
		testing.expect_value(t, host_renders(&hm, PROFILE_DESKTOP, c_key), c_r0 + 1)

		for h in ([]^Host{&hm, &ho}) {
			tr := &h.profiles[PROFILE_DESKTOP].tree
			ok, err := host_event(h, PROFILE_DESKTOP, tr.nodes[find_key(tr, "noop")].id, "press")
			testing.expectf(t, ok, "noop: %s", err)
			host_update(h)
		}
		check_equal(t, &hm, &ho, "after noop intent")
		testing.expect_value(t, host_renders(&hm, PROFILE_DESKTOP, c_key), c_r0 + 1)
		testing.expect_value(t, host_memo_hits(&hm, PROFILE_DESKTOP, c_key), c_h0 + 1)

		// Mutate module-level local `hidden` inside D's select while returning identical props:
		// closure upvalue hashing must detect the change and re-render D to match the oracle!
		d_r0 := host_renders(&hm, PROFILE_DESKTOP, d_key)
		testing.expect(t, host_set_view(&hm, "status", `{"a":4,"b":10,"tag":"v","hidden":42}`))
		testing.expect(t, host_set_view(&ho, "status", `{"a":4,"b":10,"tag":"v","hidden":42}`))
		host_update(&hm)
		host_update(&ho)
		check_equal(t, &hm, &ho, "after hidden upvalue change")
		testing.expect_value(t, host_renders(&hm, PROFILE_DESKTOP, d_key), d_r0 + 1)
		tr := &hm.profiles[PROFILE_DESKTOP].tree
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[find_key(tr, "deckhand.d")].text), "h=42")
	}
}

// Unhashable props (closures, cycles, metatables, userdata) must safely miss memoization and
// re-render every time without panicking or serving stale output.
@(test)
props_memo_unhashable_props_always_render :: proc(t: ^testing.T) {
	pkg := with_files(t,
		{"deckhand/root.lua", `return ui.component{
			id = "deckhand.root", api = 1,
			render = function()
				return ui.column{key = "root",
					ui.use("deckhand.fn_prop", {key = "fn"}),
					ui.use("deckhand.cycle_prop", {key = "cy"}),
					ui.use("deckhand.mt_prop", {key = "mt"}),
					ui.use("deckhand.ud_prop", {key = "ud"}),
				}
			end,
		}`},
		{"deckhand/components/fn_prop.lua", `return ui.component{
			id = "deckhand.fn_prop", api = 1,
			select = function(v)
				local n = (v.status or {}).n or 0
				return {get = function() return "fn:" .. tostring(n) end}
			end,
			render = function(p) return ui.text{key = "t", p.get()} end,
		}`},
		{"deckhand/components/cycle_prop.lua", `return ui.component{
			id = "deckhand.cycle_prop", api = 1,
			select = function(v)
				local t = {n = (v.status or {}).n or 0}
				t.self = t
				return t
			end,
			render = function(p) return ui.text{key = "t", "cy:" .. tostring(p.self.n)} end,
		}`},
		{"deckhand/components/mt_prop.lua", `return ui.component{
			id = "deckhand.mt_prop", api = 1,
			select = function(v)
				local n = (v.status or {}).n or 0
				return setmetatable({}, {__index = {n = n}})
			end,
			render = function(p) return ui.text{key = "t", "mt:" .. tostring(p.n)} end,
		}`},
		{"deckhand/components/ud_prop.lua", `return ui.component{
			id = "deckhand.ud_prop", api = 1,
			select = function(v)
				return {n = (v.status or {}).n or 0, tok = ui.tokens}
			end,
			render = function(p) return ui.text{key = "t", "ud:" .. tostring(p.n)} end,
		}`},
	)
	defer package_destroy(&pkg)
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	testing.expect(t, host_set_view(&h, "status", `{"n":1,"other":1}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_units_check(&h)

	keys := []string{
		"deckhand.fn_prop@deckhand.root/fn",
		"deckhand.cycle_prop@deckhand.root/cy",
		"deckhand.mt_prop@deckhand.root/mt",
		"deckhand.ud_prop@deckhand.root/ud",
	}
	for k in keys {
		u := h.cur.units[PROFILE_DESKTOP][k]
		testing.expectf(t, u != nil && !u.has_props_hash, "%s must not cache a hash for unhashable props", k)
		testing.expect_value(t, host_renders(&h, PROFILE_DESKTOP, k), 1)
		testing.expect_value(t, host_memo_hits(&h, PROFILE_DESKTOP, k), 0)
	}

	// Even when status.n stays 1 (only status.other bumps), unhashable units must miss and render.
	testing.expect(t, host_set_view(&h, "status", `{"n":1,"other":2}`))
	host_update(&h)
	host_units_check(&h)
	for k in keys {
		testing.expect_value(t, host_renders(&h, PROFILE_DESKTOP, k), 2)
		testing.expect_value(t, host_memo_hits(&h, PROFILE_DESKTOP, k), 0)
	}

	// When status.n changes to 2, all 4 units render the new value cleanly.
	testing.expect(t, host_set_view(&h, "status", `{"n":2,"other":3}`))
	host_update(&h)
	host_units_check(&h)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[find_key(tr, "deckhand.fn_prop")].text), "fn:2")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[find_key(tr, "deckhand.cycle_prop")].text), "cy:2")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[find_key(tr, "deckhand.mt_prop")].text), "mt:2")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[find_key(tr, "deckhand.ud_prop")].text), "ud:2")
	testing.expect_value(t, h.memo_hits, 0)
}

// Reload, mark_all_dirty (restore/override), host_state_reset, and render failure must all
// clear cached props hashes so stale fragments are never reused.
@(test)
props_memo_reload_and_invalidation_clear_cache :: proc(t: ^testing.T) {
	make_pkg :: proc(t: ^testing.T, prefix: string) -> Package {
		return with_files(t, {"deckhand/root.lua", fmt.tprintf(`return ui.component{{
			id = "deckhand.root", api = 1,
			state = {{schema = 1, defaults = {{x = 1}}}},
			select = function(v)
				local s = v.status or {{}}
				return {{n = s.n or 0, fail = s.fail == true}}
			end,
			render = function(p, st)
				if p.fail then error("forced render failure") end
				return ui.text{{key = "r", "%s:" .. tostring(p.n) .. ":" .. tostring(st.x)}}
			end,
		}}`, prefix)})
	}

	pkg1 := make_pkg(t, "v1")
	defer package_destroy(&pkg1)
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	testing.expect(t, host_set_view(&h, "status", `{"n":1,"other":1}`))
	if !testing.expectf(t, host_reload(&h, &pkg1), "%v", h.diags[:]) do return
	testing.expect_value(t, uiir.str_get(&h.profiles[0].tree, h.profiles[0].tree.nodes[find_key(&h.profiles[0].tree, "deckhand.root")].text), "v1:1:1")

	// Confirm memo hits on unchanged props first.
	testing.expect(t, host_set_view(&h, "status", `{"n":1,"other":2}`))
	host_update(&h)
	testing.expect_value(t, host_memo_hits(&h, PROFILE_DESKTOP, "deckhand.root"), 1)
	testing.expect_value(t, host_renders(&h, PROFILE_DESKTOP, "deckhand.root"), 1)

	// (1) Reload with new render() code and identical select() props: must render v2 (never reuse v1).
	pkg2 := make_pkg(t, "v2")
	defer package_destroy(&pkg2)
	if !testing.expectf(t, host_reload(&h, &pkg2), "%v", h.diags[:]) do return
	host_units_check(&h)
	testing.expect_value(t, uiir.str_get(&h.profiles[0].tree, h.profiles[0].tree.nodes[find_key(&h.profiles[0].tree, "deckhand.root")].text), "v2:1:1")
	testing.expect_value(t, host_renders(&h, PROFILE_DESKTOP, "deckhand.root"), 1)
	testing.expect_value(t, host_memo_hits(&h, PROFILE_DESKTOP, "deckhand.root"), 0)

	// (2) mark_all_dirty (via host_restore) clears has_props_hash and forces re-render even with unchanged props.
	u := h.cur.units[PROFILE_DESKTOP]["deckhand.root"]
	testing.expect(t, u.has_props_hash, "props hash populated after clean render")
	host_restore(&h, "deckhand.root")
	testing.expect(t, !u.has_props_hash, "mark_all_dirty must clear has_props_hash")
	host_update(&h)
	host_units_check(&h)
	testing.expect_value(t, host_renders(&h, PROFILE_DESKTOP, "deckhand.root"), 2)
	testing.expect_value(t, host_memo_hits(&h, PROFILE_DESKTOP, "deckhand.root"), 0)

	// (3) host_state_reset clears has_props_hash and forces re-render even when state is already at defaults.
	testing.expect(t, u.has_props_hash, "props hash repopulated")
	host_state_reset(&h, "deckhand.root")
	testing.expect(t, !u.has_props_hash, "host_state_reset must clear has_props_hash")
	host_update(&h)
	host_units_check(&h)
	testing.expect_value(t, host_renders(&h, PROFILE_DESKTOP, "deckhand.root"), 3)
	testing.expect_value(t, host_memo_hits(&h, PROFILE_DESKTOP, "deckhand.root"), 0)

	// (4) Render failure clears has_props_hash; returning to previous props must re-render and clear u.failed.
	testing.expect(t, host_set_view(&h, "status", `{"n":1,"fail":true}`))
	host_update(&h)
	host_units_check(&h)
	testing.expect(t, u.failed && !u.has_props_hash, "failed render must clear has_props_hash")
	testing.expect(t, host_set_view(&h, "status", `{"n":1,"fail":false}`))
	host_update(&h)
	host_units_check(&h)
	testing.expect(t, !u.failed && u.ok && u.has_props_hash, "recovery render must run and clear u.failed")
	testing.expect_value(t, host_renders(&h, PROFILE_DESKTOP, "deckhand.root"), 5)
	testing.expect_value(t, host_memo_hits(&h, PROFILE_DESKTOP, "deckhand.root"), 0)
}

// Covers module-scope upvalue/closure memoization contracts against an unmemoized oracle:
// (a) mutating a module _ENV global invalidates memo and re-renders fresh text;
// (b) mutating a local read through a nested helper closure invalidates memo;
// (c) reassigning zero-upvalue closures in a module local / _ENV (with GC churn) invalidates memo via UI_REG_FN_ID;
// (d) idiomatic module global helper `function helper() ... end` memoizes cleanly via factored module_env
//     and re-renders when its _ENV state changes; self-referential non-_ENV `local M = {}; function M.label() ... end`
//     soundly refuses memoization (has_props_hash == false, memo_hits == 0) while matching the oracle.
@(test)
props_memo_env_helpers_and_closures :: proc(t: ^testing.T) {
	pkg := with_files(t,
		{"deckhand/root.lua", `return ui.component{
			id = "deckhand.root", api = 1,
			render = function()
				return ui.column{key = "root",
					ui.use("deckhand.env_global", {key = "eg"}),
					ui.use("deckhand.nested_upval", {key = "nu"}),
					ui.use("deckhand.reassign_fn", {key = "rf"}),
					ui.use("deckhand.global_helper", {key = "gh"}),
					ui.use("deckhand.method_tbl", {key = "mt"}),
				}
			end,
		}`},
		// (a) Module _ENV global mutated inside select() while returning identical props.
		{"deckhand/components/env_global.lua", `banner = "init"
		return ui.component{
			id = "deckhand.env_global", api = 1,
			select = function(v)
				banner = (v.status or {}).banner or "init"
				return {fixed = true}
			end,
			render = function() return ui.text{key = "t", "env:" .. tostring(banner)} end,
		}`},
		// (b) Local read through a nested helper closure mutated inside select().
		{"deckhand/components/nested_upval.lua", `local hidden = 0
		local function read() return hidden end
		return ui.component{
			id = "deckhand.nested_upval", api = 1,
			select = function(v)
				hidden = (v.status or {}).hidden or 0
				return {fixed = true}
			end,
			render = function() return ui.text{key = "t", "nested:" .. tostring(read())} end,
		}`},
		// (c) Reassigning zero-upvalue closures in both a module local and _ENV with allocation churn.
		{"deckhand/components/reassign_fn.lua", `local cur_fn = function() return "init" end
		env_fn = function() return "einit" end
		local last_gen = 0
		return ui.component{
			id = "deckhand.reassign_fn", api = 1,
			select = function(v)
				local g = (v.status or {}).fn_gen or 0
				if g ~= last_gen then
					last_gen = g
					-- Drop old closures and churn allocations so Lua GC collects and reuses slots.
					cur_fn = nil
					env_fn = nil
					local junk = {}
					for i = 1, 512 do junk[i] = {i, "gc_" .. tostring(g) .. "_" .. tostring(i)} end
					junk = nil
					if g % 2 == 1 then
						cur_fn = function() return "odd" end
						env_fn = function() return "eodd" end
					else
						cur_fn = function() return "even" end
						env_fn = function() return "eeven" end
					end
				end
				return {fixed = true}
			end,
			render = function() return ui.text{key = "t", cur_fn() .. "|" .. env_fn()} end,
		}`},
		// (d1) Idiomatic module global helper `function helper() ... end` referencing _ENV.
		{"deckhand/components/global_helper.lua", `gh_label = "g0"
		function helper()
			return "gh:" .. tostring(gh_label)
		end
		return ui.component{
			id = "deckhand.global_helper", api = 1,
			select = function(v)
				gh_label = (v.status or {}).gh or "g0"
				return {fixed = true}
			end,
			render = function() return ui.text{key = "t", helper()} end,
		}`},
		// (d2) Self-referential non-_ENV `local M = {}; function M.label() return M.name end` table.
		{"deckhand/components/method_tbl.lua", `local M = {name = "m0"}
		function M.label()
			return "mt:" .. tostring(M.name)
		end
		return ui.component{
			id = "deckhand.method_tbl", api = 1,
			select = function(v)
				M.name = (v.status or {}).mt or "m0"
				return {fixed = true}
			end,
			render = function() return ui.text{key = "t", M.label()} end,
		}`},
	)
	defer package_destroy(&pkg)

	hm, ho: Host
	host_init(&hm)
	host_init(&ho)
	ho.no_memo = true
	defer host_destroy(&hm)
	defer host_destroy(&ho)

	check_oracle :: proc(t: ^testing.T, hm, ho: ^Host, label: string) {
		host_units_check(hm)
		host_units_check(ho)
		ta, tb := hm.profiles[PROFILE_DESKTOP].tree, ho.profiles[PROFILE_DESKTOP].tree
		ta.generation, tb.generation = 0, 0
		ta.view_rev, tb.view_rev = 0, 0
		same, why := uiir.tree_equal(&ta, &tb)
		testing.expectf(t, same, "%s: memoized tree diverged from oracle: %s", label, why)
	}

	step :: proc(t: ^testing.T, hm, ho: ^Host, js, label: string) {
		hm.view_rev += 1
		ho.view_rev += 1
		testing.expect(t, host_set_view(hm, "status", js))
		testing.expect(t, host_set_view(ho, "status", js))
		host_update(hm)
		host_update(ho)
		check_oracle(t, hm, ho, label)
	}

	init_js := `{"tick":0,"banner":"init","hidden":0,"fn_gen":0,"gh":"g0","mt":"m0"}`
	for h in ([]^Host{&hm, &ho}) {
		testing.expect(t, host_set_view(h, "status", init_js))
		if !testing.expectf(t, host_reload(h, &pkg), "%v", h.diags[:]) do return
	}
	check_oracle(t, &hm, &ho, "initial")

	eg_key := "deckhand.env_global@deckhand.root/eg"
	nu_key := "deckhand.nested_upval@deckhand.root/nu"
	rf_key := "deckhand.reassign_fn@deckhand.root/rf"
	gh_key := "deckhand.global_helper@deckhand.root/gh"
	mt_key := "deckhand.method_tbl@deckhand.root/mt"

	// Hashable units (including global_helper via factored module_env) cache props hashes;
	// self-referential non-_ENV method_tbl soundly refuses hashing.
	for k in ([]string{eg_key, nu_key, rf_key, gh_key}) {
		u := hm.cur.units[PROFILE_DESKTOP][k]
		testing.expectf(t, u != nil && u.has_props_hash, "%s must produce a cached props hash", k)
	}
	testing.expect(t, !hm.cur.units[PROFILE_DESKTOP][mt_key].has_props_hash, "non-_ENV cyclic method_tbl must not cache props hash")

	// Unchanged bump (only `tick` changes): all 4 hashable units memo-hit; method_tbl always renders.
	step(t, &hm, &ho, `{"tick":1,"banner":"init","hidden":0,"fn_gen":0,"gh":"g0","mt":"m0"}`, "noop tick 1")
	for k in ([]string{eg_key, nu_key, rf_key, gh_key}) {
		testing.expectf(t, host_renders(&hm, PROFILE_DESKTOP, k) == 1, "%s must not re-render on noop tick (got %d)", k, host_renders(&hm, PROFILE_DESKTOP, k))
		testing.expectf(t, host_memo_hits(&hm, PROFILE_DESKTOP, k) == 1, "%s must memo-hit on noop tick (got %d)", k, host_memo_hits(&hm, PROFILE_DESKTOP, k))
	}
	testing.expect_value(t, host_memo_hits(&hm, PROFILE_DESKTOP, mt_key), 0)
	testing.expect_value(t, host_renders(&hm, PROFILE_DESKTOP, mt_key), 2)

	// (a) Mutate module _ENV global `banner`: only env_global misses and updates text.
	step(t, &hm, &ho, `{"tick":2,"banner":"fresh","hidden":0,"fn_gen":0,"gh":"g0","mt":"m0"}`, "env_global mutate")
	tr := &hm.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[find_key(tr, "deckhand.env_global")].text), "env:fresh")
	testing.expect_value(t, host_renders(&hm, PROFILE_DESKTOP, eg_key), 2)
	testing.expect_value(t, host_memo_hits(&hm, PROFILE_DESKTOP, gh_key), 2)
	testing.expect_value(t, host_memo_hits(&hm, PROFILE_DESKTOP, mt_key), 0)

	// (b) Mutate local `hidden` read only through nested helper `read()`: nested_upval misses and updates.
	step(t, &hm, &ho, `{"tick":3,"banner":"fresh","hidden":77,"fn_gen":0,"gh":"g0","mt":"m0"}`, "nested_upval mutate")
	tr = &hm.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[find_key(tr, "deckhand.nested_upval")].text), "nested:77")
	testing.expect_value(t, host_renders(&hm, PROFILE_DESKTOP, nu_key), 2)

	// (c) Reassign zero-upvalue closures in module local + _ENV across generations with GC churn.
	// Added test components run in VM_USER (trust = .User).
	for g in 1 ..= 4 {
		prev_id := hm.cur.vms[VM_USER].next_fn_id
		js := fmt.tprintf(`{{"tick":%d,"banner":"fresh","hidden":77,"fn_gen":%d,"gh":"g0","mt":"m0"}}`, 3+g, g)
		step(t, &hm, &ho, js, fmt.tprintf("reassign_fn gen %d", g))
		tr = &hm.profiles[PROFILE_DESKTOP].tree
		want := g % 2 == 1 ? "odd|eodd" : "even|eeven"
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[find_key(tr, "deckhand.reassign_fn")].text), want)
		if g <= 2 {
			testing.expectf(t, hm.cur.vms[VM_USER].next_fn_id >= prev_id + 2, "gen %d: first odd/even zero-upvalue closures must mint new UI_REG_FN_IDs (prev=%d cur=%d)", g, prev_id, hm.cur.vms[VM_USER].next_fn_id)
		}
		testing.expect(t, hm.cur.units[PROFILE_DESKTOP][rf_key].has_props_hash, "reassign_fn must stay hashable")
		testing.expect_value(t, host_renders(&hm, PROFILE_DESKTOP, rf_key), 1+g)
	}

	// (d) Mutate global_helper's _ENV value and method_tbl's M.name: both update to match oracle;
	// global_helper memo-hits again on the next unchanged tick while method_tbl keeps memo_hits == 0.
	step(t, &hm, &ho, `{"tick":10,"banner":"fresh","hidden":77,"fn_gen":4,"gh":"g1","mt":"m1"}`, "helpers mutate")
	tr = &hm.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[find_key(tr, "deckhand.global_helper")].text), "gh:g1")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[find_key(tr, "deckhand.method_tbl")].text), "mt:m1")
	testing.expect_value(t, host_renders(&hm, PROFILE_DESKTOP, gh_key), 2)
	testing.expect_value(t, host_memo_hits(&hm, PROFILE_DESKTOP, mt_key), 0)

	gh_h := host_memo_hits(&hm, PROFILE_DESKTOP, gh_key)
	mt_r := host_renders(&hm, PROFILE_DESKTOP, mt_key)
	step(t, &hm, &ho, `{"tick":11,"banner":"fresh","hidden":77,"fn_gen":4,"gh":"g1","mt":"m1"}`, "helpers hit again")
	testing.expect_value(t, host_renders(&hm, PROFILE_DESKTOP, gh_key), 2)
	testing.expect_value(t, host_memo_hits(&hm, PROFILE_DESKTOP, gh_key), gh_h + 1)
	testing.expect_value(t, host_renders(&hm, PROFILE_DESKTOP, mt_key), mt_r + 1)
	testing.expect_value(t, host_memo_hits(&hm, PROFILE_DESKTOP, mt_key), 0)
	testing.expect(t, !hm.cur.units[PROFILE_DESKTOP][mt_key].has_props_hash, "method_tbl remains unhashable")
}
