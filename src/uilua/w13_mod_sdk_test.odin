package uilua

// W13: the Mod SDK's authoring loop, through the host's own entry points and real files in a
// temporary data folder. Requirements (docs/UI-API.md; Release-Plan W13, §10.3):
// - inspect a component, copy its stock source to the user's override (never over an existing
//   file), edit it, reload: the new tree shows the edit;
// - two mods replacing the same component: neither applies, deck.ui.inspect() and Edit UI show
//   the conflict; the user's pick (Edit UI's Conflict Chooser) renders; Restore default brings
//   the bundled component back; the pins export and load as one flat map;
// - a syntax-broken file, one written for another API revision and one whose render raises are
//   each left out with their file, line and error, the bundled component stands in, and every
//   one of those files is byte for byte what it was (host_load; a plain transactional reload of
//   the same package on a fresh host shows only the recovery tree: the fix matters);
// - deckhand.edit_ui renders in both profiles, passes uiir_check, and a web or phone client gets
//   no path of this Mac (its local-disk actions off, "At your Mac");
// - every example mod in examples/mods loads and composes through uilua in both profiles.
// host_authoring_check runs after every step.

import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "../uiir"

@(private = "file")
EXAMPLES_DIR :: #directory + "/../../examples/mods"

@(private = "file")
W13_ROOT :: `return ui.component{id = "deckhand.root", render = function(p, st, ctx) return ui.row{key = "shell", grow = 1,
	ui.use("deckhand.sidebar", {key = "nav"}), ui.use("deckhand.edit_ui", {key = "edit"}),
	ui.surface{key = "terminal", kind = "terminal", view = "tab:7", grow = 1}} end}`

@(private = "file")
w13_dir :: proc(name: string) -> string {
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	dir := fmt.tprintf("%s/w13-%d-%s", strings.trim_right(tmp, "/"), posix.getpid(), name)
	os.remove_all(dir)
	os.make_directory(dir)
	return dir
}

@(private = "file")
w13_write :: proc(path, src: string) {
	for i in 1 ..< len(path) do if path[i] == '/' do os.make_directory(path[:i])
	assert(os.write_entire_file(path, transmute([]u8)src) == nil, path)
}

@(private = "file")
w13_read :: proc(path: string) -> string {
	data, err := os.read_entire_file(path, context.temp_allocator)
	return err == nil ? string(data) : "<missing>"
}

// The bundled package (root replaced when root != ""), the user's files and the mods'.
@(private = "file")
w13_pkg :: proc(t: ^testing.T, data_dir, mods_dir, root: string) -> Package {
	p: Package
	testing.expect_value(t, package_read_bundled(&p, UI_DIR), "")
	if root != "" do for &x in p.files do if x.path == "deckhand/root.lua" {
		delete(x.source, p.files.allocator)
		x.source = strings.clone(root, p.files.allocator)
	}
	if data_dir != "" do testing.expect_value(t, package_read_user(&p, data_dir), "")
	if mods_dir != "" do testing.expect_value(t, package_read_mods(&p, mods_dir), "")
	package_seal(&p)
	return p
}

@(private = "file")
w13_host :: proc(h: ^Host, data_dir, mods_dir: string, platform := "macos") {
	host_init(h)
	commands := make(json.Array, 0, context.temp_allocator)
	append(&commands, json.String("set_focus"), json.String("set_left_tab"))
	host_set_user_commands(h, commands)
	h.view_rev = 1
	for v in FIXTURE_SMALL do assert(host_set_view(h, v[0], v[1]), v[0])
	delete(h.platform)
	h.platform = strings.clone(platform)
	host_set_paths(h, UI_DIR, data_dir, mods_dir)
}

// Loads (host_load) a fresh read of the folders.
@(private = "file")
w13_load :: proc(t: ^testing.T, h: ^Host, data_dir, mods_dir, root: string) -> bool {
	pkg := w13_pkg(t, data_dir, mods_dir, root)
	defer package_destroy(&pkg)
	ok := host_load(h, &pkg)
	testing.expectf(t, ok, "loads: %v", h.diags[:])
	host_authoring_check(h)
	return ok
}

@(private = "file")
w13_key :: proc(tr: ^uiir.Tree, key: string, under_key := "") -> u32 {
	outer: for i in 1 ..< len(tr.nodes) {
		if uiir.str_get(tr, tr.nodes[i].key) != key do continue
		if under_key == "" do return u32(i)
		for p := tr.nodes[i].parent; p != 0; p = tr.nodes[p].parent do if uiir.str_get(tr, tr.nodes[p].key) == under_key do return u32(i)
	}
	return 0
}

// A node whose text is s (under a node keyed under_key, if given).
@(private = "file")
w13_text :: proc(tr: ^uiir.Tree, s: string, under_key := "") -> u32 {
	for i in 1 ..< len(tr.nodes) {
		if uiir.str_get(tr, tr.nodes[i].text) != s do continue
		if under_key == "" do return u32(i)
		for p := tr.nodes[i].parent; p != 0; p = tr.nodes[p].parent do if uiir.str_get(tr, tr.nodes[p].key) == under_key do return u32(i)
	}
	return 0
}

@(private = "file")
w13_terminal :: proc(t: ^testing.T, tr: ^uiir.Tree, what: string) {
	i := w13_key(tr, "terminal")
	testing.expectf(t, i != 0 && tr.nodes[i].kind == .Surface && tr.nodes[i].surface.kind == .Terminal && tr.nodes[i].surface.view == 7, "%s: the terminal is reachable", what)
}

@(private = "file")
w13_press :: proc(t: ^testing.T, h: ^Host, p: u8, i: u32, what: string) {
	testing.expectf(t, i != 0, "%s: the node is there", what)
	if i == 0 do return
	ok, err := host_event(h, p, h.profiles[p].tree.nodes[i].id, "press")
	testing.expectf(t, ok, "%s: %s", what, err)
	host_update(h)
	host_authoring_check(h)
}

@(private = "file")
w13_comp :: proc(h: ^Host, id: string) -> (Inspect_Component, bool) {
	for c in host_inspect_components(h) do if c.id == id do return c, true
	return {}, false
}

@(private = "file")
MOD_A :: `deck.ui.replace("deckhand.sidebar", "moda.side")
return ui.component{id = "moda.side", api = 1, render = function() return ui.column{key = "a", ui.text{key = "who", "side from moda"}} end}`
@(private = "file")
MOD_B :: `deck.ui.replace("deckhand.sidebar", "modb.side")
return ui.component{id = "modb.side", api = 1, render = function() return ui.column{key = "b", ui.text{key = "who", "side from modb"}} end}`

@(test)
w13_authoring_loop :: proc(t: ^testing.T) {
	dir := w13_dir("loop")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	os.make_directory(data)
	os.make_directory(mods)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	if !w13_load(t, &h, data, mods, W13_ROOT) do return
	D :: PROFILE_DESKTOP
	tr := &h.profiles[D].tree
	testing.expect(t, w13_text(tr, "Sessions", "nav") != 0, "the stock sidebar")

	// inspect: the stock sidebar, its source and where a copy goes
	c, ok := w13_comp(&h, "deckhand.sidebar")
	testing.expect(t, ok && c.status == "bundled" && c.provider == BUNDLED_PROVIDER && c.trust == .Bundled, "inspect: bundled")
	snap := inspect_snapshot_json(&h, false)
	ov := host_override_path(&h, "deckhand.sidebar")
	testing.expectf(t, strings.contains(snap, fmt.tprintf(`"path":"%s/deckhand/components/sidebar.lua"`, UI_DIR)) && strings.contains(snap, fmt.tprintf(`"override_path":"%s"`, ov)), "the source and the override path: %s", snap)

	// The sidebar needs bundled privileges. A hand-written override can still replace it.
	edited := USER_SIDEBAR
	w13_write(ov, edited)

	// hot reload: the edit shows
	if !w13_load(t, &h, data, mods, W13_ROOT) do return
	tr = &h.profiles[D].tree
	testing.expect(t, w13_text(tr, "side from user", "nav") != 0 && w13_text(tr, "Sessions", "nav") == 0, "the edited sidebar")
	c, _ = w13_comp(&h, "deckhand.sidebar")
	testing.expect(t, c.status == "modified" && c.provider == USER_PROVIDER && c.overridden, "inspect: modified by the user")
	testing.expect_value(t, uiir.uiir_check(tr), "")

	// two mods replace the sidebar: a conflict, neither applies (the user's override stands)
	w13_write(fmt.tprintf("%s/moda/ui/side.lua", mods), MOD_A)
	w13_write(fmt.tprintf("%s/modb/ui/side.lua", mods), MOD_B)
	if !w13_load(t, &h, data, mods, W13_ROOT) do return
	tr = &h.profiles[D].tree
	testing.expect(t, w13_text(tr, "side from moda") == 0 && w13_text(tr, "side from modb") == 0 && w13_text(tr, "side from user") != 0, "a conflict: neither replacement applies")
	c, _ = w13_comp(&h, "deckhand.sidebar")
	testing.expectf(t, c.status == "conflict" && len(c.replacers) == 2, "inspect: a conflict (%v)", c)
	snap = inspect_snapshot_json(&h, false)
	testing.expect(t, strings.contains(snap, `"conflicts":[{"component":"deckhand.sidebar","winner":"","has_bundled":true,"candidates":[{"provider":"moda","by":"moda.side"},{"provider":"modb","by":"modb.side"}]}]`), "the snapshot's conflict")
	box := w13_key(tr, "conflict:deckhand.sidebar")
	testing.expect(t, box != 0, "Edit UI shows the Conflict Chooser")

	// the user picks modb in Edit UI: it renders
	w13_press(t, &h, D, w13_text(&h.profiles[D].tree, "Use modb", "conflict:deckhand.sidebar"), "use modb")
	tr = &h.profiles[D].tree
	testing.expect(t, w13_text(tr, "side from modb", "nav") != 0 && w13_text(tr, "side from moda") == 0, "the winner renders")
	testing.expect_value(t, host_winners_json(&h, context.temp_allocator), `{"deckhand.sidebar":"modb"}`)
	c, _ = w13_comp(&h, "deckhand.sidebar")
	testing.expect(t, c.status == "modified" && c.provider == "modb" && c.winner == "modb", "inspect: modb stands for it")
	// the Odin API agrees, and refuses a provider that offers nothing
	testing.expect(t, host_set_override_winner(&h, "deckhand.sidebar", "moda"), "moda")
	testing.expect(t, w13_text(&h.profiles[D].tree, "side from moda", "nav") != 0, "moda renders at once")
	testing.expect(t, !host_set_override_winner(&h, "deckhand.sidebar", "nosuch"), "no such provider")
	testing.expect_value(t, host_winners_json(&h, context.temp_allocator), `{"deckhand.sidebar":"moda"}`)
	// the pin survives a reload (load order never decides)
	if !w13_load(t, &h, data, mods, W13_ROOT) do return
	testing.expect(t, w13_text(&h.profiles[D].tree, "side from moda", "nav") != 0, "the pin survives a reload")

	// Restore default (Edit UI): the bundled sidebar, not the override, not a mod
	w13_press(t, &h, D, w13_key(&h.profiles[D].tree, "default", "conflict:deckhand.sidebar"), "restore default")
	tr = &h.profiles[D].tree
	testing.expect(t, w13_text(tr, "Sessions", "nav") != 0 && w13_text(tr, "side from user") == 0 && w13_text(tr, "side from moda") == 0 && w13_text(tr, "side from modb") == 0, "the bundled sidebar again")
	saved := strings.clone(host_winners_json(&h, context.temp_allocator), context.temp_allocator)
	testing.expect_value(t, saved, `{"deckhand.sidebar":"deckhand"}`)
	testing.expect_value(t, uiir.uiir_check(tr), "")
	testing.expect_value(t, w13_read(ov), edited) // restoring never touches the user's file

	// the pins as a map: another host loading it composes the same tree
	h2: Host
	defer host_destroy(&h2)
	w13_host(&h2, data, mods)
	testing.expect(t, host_winners_load(&h2, saved), "the map loads")
	if w13_load(t, &h2, data, mods, W13_ROOT) {
		testing.expect(t, w13_text(&h2.profiles[D].tree, "Sessions", "nav") != 0 && w13_text(&h2.profiles[D].tree, "side from user") == 0, "the same choice")
	}
	testing.expect(t, !host_winners_load(&h2, `{"x":1}`), "not a map of strings: refused")

	// clearing the pin: the automatic rule again (a conflict: the override stands)
	testing.expect(t, host_set_override_winner(&h, "deckhand.sidebar", ""), "clear")
	testing.expect(t, w13_text(&h.profiles[D].tree, "side from user", "nav") != 0, "back to the override")
	testing.expect_value(t, host_winners_json(&h, context.temp_allocator), `{}`)
}

@(private = "file")
BROKEN_SYNTAX :: "return ui.component{\n  render = function(p)\n    return ui.column{key = 1,\n  end,\n}\n"
@(private = "file")
BROKEN_API :: `deck.ui.extend("workspace.inspector", "oldmod.panel")
return ui.component{id = "oldmod.panel", api = 2, render = function() return ui.text{key = "old", "old panel"} end}`
@(private = "file")
BROKEN_RENDER :: "deck.ui.extend(\"workspace.inspector\", \"boom.panel\")\nreturn ui.component{id = \"boom.panel\", render = function()\n  error(\"kaboom\")\nend}\n"

@(private = "file")
w13_broken_files :: proc(data, mods: string) -> [3][2]string {
	files := [3][2]string {
		{fmt.tprintf("%s/ui/overrides/deckhand.sidebar.lua", data), BROKEN_SYNTAX},
		{fmt.tprintf("%s/oldmod/ui/panel.lua", mods), BROKEN_API},
		{fmt.tprintf("%s/boom/ui/panel.lua", mods), BROKEN_RENDER},
	}
	for f in files do w13_write(f[0], f[1])
	return files
}

@(test)
w13_broken_mods_keep_their_source :: proc(t: ^testing.T) {
	dir := w13_dir("broken")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	files := w13_broken_files(data, mods)

	// the transactional reload alone: a fresh host never gets a UI (the recovery tree)
	{
		pkg := w13_pkg(t, data, mods, "")
		defer package_destroy(&pkg)
		h0: Host
		defer host_destroy(&h0)
		w13_host(&h0, data, mods)
		testing.expect(t, !host_reload(&h0, &pkg), "a plain reload refuses the package")
		testing.expect(t, h0.profiles[0].recovery, "only the recovery tree")
	}

	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	if !w13_load(t, &h, data, mods, "") do return
	host_activate(&h, PROFILE_COMPACT)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		tr := &h.profiles[p].tree
		testing.expectf(t, !h.profiles[p].recovery && uiir.uiir_check(tr) == "", "profile %d: a real, valid tree", p)
		w13_terminal(t, tr, "broken mods")
		if p == PROFILE_DESKTOP {
			testing.expect(t, w13_key(tr, "deckhand.sidebar") != 0 && w13_key(tr, "deckhand.inspector") != 0, "desktop: the bundled sidebar and inspector stand in")
		} else {
			testing.expect(t, w13_key(tr, "session_head") != 0, "compact: full-bleed session shell renders")
			host_set_view(&h, "status", `{"current_session":0}`)
			host_update(&h)
			testing.expect(t, !h.profiles[p].recovery && uiir.uiir_check(tr) == "", "compact home: a real, valid tree")
			testing.expect(t, w13_key(tr, "deckhand.compact_home") != 0, "compact home: renders without broken mods")
		}
		testing.expectf(t, w13_text(tr, "old panel") == 0 && w13_key(tr, "boom.panel") == 0, "profile %d: the broken mods are out", p)
	}
	testing.expect(t, w13_text(&h.profiles[0].tree, "Sessions") != 0, "the stock sidebar's title")
	testing.expect_value(t, len(h.excluded), 3)
	testing.expect(t, !h.safe_mode && h.fail_count == 0, "no failure counted: the UI loaded")
	// clear, actionable diagnostics: file, line, error, provider, component
	want := [3]struct {
		path, provider, component, text: string,
		line:                            u32,
	} {
		{"user/overrides/deckhand.sidebar.lua", USER_PROVIDER, "deckhand.sidebar", "", 4},
		{"mods/oldmod/panel.lua", "oldmod", "oldmod.panel", "incompatible api_version: written for UI API 2, this host speaks 1", 1},
		{"mods/boom/panel.lua", "boom", "boom.panel", "kaboom", 3},
	}
	for w in want {
		e, has := h.excluded[w.path]
		testing.expectf(t, has && e.provider == w.provider && e.component == w.component && e.line == w.line && strings.contains(e.text, w.text), "%s is left out: %v", w.path, e)
		testing.expectf(t, has_w13_diag(&h, w.path, w.line, "your file is unchanged") || has_w13_diag(&h, w.path, w.line, "unchanged on disk"), "%s: the diagnostic names file and line: %v", w.path, h.diags[:])
	}
	snap := inspect_snapshot_json(&h, false)
	// the fallback: the bundled sidebar stands in; oldmod.panel and boom.panel have no bundled one
	testing.expectf(t, strings.count(snap, `"fallback":"bundled"`) == 1 && strings.count(snap, `"fallback":"none"`) == 2, "the snapshot lists the three, with their fallback: %s", snap)
	testing.expect(t, has_w13_diag(&h, "user/overrides/deckhand.sidebar.lua", 4, "the bundled component stands in") && has_w13_diag(&h, "mods/oldmod/panel.lua", 1, "not shown meanwhile"), "the diagnostics say what stands in")
	c, _ := w13_comp(&h, "deckhand.sidebar")
	testing.expect(t, c.status == "error" && c.provider == BUNDLED_PROVIDER, "inspect: the sidebar's error, the bundled one in use")
	// the files: byte for byte, after the load, an update and another load
	host_update(&h)
	w13_load(t, &h, data, mods, "")
	testing.expect_value(t, len(h.excluded), 3)
	for f in files do testing.expectf(t, w13_read(f[0]) == f[1], "%s is unchanged", f[0])

	// fixed: the next load takes it
	w13_write(files[2][0], "deck.ui.extend(\"workspace.inspector\", \"boom.panel\")\nreturn ui.component{id = \"boom.panel\", render = function() return ui.text{key = \"ok\", \"boom fixed\"} end}\n")
	w13_load(t, &h, data, mods, "")
	testing.expect_value(t, len(h.excluded), 2)
	testing.expect(t, w13_text(&h.profiles[0].tree, "boom fixed") != 0, "the fixed mod renders")
}

@(private = "file")
has_w13_diag :: proc(h: ^Host, file: string, line: u32, text: string) -> bool {
	for d in h.diags do if d.file == file && d.line == line && strings.contains(d.text, text) do return true
	return false
}

// Every action's args in a tree (temp), for "no local path reaches this client".
@(private = "file")
w13_args :: proc(tr: ^uiir.Tree) -> string {
	b := strings.builder_make(context.temp_allocator)
	for a in tr.actions[1:] do strings.write_string(&b, uiir.str_get(tr, a.args_json))
	for i in 1 ..< len(tr.nodes) {
		n := &tr.nodes[i]
		strings.write_string(&b, uiir.str_get(tr, n.text))
		strings.write_string(&b, uiir.str_get(tr, n.sem.label))
	}
	return strings.to_string(b)
}

@(test)
w13_edit_ui_profiles_and_web :: proc(t: ^testing.T) {
	dir := w13_dir("editui")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	w13_broken_files(data, mods)
	w13_write(fmt.tprintf("%s/moda/ui/side.lua", mods), MOD_A)
	w13_write(fmt.tprintf("%s/modb/ui/side.lua", mods), MOD_B)
	for platform in ([]string{"macos", "web"}) {
		h: Host
		w13_host(&h, data, mods, platform)
		web := platform == "web"
		if w13_load(t, &h, data, mods, W13_ROOT) {
			host_activate(&h, PROFILE_COMPACT)
			for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
				tr := &h.profiles[p].tree
				what := fmt.tprintf("%s profile %d", platform, p)
				testing.expectf(t, uiir.uiir_check(tr) == "" && !h.profiles[p].recovery, "%s: valid", what)
				root := w13_key(tr, "deckhand.edit_ui", "edit")
				testing.expectf(t, root != 0 && tr.nodes[root].kind == .Column, "%s: Edit UI renders", what)
				testing.expectf(t, w13_key(tr, "conflict:deckhand.sidebar", "conflicts") != 0, "%s: the conflict", what)
				testing.expectf(t, w13_key(tr, "broken:1", "failures") != 0 && w13_key(tr, "broken:2", "failures") != 0, "%s: the failed files (boom.panel is not placed by this root: it never renders, so it never fails)", what)
				testing.expectf(t, w13_text(tr, "Not shown meanwhile; your file is unchanged") != 0 && w13_text(tr, "Using the bundled oldmod.panel meanwhile; your file is unchanged") == 0, "%s: no bundled oldmod.panel stands in, and that is said", what)
				testing.expectf(t, w13_text(tr, "Using the bundled deckhand.sidebar meanwhile; your file is unchanged") != 0, "%s: the bundled sidebar stands in", what)
				for badge in ([]string{"Bundled", "Error", "Added"}) { // (the sidebar's error outranks its conflict)
					testing.expectf(t, w13_text(tr, badge, "components") != 0, "%s: a %s badge", what, badge)
				}
				// a local path reaches only a local desktop client
				local_ := !web && p == PROFILE_DESKTOP
				testing.expectf(t, strings.contains(w13_args(tr), dir) == local_, "%s: this Mac's paths %s", what, local_ ? "shown" : "never sent")
				open := w13_key(tr, "go", "open")
				testing.expectf(t, open != 0, "%s: an Open source button", what)
				// the first Open source (a failed file's) is enabled only where its path is known
				for i in 1 ..< len(tr.nodes) {
					if uiir.str_get(tr, tr.nodes[i].key) != "broken:1" do continue
					b := w13_key(tr, "go", "broken:1")
					testing.expectf(t, b != 0 && (.Disabled in tr.nodes[b].flags) == !local_, "%s: Open source enabled only locally", what)
					break
				}
				testing.expectf(t, (w13_text(tr, "At your Mac") != 0) == web, "%s: the At your Mac hint from a browser only", what)
				if p == PROFILE_COMPACT {
					for i in 1 ..< len(tr.nodes) do if tr.nodes[i].layout.w.kind == .Fixed && tr.nodes[i].layout.w.v > 360 {
						testing.expectf(t, false, "%s: %s too wide for a phone", what, uiir.str_get(tr, tr.nodes[i].key))
					}
				}
			}
			snap := inspect_snapshot_json(&h, web)
			testing.expectf(t, strings.contains(snap, `"path"`) != web && strings.contains(snap, dir) != web, "%s: the snapshot's paths", platform)
			// filter: by provider
			D :: PROFILE_DESKTOP
			fi := w13_key(&h.profiles[D].tree, "search", "deckhand.edit_ui")
			if fi != 0 {
				ok, err := host_event(&h, D, h.profiles[D].tree.nodes[fi].id, "change", `{"value":"modb"}`)
				testing.expectf(t, ok, "search: %s", err)
				host_update(&h)
				tr := &h.profiles[D].tree
				testing.expect(t, w13_key(tr, "comp:modb.side") != 0 && w13_key(tr, "comp:deckhand.inspector") == 0, "the filter by provider")
			}
		}
		host_destroy(&h)
	}
}

// A user or mod component cannot read the snapshot or pick a winner (bundled only).
@(test)
w13_snapshot_and_choose_are_bundled_only :: proc(t: ^testing.T) {
	dir := w13_dir("guard")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	w13_write(fmt.tprintf("%s/spy/ui/spy.lua", mods), `deck.ui.extend("workspace.inspector", "spy.spy")
return ui.component{id = "spy.spy", select = function(v) return {s = deck.ui.inspect()} end, render = function() return ui.text{key = "spy", "spy"} end}`)
	w13_write(fmt.tprintf("%s/pick/ui/pick.lua", mods), `deck.ui.extend("workspace.inspector", "pick.pick")
deck.ui.replace("deckhand.sidebar", "pick.side")
return ui.component{id = "pick.pick", render = function() return ui.button{key = "pickme", label = "pick", on_press = ui.intent("go")} end,
	intents = {go = function() deck.ui.choose("deckhand.sidebar", "pick") end}}`)
	w13_write(fmt.tprintf("%s/pick/ui/side.lua", mods), `return ui.component{id = "pick.side", render = function() return ui.text{key = "x", "picked"} end}`)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	if !w13_load(t, &h, data, mods, "") do return
	e, has := h.excluded["mods/spy/spy.lua"]
	testing.expectf(t, has && strings.contains(e.text, "for bundled components only"), "the spy is refused: %v", e)
	tr := &h.profiles[0].tree
	ok, err := host_event(&h, 0, tr.nodes[w13_key(tr, "pick.pick")].id, "press")
	testing.expectf(t, !ok && strings.contains(err, "only the user"), "a mod cannot pick itself: %s", err)
	testing.expect_value(t, len(h.winners), 0)
}

// Every example mod loads and composes through uilua (each alone and all together), in both
// profiles, with no diagnostic; its components are placed; its theme passes theme_check.
@(test)
w13_example_mods_compose :: proc(t: ^testing.T) {
	all: Package
	testing.expect_value(t, package_read_mods(&all, EXAMPLES_DIR), "")
	defer package_destroy(&all)
	ids := [?]string{"blocked-permission-bell", "finished-sessions-panel", "git-fetch-all", "worktree-session"}
	for id in ids {
		n := 0
		for f in all.files do if f.provider == id && f.trust == .Mod do n += 1
		testing.expectf(t, n > 0, "%s has ui/ components", id)
	}
	placed := [?]string{"blocked-permission-bell.badge", "finished-sessions-panel.panel", "git-fetch-all.button", "deckhand.sidebar>worktree-session.sidebar"}
	for only in ([]string{"", ids[0], ids[1], ids[2], ids[3]}) {
		pkg: Package
		testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
		for f in all.files do if only == "" || f.provider == only do testing.expect_value(t, package_add(&pkg, f.path, f.provider, f.trust, f.source), "")
		package_seal(&pkg)
		h: Host
		w13_host(&h, "", "")
		ok := host_load(&h, &pkg)
		testing.expectf(t, ok && len(h.excluded) == 0 && len(h.diags) == 0, "%q loads cleanly: %v %v", only, h.diags[:], h.excluded)
		host_activate(&h, PROFILE_COMPACT)
		for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
			tr := &h.profiles[p].tree
			testing.expectf(t, uiir.uiir_check(tr) == "" && !h.profiles[p].recovery, "%q profile %d: valid", only, p)
			w13_terminal(t, tr, "examples")
			if p == PROFILE_DESKTOP {
				for id, i in ids do if only == "" || only == id {
					testing.expectf(t, host_renders(&h, p, placed[i]) > 0, "%q desktop: %s is placed", only, placed[i])
				}
			} else {
				testing.expectf(t, w13_key(tr, "session_head") != 0, "%q compact: session_head renders", only)
				host_set_view(&h, "status", `{"current_session":0}`)
				host_update(&h)
				testing.expectf(t, uiir.uiir_check(tr) == "" && !h.profiles[p].recovery && len(h.diags) == 0, "%q compact home: valid with no diagnostics", only)
				testing.expectf(t, w13_key(tr, "deckhand.compact_home") != 0, "%q compact home: mounted", only)
			}
		}
		if only == "git-fetch-all" {
			tr := &h.profiles[PROFILE_DESKTOP].tree
			if i := w13_text(tr, "Fetch all"); testing.expect(t, i != 0, "Fetch all button") {
				ok, err := host_event(&h, PROFILE_DESKTOP, tr.nodes[i].id, "press")
				testing.expect(t, ok, err)
				testing.expect(t, strings.contains(w13_dispatch(&h, "git_fetch_all"), `"kind":"mod"`), "Fetch all dispatches the mod action")
			}
		}
		if only == "" || only == "worktree-session" {
			tr := &h.profiles[PROFILE_DESKTOP].tree
			testing.expect(t, w13_key(tr, "new", "deckhand.sidebar") != 0 && w13_key(tr, "sessions", "deckhand.sidebar") != 0, "the wrapper and the stock sidebar inside it")
		}
		host_destroy(&h)
		package_destroy(&pkg)
	}
	// the mod's theme: picked as the look, in both appearances, it passes theme_check
	for light in ([]bool{false, true}) {
		pkg: Package
		testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
		for f in all.files do testing.expect_value(t, package_add(&pkg, f.path, f.provider, f.trust, f.source), "")
		package_seal(&pkg)
		h: Host
		w13_host(&h, "", "")
		delete(h.look)
		h.look = strings.clone("blocked-permission-bell.amber")
		h.light = light
		testing.expectf(t, host_load(&h, &pkg) && h.cur != nil && h.cur.look == "blocked-permission-bell.amber", "the mod's theme is the look (light %v): %v", light, h.diags[:])
		testing.expectf(t, len(h.diags) == 0, "no diagnostic: %v", h.diags[:])
		host_destroy(&h)
		package_destroy(&pkg)
	}
}

// ---- Round-1 review fixes ----

@(private = "file")
MODX :: `deck.ui.extend("workspace.inspector", "modx.panel")
return ui.component{id = "modx.panel", render = function() return ui.column{key = "c", ui.button{key = "rs", label = "restore", on_press = ui.intent("go")}} end,
	intents = {go = function() deck.ui.restore("modx.panel") end}}`

// Restoring a component with no bundled counterpart (deck.ui.restore from a mod, Restore
// default, a saved pin) is refused: the component stays as it is, and nothing that inspects or
// composes it ever finds no component.
@(test)
w13_restore_without_bundled :: proc(t: ^testing.T) {
	dir := w13_dir("restore")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	w13_write(fmt.tprintf("%s/modx/ui/panel.lua", mods), MODX)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	if !w13_load(t, &h, data, mods, "") do return
	placed :: proc(t: ^testing.T, h: ^Host, what: string) {
		host_update(h)
		snap := inspect_snapshot_json(h, false)
		c, ok := w13_comp(h, "modx.panel")
		testing.expectf(t, ok && c.provider == "modx" && strings.contains(snap, `"id":"modx.panel","provider":"modx"`), "%s: modx.panel still stands for itself", what)
		testing.expectf(t, w13_key(&h.profiles[0].tree, "rs") != 0, "%s: modx.panel still renders", what)
		testing.expectf(t, !h.restored["modx.panel"] && "modx.panel" not_in h.winners, "%s: no restore recorded", what)
		host_authoring_check(h)
	}
	placed(t, &h, "loaded")
	tr := &h.profiles[0].tree
	ok, err := host_event(&h, 0, tr.nodes[w13_key(tr, "rs")].id, "press")
	testing.expectf(t, ok, "the mod's intent runs: %s", err)
	placed(t, &h, "deck.ui.restore")
	host_restore(&h, "modx.panel")
	placed(t, &h, "host_restore")
	testing.expect(t, !host_restore_default(&h, "modx.panel"), "Restore default: no bundled modx.panel")
	placed(t, &h, "host_restore_default")
	testing.expect(t, !host_set_override_winner(&h, "modx.panel", BUNDLED_PROVIDER), "pin deckhand: no bundled modx.panel")
	placed(t, &h, "host_set_override_winner")
	testing.expect(t, host_winners_load(&h, `{"modx.panel":"deckhand","deckhand.sidebar":"deckhand"}`), "the map loads")
	testing.expect_value(t, host_winners_json(&h, context.temp_allocator), `{"deckhand.sidebar":"deckhand"}`)
	placed(t, &h, "host_winners_load")
	// a map loaded before any generation: the entry is kept (nothing to check it against) and
	// is harmless once loaded
	h2: Host
	defer host_destroy(&h2)
	w13_host(&h2, data, mods)
	testing.expect(t, host_winners_load(&h2, `{"modx.panel":"deckhand"}`), "the map loads")
	if w13_load(t, &h2, data, mods, "") {
		host_update(&h2)
		_ = inspect_snapshot_json(&h2, false)
		c, cok := w13_comp(&h2, "modx.panel")
		testing.expect(t, cok && c.provider == "modx" && w13_key(&h2.profiles[0].tree, "rs") != 0, "a stale pin never hides it")
	}
}

@(private = "file")
BROKEN_X :: "return ui.component{\n  render = function(\n"

// host_load leaves out a broken mod; the mod is then removed and a plain host_reload of the new
// package runs: nothing it left out stays behind, and picking a winner works (no assert).
@(test)
w13_reload_prunes_excluded :: proc(t: ^testing.T) {
	dir := w13_dir("prune")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	w13_write(fmt.tprintf("%s/x/ui/a.lua", mods), BROKEN_X)
	w13_write(fmt.tprintf("%s/moda/ui/side.lua", mods), MOD_A)
	w13_write(fmt.tprintf("%s/modb/ui/side.lua", mods), MOD_B)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	if !w13_load(t, &h, data, mods, "") do return
	testing.expect(t, "mods/x/a.lua" in h.excluded, "x is left out")
	os.remove_all(fmt.tprintf("%s/x", mods))
	pkg := w13_pkg(t, data, mods, "")
	defer package_destroy(&pkg)
	testing.expect(t, host_reload(&h, &pkg), "the new package loads")
	testing.expect_value(t, len(h.excluded), 0)
	host_authoring_check(&h)
	testing.expect(t, host_set_override_winner(&h, "deckhand.sidebar", "modb"), "pick modb")
	testing.expect(t, w13_text(&h.profiles[0].tree, "side from modb") != 0, "modb renders")
	host_authoring_check(&h)
}

@(private = "file")
w13_dispatch :: proc(h: ^Host, action: string) -> string {
	for e in h.effects do if e.kind == "deck.actions.dispatch" && strings.contains(e.json, fmt.tprintf(`"action":"%s"`, action)) do return e.json
	return ""
}

@(private = "file")
w13_expand :: proc(t: ^testing.T, h: ^Host, id: string) {
	tr := &h.profiles[PROFILE_DESKTOP].tree
	button := w13_key(tr, "id", fmt.tprintf("comp:%s", id))
	if !testing.expect(t, button != 0, id) do return
	ok, err := host_event(h, PROFILE_DESKTOP, tr.nodes[button].id, "press")
	testing.expect(t, ok, err)
	host_update(h)
}

// Edit UI's native buttons (Edit a copy, Reload UI, Leave safe mode) reach the client as native
// actions, its Open source as a core command: the dispatch effect says which.
@(test)
w13_dispatch_keeps_the_action_kind :: proc(t: ^testing.T) {
	dir := w13_dir("dispatch")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	if !w13_load(t, &h, data, mods, W13_ROOT) do return
	D :: PROFILE_DESKTOP
	press :: proc(t: ^testing.T, h: ^Host, i: u32, what: string) {
		testing.expectf(t, i != 0, "%s: the node is there", what)
		if i == 0 do return
		ok, err := host_event(h, D, h.profiles[D].tree.nodes[i].id, "press")
		testing.expectf(t, ok, "%s: %s", what, err)
	}
	tr := &h.profiles[D].tree
	w13_expand(t, &h, "deckhand.navigation")
	press(t, &h, w13_key(tr, "go", "copy"), "Edit a copy")
	press(t, &h, w13_key(tr, "go", "reload"), "Reload UI")
	press(t, &h, w13_key(tr, "go", "open"), "Open source")
	for a in ([]string{"ui_edit_copy", "ui_reload"}) {
		e := w13_dispatch(&h, a)
		testing.expectf(t, strings.contains(e, `"kind":"native"`), "%s is a native action: %s", a, e)
	}
	e := w13_dispatch(&h, "open_file")
	testing.expectf(t, strings.contains(e, `"kind":"core"`), "open_file is a core command: %s", e)
	host_effects_clear(&h)
	// safe mode: Leave safe mode
	h.safe_mode = true
	if !w13_load(t, &h, data, mods, W13_ROOT) do return
	press(t, &h, w13_key(&h.profiles[D].tree, "go", "leave"), "Leave safe mode")
	e = w13_dispatch(&h, "ui_safe_mode_off")
	testing.expectf(t, strings.contains(e, `"kind":"native"`), "ui_safe_mode_off is a native action: %s", e)
}

@(private = "file")
MOD_M_SIDEBAR :: `return ui.component{id = "deckhand.sidebar", render = function() return ui.column{key = "m", ui.text{key = "who", "side from m"}} end}`
@(private = "file")
USER_SIDEBAR :: `return ui.component{id = "deckhand.sidebar", render = function() return ui.column{key = "u", ui.text{key = "who", "side from user"}} end}`

// Two overrides of one component (the user's and a mod's): the pin decides which renders.
@(test)
w13_pin_picks_an_override :: proc(t: ^testing.T) {
	dir := w13_dir("pinov")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	w13_write(fmt.tprintf("%s/ui/overrides/deckhand.sidebar.lua", data), USER_SIDEBAR)
	w13_write(fmt.tprintf("%s/m/ui/sidebar.lua", mods), MOD_M_SIDEBAR)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	if !w13_load(t, &h, data, mods, W13_ROOT) do return
	for p in ([]string{"m", USER_PROVIDER, "m"}) {
		testing.expectf(t, host_set_override_winner(&h, "deckhand.sidebar", p), "pin %s", p)
		tr := &h.profiles[0].tree
		want, other := fmt.tprintf("side from %s", p == "m" ? "m" : "user"), fmt.tprintf("side from %s", p == "m" ? "user" : "m")
		testing.expectf(t, w13_text(tr, want, "nav") != 0 && w13_text(tr, other) == 0, "pin %s: %s renders", p, want)
		c, _ := w13_comp(&h, "deckhand.sidebar")
		testing.expectf(t, c.provider == p, "pin %s: inspect says %s", p, c.provider)
		host_authoring_check(&h)
	}
	// and the pin survives a reload
	if w13_load(t, &h, data, mods, W13_ROOT) do testing.expect(t, w13_text(&h.profiles[0].tree, "side from m", "nav") != 0, "the pin survives a reload")
}

// Several broken mod files: every file that fails to load is left out in one trial, the trials
// are bounded, and the probes count no reload (one reload, no failure).
@(test)
w13_host_load_bounded_trials :: proc(t: ^testing.T) {
	dir := w13_dir("trials")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	for i in 0 ..< 6 do w13_write(fmt.tprintf("%s/bad%d/ui/a.lua", mods, i), BROKEN_X)
	w13_write(fmt.tprintf("%s/boom/ui/panel.lua", mods), BROKEN_RENDER)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	if !w13_load(t, &h, data, mods, "") do return
	testing.expect_value(t, len(h.excluded), 7)
	testing.expectf(t, h.numbers == 3, "three trials (the load failures, the render failure, the commit): %d", h.numbers)
	testing.expect_value(t, h.reloads, 1)
	testing.expect_value(t, h.reload_failures, 0)
	testing.expect(t, !h.safe_mode && h.fail_count == 0, "no failure counted")
	for i in 0 ..< 6 do testing.expectf(t, fmt.tprintf("mods/bad%d/a.lua", i) in h.excluded, "bad%d is left out", i)
}

// A mod folder that is a link (mods/evil -> elsewhere) is never followed.
@(test)
w13_mods_link_refused :: proc(t: ^testing.T) {
	dir := w13_dir("link")
	defer os.remove_all(dir)
	mods, outside := fmt.tprintf("%s/mods", dir), fmt.tprintf("%s/outside", dir)
	w13_write(fmt.tprintf("%s/good/ui/a.lua", mods), `return ui.component{render = function() return ui.text{"a"} end}`)
	w13_write(fmt.tprintf("%s/ui/b.lua", outside), `return ui.component{render = function() return ui.text{"b"} end}`)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/evil", mods), context.temp_allocator)) == .OK, "the link")
	p: Package
	defer package_destroy(&p)
	testing.expect_value(t, package_read_mods(&p, mods), "")
	paths := make([dynamic]string, context.temp_allocator)
	for f in p.files do append(&paths, f.path)
	testing.expectf(t, len(paths) == 1 && paths[0] == "mods/good/a.lua", "only the real mod: %v", paths[:])
}

// Edit a copy is offered for every bundled component, including privileged chrome like Edit UI
// and Sidebar, and each copy loads and renders as a local .User override.
@(test)
w13_edit_a_copy_only_when_it_loads :: proc(t: ^testing.T) {
	dir := w13_dir("copyable")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	os.make_directory(data)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	if !w13_load(t, &h, data, mods, W13_ROOT) do return
	for id in ([]string{"deckhand.edit_ui", "deckhand.sidebar", "deckhand.navigation", "deckhand.atlas", "deckhand.work", "deckhand.inspector", "deckhand.settings"}) {
		c, found := w13_comp(&h, id)
		testing.expectf(t, found && c.copyable, "%s should be copyable", id)
	}
	snap := inspect_snapshot_json(&h, false)
	testing.expect(t, strings.contains(snap, `"id":"deckhand.edit_ui"`) && strings.contains(snap, `"copyable":true`) && !strings.contains(snap, `"copyable":false`), "all bundled components report copyable=true")
	tr := &h.profiles[0].tree
	for id in ([]string{"deckhand.edit_ui", "deckhand.sidebar", "deckhand.navigation"}) {
		w13_expand(t, &h, id)
		testing.expectf(t, w13_key(tr, "copy", fmt.tprintf("comp:%s", id)) != 0, "Edit a copy shown on %s", id)
	}
	// Copying Edit UI itself works and reloads cleanly as a .User override.
	path, created, err := host_user_copy(&h, "deckhand.edit_ui")
	testing.expectf(t, created && err == "" && path == host_override_path(&h, "deckhand.edit_ui"), "copied edit_ui: %v %s", created, err)
	testing.expect(t, strings.has_suffix(w13_read(path), w13_read(UI_DIR + "/deckhand/components/edit_ui.lua")), "edit_ui source copied")
	if !w13_load(t, &h, data, mods, W13_ROOT) do return
	e, ok := w13_comp(&h, "deckhand.edit_ui")
	testing.expectf(t, ok && e.overridden && e.trust == .User && e.render == "ok", "copied edit_ui renders as .User: %v", e)
	// Non-bundled or unknown ids are still refused.
	bad_path, bad_created, bad_err := host_user_copy(&h, "deckhand.no_such_component")
	testing.expectf(t, !bad_created && bad_err != "" && bad_path == "", "unknown component refused: %s", bad_err)
}

// Local .User overrides have full component capabilities (copyable regardless of privileged
// selectors/actions/props), while third-party .Mod components remain strictly blocked.
@(test)
w13_copy_user_dependencies :: proc(t: ^testing.T) {
	dir := w13_dir("dependencies")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	os.make_directory(data)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	testing.expect(t, !source_copyable(&h, nil), "nil package file is not copyable")
	pkg := w13_pkg(t, "", "", W13_ROOT)
	defer package_destroy(&pkg)
	privileged := [?]string{
		`v.window`, `v.library`, `v.service_log`, `v.queued_answers`, `ui.native{kind = "approval", ref = "confirmation:1"}`,
		`{shortcut = "1"}`, `{save_key = true}`, `{file_keys = true}`, `{replace_parent = true}`, `{accept_files = true}`, `{on_drag = ui.intent("drag")}`,
		`deck.ui.choose("a", "b")`, `deck.act("restart_session")`, `deck.timer.after(1, "go")`, `deck.act(cmd)`,
	}
	for expr, i in privileged {
		source := fmt.tprintf(`return ui.component{{id = "deckhand.priv%d", render = function() return ui.text{{key = "t", %q}} end}}`, i, expr)
		testing.expect_value(t, package_add(&pkg, fmt.tprintf("deckhand/components/priv%d.lua", i), BUNDLED_PROVIDER, .Bundled, source), "")
	}
	package_seal(&pkg)
	if !testing.expect(t, host_load(&h, &pkg)) do return
	for expr, i in privileged {
		id := fmt.tprintf("deckhand.priv%d", i)
		c, found := w13_comp(&h, id)
		path, created, err := host_user_copy(&h, id)
		testing.expectf(t, found && c.copyable && created && err == "" && path != "", "allow copy %s: err=%s", expr, err)
	}
	// Third-party .Mod components are STILL blocked from deck.ui.inspect(), deck.ui.choose(),
	// ui.native, and BUNDLED_ONLY_SELECTORS.
	w13_write(fmt.tprintf("%s/spy/ui/inspect.lua", mods), `deck.ui.extend("workspace.work", "spy.inspect")
return ui.component{id = "spy.inspect", select = function() return {s = deck.ui.inspect()} end, render = function() return ui.text{key = "t", "x"} end}`)
	w13_write(fmt.tprintf("%s/native_mod/ui/nat.lua", mods), `deck.ui.extend("workspace.work", "native_mod.nat")
return ui.component{id = "native_mod.nat", render = function() return ui.native{key = "n", kind = "approval", ref = "confirmation:1"} end}`)
	if !w13_load(t, &h, data, mods, "") do return
	testing.expect(t, "mods/spy/inspect.lua" in h.excluded, "mod calling deck.ui.inspect() is excluded")
	testing.expect(t, "mods/native_mod/nat.lua" in h.excluded, "mod emitting ui.native is excluded")
}

@(test)
w13_copy_provenance :: proc(t: ^testing.T) {
	dir := w13_dir("provenance")
	defer os.remove_all(dir)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, dir, "")
	ID :: "deckhand.example"
	SOURCE :: `-- v.window and deck.act("forbidden") are comments
return ui.component{id = "deckhand.example", render = function() return ui.button{key = "ok", on_press = deck.act("set_focus")} end}`
	for step in 0 ..< 3 {
		pkg := w13_pkg(t, dir, "", W13_ROOT)
		defer package_destroy(&pkg)
		source := step == 2 ? SOURCE + "\n-- new release" : SOURCE
		testing.expect_value(t, package_add(&pkg, "deckhand/components/example.lua", BUNDLED_PROVIDER, .Bundled, source), "")
		digest := string(hex.encode(pkg.files[len(pkg.files)-1].sha256[:], context.temp_allocator))
		package_seal(&pkg)
		if !testing.expect(t, host_load(&h, &pkg)) do return
		if step == 0 {
			path, created, err := host_user_copy(&h, ID)
			if !testing.expect(t, created && err == "" && path == host_override_path(&h, ID)) do return
			copy := fmt.tprintf("-- deckhand:copied-from %s sha256:%s\n%s", ID, digest, SOURCE)
			testing.expect_value(t, w13_read(path), copy)
			other := Package_File{}
			for header in ([]string{
				"", fmt.tprintf("-- deckhand:copied-from deckhand.other sha256:%s", digest),
				"-- deckhand:copied-from deckhand.example sha256:abcd",
				fmt.tprintf("-- deckhand:copied-from deckhand.example sha256:z%s", digest[1:]),
			}) {
				testing.expect(t, !copy_outdated(ID, &other, &Package_File{source = header}))
			}
			edited := fmt.tprintf("%s\n-- local edit", copy)
			w13_write(path, edited)
			_, created, err = host_user_copy(&h, ID)
			testing.expect(t, !created && err == "" && w13_read(path) == edited, "never overwrite a user's file")
		} else {
			c, found := w13_comp(&h, ID)
			testing.expect(t, found && c.overridden && c.trust == .User)
			testing.expect_value(t, c.outdated, step == 2)
			testing.expect_value(t, strings.contains(inspect_snapshot_json(&h, false), `"outdated":true`), step == 2)
			testing.expect_value(t, w13_key(&h.profiles[0].tree, "outdated", "comp:" + ID) != 0, step == 2)
		}
	}
}

// The snapshot is built only while a placed unit reads it: an unrelated update with no reader
// builds nothing; with Edit UI placed it is built, and Edit UI follows what it says.
@(test)
w13_snapshot_is_lazy :: proc(t: ^testing.T) {
	dir := w13_dir("lazy")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	for root in ([]string{"", W13_ROOT}) {
		h: Host
		w13_host(&h, data, mods)
		if w13_load(t, &h, data, mods, root) {
			before := h.inspect_builds
			for i in 0 ..< 3 {
				testing.expect(t, host_set_view(&h, "status", fmt.tprintf(`{{"active_tab":7,"n":%d}}`, i)), "a view")
				host_update(&h)
			}
			if root == "" {
				testing.expectf(t, h.inspect_builds == 0, "no reader: no snapshot built (%d)", h.inspect_builds)
			} else {
				testing.expectf(t, h.inspect_builds >= before + 3, "a reader: built every update (%d -> %d)", before, h.inspect_builds)
				// what it says reaches Edit UI: a pin shows as the winner
				w13_write(fmt.tprintf("%s/moda/ui/side.lua", mods), MOD_A)
				w13_write(fmt.tprintf("%s/modb/ui/side.lua", mods), MOD_B)
				if w13_load(t, &h, data, mods, root) {
					testing.expect(t, w13_text(&h.profiles[0].tree, "None applies until you choose") != 0, "the conflict shows")
					testing.expect(t, host_set_override_winner(&h, "deckhand.sidebar", "moda"), "pin moda")
					testing.expect(t, w13_text(&h.profiles[0].tree, "Using moda") != 0, "Edit UI shows the pin")
				}
				os.remove_all(fmt.tprintf("%s/moda", mods))
				os.remove_all(fmt.tprintf("%s/modb", mods))
			}
		}
		host_destroy(&h)
	}
}

// A copy whose write fails (a full disk) leaves no half-written file behind: the next Edit a
// copy makes a whole one.
@(test)
w13_user_copy_write_failure :: proc(t: ^testing.T) {
	dir := w13_dir("copyfail")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	os.make_directory(data)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	if !w13_load(t, &h, data, mods, "") do return
	user_copy_fault = true
	path, created, err := host_user_copy(&h, "deckhand.location")
	user_copy_fault = false
	testing.expectf(t, !created && strings.contains(err, "cannot write"), "the write fails: %v %s", created, err)
	testing.expect_value(t, w13_read(path), "<missing>")
	path, created, err = host_user_copy(&h, "deckhand.location")
	testing.expect(t, created && err == "", "the next copy is made")
	testing.expect(t, strings.has_suffix(w13_read(path), w13_read(UI_DIR + "/deckhand/components/location.lua")))
}

// W14 (review_w13_r2 P2): ten mods each shipping a theme with the same explicit id. Every
// duplicate is left out in one trial (batched like a component defined twice), and the load
// never ends on the recovery tree: the bundled UI comes up.
@(test)
w14_duplicate_themes_batch_and_never_recover :: proc(t: ^testing.T) {
	dir := w13_dir("dupthemes")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	src := w13_read(UI_DIR + "/deckhand/themes/graphite.lua")
	src, _ = strings.replace(src, `id = "deckhand.graphite"`, `id = "dup.look"`, 1, context.temp_allocator)
	testing.expect(t, strings.contains(src, `id = "dup.look"`), "the theme's id replaced")
	for i in 0 ..< 10 do w13_write(fmt.tprintf("%s/theme%d/ui/look.lua", mods, i), src)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	if !w13_load(t, &h, data, mods, "") do return
	testing.expect(t, h.cur != nil && !h.profiles[0].recovery, "the bundled UI, never the recovery tree")
	testing.expect_value(t, len(h.excluded), 9)
	testing.expectf(t, h.numbers == 2, "one trial found every duplicate, then the commit: %d", h.numbers)
}

// When the trials run out with the load still failing, every user and mod file is left out and
// the bundled UI loads (host_load never ends on the recovery tree because of untrusted files).
@(test)
w14_host_load_cap_falls_back_to_bundled :: proc(t: ^testing.T) {
	dir := w13_dir("capfallback")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	for i in 0 ..< 3 do w13_write(fmt.tprintf("%s/bad%d/ui/a.lua", mods, i), BROKEN_X)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	pkg := w13_pkg(t, data, mods, "")
	defer package_destroy(&pkg)
	// a trial that blames nothing (as a failure no file can be blamed for would): the first
	// trial's probes are dropped by a fault, so the loop stops with nothing left out
	host_load_blame_fault = true
	ok := host_load(&h, &pkg)
	host_load_blame_fault = false
	testing.expectf(t, ok, "loads: %v", h.diags[:])
	testing.expect(t, h.cur != nil && !h.profiles[0].recovery, "the bundled UI, never the recovery tree")
	for i in 0 ..< 3 do testing.expectf(t, fmt.tprintf("mods/bad%d/a.lua", i) in h.excluded, "bad%d is left out", i)
	host_authoring_check(&h)
}

// has_bundled in the snapshot gates Restore default (a mod-only component in error has none),
// and Edit a copy needs the bundled component standing (not a mod's replacement).
@(test)
w14_edit_ui_gates_restore_and_copy :: proc(t: ^testing.T) {
	dir := w13_dir("gates")
	defer os.remove_all(dir)
	data, mods := fmt.tprintf("%s/data", dir), fmt.tprintf("%s/mods", dir)
	w13_write(fmt.tprintf("%s/modx/ui/panel.lua", mods), MODX)
	w13_write(fmt.tprintf("%s/moda/ui/side.lua", mods), MOD_A)
	h: Host
	defer host_destroy(&h)
	w13_host(&h, data, mods)
	if !w13_load(t, &h, data, mods, W13_ROOT) do return
	host_update(&h)
	snap := inspect_snapshot_json(&h, false)
	testing.expect(t, strings.contains(snap, `"id":"modx.panel","provider":"modx"`), "modx.panel in the snapshot")
	x, _ := w13_comp(&h, "modx.panel")
	s, _ := w13_comp(&h, "deckhand.sidebar")
	testing.expect(t, !x.has_bundled && s.has_bundled, "has_bundled: only for a component with a bundled one")
	testing.expect(t, strings.contains(snap, `"has_bundled":false`) && strings.contains(snap, `"has_bundled":true`), "the snapshot says so")
	tr := &h.profiles[0].tree
	w13_expand(t, &h, "modx.panel")
	testing.expect(t, w13_key(tr, "restore", "comp:modx.panel") == 0, "no Restore default for a mod-only component")
	w13_expand(t, &h, "deckhand.sidebar")
	testing.expect(t, s.provider == "moda" && w13_key(tr, "copy", "comp:deckhand.sidebar") == 0, "no Edit a copy while a mod's replacement stands in")
}
