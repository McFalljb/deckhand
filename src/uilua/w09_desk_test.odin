package uilua

// The Desk (W09: D01 The Bridge, D02 navigation, D03 tabs and panes, D04 the Inspector, D05 IDE,
// notifications and handoff, D13 onboarding) over the bundled package, in both profiles.
// Requirements (Release-Plan §06, Web-and-Phone, W00 §3):
// - every Desk component (root, bridge, sidebar, work, ide, inspector, palette, picker,
//   notifications, handoff, welcome, fleet, usage) makes a tree passing uiir_check, desktop and
//   compact, with no diagnostic;
// - every core action a Desk file names (deck.act) and every one a tree carries is a command of
//   src/core/command_table.odin;
// - all nine tab kinds show in the strip; each pane's active tab is one surface of its kind and a
//   tab is never two interactive surfaces (zoom shows one; Peek is a mirror);
// - the Bridge groups by machine (with its link's status), Dry Dock and project, lists Pinned and
//   Recent, and its filter narrows by every word (toggle-off identity: clearing it restores the list);
// - the Inspector shows Questions (answer by choice or by a draft of its own), Todos, Crew (a row's
//   own actions: panel.action), Background shells, Usage, Context and a mod's inspector.sections
//   panel; the phone's pull-up goes collapsed → peek → expanded and back.

import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

@(private = "file")
W9_VIEWS := [?][2]string {
	{"workspaces", `{"selected":1,"items":[{"id":1,"label":"deckhand","name":"Deckhand","machine":0,"missing":false,"pinned":true},` +
		`{"id":2,"label":"harbor","name":"Harbor","machine":0,"missing":false},{"id":3,"label":"harbor","name":"Harbor","machine":2,"missing":false}],` +
		`"machines":[{"no":2,"name":"buildbox","status":"offline","os":"linux"}],` +
		`"docks":[{"id":"dock1","name":"Review","workspace":1,"project":2,"recipe":"","created_at":1,"last_opened_at":1,"resources":[]}],"dock_recipes":[]}`},
	{"sessions", `{"current":5,"open":[` +
		`{"id":4,"project":1,"title":"Fix the build","home":false,"machine":0,"pinned":true,"shown_at":100},` +
		`{"id":5,"project":1,"title":"Ship it","agent":"claude","harness":"codex","home":false,"machine":0,"shown_at":200,"working":true},` +
		`{"id":6,"project":2,"title":"Dock work","home":false,"machine":0,"waiting":true,"shown_at":150},` +
		`{"id":8,"project":3,"title":"Remote","home":false,"machine":2,"error":true},` +
		`{"id":9,"project":0,"title":"Atlas","home":true}]}`},
	{"status", `{"current_session":5,"active_tab":11,"machine":0,"allowed":{"panel.action":true}}`},
	{"tabs", `{"items":[` +
		`{"id":10,"session":5,"kind":"pi","title":"pi","harness":"pi","agent":"working","pinned":true},` +
		`{"id":11,"session":5,"kind":"shell","title":"zsh"},` +
		`{"id":12,"session":5,"kind":"claude","title":"claude","harness":"claude","permission_mode":"plan","waiting":true},` +
		`{"id":13,"session":5,"kind":"claude","title":"codex","harness":"codex"},` +
		`{"id":14,"session":5,"kind":"claude","title":"agy","harness":"agy"},` +
		`{"id":15,"session":5,"kind":"claude","title":"copilot","harness":"copilot"},` +
		`{"id":16,"session":5,"kind":"editor","title":"main.odin","preview":true,"dirty":true,"doc":4},` +
		`{"id":17,"session":5,"kind":"browser","title":"docs","comments":2},` +
		`{"id":18,"session":5,"kind":"app","title":"game"},` +
		`{"id":19,"session":5,"kind":"markdown","title":"README.md","doc":5},` +
		`{"id":20,"session":5,"kind":"changes","title":"Changes"},` +
		`{"id":21,"session":5,"kind":"atlas_view","title":"Inbox"},` +
		`{"id":30,"session":6,"kind":"shell","title":"zsh"}]}`},
	{"panes", `{"sessions":[{"session":5,"focused":1,"zoomed":0,"active_kind":"shell","panes":[` +
		`{"id":1,"active":11,"kind":"shell","slot":0},{"id":2,"active":12,"kind":"claude","slot":1},{"id":3,"active":16,"kind":"editor","slot":2},{"id":4,"active":17,"kind":"browser","slot":3},` +
		`{"id":5,"active":18,"kind":"app","slot":4},{"id":6,"active":19,"kind":"markdown","slot":5},{"id":7,"active":20,"kind":"changes","slot":6},{"id":8,"active":21,"kind":"atlas_view","slot":7},{"id":9,"active":10,"kind":"pi","slot":8}]}]}`},
	{"agents", `{"items":[` +
		`{"session":5,"tab":10,"fleet_rank":3,"kind":"pi","state":"working","status":"running","waiting":false,"question":true,"unseen":false,"blockers":0,"harness":"pi","model":"opus",` +
		`"action_items":[{"id":"q1","rev":3,"title":"Ship now?","context":"The tests pass.","mode":"single","status":"open","free_text":true,"options":[{"label":"Ship","description":""},{"label":"Wait","description":""}]}],` +
		`"panels":[{"id":"subagents","title":"Crew","rows":[{"id":"w1","text":"Reviewer","title":"","subtitle":"opus","badge":"running","tone":"accent","head":false,"indent":0,` +
		`"actions":[{"id":"pause","label":"Pause","asks":false,"prompt":""},{"id":"stop","label":"Stop","asks":true,"prompt":""},{"id":"reply","label":"Reply","asks":false,"prompt":"Steer the reviewer"}]}]},` +
		`{"id":"todos","title":"Todos","rows":[{"id":"t1","text":"Write tests","title":"","subtitle":"","badge":"done","tone":"success","head":false,"indent":0,"actions":[]},` +
		`{"id":"t2","text":"Ship","title":"","subtitle":"","badge":"","tone":"normal","head":false,"indent":0,"actions":[]}]},` +
		`{"id":"shells","title":"Background","rows":[{"id":"s1","text":"npm test","title":"","subtitle":"","badge":"running","tone":"normal","head":false,"indent":0,"actions":[]}]},` +
		`{"id":"deploy","title":"Deploy","rows":[{"id":"d1","text":"staging","title":"","subtitle":"","badge":"","tone":"normal","head":false,"indent":0,"actions":[]}]}]},` +
		`{"session":5,"tab":12,"fleet_rank":1,"kind":"claude","state":"idle","status":"running","waiting":true,"question":false,"unseen":false,"blockers":0,"harness":"claude","model":"","action_items":[],"panels":[]},` +
		`{"session":6,"tab":30,"fleet_rank":1,"kind":"pi","state":"idle","status":"running","waiting":true,"question":false,"unseen":false,"blockers":0,"harness":"pi","model":"","action_items":[],"panels":[]}]}`},
	{"attention", `{"confirmations":[{"id":7,"summary":"Close tab","class":"tab_close"}],"waiting":2,"unseen":0,"questions":1,"errors":1,"needing_you":2,"session_keys":[5,6,4]}`},
	{"notifications", `{"unread":1,"items":[{"id":3,"kind":"finished","title":"Fix the build","place":"Deckhand","read":false,"session":4,"tab":0}],` +
		`"web":{"listening":true,"devices":1,"viewer":"Pixel","push":"per_browser"}}`},
	{"usage", `{"items":[{"label":"work","source":"claude","plan":"max","status":"ok","limit_hit":false,"failed":false,"windows":1,"credits":"",` +
		`"reading":false,"read_at":1,"bars":[{"name":"","known":true,"used":42,"window_mins":300,"resets_at":1}]}]}`},
	{"docs", `{"items":[{"tab":16,"session":5,"kind":"editor","title":"main.odin","doc":4,"dirty":true,"preview":true,"pinned":false,"name":"main.odin"},` +
		`{"tab":19,"session":5,"kind":"markdown","title":"README.md","doc":5,"dirty":false,"preview":false,"pinned":false,"name":"README.md"}],` +
		`"open":[{"id":4,"name":"main.odin","dirty":true},{"id":5,"name":"README.md","dirty":false},{"id":6,"name":"notes.md","dirty":false}],"recoverable":0}`},
	{"files", `{"filter":"","hide_ignored":false,"roots":1,"checkouts":1,"left_tab":"sessions","checkout_names":["deckhand-wt"]}`},
	{"settings", `{"harnesses":[{"id":"pi","name":"pi","installed":true,"accounts":[]},{"id":"claude","name":"Claude Code","installed":true,"accounts":["default","work"],"chosen":"work"},` +
		`{"id":"codex","name":"Codex","installed":false,"accounts":[]}]}`},
	{"tools", `{"actions":[{"mod":"m1","id":"refresh","title":"Refresh things","subtitle":""}],"project":{"id":1,"label":"Deckhand","harness":"pi"},` +
		`"catalog":{"items":[{"id":"skill:a","here":{"on":true}},{"id":"skill:b","here":{"on":false}}]}}`},
	{"jobs", `{"items":[],"unread":0}`},
	{"client", `{"profile":"desktop","platform":"macos"}`},
}

// Every overlay placed (each one's ui.use), and a mod's Inspector panel.
@(private = "file")
W9_PLACE :: `return ui.component{id = "user.w9_place", slot = "workspace.overlay",
	render = function() return ui.column{key = "all",
		ui.use("deckhand.palette", {key = "palette"}), ui.use("deckhand.picker", {key = "picker"}),
		ui.use("deckhand.notifications", {key = "bell"}), ui.use("deckhand.welcome", {key = "welcome"}),
		ui.use("deckhand.fleet", {key = "fleet"}), ui.use("deckhand.usage", {key = "usage"}),
		ui.use("deckhand.ide", {key = "ide"})} end}`

@(private = "file")
W9_MOD_PANEL :: `return ui.component{id = "user.w9_panel", slot = "inspector.sections", render = function() return ui.text{key = "user.w9_panel", "Deploy status"} end}`

@(private = "file")
W9_FILES := [?]string{"root.lua", "components/bridge.lua", "components/navigation.lua", "components/sidebar.lua", "components/work.lua", "components/ide.lua",
	"components/inspector.lua", "components/palette.lua", "components/picker.lua", "components/notifications.lua",
	"components/handoff.lua", "components/welcome.lua", "components/fleet.lua", "components/usage.lua", "components/jobs.lua", "components/job_sheet.lua"}

@(private = "file")
W9_COMPONENTS := [?]string{"deckhand.bridge", "deckhand.sidebar", "deckhand.work", "deckhand.inspector", "deckhand.handoff",
	"deckhand.palette", "deckhand.picker", "deckhand.notifications", "deckhand.welcome", "deckhand.fleet", "deckhand.usage", "deckhand.ide"}

@(private = "file")
w9_pkg :: proc(t: ^testing.T, extra: ..[2]string) -> Package {
	p: Package
	testing.expect_value(t, package_read_bundled(&p, UI_DIR), "")
	for f in extra do testing.expect_value(t, package_add(&p, f[0], USER_PROVIDER, .User, f[1]), "")
	package_seal(&p)
	return p
}

@(private = "file")
w9_start :: proc(t: ^testing.T, h: ^Host, pkg: ^Package, views: [][2]string) -> bool {
	host_init(h)
	h.view_rev = 1
	for v in views do testing.expect(t, host_set_view(h, v[0], v[1]), v[0])
	ok := host_reload(h, pkg)
	testing.expectf(t, ok, "the package loads: %v", h.diags[:])
	if ok do host_activate(h, PROFILE_COMPACT)
	return ok
}

// The first node with key under (and including) i; 0 if none.
@(private = "file")
w9_under :: proc(t: ^uiir.Tree, i: u32, key: string) -> u32 {
	if i == 0 do return 0
	if uiir.str_get(t, t.nodes[i].key) == key do return i
	for c := t.nodes[i].first_child; c != 0; c = t.nodes[c].next_sibling {
		if f := w9_under(t, c, key); f != 0 do return f
	}
	return 0
}

@(private = "file")
w9_path :: proc(t: ^uiir.Tree, path: ..string) -> u32 {
	i := t.root
	for k in path do i = w9_under(t, i, k)
	return i
}

@(private = "file")
w9_count :: proc(t: ^uiir.Tree, i: u32, key: string) -> int {
	if i == 0 do return 0
	n := uiir.str_get(t, t.nodes[i].key) == key ? 1 : 0
	for c := t.nodes[i].first_child; c != 0; c = t.nodes[c].next_sibling do n += w9_count(t, c, key)
	return n
}

@(private = "file")
w9_texts :: proc(t: ^uiir.Tree, i: u32) -> string {
	b := strings.builder_make(context.temp_allocator)
	walk :: proc(t: ^uiir.Tree, i: u32, b: ^strings.Builder) {
		n := &t.nodes[i]
		for s in ([]uiir.Str{n.text, n.sem.label, n.sem.desc}) {strings.write_string(b, uiir.str_get(t, s)); strings.write_byte(b, '\n')}
		for c := n.first_child; c != 0; c = t.nodes[c].next_sibling do walk(t, c, b)
	}
	if i != 0 do walk(t, i, &b)
	return strings.to_string(b)
}

// Fires event on the node at path; the effects it made (cleared first).
@(private = "file")
w9_fire :: proc(t: ^testing.T, h: ^Host, p: u8, event: string, args: string, path: ..string) -> []Effect {
	host_effects_clear(h)
	tree := &h.profiles[p].tree
	i := w9_path(tree, ..path)
	if !testing.expectf(t, i != 0, "%v is in the tree", path) do return nil
	ok, err := host_event(h, p, tree.nodes[i].id, event, args, tree.generation)
	testing.expectf(t, ok, "%s on %v: %s", event, path, err)
	host_update(h)
	return h.effects[:]
}

@(private = "file")
w9_effect :: proc(effects: []Effect, want: ..string) -> bool {
	for e in effects {
		all := true
		for w in want do if !strings.contains(e.json, w) do all = false
		if all do return true
	}
	return false
}

// The command names of src/core/command_table.odin (`type = "<name>"`).
@(private = "file")
w9_commands :: proc() -> map[string]bool {
	src := #load("../core/command_table.odin", string)
	out := make(map[string]bool, 512, context.temp_allocator)
	rest := src
	for {
		i := strings.index(rest, `{type = "`)
		if i < 0 do break
		rest = rest[i + 9:]
		j := strings.index_byte(rest, '"')
		if j <= 0 do break
		out[rest[:j]] = true
	}
	return out
}

// The commands that only answer with data (who = .Query, and the ones whose does says they
// return data): a button bound to one shows nothing.
@(private = "file")
w9_query_commands :: proc() -> map[string]bool {
	src := #load("../core/command_table.odin", string)
	out := make(map[string]bool, 128, context.temp_allocator)
	for line in strings.split_lines_iterator(&src) {
		i := strings.index(line, `{type = "`)
		if i < 0 do continue
		rest := line[i + 9:]
		j := strings.index_byte(rest, '"')
		if j <= 0 do continue
		// show_file answers data but its point is the tab it opens: an effect, not a query
		if rest[:j] == "show_file" do continue
		if strings.contains(line, "who = .Query") || strings.contains(line, "; data {") || strings.contains(line, ": data {") || strings.contains(line, "data.comments") do out[rest[:j]] = true
	}
	return out
}

// Every core action a tree carries is a command.
@(private = "file")
w9_tree_actions_known :: proc(t: ^testing.T, tree: ^uiir.Tree, cmds: map[string]bool, what: string) -> int {
	n := 0
	for a in tree.actions[1:] {
		if a.id.len == 0 || a.kind != 0 do continue // cleared, or an intent
		id := uiir.str_get(tree, a.id)
		testing.expectf(t, cmds[id], "%s: the tree's action %q is a command", what, id)
		n += 1
	}
	return n
}

// Interactive surfaces per view: never two.
@(private = "file")
w9_one_interactive :: proc(t: ^testing.T, tree: ^uiir.Tree, what: string) -> (interactive, mirrors: int) {
	seen := make(map[[2]u64]bool, 16, context.temp_allocator)
	for n in tree.nodes[1:] {
		if n.kind != .Surface do continue
		if .Mirror in n.flags {mirrors += 1; continue}
		v := [2]u64{u64(n.surface.view_kind), n.surface.view}
		testing.expectf(t, !seen[v], "%s: view %v has one interactive surface", what, v)
		seen[v] = true
		interactive += 1
	}
	return
}

// Every Desk component makes a valid tree in both profiles; every action is a command.
@(test)
w09_desk_components_compose :: proc(t: ^testing.T) {
	pkg := w9_pkg(t, {"user/components/w9_place.lua", W9_PLACE}, {"user/components/w9_panel.lua", W9_MOD_PANEL})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w9_start(t, &h, &pkg, W9_VIEWS[:]) do return
	cmds := w9_commands()
	host_set_view(&h, "status", `{"current_session":5}`)
	host_update(&h)
	testing.expect(t, len(cmds) > 300 && cmds["focus_tab"] && cmds["panel.action"], "the command table reads")
	acts := 0
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		tree := &h.profiles[p].tree
		what := uiir.PROFILE_NAMES[p]
		testing.expect_value(t, uiir.uiir_check(tree), "")
		if p == PROFILE_DESKTOP {
			for c in W9_COMPONENTS do testing.expectf(t, w9_under(tree, tree.root, c) != 0, "%s: %s is placed", what, c)
			testing.expectf(t, w9_under(tree, tree.root, "user.w9_panel") != 0, "%s: a mod's inspector.sections panel", what)
		} else {
			testing.expect(t, w9_under(tree, tree.root, "deckhand.compact_home") != 0, "compact: compact_home is placed when no tab is active")
		}
		acts += w9_tree_actions_known(t, tree, cmds, what)
		w9_one_interactive(t, tree, what)
	}
	// Active compact session mounts the M1 full-bleed session_head + PTY canvas with known actions.
	host_set_view(&h, "status", `{"current_session":5,"active_tab":11}`)
	host_update(&h)
	{
		ct := &h.profiles[PROFILE_COMPACT].tree
		testing.expect_value(t, uiir.uiir_check(ct), "")
		testing.expect(t, w9_under(ct, ct.root, "session_head") != 0 && w9_under(ct, ct.root, "deckhand.compact_home") == 0, "compact: active session mounts session_head")
		acts += w9_tree_actions_known(t, ct, cmds, "compact-session")
		w9_one_interactive(t, ct, "compact-session")
	}
	testing.expect(t, acts > 40, "the trees carry core actions")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
	// every deck.act name in the Desk's files
	named := 0
	for f in W9_FILES {
		src := ""
		for x in pkg.files do if x.path == fmt.tprintf("deckhand/%s", f) do src = x.source
		testing.expectf(t, src != "", "%s is in the package", f)
		rest := src
		for {
			i := strings.index(rest, `deck.act("`)
			if i < 0 do break
			rest = rest[i + 10:]
			j := strings.index_byte(rest, '"')
			if j <= 0 do break
			testing.expectf(t, cmds[rest[:j]], "%s: deck.act(%q) is a command", f, rest[:j])
			named += 1
		}
	}
	testing.expect(t, named > 50, "the files name their actions")
	// Queries need an actual consumer. A private window reply may be opened
	// from a different component (Quick switch → New app tab in Work).
	queries := w9_query_commands()
	// Browsers only get outcomes on the private web_result allowlist, not
	// everything consumed through window.last_result on the Mac.
	_, _, results := strings.partition(#load("../core/window_link.odin", string), "link_web_result :: proc")
	web_results, _, _ := strings.partition(results, `case "rescan"`)
	consumed := make(map[string]bool, context.temp_allocator)
	for x in pkg.files do if strings.contains(x.source, "last_result") {
		for id in queries do if strings.contains(x.source, fmt.tprintf(`.command == "%s"`, id)) do consumed[id] = true
	}
	testing.expect(t, consumed["app_declared"] && !consumed["list_worktrees"])
	testing.expect(t, queries["list_worktrees"] && queries["find_files"] && queries["browser_comments"], "the query commands read")
	for f in W9_FILES {
		src := ""
		for x in pkg.files do if x.path == fmt.tprintf("deckhand/%s", f) do src = x.source
		rest := src
		for {
			i := strings.index(rest, `deck.act("`)
			if i < 0 do break
			rest = rest[i + 10:]
			j := strings.index_byte(rest, '"')
			if j <= 0 do break
			id := rest[:j]
			if !queries[id] do continue
			testing.expectf(t, consumed[id], "%s: deck.act(%q) is a query: its reply never reaches Lua", f, id)
			// app_declared is Mac-only: browsers type a command instead.
			if id != "app_declared" do testing.expectf(t, strings.contains(web_results, fmt.tprintf(`"%s"`, id)), "%s: %s is not mirrored to web_result", f, id)
		}
	}
	// the empty desk (no view at all): every component still composes, the welcome shows
	h2: Host
	defer host_destroy(&h2)
	if !w9_start(t, &h2, &pkg, {}) do return
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		tree := &h2.profiles[p].tree
		testing.expect_value(t, uiir.uiir_check(tree), "")
		if p == PROFILE_DESKTOP {
			testing.expect(t, w9_path(tree, "no_session", "deckhand.welcome") != 0, "the welcome in place of a session")
			for k in ([]string{"strip_empty", "section:usage", "state"}) do testing.expect(t, w9_path(tree, k) == 0, k)
			for k in ([]string{"new", "open_folder", "new_chat", "docks"}) do testing.expect(t, w9_path(tree, "deckhand.welcome", k) == 0, k)
			e := w9_fire(t, &h2, p, "press", "", "deckhand.welcome", "actions", "folder")
			testing.expect(t, w9_effect(e, `"widget":"picker:add_project"`), "no projects: offer Add project")
		} else {
			testing.expect(t, w9_path(tree, "deckhand.compact_home") != 0, "compact home in place of a session on phone")
		}
		// New… opens the chooser, never the native browser directly.
		host_set_view(&h2, "status", `{"focus_widget":"picker","focus_target":"new"}`)
		host_update(&h2)
		folder := tree.nodes[w9_path(tree, "new_menu", "folder")]
		testing.expect_value(t, uiir.str_get(tree, folder.sem.label), "Open in IDE…")
		testing.expect(t, .Disabled not_in folder.flags)
		e := w9_fire(t, &h2, p, "press", "", "new_menu", "folder")
		testing.expect(t, w9_effect(e, `"action":"set_focus"`, `"widget":"picker:open_folder"`))
		e = w9_fire(t, &h2, p, "press", "", "new_menu", "current")
		testing.expect(t, w9_effect(e, `"widget":"picker:new_session"`), "no projects: reveal the project route without launching")
		host_set_view(&h2, "status", `{}`)
		host_update(&h2)
	}
}

// The Bridge and the shortcuts share the same focus-owned overlays. The test
// host records the command; feed back the status the core would publish.
@(private = "file")
w9_focus :: proc(h: ^Host, widget: string) {
	h.view_rev += 1
	host_set_view(h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":11,"machine":0,"focus_widget":%q}}`, widget))
	host_update(h)
}

// Finder payloads belong to the local window. The Bridge adds only folders, the
// Inspector does nothing, and a paste goes to the hit pane, not the focused one.
@(test)
w09_finder_drops :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w9_start(t, &h, &pkg, W9_VIEWS[:]) do return
	tree := &h.profiles[PROFILE_DESKTOP].tree
	drop :: proc(t: ^testing.T, h: ^Host, key, payload: string) -> []Effect {
		tree := &h.profiles[PROFILE_DESKTOP].tree
		// The work bar also has an Inspector button; target the rail itself.
		id: uiir.Node_Id
		for n in tree.nodes do if (n.kind == .Slot || n.kind == .Surface) && uiir.str_get(tree, n.key) == key do id = n.id
		host_effects_clear(h)
		ok, err := host_event(h, PROFILE_DESKTOP, id, "drop", payload, tree.generation)
		testing.expectf(t, (ok || err == "not a current drag") && len(h.effects) == 0, "%s refuses client paths: %s", key, err)
		ok, err = host_event(h, PROFILE_DESKTOP, id, "drop", "", tree.generation, payload)
		testing.expectf(t, ok, "local drop on %s: %s", key, err)
		host_update(h)
		return h.effects[:]
	}
	folders := `{"folders":["/one","/two"]}`
	testing.expect_value(t, len(drop(t, &h, "inspector", folders)), 0)
	testing.expect_value(t, len(drop(t, &h, "navigator", `{"file":"/one.txt"}`)), 0)
	e := drop(t, &h, "navigator", folders)
	if testing.expect_value(t, len(e), 2) {
		testing.expect(t, w9_effect(e[:1], `"action":"add_project"`, `"cwd":"/one"`))
		testing.expect(t, w9_effect(e[1:], `"action":"add_project"`, `"cwd":"/two"`))
	}
	paste := `{"text":"'/one' '/two' "}`
	e = drop(t, &h, "pane:2", paste)
	testing.expect(t, len(e) == 1 && w9_effect(e, `"action":"send_text"`, `"tab_id":12`, `"generated":true`, `"text":"'/one' '/two' "`))
	id, gen := tree.nodes[w9_path(tree, "pane:2")].id, tree.generation
	h.view_rev += 1
	host_set_view(&h, "status", `{"current_session":5,"active_tab":11,"left_tab":"files"}`)
	host_update(&h)
	host_effects_clear(&h)
	ok, _ := host_event(&h, PROFILE_DESKTOP, id, "drop", "", gen, paste)
	testing.expect(t, !ok && len(h.effects) == 0, "no paste into a terminal behind the IDE")
	host_set_view(&h, "status", W9_VIEWS[2][1])
	delete(h.platform)
	h.platform = strings.clone("web")
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	for n in tree.nodes do if n.kind == .Slot || n.kind == .Surface {
		if n.kind == .Slot do testing.expect(t, n.events[.Drop] == 0, uiir.str_get(tree, n.key))
		if ref := n.events[.Drop]; ref != 0 do testing.expect(t, !strings.contains(uiir.str_get(tree, tree.actions[ref].args_json), `"accept_files":true`), "no Finder paths on web")
	}
}

// All nine tab kinds in the strip; one surface per pane of the right kind; zoom shows one; Peek
// is a mirror; the Markdown, preview and browser tools act on their tab.
@(test)
w09_tabs_and_panes :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w9_start(t, &h, &pkg, W9_VIEWS[:]) do return
	tree := &h.profiles[PROFILE_DESKTOP].tree
	strip := w9_path(tree, "deckhand.work", "tabs")
	for id in 10 ..= 21 do testing.expectf(t, (w9_under(tree, strip, fmt.tprintf("tab:%d", id)) != 0) == (id != 16 && id != 19 && id != 20), "Session strip membership of tab %d", id)
	texts := w9_texts(tree, strip)
	for want in ([]string{"pi", "Claude Code", "Codex", "Antigravity", "Copilot", "Browser", "App", "Atlas", "Shell", "plan", "2 comments", "Waiting"}) {
		testing.expectf(t, strings.contains(texts, want), "the strip says %q", want)
	}
	testing.expect(t, .Selected in tree.nodes[w9_under(tree, strip, "tab:11")].flags, "the focused tab is active")
	// the panes: one surface each, of its tab's kind; the focused terminal keyed "terminal"
	want := make(map[u64]uiir.Surface_Kind, 16, context.temp_allocator)
	for x in ([]struct{tab: u64, k: uiir.Surface_Kind}{{11, .Terminal}, {12, .Terminal}, {16, .Editor}, {17, .Browser}, {18, .App}, {19, .Markdown}, {20, .Diff}, {10, .Terminal}}) do want[x.tab] = x.k
	panes := w9_path(tree, "panes")
	testing.expect(t, panes != 0 && tree.nodes[panes].kind == .Split, "a split")
	got := 0
	for c := tree.nodes[panes].first_child; c != 0; c = tree.nodes[c].next_sibling {
		n := tree.nodes[c]
		if n.kind != .Surface do continue
		got += 1
		testing.expectf(t, want[n.surface.view] == n.surface.kind && .Mirror not_in n.flags, "tab %d: an interactive %v surface (%v)", n.surface.view, want[n.surface.view], n.surface.kind)
	}
	testing.expect_value(t, got, 8) // the Atlas view tab draws itself: a note, no surface
	term := tree.nodes[w9_path(tree, "terminal")]
	testing.expect(t, term.kind == .Surface && term.surface.view == 11, "the focused terminal")
	interactive, _ := w9_one_interactive(t, tree, "split")
	testing.expect_value(t, interactive, 8)
	// zoom: one surface (the focused tab's), toggle-off identity on unzoom
	h.view_rev += 1
	zoomed, _ := strings.replace(W9_VIEWS[4][1], `"zoomed":0`, `"zoomed":1`, 1, context.temp_allocator)
	host_set_view(&h, "panes", zoomed)
	host_update(&h)
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.uiir_check(tree), "")
	interactive, _ = w9_one_interactive(t, tree, "zoomed")
	testing.expect_value(t, interactive, 1)
	testing.expect(t, w9_path(tree, "panes") == 0 && w9_path(tree, "terminal") != 0, "zoomed: the focused pane alone")
	host_set_view(&h, "panes", W9_VIEWS[4][1])
	host_update(&h)
	interactive, _ = w9_one_interactive(t, tree, "unzoomed")
	testing.expect_value(t, interactive, 8)
	// Peek a waiting tab that is on screen: a mirror, never a second interactive surface
	w9_fire(t, &h, PROFILE_DESKTOP, "context", "", "deckhand.bridge", "open:picker")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.bridge", "open:fleet")
	w9_focus(&h, "fleet")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.fleet", "agent:12", "peek")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.uiir_check(tree), "")
	peek := tree.nodes[w9_path(tree, "deckhand.fleet", "peek_view")]
	testing.expect(t, peek.kind == .Surface && .Mirror in peek.flags && peek.surface.view == 12, "Peek mirrors tab 12")
	_, mirrors := w9_one_interactive(t, tree, "peek")
	testing.expect_value(t, mirrors, 1)
	// Peek a waiting tab no pane shows (another session's): still a mirror (W09 round 2: an
	// interactive Peek would fit the agent's PTY to the Peek box and take its keys)
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.fleet", "agent:30", "peek")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.uiir_check(tree), "")
	peek = tree.nodes[w9_path(tree, "deckhand.fleet", "peek_view")]
	testing.expect(t, peek.kind == .Surface && .Mirror in peek.flags && peek.surface.view == 30, "Peek mirrors tab 30")
	interactive, mirrors = w9_one_interactive(t, tree, "peek elsewhere")
	testing.expect(t, interactive == 8 && mirrors == 1, "no more interactive surfaces, one mirror")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.fleet", "agent:30", "peek") // hide
	// the focused tab's tools: each acts on its tab
	for c in ([][3]string{{"16", "keep", `"action":"keep_tab","args":{"tab_id":16}`}, {"17", "comments", `"action":"comments_send_now","args":{"session":5,"tab_id":17}`},
		{"19", "source", `"action":"markdown_view","args":{"source":true,"tab_id":19}`}}) {
		h.view_rev += 1
		file := c[1] != "comments"
		host_set_view(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":%s,"machine":0,"left_tab":%q}}`, c[0], file ? "files" : "sessions"))
		host_update(&h)
		event := c[1] == "source" ? "toggle" : "press"
		eff := w9_fire(t, &h, PROFILE_DESKTOP, event, "", file ? "deckhand.ide" : "deckhand.work", file ? "doc_bar" : "tab_tools", c[1])
		testing.expectf(t, w9_effect(eff, c[2]), "%s: %v", c[1], eff)
	}
	// the core's layout tree: pane 1 | (pane 2 over pane 3), each split with its own ratio key and share
	h.view_rev += 1
	host_set_view(&h, "status", W9_VIEWS[2][1])
	host_set_view(&h, "panes", `{"sessions":[{"session":5,"focused":1,"zoomed":0,"active_kind":"shell","panes":[{"id":1,"active":11,"kind":"shell","slot":0},{"id":2,"active":12,"kind":"claude","slot":1},{"id":3,"active":16,"kind":"editor","slot":2}],` +
		`"layout":{"split":50,"dir":"right","per_mille":600,"a":{"pane":1},"b":{"split":51,"dir":"down","per_mille":300,"a":{"pane":2},"b":{"pane":3}}}}]}`)
	host_update(&h)
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.uiir_check(tree), "")
	top := w9_path(tree, "panes")
	inner := w9_path(tree, "panes", "split:51")
	testing.expect(t, top != 0 && tree.nodes[top].kind == .Split && tree.nodes[top].layout.dir == .Row, "the outer split: side by side")
	testing.expect(t, inner != 0 && tree.nodes[inner].kind == .Split && tree.nodes[inner].layout.dir == .Column && tree.nodes[inner].parent == top, "the inner split: stacked, inside the outer")
	if top != 0 && inner != 0 {
		testing.expect(t, tree.nodes[top].layout.split_ratio_key != 0 && tree.nodes[top].layout.split_ratio_key != tree.nodes[inner].layout.split_ratio_key, "each split its own ratio key")
		a := tree.nodes[tree.nodes[top].first_child]
		testing.expect(t, a.kind == .Surface && a.surface.view == 11 && abs(a.layout.w.v - 0.6) < 0.001, "pane 1: 60%")
		testing.expect(t, abs(tree.nodes[inner].layout.h.v - 0.4) < 0.001, "the inner split: 40%")
		b := tree.nodes[tree.nodes[inner].first_child]
		c := tree.nodes[b.next_sibling]
		testing.expect(t, b.surface.view == 12 && c.surface.view == 16 && abs(b.layout.h.v - 0.3) < 0.001 && abs(c.layout.h.v - 0.7) < 0.001, "pane 2 over pane 3: 30/70")
	}
	interactive, _ = w9_one_interactive(t, tree, "layout")
	testing.expect_value(t, interactive, 3)
	// stacked at the top: a vertical split
	host_set_view(&h, "panes", `{"sessions":[{"session":5,"focused":1,"zoomed":0,"active_kind":"shell","panes":[{"id":1,"active":11,"kind":"shell","slot":0},{"id":2,"active":12,"kind":"claude","slot":1}],` +
		`"layout":{"split":52,"dir":"down","per_mille":500,"a":{"pane":1},"b":{"pane":2}}}]}`)
	host_update(&h)
	tree = &h.profiles[PROFILE_DESKTOP].tree
	top = w9_path(tree, "panes")
	testing.expect(t, top != 0 && tree.nodes[top].layout.dir == .Column, "down: stacked")
	host_set_view(&h, "panes", W9_VIEWS[4][1])
	host_update(&h)
	// split and new tabs
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.work", "pane_actions")
	eff := w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "pane_menu", "split_right")
	testing.expect(t, w9_effect(eff, `"action":"split_pane","args":{"direction":"right"}`), "split right")
	// compact: one visible tab
	host_update(&h)
	ct := &h.profiles[PROFILE_COMPACT].tree
	testing.expect_value(t, uiir.uiir_check(ct), "")
	interactive, _ = w9_one_interactive(t, ct, "compact")
	testing.expect_value(t, interactive, 1)
	// the IDE mode: the document as the core's editor (tab view), beside the tabs' surfaces
	// the IDE mode is the layout's left tab "files": the press asks the core, the view follows
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.work", "mode:ide")
	testing.expectf(t, w9_effect(eff, `"action":"set_left_tab","args":{"keep_layout":true,"tab":"files"}`), "the IDE mode sets the left tab, a hidden navigator kept hidden: %v", eff)
	host_set_view(&h, "files", `{"filter":"","hide_ignored":false,"roots":1,"checkouts":1,"left_tab":"files","checkout_names":["deckhand-wt"],"entries":[]}`)
	host_update(&h)
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.ide", "tabs", "tab:16")
	testing.expect(t, w9_effect(eff, `"action":"focus_tab","args":{"tab_id":16}`))
	host_set_view(&h, "status", `{"current_session":5,"active_tab":16,"left_tab":"files"}`)
	host_update(&h)
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.uiir_check(tree), "")
	ed := tree.nodes[w9_path(tree, "deckhand.ide", "editor")]
	testing.expect(t, ed.kind == .Surface && ed.surface.kind == .Editor && ed.surface.view == 16 && ed.surface.view_kind == 1, "tab:16 in the core's editor")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, tree.nodes[w9_path(tree, "deckhand.ide", "filter")].events[.Submit] == 0, "an empty query: no submit")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"todo"}`, "deckhand.ide", "filter")
	testing.expectf(t, w9_effect(eff, `"action":"set_files_filter","args":{"text":"todo"}`), "project find filters the Files tree: %v", eff)
	host_set_view(&h, "files", `{"filter":"todo","root":"/p","visible":[{"path":"/p/TODO.md","name":"TODO.md"},{"path":"/p/todo.txt","name":"todo.txt"}]}`)
	host_update(&h)
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "submit", "", "deckhand.ide", "filter")
	testing.expect(t, w9_effect(eff, `"action":"explorer_filter_submit"`, `"text":"todo"`), "Enter submits the project query for the first match")
	testing.expect(t, w9_path(tree, "deckhand.ide", "show_files") == 0 && w9_path(tree, "deckhand.ide", "worktrees") == 0, "no dead Show in Files / Worktrees")
	testing.expect_value(t, len(h.diags), 0)
}

// The desktop link strip must only recompose when the rail crosses the height boundary.
@(test)
bridge_height :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	hs: Headless
	headless_init(&hs)
	defer headless_destroy(&hs)
	h := &hs.host
	h.view_rev = 1
	for v in W9_VIEWS do testing.expect(t, host_set_view(h, v[0], v[1]), v[0])
	if !testing.expectf(t, host_reload(h, &pkg), "%v", h.diags[:]) do return
	host_activate(h, PROFILE_COMPACT)
	for height, i in ([]int{900, 850, 849, 600, 480, 900}) {
		prior := host_renders(h, PROFILE_DESKTOP, "deckhand.navigation")
		phone := host_renders(h, PROFILE_COMPACT, "deckhand.navigation")
		testing.expect(t, headless_handle(&hs, fmt.tprintf(`{{"type":"ui.subscribe","client":"one","profile":"desktop","viewport":{{"w":1200,"h":%d}}}}`, height)))
		tr := &h.profiles[PROFILE_DESKTOP].tree
		strip := w9_path(tr, "deckhand.navigation")
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
		for key in ([]string{"tools", "library"}) do testing.expect_value(t, w9_under(tr, strip, key), 0)
		open := w9_under(tr, strip, "open:folder")
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[open].sem.label), "Open in IDE")
		if height < 850 {
			for key in ([]string{"open_docks", "open:projects", "open:chats", "open:folder", "jobs", "settings"}) {
				link := w9_under(tr, strip, key)
				n := tr.nodes[link]
				testing.expect(t, n.sem.label.len > 0 && w9_under(tr, link, "tip") != 0 && n.events[.Press] != 0, key)
			}
		}
		testing.expect_value(t, host_renders(h, PROFILE_DESKTOP, "deckhand.navigation") > prior, i == 2 || i == 5)
		testing.expect_value(t, host_renders(h, PROFILE_COMPACT, "deckhand.navigation"), phone)
	}
}

// A transient Inspector never overwrites the saved rail choice on either desktop host.
@(test)
desk_inspector_sheet :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	for local in ([]bool{true, false}) {
		h: Host
		defer host_destroy(&h)
		if !w9_start(t, &h, &pkg, W9_VIEWS[:]) do return
		h.local_window = local
		tr := &h.profiles[PROFILE_DESKTOP].tree
		for open in ([]bool{true, false}) {
			h.view_rev += 1
			host_set_view(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":11,"right_open":%v}}`, open))
			for width in ([]int{1440, 1024, 900, 1440}) {
				host_set_width(&h, width)
				host_update(&h)
				testing.expect_value(t, w9_path(tr, "rail:right") != 0, width == 1440 && open)
				testing.expect(t, w9_path(tr, "deckhand.navigation", "folder") == 0 && w9_path(tr, "navigator", "open:new_chat") == 0)
				filters := w9_path(tr, "deckhand.sidebar", "filters")
				testing.expect(t, w9_under(tr, filters, "filters_more") != 0, "one filter control")
				for key in ([]string{"open:picker", "atlas"}) {
					i := w9_path(tr, "deckhand.bridge", key)
					testing.expect(t, tr.nodes[i].sem.label.len > 0 && (width == 1440 || w9_under(tr, i, "tip") != 0))
				}
				// Every filter is one press away at every width.
				w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "filters_more")
				filters = w9_path(tr, "filter_menu")
				for key in ([]string{"view:all", "view:attention", "view:working", "view:waiting", "view:pinned"}) do testing.expect(t, w9_under(tr, filters, key) != 0, key)
				w9_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "filter_menu")
				if width == 1440 {
					// Show Inspector only reveals: while the Inspector is shown there is none to press.
					if open do testing.expect_value(t, w9_path(tr, "work", "show_inspector"), 0)
					else do testing.expect(t, w9_effect(w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "work", "show_inspector"), `"action":"set_layout"`, `"right_open":true`))
					continue
				}
				e := w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "work", "show_inspector")
				testing.expect(t, len(e) == 1 && w9_effect(e, `"action":"set_focus"`, `"widget":"inspector"`))
				saved := strings.clone(h.views["status"].json, context.temp_allocator)
				w9_focus(&h, "inspector")
				testing.expect(t, w9_path(tr, "inspector_sheet", "deckhand.inspector") != 0 && w9_count(tr, tr.root, "deckhand.inspector") == 1)
				testing.expect_value(t, w9_path(tr, "inspector_sheet", "hide_inspector"), 0)
				e = w9_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "inspector_sheet")
				testing.expect(t, len(e) == 1 && w9_effect(e, `"action":"set_focus"`, `"widget":""`))
				h.view_rev += 1
				host_set_view(&h, "status", saved)
				host_update(&h)
				testing.expect_value(t, w9_path(tr, "inspector_sheet"), 0)
			}
		}
	}
}

// The Bridge: machine headers, Dry Dock and project groups, Pinned and Recent, the filter.
@(test)
w09_bridge_navigates :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w9_start(t, &h, &pkg, W9_VIEWS[:]) do return
	tree := &h.profiles[PROFILE_DESKTOP].tree
	sb := w9_path(tree, "deckhand.sidebar", "sessions")
	for k in ([]string{"pinned", "recent", "machine:0", "machine:2"}) do testing.expectf(t, w9_under(tree, sb, k) != 0, "%s", k)
	testing.expect(t, w9_path(tree, "deckhand.sidebar", "machine:0", "group:project:1", "session:5") != 0, "this Mac › Deckhand › Ship it")
	testing.expect(t, strings.contains(w9_texts(tree, w9_path(tree, "deckhand.sidebar", "recent", "session:6")), "Dry Dock · Review"), "Recent retains its Dry Dock")
	scroll := w9_path(tree, "deckhand.sidebar", "session_scroll")
	testing.expect(t, tree.nodes[scroll].kind == .Scroll && w9_under(tree, scroll, "sessions") != 0)
	selected := w9_under(tree, sb, "session:5")
	testing.expect_value(t, uiir.str_get(tree, tree.nodes[selected].icon), "harness_codex")
	testing.expect(t, .Selected in tree.nodes[selected].flags && w9_under(tree, sb, "machine_project:1") == 0, "only the session appears, not a second project list")
	remote := w9_path(tree, "deckhand.sidebar", "machine:2")
	testing.expect_value(t, uiir.str_get(tree, tree.nodes[w9_path(tree, "deckhand.sidebar", "session:8", "status")].icon), "mark_offline")
	testing.expect(t, w9_under(tree, remote, "session:8") != 0 && strings.contains(w9_texts(tree, remote), "Offline"), "buildbox's session under its header, with the link's status")
	testing.expect(t, w9_path(tree, "deckhand.sidebar", "pinned", "session:4") != 0, "Pinned")
	recent := w9_path(tree, "deckhand.sidebar", "recent")
	testing.expect(t, w9_under(tree, recent, "session:6") != 0 && w9_under(tree, recent, "session:5") == 0, "Recent: not the current one")
	testing.expect(t, w9_count(tree, sb, "session:9") == 0, "Atlas's home session is not listed")
	testing.expect(t, w9_path(tree, "deckhand.sidebar", "recent", "session:6", "status") != 0, "list row retains its status")
	// The row's explanation lives in its ⋯ menu now, not a tooltip.
	testing.expect(t, w9_path(tree, "deckhand.sidebar", "recent", "session:6", "info") == 0, "list row has no tooltip")
	row8 := w9_texts(tree, w9_path(tree, "deckhand.sidebar", "machine:2", "session:8"))
	testing.expect(t, strings.contains(row8, "Error"), "the error mark")
	testing.expect(t, strings.contains(w9_texts(tree, w9_path(tree, "deckhand.sidebar", "recent", "session:6")), "Waiting"), "the waiting mark")
	before := w9_count(tree, sb, "session:5") + w9_count(tree, sb, "session:4") + w9_count(tree, sb, "session:6") + w9_count(tree, sb, "session:8")
	testing.expect(t, before == 4, "one visible row per open session across Pinned, Recent and machines")
	// the filter: every word
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"SHIP deckhand"}`, "deckhand.sidebar", "filter")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	sb = w9_path(tree, "deckhand.sidebar", "sessions")
	testing.expect(t, w9_count(tree, sb, "session:5") == 1 && w9_count(tree, sb, "session:4") == 0 && w9_count(tree, sb, "session:6") == 0, "only matching sessions, even if others wait")
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"buildbox"}`, "deckhand.sidebar", "filter")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, w9_count(tree, w9_path(tree, "deckhand.sidebar", "sessions"), "session:8") == 1, "by machine name")
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"zzz"}`, "deckhand.sidebar", "filter")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	for k in ([]string{"session:6", "session:8", "machine:0", "machine:2", "add_machine"}) do testing.expect(t, w9_path(tree, "deckhand.sidebar", k) == 0, k)
	testing.expect(t, w9_path(tree, "deckhand.sidebar", "no_match", "clear") != 0 && w9_path(tree, "deckhand.bridge", "next") != 0, "empty results preserve Next and a way to clear")
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":""}`, "deckhand.sidebar", "filter")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	sb = w9_path(tree, "deckhand.sidebar", "sessions")
	testing.expect_value(t, w9_count(tree, sb, "session:5") + w9_count(tree, sb, "session:4") + w9_count(tree, sb, "session:6") + w9_count(tree, sb, "session:8"), before)
	// a row opens its session; the remote machine's menu waits for a choice
	eff := w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.sidebar", "machine:0", "group:project:1", "session:5")
	testing.expect(t, w9_effect(eff, `"action":"focus_session","args":{"reopen":true,"session":5}`), "explicit row reopens")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "context", "", "deckhand.sidebar", "machine:2")
	testing.expect_value(t, len(eff), 0)
	for k in ([]string{"connect", "login", "page", "remove"}) do testing.expect(t, w9_path(tree, "machine_menu", k) != 0, k)
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.sidebar", "machine_menu", "connect")
	testing.expect(t, w9_effect(eff, `"action":"machine_connect","args":{"no":2}`), "machine_connect")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.sidebar", "machine:0", "machine_more")
	testing.expect(t, w9_path(tree, "machine_menu", "settings") != 0)
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "machine_menu", "add")
	testing.expect(t, w9_effect(eff, `"widget":"settings:machine_add"`) && !w9_effect(eff, `"action":"machine_add"`), "open the Settings field without adding a machine")
	// A machine's own number (not its position) targets its folder and page.
	// Being online alone does not imply an older core supports adding folders.
	online, _ := strings.replace_all(W9_VIEWS[0][1], `"offline"`, `"online"`, context.temp_allocator)
	h.view_rev += 1
	host_set_view(&h, "workspaces", online)
	host_update(&h)
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.sidebar", "machine:2", "machine_more")
	testing.expect(t, w9_path(tree, "machine_menu", "folder") == 0, "no Add folder on older cores")
	capable, _ := strings.replace_all(online, `"online"`, `"online","hub_add_project":true`, context.temp_allocator)
	h.view_rev += 1
	host_set_view(&h, "workspaces", capable)
	host_update(&h)
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "machine_menu", "folder")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "submit", `{"value":"~/app"}`, "deckhand.sidebar", "folder", "path")
	testing.expectf(t, w9_effect(eff, `"action":"add_project","args":{"cwd":"~/app","machine":2}`), "add folder: %v", eff)
	w9_fire(t, &h, PROFILE_DESKTOP, "context", "", "deckhand.sidebar", "machine:2")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "machine_menu", "page")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "submit", `{"value":"3000/docs"}`, "deckhand.sidebar", "page", "port")
	testing.expectf(t, w9_effect(eff, `"action":"machine_open_page","args":{"no":2,"path":"/docs","port":3000}`), "open page: %v", eff)
	// the header: counts, Next and the quick actions
	tree = &h.profiles[PROFILE_DESKTOP].tree
	w9_fire(t, &h, PROFILE_DESKTOP, "context", "", "deckhand.bridge", "open:picker")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	for key in ([]string{"open:dock", "folder"}) do testing.expect(t, w9_path(tree, "bridge_menu", key) == 0)
	for word in ([]string{"2 waiting", "1 approval", "1 question", "1 error", "1 unread"}) do testing.expect(t, strings.contains(w9_texts(tree, w9_path(tree, "deckhand.bridge", "counts")), word), word)
	for c in ([][2]string{{"next", `"action":"next_needing_you"`}, {"deck", `"action":"show_no_session"`}, {"atlas", `"action":"set_home","args":{"open":true}`}, {"settings", `"widget":"settings"`}}) {
		eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "navigator", c[0])
		testing.expectf(t, w9_effect(eff, c[1]), "%s: %v", c[0], eff)
	}
	host_set_view(&h, "status", `{"current_session":5}`)
	host_update(&h)
	host_set_view(&h, "attention", `{"unseen":1,"needing_you":0}`)
	host_update(&h)
	testing.expect(t, w9_path(&h.profiles[PROFILE_DESKTOP].tree, "deckhand.bridge", "next") == 0, "an offline unseen tab alone is not a destination")
	testing.expect_value(t, uiir.uiir_check(&h.profiles[PROFILE_COMPACT].tree), "")
	testing.expect(t, w9_path(&h.profiles[PROFILE_COMPACT].tree, "deckhand.compact_home") != 0, "compact home owns no-tab sessions view")
	host_set_view(&h, "attention", `{"unseen":1,"needing_you":1}`)
	host_set_view(&h, "sessions", `{"open":[{"id":4,"done":true},{"id":5,"working":true,"question":true}]}`)
	host_set_view(&h, "tabs", `{"items":[{"id":11,"session":5,"kind":"shell","done":true,"unseen":true}]}`)
	host_update(&h)
	{
		tr := &h.profiles[PROFILE_DESKTOP].tree
		testing.expect(t, w9_path(tr, "deckhand.bridge", "next") != 0, "unseen alone is a Next destination")
		testing.expect(t, w9_path(tr, "deckhand.bridge", "search") != 0, "visible Quick switch")
		testing.expect(t, strings.contains(w9_texts(tr, w9_path(tr, "deckhand.work", "tab:11")), "Finished"), "finished tab")
		testing.expect(t, strings.contains(w9_texts(tr, w9_path(tr, "deckhand.sidebar", "session:4")), "Finished"), "finished row")
		testing.expect(t, strings.contains(w9_texts(tr, w9_path(tr, "deckhand.sidebar", "session:5")), "Working · Question"), "optional question is not blocked")
		ct := &h.profiles[PROFILE_COMPACT].tree
		testing.expect_value(t, uiir.uiir_check(ct), "")
		testing.expect(t, w9_path(ct, "deckhand.compact_home") != 0, "compact home renders with updated sessions")
	}
	for v in W9_VIEWS do host_set_view(&h, v[0], v[1])
	host_update(&h)
	// Each entry point requests its focus widget, with one dialog at the root.
	for o in ([][3]string{{"picker", "picker:new", "new_menu"}, {"palette", "palette", "deckhand.palette"}, {"fleet", "fleet", "deckhand.fleet"}, {"usage", "usage", "deckhand.usage"}, {"bell", "notifications", "deckhand.notifications"}, {"dock", "dry_dock", "deckhand.dry_dock_create"}}) {
		if o[0] == "dock" {
			// New Dry Dock moved from Bridge actions to New….
			host_set_view(&h, "status", `{"focus_widget":"picker","focus_target":"new"}`)
			host_update(&h)
			eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "new_menu", "dock")
		} else {
			if o[0] != "picker" do w9_fire(t, &h, PROFILE_DESKTOP, "context", "", "deckhand.bridge", "open:picker")
			eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "navigator", fmt.tprintf("open:%s", o[0]))
		}
		testing.expectf(t, w9_effect(eff, `"action":"set_focus"`, fmt.tprintf(`"widget":%q`, o[1])), "%s: %v", o[0], eff)
		if o[0] == "picker" {
			host_set_view(&h, "status", `{"focus_widget":"picker","focus_target":"new"}`)
			host_update(&h)
		} else do w9_focus(&h, o[1])
		testing.expect_value(t, uiir.uiir_check(tree), "")
		testing.expect_value(t, w9_count(tree, tree.root, o[2]), 1)
		if o[0] == "bell" do testing.expect(t, strings.contains(w9_texts(tree, w9_path(tree, "n:3", "tip")), "Open session"))
		w9_focus(&h, "")
		testing.expectf(t, w9_path(tree, o[2]) == 0, "%s closes", o[1])
	}
	// the picker: Claude Code in Harbor on buildbox (two Harbors apart), its account
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.bridge", "open:picker")
	w9_focus(&h, "picker")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, strings.contains(w9_texts(tree, w9_path(tree, "deckhand.picker", "project:3")), "on buildbox"), "the remote Harbor says its machine")
	// until one is picked, the selected project (1) is: Start is on
	testing.expect(t, .Selected in tree.nodes[w9_path(tree, "deckhand.picker", "project:1")].flags, "the selected project is picked")
	testing.expect_value(t, len(w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.picker", "create")), 0) // choose a terminal before starting
	testing.expect(t, .Disabled not_in tree.nodes[w9_path(tree, "deckhand.picker", "start")].flags, "the selected project: Start is on")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.picker", "harness:claude")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.picker", "project:2")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.picker", "accounts", "trigger")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.picker", "accounts", "option:1")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.picker", "start")
	testing.expectf(t, w9_effect(eff, `"action":"new_claude_session"`, `"harness":"claude"`, `"project_id":2`, `"account":"default"`), "Claude Code session: %v", eff)
	testing.expect(t, w9_path(tree, "deckhand.picker", "harness:codex") == 0, "uninstalled Codex is not offered")
	host_set_view(&h, "settings", `{"harnesses":[{"id":"pi","installed":true},{"id":"claude","installed":false}]}`)
	host_update(&h)
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, .Disabled in tree.nodes[w9_path(tree, "deckhand.picker", "start")].flags, "chosen harness removed: Start is off")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.picker", "harness:pi")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.picker", "start")
	testing.expectf(t, w9_effect(eff, `"action":"new_chat","args":{"project_id":2}`), "pi: new_chat: %v", eff)
	// Local pi availability does not determine whether a remote pi session can start.
	h.view_rev += 1
	host_set_view(&h, "settings", `{"harnesses":[{"id":"pi","installed":false}]}`)
	host_update(&h)
	testing.expect(t, .Disabled in tree.nodes[w9_path(tree, "deckhand.picker", "start")].flags, "local pi still unavailable")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.picker", "project:3")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.picker", "start")
	testing.expectf(t, w9_effect(eff, `"action":"new_chat","args":{"project_id":3}`), "remote pi: %v", eff)
	// the palette: a session, a project, a file and a mod's action by every word
	w9_focus(&h, "")
	w9_fire(t, &h, PROFILE_DESKTOP, "context", "", "deckhand.bridge", "open:picker")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.bridge", "open:palette")
	w9_focus(&h, "palette")
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"Ship it"}`, "deckhand.palette", "query")
	tr := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[w9_path(tr, "deckhand.palette", "session:5")].icon), "harness_codex")
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"refresh things"}`, "deckhand.palette", "query")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "submit", "", "deckhand.palette", "query")
	testing.expectf(t, w9_effect(eff, `"action":"mod.action","args":{"action_id":"refresh","mod_id":"m1"}`), "a mod's action: %v", eff)
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"main.odin"}`, "deckhand.palette", "query")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "submit", "", "deckhand.palette", "query")
	testing.expectf(t, w9_effect(eff, `"action":"focus_tab","args":{"tab_id":16}`), "a file: %v", eff)
	// A tab in a different session and the local machine routes.
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"zsh dock"}`, "deckhand.palette", "query")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "submit", "", "deckhand.palette", "query")
	testing.expect(t, w9_effect(eff, `"action":"focus_tab"`, `"tab_id":30`))
	testing.expect(t, !strings.contains(host_state_json(&h, context.temp_allocator), "tab:30"), "a tab id cannot identify a recent after restart")
	w9_focus(&h, "")
	host_set_view(&h, "workspaces", `{"machines":[{"no":4,"name":"Studio","status":"online","hub_add_project":true},{"no":9,"name":"Farm","target":"otherbox","status":"offline","action":"Cancel"}]}`)
	w9_focus(&h, "palette")
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"otherbox"}`, "deckhand.palette", "query")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "submit", "", "deckhand.palette", "query")
	testing.expect(t, w9_effect(eff, `"action":"machine_install"`, `"cancel":true`, `"no":9`), "SSH alias and install job")
	for row in ([][5]string{{"page:4", "65536", "3000/admin", `"action":"machine_open_page"`, `"no":4,"path":"/admin","port":3000`},
	                        {"folder:4", "relative", "~/src", `"action":"add_project"`, `"cwd":"~/src","machine":4`}}) {
		w9_focus(&h, "")
		w9_focus(&h, "palette")
		w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.palette", row[0])
		bad := w9_fire(t, &h, PROFILE_DESKTOP, "submit", fmt.tprintf(`{{"value":%q}}`, row[1]), "deckhand.palette", "query")
		testing.expect(t, len(bad) == 0, "bad input leaves the form open")
		eff = w9_fire(t, &h, PROFILE_DESKTOP, "submit", fmt.tprintf(`{{"value":%q}}`, row[2]), "deckhand.palette", "query")
		testing.expectf(t, w9_effect(eff, row[3], row[4]), "%s: %v", row[0], eff)
	}
	// compact: home mounts deckhand.compact_home (no desktop Bridge drawer) and opens its + New launcher.
	host_set_view(&h, "status", `{"current_session":0}`)
	host_update(&h)
	ct := &h.profiles[PROFILE_COMPACT].tree
	testing.expect_value(t, uiir.uiir_check(ct), "")
	testing.expect(t, w9_path(ct, "deckhand.compact_home") != 0 && w9_path(ct, "deckhand.bridge") == 0, "compact: home mounts compact_home instead of desktop Bridge")
	w9_fire(t, &h, PROFILE_COMPACT, "press", "", "deckhand.compact_home", "new")
	ct = &h.profiles[PROFILE_COMPACT].tree
	testing.expect_value(t, uiir.uiir_check(ct), "")
	testing.expect(t, w9_path(ct, "deckhand.compact_home", "sheet:new") != 0, "compact: + New launcher opens from home")
	testing.expect_value(t, len(h.diags), 0)
}

// The Inspector: Questions, Todos, Crew, Background shells, Usage, Context, a mod's panel; the
// phone's pull-up; handoff and notifications.
@(test)
w09_inspector_sections :: proc(t: ^testing.T) {
	pkg := w9_pkg(t, {"user/components/w9_panel.lua", W9_MOD_PANEL})
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w9_start(t, &h, &pkg, W9_VIEWS[:]) do return
	tree := &h.profiles[PROFILE_DESKTOP].tree
	ins := w9_path(tree, "deckhand.inspector")
	for k in ([]string{"confirm:7", "attention", "section:questions", "section:todos", "section:crew", "section:shells", "section:panels", "user.w9_panel", "crew", "todo", "questions"}) {
		testing.expectf(t, w9_under(tree, ins, k) != 0, "the Inspector's %s", k)
	}
	attention := tree.nodes[w9_under(tree, ins, "attention")]
	testing.expect(t, attention.kind == .Button && strings.contains(uiir.str_get(tree, attention.sem.label), "2"), "counted attention action")
	// The header names the active tab; with the Inspector shown, the work bar has no control that hides it.
	for id in ([]int{10, 12, 11}) {
		host_set_view(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":%d,"right_open":true}}`, id))
		host_update(&h)
		head := w9_texts(tree, w9_path(tree, "deckhand.inspector", "header"))
		if id == 10 do testing.expectf(t, strings.contains(head, "pi · opus") && strings.contains(head, "Working") && strings.contains(head, "Process: Running"), "%s", head)
		if id == 12 do testing.expectf(t, strings.contains(head, "claude") && strings.contains(head, "Waiting for you") && !strings.contains(head, "Working"), "%s", head)
		if id == 11 do testing.expectf(t, strings.contains(head, "zsh") && !strings.contains(head, "opus"), "%s", head)
		testing.expect_value(t, w9_path(tree, "deckhand.work", "show_inspector"), 0)
	}
	host_set_view(&h, "status", W9_VIEWS[2][1])
	host_update(&h)
	testing.expect(t, w9_under(tree, ins, "section:notices") == 0 && w9_path(tree, "deckhand.bridge", "open:bell") != 0, "notifications live behind the bell")
	testing.expect(t, tree.nodes[w9_under(tree, ins, "confirm:7")].native == .Approval, "the confirmation is the protected native approval")
	testing.expect(t, strings.contains(w9_texts(tree, w9_under(tree, ins, "todo")), "1/2"), "todo progress")
	open_usage := w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.navigation", "usage")
	testing.expect(t, w9_effect(open_usage, `"action":"set_focus"`, `"widget":"usage"`), "open the dashboard without dispatching Refresh")
	testing.expect(t, w9_path(tree, "deckhand.inspector", "section:crew", "row:w1") != 0 && w9_path(tree, "deckhand.inspector", "section:panels", "row:d1") != 0, "Crew and other panels")
	testing.expect(t, w9_path(tree, "section:todos", "row:t1") == 0, "completed rows are tucked away")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "section:todos", "completed")
	testing.expect(t, w9_path(tree, "section:todos", "row:t1") != 0, "completed rows are available")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "section:questions", "quick")
	// a choice answers its question; a draft of its own answers by text
	eff := w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.inspector", "section:questions", "opt:2")
	testing.expectf(t, w9_effect(eff, `"action":"action_item_answer"`, `"item_id":"q1"`, `"rev":3`, `"selected":[1]`, `"tab_id":10`), "a choice: %v", eff)
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"after lunch"}`, "deckhand.inspector", "section:questions", "draft")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.inspector", "section:questions", "send")
	testing.expectf(t, w9_effect(eff, `"action":"action_item_answer"`, `"text":"after lunch"`), "a reply: %v", eff)
	// Crew can stop the worker without taking over the parent session's prompts.
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "section:crew", "row:w1", "more")
	testing.expect(t, !w9_effect(eff, `"action":"panel.action"`), "opening the menu never operates on the worker")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.inspector", "section:crew", "row:w1", "act:stop")
	STOP :: `"action":"panel.action","args":{"action":"stop","panel":"subagents","row":"w1","tab_id":10}`
	testing.expectf(t, w9_effect(eff, STOP), "stop: %v", eff)
	// Choosing the card opens its details: the same Stop, no prompt of its own; Esc and an action
	// put them away.
	for close in ([]string{"toggle", "act:stop"}) {
		w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "section:crew", "row:w1", "inspect")
		tree = &h.profiles[PROFILE_DESKTOP].tree
		dlg := w9_path(tree, "deckhand.inspector", "crew_dialog")
		if !testing.expect(t, dlg != 0, "the card's details") do break
		testing.expectf(t, strings.contains(w9_texts(tree, dlg), "Working") && w9_under(tree, dlg, "draft") == 0, "%s", w9_texts(tree, dlg))
		if close == "toggle" do eff = w9_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "deckhand.inspector", "crew_dialog")
		else do eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "crew_dialog", close)
		testing.expectf(t, (close == "toggle") != w9_effect(eff, STOP), "%s: %v", close, eff)
		tree = &h.profiles[PROFILE_DESKTOP].tree
		testing.expect(t, w9_path(tree, "deckhand.inspector", "crew_dialog") == 0, close)
	}
	testing.expect(t, uiir.str_get(tree, tree.nodes[w9_path(tree, "deckhand.inspector", "section:questions", "draft")].text) == "after lunch", "the question's draft stays its own")
	crew := w9_texts(tree, w9_path(tree, "section:crew"))
	testing.expectf(t, strings.contains(crew, "Working"), "%s", crew)
	// a section folds and unfolds (toggle-off identity)
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.inspector", "section:crew", "fold")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, w9_path(tree, "deckhand.inspector", "section:crew", "row:w1") == 0, "folded")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.inspector", "section:crew", "fold")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, w9_path(tree, "deckhand.inspector", "section:crew", "row:w1") != 0, "unfolded")
	// another session: its own content (no Crew of session 5)
	h.view_rev += 1
	host_set_view(&h, "status", `{"current_session":6,"active_tab":30,"machine":0}`)
	host_update(&h)
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, w9_path(tree, "deckhand.inspector", "section:crew") == 0 && w9_path(tree, "deckhand.inspector", "section:questions") == 0, "scoped to the session")
	// Compact on left_tab="sessions" mounts compact_home (no tab) or session_head (active tab), never the desktop inspector.
	host_set_view(&h, "status", `{"current_session":5,"machine":0,"allowed":{"panel.action":true}}`)
	host_update(&h)
	ct := &h.profiles[PROFILE_COMPACT].tree
	testing.expect_value(t, uiir.uiir_check(ct), "")
	testing.expect(t, w9_path(ct, "deckhand.compact_home") != 0 && w9_path(ct, "deckhand.inspector") == 0, "compact no-tab renders compact_home without desktop inspector")
	host_set_view(&h, "status", `{"current_session":5,"active_tab":11,"machine":0,"allowed":{"panel.action":true}}`)
	host_update(&h)
	ct = &h.profiles[PROFILE_COMPACT].tree
	testing.expect_value(t, uiir.uiir_check(ct), "")
	testing.expect(t, w9_path(ct, "session_head") != 0 && w9_path(ct, "deckhand.inspector") == 0, "compact active session renders session_head without desktop inspector")
	host_set_view(&h, "status", `{"current_session":5,"machine":0,"allowed":{"panel.action":true}}`)
	host_update(&h)
	// handoff: a browser holds the view; Take Back shows it on this Mac
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, strings.contains(w9_texts(tree, w9_path(tree, "deckhand.handoff")), "Viewed in Pixel"), "who holds the view")
	testing.expect(t, strings.contains(w9_texts(tree, w9_path(tree, "deckhand.handoff", "view_here")), "Take Back"))
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.handoff", "view_here")
	testing.expect(t, w9_effect(eff, `"action":"focus_session","args":{"session":5}`), "Take Back")
	h.view_rev += 1
	host_set_view(&h, "notifications", `{"unread":0,"items":[],"web":{"listening":false,"devices":0,"viewer":"","push":"per_browser"}}`)
	host_set_view(&h, "status", `{"current_session":8,"active_tab":0,"machine":2}`)
	host_update(&h)
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, w9_path(tree, "deckhand.handoff", "take_back") == 0, "no enabled machine action without authority")
	host_set_view(&h, "workspaces", `{"machines":[{"no":2,"name":"buildbox","status":"offline"}],"allowed":{"machine_connect":true}}`)
	host_update(&h)
	testing.expect(t, strings.contains(w9_texts(tree, w9_path(tree, "deckhand.handoff", "take_back")), "Reconnect"))
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.handoff", "take_back")
	testing.expect(t, w9_effect(eff, `"action":"machine_connect","args":{"no":2}`), "Reconnect buildbox")
	host_set_view(&h, "status", `{"current_session":5,"active_tab":11,"machine":0}`)
	host_update(&h)
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, .Hidden in tree.nodes[w9_path(tree, "deckhand.handoff")].flags, "nothing to hand off: hidden")
	// The mirror retains the last observed process and activity, not live controls.
	host_set_view(&h, "status", `{"current_session":8,"active_tab":90,"machine":2,"allowed":{"panel.action":true}}`)
	host_set_view(&h, "agents", `{"items":[{"session":8,"tab":90,"harness":"pi","state":"working","status":"running"}]}`)
	host_update(&h)
	testing.expect(t, strings.contains(w9_texts(tree, w9_path(tree, "terminal")), "Output unavailable"))
	offline := w9_texts(tree, w9_path(tree, "deckhand.inspector"))
	testing.expectf(t, strings.contains(offline, "Offline · buildbox") && strings.contains(offline, "Last reported") && !strings.contains(offline, "Process: Running"), "%s", offline)
	host_set_view(&h, "workspaces", `{"machines":[{"no":2,"name":"buildbox","status":"taken"}],"allowed":{"machine_connect":true}}`)
	host_update(&h)
	testing.expect(t, strings.contains(w9_texts(tree, w9_path(tree, "deckhand.handoff", "take_back")), "Take Back"))
	host_set_view(&h, "workspaces", `{"machines":[{"no":2,"name":"buildbox","status":"online"}],"allowed":{"machine_connect":true}}`)
	host_update(&h)
	testing.expect(t, tree.nodes[w9_path(tree, "terminal")].kind == .Surface, "live terminal restored after reconnect")
	host_set_view(&h, "status", `{"current_session":5,"active_tab":20,"left_tab":"files"}`)
	host_set_view(&h, "docs", `{"items":[{"session":5,"tab":20,"kind":"changes","title":"Changes"}]}`)
	host_set_view(&h, "files", `{"changes":{"selected":20,"files":[{"path":"other.ts"},{"path":"cart.ts","selected":true}]}}`)
	host_update(&h)
	document := w9_texts(tree, w9_path(tree, "deckhand.inspector", "document"))
	testing.expectf(t, strings.contains(document, "cart.ts") && !strings.contains(document, "No file selected"), "%s", document)
	testing.expect_value(t, len(h.diags), 0)
}

// Two agents in session 5 whose questions share the id "q1" (a single-choice one with a
// multi-choice beside it on pi; an open one on Claude), and Claude's panels as
// claude_panels.odin makes them: heads, todo, shell and "+N more" rows with no id.
@(private = "file")
W9_AGENTS_ROWS :: `{"items":[` +
	`{"session":5,"tab":10,"kind":"pi","state":"working","status":"running","waiting":false,"question":true,"unseen":false,"blockers":0,"harness":"pi","model":"opus",` +
	`"action_items":[{"id":"q1","rev":3,"title":"Ship now?","context":"","mode":"single","status":"open","free_text":true,"options":[{"label":"Ship","description":""},{"label":"Wait","description":""}]},` +
	`{"id":"q2","rev":1,"title":"Which targets?","context":"","mode":"multi","status":"open","free_text":false,"options":[{"label":"mac","description":""},{"label":"linux","description":""},{"label":"web","description":""}]}],` +
	`"panels":[{"id":"review","title":"Review","rows":[{"id":"w1","text":"Reviewer","title":"","subtitle":"opus","badge":"running","tone":"accent","head":false,"indent":0,` +
	`"actions":[{"id":"stop","label":"Stop","asks":true,"prompt":""},{"id":"steer","label":"Steer","asks":false,"prompt":"Steer the reviewer"},{"id":"message","label":"Message","asks":false,"prompt":"Message the reviewer"}]}]}]},` +
	`{"session":5,"tab":12,"kind":"claude","state":"working","status":"running","waiting":false,"question":true,"unseen":false,"blockers":0,"harness":"claude","model":"",` +
	`"action_items":[{"id":"q1","rev":1,"title":"Which branch?","context":"","mode":"open","status":"open","free_text":true,"options":[]}],` +
	`"panels":[{"id":"subagents","title":"Subagents","rows":[` +
	`{"id":"","text":"Subagents · 1 running","title":"","subtitle":"","badge":"","tone":"normal","head":true,"indent":0,"actions":[]},` +
	`{"id":"a1","text":"● Explore","title":"Explore","subtitle":"find the bug","badge":"Running","tone":"accent","head":false,"indent":0,"actions":[{"id":"open","label":"Open transcript","asks":false,"prompt":""}]},` +
	`{"id":"","text":"▸ Read files","title":"","subtitle":"","badge":"","tone":"accent","head":false,"indent":1,"actions":[]},` +
	`{"id":"","text":"○ Report","title":"","subtitle":"","badge":"","tone":"normal","head":false,"indent":1,"actions":[]},` +
	`{"id":"","text":"+2 more","title":"","subtitle":"","badge":"","tone":"muted","head":false,"indent":1,"actions":[]}]},` +
	`{"id":"background","title":"Background","rows":[` +
	`{"id":"","text":"Background · 2 running","title":"","subtitle":"","badge":"","tone":"normal","head":true,"indent":0,"actions":[]},` +
	`{"id":"","text":"● bash · npm test","title":"","subtitle":"","badge":"","tone":"accent","head":false,"indent":0,"actions":[]},` +
	`{"id":"","text":"● bash · npm run dev","title":"","subtitle":"","badge":"","tone":"accent","head":false,"indent":0,"actions":[]},` +
	`{"id":"","text":"Deckhand can't stop these: ask Claude","title":"","subtitle":"","badge":"","tone":"dim","head":false,"indent":0,"actions":[]}]}]},` +
	`{"session":5,"tab":13,"kind":"pi","state":"working","status":"running","waiting":false,"question":false,"unseen":false,"blockers":0,"harness":"pi","model":"","action_items":[],` +
	`"panels":[{"id":"shells","title":"Shells","rows":[` +
	`{"id":"sh1","text":"sh1 5s","title":"","subtitle":"","badge":"","tone":"normal","head":false,"indent":0,"actions":[{"id":"kill","label":"Kill","asks":false,"prompt":""},{"id":"kill","label":"Kill","asks":false,"prompt":""}]},` +
	`{"id":"sh1","text":"  npm test","title":"","subtitle":"","badge":"","tone":"normal","head":false,"indent":1,"actions":[]},` +
	`{"id":"sh1","text":"  watching","title":"","subtitle":"","badge":"","tone":"normal","head":false,"indent":1,"actions":[]}]}]}]}`

@(private = "file")
w9_views_with :: proc(name, json: string) -> [dynamic][2]string {
	out := make([dynamic][2]string, context.temp_allocator)
	for v in W9_VIEWS do append(&out, v[0] == name ? [2]string{name, json} : v)
	return out
}

// Requirements (W09 round 1): panel rows without an id (Claude's heads, todos, shells) compose
// (each row its own key; no duplicate-id failure, no safe mode); a question's draft is its own
// per agent (tab and item: two agents' "q1" never share one); a multi-choice question picks
// options and Submit sends every one (0-based), a single-choice one answers with one press.
@(test)
w09_inspector_rows_and_answers :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	views := w9_views_with("agents", W9_AGENTS_ROWS)
	if !w9_start(t, &h, &pkg, views[:]) do return
	for _ in 0 ..< 6 do host_update(&h) // as many updates as reach safe mode
	testing.expect(t, !h.safe_mode, "no safe mode")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
	tree := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.uiir_check(tree), "")
	sub := w9_path(tree, "deckhand.inspector", "panel:12:subagents")
	bg := w9_path(tree, "deckhand.inspector", "panel:12:background")
	testing.expect(t, sub != 0 && bg != 0, "Claude's panels are shown")
	// Crew leaves the panel's own heading to the section's; a card's todo lines are its details.
	testing.expect(t, w9_under(tree, sub, "row:a1") != 0 && w9_under(tree, sub, "row:#1") == 0, "Claude's subagent card")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "row:a1", "inspect")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	todos := w9_texts(tree, w9_path(tree, "crew_dialog", "todos"))
	for want in ([]string{"▸ Read files", "○ Report", "+2 more"}) do testing.expectf(t, strings.contains(todos, want), "todos %s: %s", want, todos)
	w9_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "deckhand.inspector", "crew_dialog")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	for k in ([]string{"row:#1", "row:#2", "row:#3", "row:#4"}) do testing.expectf(t, w9_under(tree, bg, k) != 0, "background %s", k)
	testing.expect(t, strings.contains(w9_texts(tree, bg), "npm run dev"), "every shell row")
	// pi's continuation rows share their head's id (docs/PROTOCOL.md): each its own key
	sh := w9_path(tree, "deckhand.inspector", "panel:13:shells")
	testing.expect(t, sh != 0, "pi's shells panel is shown")
	// ... one entry: the command on the head's row; its actions in its details
	testing.expect(t, w9_under(tree, sh, "row:sh1") != 0 && w9_under(tree, sh, "row:sh1#2") == 0, "one shell entry")
	testing.expect(t, strings.contains(w9_texts(tree, w9_under(tree, sh, "row:sh1")), "npm test"), "the shell's command")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "panel:13:shells", "row:sh1", "inspect")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, w9_path(tree, "shell_dialog", "act:kill") != 0 && w9_path(tree, "shell_dialog", "act:kill#2") != 0, "a repeated action id its own key")
	testing.expect(t, strings.contains(w9_texts(tree, w9_path(tree, "shell_dialog")), "watching"), "the shell's other lines")
	w9_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "deckhand.inspector", "shell_dialog")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	for q in ([]string{"q:10:q1", "q:10:q2", "q:12:q1"}) do w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.inspector", q, "quick")
	// A non-Crew panel can accept two different prompt commands. Editing one
	// doesn't change the text (or action) posted by the other.
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"check auth"}`, "row:w1", "reply:steer", "draft")
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"see ticket"}`, "row:w1", "reply:message", "draft")
	for op, i in ([]string{"steer", "message"}) {
		sent := w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "row:w1", fmt.tprintf("reply:%s", op), "send")
		testing.expectf(t, w9_effect(sent, `"action":"panel.action"`, fmt.tprintf(`"action":"%s"`, op), i == 0 ? `"text":"check auth"` : `"text":"see ticket"`), "%s: %v", op, sent)
	}
	// drafts: one per agent's question
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"ten"}`, "deckhand.inspector", "q:10:q1", "draft")
	w9_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"twelve"}`, "deckhand.inspector", "q:12:q1", "draft")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.str_get(tree, tree.nodes[w9_path(tree, "deckhand.inspector", "q:10:q1", "draft")].text), "ten")
	testing.expect_value(t, uiir.str_get(tree, tree.nodes[w9_path(tree, "deckhand.inspector", "q:12:q1", "draft")].text), "twelve")
	eff := w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.inspector", "q:12:q1", "send")
	testing.expectf(t, w9_effect(eff, `"item_id":"q1"`, `"tab_id":12`, `"text":"twelve"`), "Claude's answer: %v", eff)
	// single choice: one press answers
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.inspector", "q:10:q1", "opt:1")
	testing.expectf(t, w9_effect(eff, `"item_id":"q1"`, `"selected":[0]`, `"tab_id":10`), "one choice: %v", eff)
	// multi choice: picking sends nothing; Submit sends every pick; un-picking takes it out
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, .Disabled in tree.nodes[w9_path(tree, "deckhand.inspector", "q:10:q2", "send")].flags, "nothing picked: Submit is off")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "deckhand.inspector", "q:10:q2", "opt:1")
	testing.expectf(t, !w9_effect(eff, `"action":"action_item_answer"`), "a pick is not an answer: %v", eff)
	w9_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "deckhand.inspector", "q:10:q2", "opt:3")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.inspector", "q:10:q2", "send")
	testing.expectf(t, w9_effect(eff, `"action":"action_item_answer"`, `"item_id":"q2"`, `"selected":[0,2]`, `"tab_id":10`), "every pick: %v", eff)
	w9_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "deckhand.inspector", "q:10:q2", "opt:1")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.inspector", "q:10:q2", "send")
	testing.expectf(t, w9_effect(eff, `"item_id":"q2"`, `"selected":[2]`), "un-picked: %v", eff)
	testing.expect(t, !h.safe_mode, "no safe mode")
	testing.expect_value(t, len(h.diags), 0)
}

// Panel controls follow the projected capability in either profile, independently
// of the Mac-only action item answers and the protected approval bar.
@(test)
w09_inspector_panel_capability :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	for web in ([]bool{false, true}) do for allowed in ([]bool{false, true}) {
		h: Host
		host_init(&h)
		h.local_window = !web
		if web {delete(h.platform); h.platform = strings.clone("web")}
		h.view_rev = 1
		for v in W9_VIEWS do host_set_view(&h, v[0], v[1])
		host_set_view(&h, "status", fmt.tprintf(`{{"current_session":5,"machine":0,"allowed":{{"panel.action":%v}}}}`, allowed))
		ok := host_reload(&h, &pkg)
		testing.expectf(t, ok, "loads: %v", h.diags[:])
		host_activate(&h, PROFILE_COMPACT)
		{
			p :: PROFILE_DESKTOP
			tree := &h.profiles[p].tree
			what := fmt.tprintf("%s web=%v allowed=%v", uiir.PROFILE_NAMES[p], web, allowed)
			testing.expect_value(t, uiir.uiir_check(tree), "")
			ins := w9_path(tree, "deckhand.inspector")
			if w9_path(tree, "section:questions", "opt:1") == 0 do w9_fire(t, &h, p, "press", "", "deckhand.inspector", "section:questions", "quick")
			w9_fire(t, &h, p, "press", "", "section:crew", "row:w1", "more")
			for k, j in ([][]string{{"deckhand.inspector", "section:questions", "opt:1"}, {"deckhand.inspector", "section:crew", "row:w1", "act:stop"}}) {
				i := w9_path(tree, ..k)
				testing.expectf(t, i != 0, "%s: %v shown", what, k)
				if i != 0 do testing.expectf(t, (.Disabled in tree.nodes[i].flags) == (j == 0 ? web : !allowed), "%s: %v respects its own permission", what, k)
			}
			testing.expectf(t, w9_under(tree, ins, "at_mac") == 0, "%s: no Mac-only note on panel actions", what)
			testing.expectf(t, w9_under(tree, ins, "confirm:7") != 0, "%s: the native approval stays", what)
			answers := 0
			for a in tree.actions[1:] do if uiir.str_get(tree, a.id) == "action_item_answer" do answers += 1
			testing.expectf(t, (answers > 0) == !web, "%s: %d answers", what, answers)
			if allowed {
				eff := w9_fire(t, &h, p, "press", "", "section:crew", "row:w1", "act:stop")
				testing.expectf(t, w9_effect(eff, `"action":"panel.action"`, `"action":"stop"`, `"row":"w1"`, `"tab_id":10`), "%s: %v", what, eff)
				testing.expect(t, w9_path(tree, "row:w1", "act:stop") == 0, "choosing an action closes the menu")
			} else {
				stop := w9_path(tree, "section:crew", "row:w1", "act:stop")
				testing.expect(t, tree.nodes[stop].events[.Press] == 0, "no stop dispatch without permission")
			}
			testing.expectf(t, w9_path(tree, "section:crew", "row:w1", "draft") == 0, "%s: only the parent session directs Crew", what)
		}
		{
			ct := &h.profiles[PROFILE_COMPACT].tree
			testing.expect_value(t, uiir.uiir_check(ct), "")
			testing.expect(t, w9_path(ct, "deckhand.compact_home") != 0, "compact no-tab mounts compact_home")
			if web do testing.expect(t, w9_path(ct, "approvals", "approve:7") != 0, "compact web keeps native approval bar")
			host_set_view(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":10,"machine":0,"allowed":{{"panel.action":%v}}}}`, allowed))
			host_update(&h)
			testing.expect_value(t, uiir.uiir_check(ct), "")
			testing.expect(t, w9_path(ct, "session_head") != 0, "compact active session mounts session_head")
			if web do testing.expect(t, w9_path(ct, "approvals", "approve:7") != 0, "compact session web keeps native approval bar")
		}
		if web {
			dt := &h.profiles[PROFILE_DESKTOP].tree
			testing.expect(t, strings.contains(w9_texts(dt, w9_path(dt, "deckhand.inspector")), "at your Mac"), "says why")
		}
		testing.expect_value(t, len(h.diags), 0)
		host_destroy(&h)
	}
}

// Requirement (W09 round 1): the root re-renders on what it lays out (the current session, its
// panes and their tabs' kinds), never on an agent's state, a page loading or a new comment
// (deck.view.tabs churn); a pane change does re-render it.
@(test)
w09_root_is_narrow :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w9_start(t, &h, &pkg, W9_VIEWS[:]) do return
	root0, work0 := host_renders(&h, PROFILE_DESKTOP, "deckhand.root"), host_renders(&h, PROFILE_DESKTOP, "deckhand.work")
	churn := W9_VIEWS[3][1]
	for r in ([][2]string{{`"agent":"working","pinned":true`, `"agent":"idle","pinned":true,"loading":true`}, {`"comments":2`, `"comments":3`}, {`"title":"zsh"},`, `"title":"zsh — make"},`}}) {
		churn, _ = strings.replace(churn, r[0], r[1], 1, context.temp_allocator)
	}
	testing.expect(t, churn != W9_VIEWS[3][1], "the tabs changed")
	h.view_rev += 1
	host_set_view(&h, "tabs", churn)
	host_update(&h)
	testing.expect(t, host_renders(&h, PROFILE_DESKTOP, "deckhand.work") > work0, "sometimes: the tab strip did re-render")
	testing.expect_value(t, host_renders(&h, PROFILE_DESKTOP, "deckhand.root"), root0)
	zoomed, _ := strings.replace(W9_VIEWS[4][1], `"zoomed":0`, `"zoomed":1`, 1, context.temp_allocator)
	host_set_view(&h, "panes", zoomed)
	host_update(&h)
	testing.expect(t, host_renders(&h, PROFILE_DESKTOP, "deckhand.root") > root0, "a pane change re-renders the root")
	testing.expect_value(t, len(h.diags), 0)
}

// A browser has no native folder chooser or action table. Adding a folder must
// never start an agent, even when the new project's display name is Chats.
@(test)
w09_library_web :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		delete(h.platform)
		h.platform = strings.clone("web")
		h.view_rev = 1
		host_set_view(&h, "client", `{"platform":"web","caps":{"local_window":false}}`)
		host_set_view(&h, "workspaces", `{"selected":8,"items":[{"id":8,"group":"chats","label":"Research","cwd":"/Users/test/Notes/chats"}]}`)
		host_set_view(&h, "tools", `{"templates":{"items":[{"id":"coding","name":"Coding setup","harness":"claude"}]}}`)
		host_set_view(&h, "settings", `{"can_manage_tools":false,"harnesses":[{"id":"pi","installed":false},{"id":"claude","installed":true,"accounts":["default","personal"]},{"id":"codex","installed":true}]}`)
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		// Even without projects, the Bridge's New… opens a standalone chat on desktop; compact uses compact_home.
		if p == PROFILE_DESKTOP {
			e := w9_fire(t, &h, p, "press", "", "deckhand.bridge", "open:picker")
			testing.expect(t, w9_effect(e, `"widget":"picker:new"`))
		} else {
			testing.expect(t, w9_path(tr, "deckhand.compact_home") != 0, "compact home owns no-session phone view")
		}
		host_set_view(&h, "status", `{"focus_widget":"picker","focus_target":"new"}`)
		host_update(&h)
		e := w9_fire(t, &h, p, "press", "", "new_menu", "chat")
		testing.expect(t, w9_effect(e, `"widget":"picker:new_chat"`))
		host_set_view(&h, "status", `{"focus_widget":"picker","focus_target":"new_chat"}`)
		host_update(&h)
		testing.expect(t, w9_path(tr, "deckhand.picker") == 0)
		w9_fire(t, &h, p, "press", "", "chat_launch", "accounts", "trigger")
		w9_fire(t, &h, p, "press", "", "chat_launch", "accounts", "option:2")
		e = w9_fire(t, &h, p, "press", "", "chat_launch", "start")
		testing.expectf(t, w9_effect(e, `"action":"new_claude_session"`, `"project_id":8`, `"account":"personal"`) && !w9_effect(e, `"action":"select_project"`), "%v", e)
		host_set_view(&h, "status", `{"focus_widget":"picker"}`)
		host_update(&h)
		testing.expect(t, w9_path(tr, "deckhand.projects", "folder") != 0 && w9_path(tr, "deckhand.picker", "start") == 0 && w9_path(tr, "deckhand.picker", "create") == 0, "add a real project first")
		host_set_view(&h, "status", `{}`)
		host_update(&h)
		if p == PROFILE_DESKTOP {
			e = w9_fire(t, &h, p, "press", "", "deckhand.welcome", "folder")
			testing.expect(t, w9_effect(e, `"widget":"picker:add_project"`))
		} else {
			w9_fire(t, &h, p, "press", "", "deckhand.compact_home", "nav:spaces")
			e = w9_fire(t, &h, p, "press", "", "deckhand.compact_home", "add_project_btn")
			testing.expect(t, w9_effect(e, `"widget":"picker:add_project"`))
		}
		host_set_view(&h, "status", `{"focus_widget":"picker","focus_target":"add_project"}`)
		host_update(&h)
		e = w9_fire(t, &h, p, "submit", `{"value":"/code/Chats"}`, "add_project", "path")
		testing.expectf(t, len(e) == 2 && w9_effect(e, `"action":"add_project"`, `"cwd":"/code/Chats"`) && w9_effect(e, `"widget":"picker:projects"`), "%v", e)
		host_set_view(&h, "workspaces", `{"selected":8,"items":[{"id":8,"group":"chats","label":"Chats"},{"id":2,"label":"Chats"}]}`)
		w9_focus(&h, "picker")
		testing.expect(t, .Selected in tr.nodes[w9_path(tr, "deckhand.picker", "project:2")].flags && w9_path(tr, "deckhand.picker", "project:8") == 0)
		w9_fire(t, &h, p, "press", "", "deckhand.picker", "create")
		for key in ([]string{"presets", "apply_setup"}) {
			i := w9_path(tr, "deckhand.picker", key)
			if key == "presets" do i = w9_under(tr, i, "trigger")
			testing.expect(t, i != 0 && .Disabled in tr.nodes[i].flags && tr.nodes[i].events[.Press] == 0, "project setup requires the host")
		}
		e = w9_fire(t, &h, p, "press", "", "deckhand.picker", "start")
		testing.expectf(t, w9_effect(e, `"action":"select_project"`, `"project_id":2`) && !w9_effect(e, `"action":"setup_template_apply"`) &&
			w9_effect(e, `"action":"new_claude_session"`, `"project_id":2`, `"harness":"claude"`), "%v", e)
		for source in ([]string{"projects", "chats", "palette"}) {
			w9_focus(&h, "")
			w9_focus(&h, source == "palette" ? "palette" : "picker")
			if source == "palette" {
				w9_fire(t, &h, p, "change", `{"value":"new chat"}`, "deckhand.palette", "query")
				e = w9_fire(t, &h, p, "press", "", "deckhand.palette", "quick:chat")
				testing.expect(t, w9_effect(e, `"widget":"picker:new_chat"`))
				host_set_view(&h, "status", `{"focus_widget":"picker","focus_target":"new_chat"}`)
				host_update(&h)
			} else {
				// Projects now navigates to Chats; only its own footer starts a chat.
				if source == "projects" {
					e = w9_fire(t, &h, p, "press", "", "deckhand.projects", "footer", "chats")
					testing.expect(t, w9_effect(e, `"widget":"picker:chats"`))
				}
				host_set_view(&h, "status", `{"focus_widget":"picker","focus_target":"chats"}`)
				host_update(&h)
				testing.expect_value(t, w9_count(tr, w9_path(tr, "deckhand.chats"), "new_chat"), 1)
				e = w9_fire(t, &h, p, "press", "", "deckhand.chats", "footer", "new_chat")
			}
			testing.expect(t, !w9_effect(e, `"action":"new_chat"`) && !w9_effect(e, `"action":"select_project"`) && w9_path(tr, "deckhand.picker") == 0, source)
			owner := "deckhand.projects"
			launch := w9_path(tr, owner, "deckhand.chats")
			for key in ([]string{"branch", "presets", "flags_toggle", "projects"}) do testing.expect(t, w9_under(tr, launch, key) == 0, key)
			text := w9_texts(tr, launch)
			testing.expect(t, strings.contains(text, "AGENTS.md") && strings.contains(text, "read-only by default"), text)
			// The selected segment has no action: choose Codex only when another harness is selected.
			codex := w9_path(tr, owner, "deckhand.chats", "harness:codex")
			testing.expect(t, codex != 0, "Codex is offered")
			if codex != 0 && tr.nodes[codex].events[.Press] != 0 {
				w9_fire(t, &h, p, "press", "", owner, "deckhand.chats", "harness:codex")
			}
			e = w9_fire(t, &h, p, "press", "", owner, "deckhand.chats", "start")
			testing.expectf(t, len(e) == 2 && w9_effect(e, `"widget":""`) && w9_effect(e, `"action":"new_claude_session"`, `"project_id":8`, `"harness":"codex"`), "%s: %v", source, e)
			testing.expect_value(t, uiir.uiir_check(tr), "")
		}
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}

// A browser uses the same palette component, but only command-backed rows,
// project-relative filenames and replies from its own link.
@(test)
w09_palette_web :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	delete(h.platform)
	h.platform = strings.clone("web")
	h.view_rev = 1
	host_set_view(&h, "workspaces", `{"selected":7,"items":[{"id":7,"label":"Project"}],"machines":[{"no":3,"name":"Farm","status":"offline","action":"Connect"},{"no":4,"name":"Lab","status":"online","hub_add_project":true}]}`)
	host_set_view(&h, "actions", `{"allowed":{"machine_connect":true,"add_project":true},"items":[` +
		`{"id":"new_session","title":"New session","command":{"type":"set_focus","widget":"picker:new_session"},"enabled":true},{"id":"atlas_tab_inbox","title":"Atlas: Inbox","enabled":false},` +
		`{"id":"text_bigger","title":"Bigger text","device":true,"enabled":true},{"id":"select_next_occurrence","title":"Select next occurrence","reason":"Not in the web editor","enabled":false},` +
		`{"id":"browser_find","title":"Browser: find in page","command":{"type":"browser_find","tab_id":57},"enabled":true},` +
		`{"id":"deck_view","title":"Toggle Deck view","enabled":true,"command":{"type":"focus_session","session":44}},{"id":"machine_add","title":"Add a machine…","command":{"type":"set_focus","widget":"settings:machine_add"},"enabled":true},{"id":"reveal_file","title":"Reveal in Finder","reason":"Finder","enabled":false}]}`)
	host_set_view(&h, "files", `{"root":"@abc","preview":[{"name":"readme","rel":"readme","path":"/unexpected/readme"}]}`)
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	p := PROFILE_DESKTOP
	tr := &h.profiles[p].tree
	w9_focus(&h, "palette")
	for k in ([]string{"quick:deck", "quick:inbox", "quick:log", "quick:shortcuts", "quick:all_sessions", "connect:3", "folder:4", "action:machine_add", "path:readme"}) do testing.expectf(t, w9_path(tr, "deckhand.palette", k) != 0, "%s available", k)
	for k in ([]string{"page:4", "remove:3", "action:reveal_file"}) {
		i := w9_path(tr, "deckhand.palette", k)
		testing.expectf(t, i != 0 && .Disabled in tr.nodes[i].flags && strings.contains(w9_texts(tr, i), "At your Mac"), "%s explains Mac-only access", k)
	}
	multi := w9_path(tr, "deckhand.palette", "action:select_next_occurrence")
	testing.expect(t, strings.contains(w9_texts(tr, multi), "Not in the web editor"), "editor limitation is not a host-only action")
	bigger := w9_path(tr, "deckhand.palette", "action:text_bigger")
	testing.expect_value(t, uiir.str_get(tr, tr.actions[tr.nodes[bigger].events[.Press]].id), "palette_device")
	testing.expect(t, .Disabled in tr.nodes[w9_path(tr, "deckhand.palette", "quick:inbox")].flags, "quick alias respects atlas_offered")
	// Same titles: only Claude Bridge provenance removes a saved result, regardless
	// of whether it arrived from the selected folder, Chats or the library index.
	host_set_view(&h, "sessions", `{"history":[
		{"id":"c1a0deb0-1d6e-4812-b123-123456789abc","harness":"claude","title":"Harbor","project_id":7},
		{"id":"real","harness":"claude","title":"Harbor","project_id":7},
		{"id":"old","harness":"claude","title":"Harbor","project_id":7}],
		"chat_history":[{"id":"pinned","harness":"claude","pinned":true,"title":"Harbor","project_id":7}]}`)
	host_set_view(&h, "library", `{"bridge_mirrors":{"old":true,"pinned":true,"pi":true},"history":[
		{"id":"old","harness":"claude","title":"Harbor","project_id":7},
		{"id":"pi","harness":"pi","title":"Harbor","project_id":7}]}`)
	host_update(&h)
	w9_fire(t, &h, p, "change", `{"value":"Harbor"}`, "deckhand.palette", "query")
	for id in ([]string{"real", "pinned", "pi"}) do testing.expect(t, w9_path(tr, "deckhand.palette", fmt.tprintf("session:%s", id)) != 0, id)
	for id in ([]string{"old", "c1a0deb0-1d6e-4812-b123-123456789abc"}) do testing.expect(t, w9_path(tr, "deckhand.palette", fmt.tprintf("session:%s", id)) == 0, id)
	w9_fire(t, &h, p, "change", `{"value":"new session"}`, "deckhand.palette", "query")
	e := w9_fire(t, &h, p, "press", "", "deckhand.palette", "action:new_session")
	testing.expect(t, w9_effect(e, `"widget":"picker:new_session"`), "search opens the selected project's launcher")
	w9_fire(t, &h, p, "change", `{"value":""}`, "deckhand.palette", "query")
	e = w9_fire(t, &h, p, "press", "", "deckhand.palette", "quick:shortcuts")
	testing.expect(t, w9_effect(e, `"widget":"shortcuts"`))
	e = w9_fire(t, &h, p, "press", "", "deckhand.palette", "quick:all_sessions")
	testing.expect(t, w9_effect(e, `"action":"focus_session"`, `"session":44`), "Deck: every session toggles back, unlike Deck")
	e = w9_fire(t, &h, p, "press", "", "deckhand.palette", "action:machine_add")
	testing.expect(t, w9_effect(e, `"action":"set_focus"`, `"widget":"settings:machine_add"`))
	e = w9_fire(t, &h, p, "press", "", "deckhand.palette", "path:readme")
	testing.expect(t, w9_effect(e, `"action":"show_file"`, `"path":"@abc/readme"`) && !w9_effect(e, "/unexpected"))
	host_set_view(&h, "status", `{"focus_widget":"palette","focus_target":"open_file","session_project":7}`)
	host_update(&h)
	testing.expect(t, w9_path(tr, "deckhand.palette", "quick:deck") == 0, "files only")
	e = w9_fire(t, &h, p, "change", `{"value":"needle"}`, "deckhand.palette", "query")
	testing.expect(t, w9_effect(e, `"action":"find_files"`, `"query":"needle"`, `"root":"@abc"`))
	host_set_view(&h, "web_result", `{"last_result":{"seq":1,"command":"find_files","ok":true,"data":{"root":"@def","query":"needle","paths":["needle.ts"]}}}`)
	host_update(&h)
	testing.expect(t, w9_path(tr, "deckhand.palette", "path:needle.ts") == 0, "a reply from a different project is stale")
	host_set_view(&h, "web_result", `{"last_result":{"seq":2,"command":"find_files","ok":true,"data":{"root":"@abc","query":"needle","paths":["a/b/needle.ts","../needle.ts","/needle.ts"]}}}`)
	host_update(&h)
	testing.expect(t, w9_path(tr, "deckhand.palette", "path:../needle.ts") == 0 && w9_path(tr, "deckhand.palette", "path:/needle.ts") == 0, "only relative paths within the project")
	e = w9_fire(t, &h, p, "submit", "", "deckhand.palette", "query")
	testing.expectf(t, w9_effect(e, `"action":"show_file"`, `"path":"@abc/a/b/needle.ts"`), "relative open: %v", e)
	w9_focus(&h, "palette")
	w9_fire(t, &h, p, "press", "", "deckhand.palette", "action:browser_find")
	e = w9_fire(t, &h, p, "submit", `{"value":"phrase"}`, "deckhand.palette", "query")
	testing.expect(t, w9_effect(e, `"action":"browser_find"`, `"text":"phrase"`, `"tab_id":57`), "search the chosen browser tab")
	host_set_view(&h, "status", `{"focus_widget":"atlas","focus_target":"inbox"}`)
	host_update(&h)
	testing.expect(t, .Selected in tr.nodes[w9_path(tr, "deckhand.atlas", "section:inbox")].flags, "the Atlas Inbox, not Chat")
	host_set_view(&h, "settings", `{"items":[{"id":"machine_add","section":"machines","label":"Add a machine…","kind":"button"}]}`)
	host_set_view(&h, "status", `{"focus_widget":"settings","focus_target":"machine_add"}`)
	host_update(&h)
	testing.expect(t, w9_path(tr, "deckhand.settings", "setting:machine_add") != 0, "the named Settings row")
	testing.expect_value(t, len(h.diags), 0)
}

// The library must search all records, but materialize only a page of controls.
// Put 1,600 records in each list at once, without raising the stock VM limits.
@(test)
w09_large_library :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	ws, ss := strings.builder_make(context.temp_allocator), strings.builder_make(context.temp_allocator)
	strings.write_string(&ws, `{"selected":4,"items":[{"id":9000,"group":"chats","label":"Chats"}`)
	for i in 1 ..= 1600 {
		fmt.sbprintf(&ws, `,{{"id":%d,"label":"Project %04d","name":"","machine":0,"cwd":"/code/p%04d","pinned":%v,"repo":true,"missing":false}}`, i, i, i, i == 3)
	}
	strings.write_string(&ws, `]}`)
	strings.write_string(&ss, `{"open":[{"id":5,"project":4,"title":"Working"},{"id":6,"project":9000,"title":"Notes"}]`)
	for list, j in ([]string{"history", "chat_history"}) {
		fmt.sbprintf(&ss, `,%q:[`, list)
		for i in 1 ..= 1600 {
			if i > 1 do strings.write_byte(&ss, ',')
			fmt.sbprintf(&ss, `{{"id":"%s-%d","title":"%s %04d","harness":"codex","project_id":%d,"resume_id":"saved-%d","gone":false}}`, list, i, j == 0 ? "Session" : "Chat", i, j == 0 ? 4 : 9000, i)
		}
		strings.write_byte(&ss, ']')
	}
	strings.write_byte(&ss, '}')
	h: Host
	defer host_destroy(&h)
	if !w9_start(t, &h, &pkg, {{"workspaces", strings.to_string(ws)}, {"sessions", strings.to_string(ss)}}) do return
	// Walk the actual Next controls. Every expected id appears once, with a
	// press binding; disabled Next marks the end, not an arbitrary render cap.
	walk :: proc(t: ^testing.T, h: ^Host, comp, next, prefix: string) {
		tr := &h.profiles[PROFILE_DESKTOP].tree
		seen := make(map[string]bool, context.temp_allocator)
		peak := 0
		for {
			peak = max(peak, len(tr.nodes))
			before := len(seen)
			for n in tr.nodes {
				key := uiir.str_get(tr, n.key)
				if !strings.has_prefix(key, prefix) do continue
				if !testing.expectf(t, key not_in seen && n.events[.Press] != 0, "duplicate or inert %s", key) do return
				seen[strings.clone(key, context.temp_allocator)] = true
			}
			button := w9_path(tr, comp, next)
			if !testing.expect(t, len(seen) > before && button != 0, "a page advances") do return
			if .Disabled in tr.nodes[button].flags do break
			w9_fire(t, h, PROFILE_DESKTOP, "press", "", comp, next)
		}
		testing.expect_value(t, len(seen), 1600)
		for i in 1 ..= 1600 do testing.expect(t, fmt.tprintf("%s%d", prefix, i) in seen, prefix)
		testing.expect(t, peak < uiir.MAX_NODES_PER_COMPONENT, "bounded whole tree")
		fmt.printf("%s %s: %d clickable rows, peak %d nodes in whole tree\n", comp, prefix, len(seen), peak)
	}
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		tr := &h.profiles[p].tree
		if p == PROFILE_DESKTOP do w9_fire(t, &h, p, "press", "", "deckhand.projects", "open:projects")
		w9_focus(&h, "picker")
		if !testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:]) do return
		testing.expect(t, len(tr.nodes) < uiir.MAX_NODES_PER_COMPONENT, "bounded picker tree")
		list := w9_path(tr, "deckhand.picker", "projects", "list")
		first := tr.nodes[list].first_child
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[first].key), "row:4")
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[tr.nodes[first].next_sibling].key), "row:3")
		if p == PROFILE_DESKTOP do walk(t, &h, "deckhand.picker", "session_next", "resume:history-")
		else do w9_fire(t, &h, p, "press", "", "deckhand.picker", "session_next")
		testing.expect(t, w9_path(tr, "deckhand.picker", "resume:history-1") == 0)
		w9_fire(t, &h, p, "change", `{"value":"Session 1600"}`, "deckhand.picker", "session_filter")
		e := w9_fire(t, &h, p, "press", "", "deckhand.picker", "resume:history-1600")
		testing.expect(t, w9_effect(e, `"action":"open_session"`, `"project_id":4`, `"pi_session_id":"saved-1600"`))
		e = w9_fire(t, &h, p, "submit", "", "deckhand.picker", "session_filter")
		testing.expect(t, w9_effect(e, `"pi_session_id":"saved-1600"`))
		if p == PROFILE_DESKTOP {
			walk(t, &h, "deckhand.picker", "project_next", "project:")
			w9_fire(t, &h, p, "press", "", "deckhand.picker", "project_prev")
			w9_fire(t, &h, p, "change", `{"value":"Project"}`, "deckhand.picker", "filter")
		}
		w9_fire(t, &h, p, "press", "", "deckhand.picker", "project_next")
		testing.expect(t, w9_path(tr, "deckhand.picker", "project:4") == 0, "selected project not on second page")
		w9_fire(t, &h, p, "press", "", "deckhand.picker", "create")
		e = w9_fire(t, &h, p, "press", "", "deckhand.picker", "start")
		testing.expect(t, w9_effect(e, `"project_id":61`), "Start uses the visible first project")
		w9_fire(t, &h, p, "change", `{"value":"Project 1600"}`, "deckhand.picker", "filter")
		testing.expect(t, .Selected in tr.nodes[w9_path(tr, "deckhand.picker", "project:1600")].flags)
		e = w9_fire(t, &h, p, "submit", "", "deckhand.picker", "filter")
		testing.expect(t, w9_effect(e, `"action":"select_project"`, `"project_id":1600`))
		e = w9_fire(t, &h, p, "press", "", "deckhand.picker", "start")
		testing.expect(t, w9_effect(e, `"action":"new_chat"`, `"project_id":1600`))
		w9_fire(t, &h, p, "change", `{"value":"No matches"}`, "deckhand.picker", "filter")
		testing.expect(t, w9_path(tr, "deckhand.picker", "start") == 0, "a filtered-out project cannot launch")
		// Leave launch options before switching to Chats.
		w9_focus(&h, "")
		w9_focus(&h, "picker")
		e = w9_fire(t, &h, p, "press", "", "deckhand.projects", "footer", "chats")
		testing.expect(t, w9_effect(e, `"widget":"picker:chats"`))
		host_set_view(&h, "status", `{"focus_widget":"picker","focus_target":"chats"}`)
		host_update(&h)
		if !testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:]) do return
		testing.expect(t, len(tr.nodes) < uiir.MAX_NODES_PER_COMPONENT, "bounded chats tree")
		w9_fire(t, &h, p, "press", "", "deckhand.chats", "next")
		e = w9_fire(t, &h, p, "submit", "", "deckhand.chats", "query")
		testing.expect(t, w9_effect(e, `"pi_session_id":"saved-60"`), "Enter targets the visible page after an open chat")
		if p == PROFILE_DESKTOP {
			w9_fire(t, &h, p, "press", "", "deckhand.chats", "prev")
			walk(t, &h, "deckhand.chats", "next", "resume:chat_history-")
		}
		w9_fire(t, &h, p, "change", `{"value":"Chat 1600"}`, "deckhand.chats", "query")
		e = w9_fire(t, &h, p, "submit", "", "deckhand.chats", "query")
		testing.expect(t, w9_effect(e, `"action":"open_session"`, `"project_id":9000`, `"pi_session_id":"saved-1600"`))
		w9_focus(&h, "palette")
		w9_fire(t, &h, p, "change", `{"value":"Session"}`, "deckhand.palette", "query")
		w9_fire(t, &h, p, "press", "", "deckhand.palette", "next")
		testing.expect(t, w9_path(tr, "deckhand.palette", "session:history-61") != 0)
		if p == PROFILE_DESKTOP {
			w9_fire(t, &h, p, "press", "", "deckhand.palette", "prev")
			walk(t, &h, "deckhand.palette", "next", "session:history-")
		}
		w9_fire(t, &h, p, "change", `{"value":"Session 1600"}`, "deckhand.palette", "query")
		e = w9_fire(t, &h, p, "submit", "", "deckhand.palette", "query")
		testing.expect(t, w9_effect(e, `"project_id":4`, `"pi_session_id":"saved-1600"`))
		testing.expect(t, len(tr.nodes) < uiir.MAX_NODES_PER_COMPONENT, "bounded palette tree")
		testing.expect_value(t, uiir.uiir_check(tr), "")
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
		w9_focus(&h, "")
	}
}

@(test)
bridge_session_keys :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w9_start(t, &h, &pkg, W9_VIEWS[:]) do return
	p :: PROFILE_DESKTOP
	tr := &h.profiles[p].tree
	for mode in ([]string{"expanded", "collapsed", "files"}) {
		if mode == "collapsed" do w9_fire(t, &h, p, "press", "", "deckhand.sidebar", "collapse")
		if mode == "files" {
			host_set_view(&h, "status", `{"left_open":false,"left_tab":"files","current_session":5,"active_tab":11}`)
			host_update(&h)
		}
		want := mode == "expanded" ? []int{4,6,5,8} : []int{5,6,4}
		count := 0
		for n in tr.nodes {
			if n.focus.shortcut < 18 || n.focus.shortcut > 23 do continue
			i := int(n.focus.shortcut) - 18
			if !testing.expect(t, i == count && i < len(want), mode) do continue
			if mode != "expanded" do testing.expect(t, !n.focus.focusable && .Hidden in tr.nodes[n.parent].flags, "not in layout or tab order")
			a := tr.actions[n.events[.Press]]
			testing.expect_value(t, uiir.str_get(tr, a.id), "focus_session")
			testing.expect_value(t, uiir.str_get(tr, a.args_json), fmt.tprintf(mode == "expanded" ? `{{"reopen":true,"session":%d}}` : `{{"session":%d}}`, want[i]))
			count += 1
		}
		testing.expectf(t, count == len(want), "%s: %d keys", mode, count)
	}
}

@(test)
bridge_optional_filter :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w9_start(t, &h, &pkg, W9_VIEWS[:]) do return
	host_set_view(&h, "status", `{"current_session":0}`)
	for filter in ([]string{"", `"filter":"other",`, `"only_waiting":true,`, `"only_pinned":true,`, `"only_running":true,`, ""}) {
		host_set_view(&h, "sessions", strings.concatenate({`{`, filter, `"open":[{"id":4,"waiting":true},{"id":5,"working":true,"question":true,"quick":"running"}]}`}, context.temp_allocator))
		host_update(&h)
		for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
			tr := &h.profiles[p].tree
			testing.expect_value(t, uiir.uiir_check(tr), "")
			if p == PROFILE_DESKTOP {
				testing.expect_value(t, w9_path(tr, "deckhand.sidebar", "session:4") != 0, filter == "" || filter == `"only_waiting":true,`)
				testing.expect_value(t, w9_path(tr, "deckhand.sidebar", "session:5") != 0, filter == "" || filter == `"only_running":true,`)
			} else {
				testing.expect(t, w9_path(tr, "deckhand.compact_home") != 0 && w9_path(tr, "deckhand.sidebar") == 0, "compact home owns no-session view")
			}
		}
	}
}

// Requirements (docs/PROTOCOL.md §5, a row's details): a card's dialog shows its whole task,
// wrapped and never cut, however long, in the dialog's scrolling body (its header and actions
// stay put); its latest output, tokens, cost, skills and start; and Open output, its default
// action, when it is clickable. A shell's dialog shows its whole command, folder, exit code and
// output. A row without them shows none of them, and no Open output when it can't be opened.
@(test)
w09_inspector_row_details :: proc(t: ^testing.T) {
	TASK :: "Review the sidebar layout.\n\nFirst paragraph: check every card at 280 points wide and keep the task readable on two lines.\n\nSecond paragraph: open each dialog and confirm long tasks are never cut, then report what you changed.\n\nThird paragraph: run the scenes."
	OUTPUT :: "ok 1 cards\nok 2 dialogs\n# pass 2"
	agents := fmt.tprintf(`{{"items":[{{"session":5,"tab":10,"kind":"pi","state":"working","harness":"pi","action_items":[],"panels":[` +
		`{{"id":"subagents","title":"Subagents","rows":[` +
		`{{"id":"w1","text":"● reviewer 2m14s","title":"reviewer","subtitle":"Review the sidebar layout.","badge":"Running","tone":"accent","chips":["claude-sonnet-4-5","high","84k/200k"],"clickable":true,"actions":[],` +
		`"task":%q,"output":%q,"skills":["deckhand","tdd"],"tokens_in":120000,"tokens_out":9000,"tokens_cache":305000,"context_tokens":84000,"context_limit":200000,"cost":"$0.42","started_at":"14:05"}},` +
		`{{"id":"w2","text":"● writer 5s","title":"writer","badge":"Running","tone":"accent","clickable":false,"actions":[]}}]}},` +
		`{{"id":"shells","title":"Shells","rows":[` +
		`{{"id":"sh1","text":"sh1 exited, processes left in its group","tone":"warning","clickable":true,"actions":[],"task":"npm run dev\n  --port 3000","cwd":"/repo/web","exit_code":1,"output":"ready on :3000","started_at":"14:01"}},` +
		`{{"id":"sh1","text":"  npm run dev","tone":"muted","clickable":true,"actions":[]}},` +
		`{{"id":"sh2","text":"sh2 5s","tone":"accent","actions":[]}},{{"id":"sh2","text":"  make","tone":"muted","actions":[]}}]}}]}}]}}`, TASK, OUTPUT)
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	views := w9_views_with("agents", agents)
	if !w9_start(t, &h, &pkg, views[:]) do return
	host_set_view(&h, "status", `{"current_session":5,"active_tab":10,"machine":0,"allowed":{"panel.action":true}}`)
	host_update(&h)
	tree := &h.profiles[PROFILE_DESKTOP].tree
	text :: proc(tree: ^uiir.Tree, path: ..string) -> string {
		n := w9_path(tree, ..path)
		return n == 0 ? "" : uiir.str_get(tree, tree.nodes[n].text)
	}
	value :: proc(tree: ^uiir.Tree, path: ..string) -> string {
		n := w9_path(tree, ..path)
		v := n == 0 ? 0 : w9_under(tree, n, "value")
		return v == 0 ? "" : uiir.str_get(tree, tree.nodes[v].text)
	}
	testing.expect(t, strings.contains(w9_texts(tree, w9_path(tree, "row:w1", "meta")), "$0.42"), "the cost on the card")
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "row:w1", "inspect")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	task := w9_path(tree, "crew_dialog", "task", "text")
	testing.expect(t, task != 0, "the task")
	if task != 0 {
		testing.expect_value(t, uiir.str_get(tree, tree.nodes[task].text), TASK)
		testing.expect(t, .Wrap in tree.nodes[task].flags && tree.nodes[task].flags & {.Elide_End, .Elide_Middle} == {}, "wrapped, never cut")
		// in the scrolling body; the actions are not
		body := u32(0)
		for p := tree.nodes[task].parent; p != 0; p = tree.nodes[p].parent do if tree.nodes[p].kind == .Scroll do body = p
		testing.expect(t, body != 0 && uiir.str_get(tree, tree.nodes[body].key) == "dialog_body", "the body scrolls")
		testing.expect(t, w9_under(tree, body, "act:default") == 0 && w9_path(tree, "crew_dialog", "actions", "act:default") != 0, "the actions stay below it")
	}
	testing.expect_value(t, text(tree, "crew_dialog", "output", "text"), OUTPUT)
	for f in ([][2]string{{"tokens", "120k in · 9k out · 305k cached"}, {"cost", "$0.42"}, {"skills", "deckhand, tdd"}, {"started", "14:05"}, {"context", "84k of 200k tokens · 42%"}}) {
		got := value(tree, "crew_dialog", f[0])
		testing.expectf(t, got == f[1], "%s: %q", f[0], got)
	}
	eff := w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "crew_dialog", "act:default")
	testing.expectf(t, w9_effect(eff, `"action":"panel.action"`, `"action":"default"`, `"row":"w1"`, `"tab_id":10`), "Open output: %v", eff)
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, w9_path(tree, "crew_dialog") == 0, "an action puts the details away")
	// a card without details: none of them, and nothing to open
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "row:w2", "inspect")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, w9_path(tree, "crew_dialog") != 0, "its details")
	for k in ([]string{"task", "output", "tokens", "cost", "skills", "started", "act:default"}) do testing.expectf(t, w9_path(tree, "crew_dialog", k) == 0, "no %s", k)
	w9_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "deckhand.inspector", "crew_dialog")
	// a shell: its whole command, folder, exit code, start and output; Open output
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "panel:10:shells", "row:sh1", "inspect")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, text(tree, "shell_dialog", "command"), "npm run dev\n  --port 3000")
	for f in ([][2]string{{"cwd", "/repo/web"}, {"exit", "1"}, {"started", "14:01"}}) {
		got := value(tree, "shell_dialog", f[0])
		testing.expectf(t, got == f[1], "%s: %q", f[0], got)
	}
	testing.expect_value(t, text(tree, "shell_dialog", "output", "text"), "ready on :3000")
	eff = w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "shell_dialog", "act:default")
	testing.expectf(t, w9_effect(eff, `"action":"default"`, `"row":"sh1"`, `"panel":"shells"`), "Open output: %v", eff)
	w9_fire(t, &h, PROFILE_DESKTOP, "press", "", "panel:10:shells", "row:sh2", "inspect")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, text(tree, "shell_dialog", "command"), "make")
	for k in ([]string{"cwd", "exit", "started", "output", "act:default"}) do testing.expectf(t, w9_path(tree, "shell_dialog", k) == 0, "no %s", k)
	testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
}

// A compact active session owns the viewport. Only another open, non-home
// session's core attention tier can light Back, never raw waiting flags.
@(test)
compact_session_shell :: proc(t: ^testing.T) {
	pkg := w9_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w9_start(t, &h, &pkg, W9_VIEWS[:]) do return
	C :: PROFILE_COMPACT
	ct := &h.profiles[C].tree
	for key in ([]string{"navigator", "work.bar", "inspector", "waiting_dot"}) do testing.expectf(t, w9_path(ct, key) == 0, "no %s", key)
	host_set_view(&h, "sessions", `{"open":[{"id":5,"project":1,"title":"Ship it","attention_tier":"needs_you"},{"id":9,"home":true,"attention_tier":"needs_you"}]}`)
	host_update(&h)
	testing.expect(t, w9_path(ct, "waiting_dot") == 0)
	host_set_view(&h, "sessions", `{"open":[{"id":5,"project":1,"title":"Ship it"},{"id":4,"attention_tier":"needs_you"}]}`)
	host_update(&h)
	for key in ([]string{"back", "waiting_dot", "status_dot", "title", "tabs", "read", "actions"}) do testing.expectf(t, w9_path(ct, "session_head", key) != 0, "header: %s", key)
	testing.expect(t, strings.contains(w9_texts(ct, w9_path(ct, "session_head", "title")), "Shell · Deckhand"))
	testing.expect(t, strings.contains(w9_texts(ct, w9_path(ct, "session_head", "tabs")), "13"), "12 tabs and one worker")
	i := w9_path(ct, "shell", "terminal")
	testing.expect(t, i != 0 && ct.nodes[i].surface.view == 11 && .Mirror not_in ct.nodes[i].flags)
	if w9_path(ct, "session_head") == 0 do return
	host_set_view(&h, "agents", `{"items":[{"session":5,"tab":10,"panels":[{"id":"crew","rows":[{"id":"worker","text":"worker"},{"text":"detail"},{"indent":1,"id":"step"},{"id":"old","badge":"closed"}]}]}]}`)
	host_update(&h)
	testing.expect(t, strings.contains(w9_texts(ct, w9_path(ct, "session_head", "tabs")), "13"), "only open worker cards count")
	for key in ([]string{"read", "actions", "tabs"}) {
		w9_fire(t, &h, C, "press", "", "session_head", key)
		if key == "read" {
			testing.expect(t, w9_path(ct, "approval", "approve:7") != 0, "the confirmation stays above the sheet")
			host_set_view(&h, "attention", `{"confirmations":[]}`)
			host_update(&h)
		}
		if key == "actions" {
			for action in ([]string{"text_smaller", "text_bigger", "term_copy", "term_select", "term_paste", "term_interrupt", "inspect_ui"}) do testing.expectf(t, w9_path(ct, "session_sheet", action) != 0, "actions: %s", action)
		}
		testing.expect(t, w9_path(ct, "session_sheet", "close") != 0)
		if key != "tabs" do w9_fire(t, &h, C, "press", "", "session_sheet", "close")
	}
	testing.expect(t, w9_effect(w9_fire(t, &h, C, "press", "", "session_sheet", "tab:10"), `"action":"focus_tab"`, `"tab_id":10`))
	testing.expect(t, w9_path(ct, "session_sheet") == 0)
	host_set_view(&h, "tabs", `{"items":[{"id":11,"session":5,"kind":"shell","title":""}]}`)
	host_update(&h)
	w9_fire(t, &h, C, "press", "", "session_head", "read")
	testing.expect(t, strings.contains(w9_texts(ct, w9_path(ct, "session_sheet", "output")), "shell"), "untitled output uses the tab kind")
	for widget in ([]string{"settings", "palette"}) {
		host_set_view(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":11,"focus_widget":%q}}`, widget))
		host_update(&h)
		testing.expectf(t, w9_path(ct, "session_head") != 0 && w9_path(ct, "terminal") != 0 && w9_path(ct, "inspector") == 0, "%s keeps the compact shell", widget)
		testing.expect(t, w9_path(ct, "session_sheet") == 0, "only the core overlay is visible")
	}
	host_set_view(&h, "status", W9_VIEWS[2][1])
	host_update(&h)
	testing.expect(t, w9_path(ct, "session_sheet") != 0)
	testing.expect(t, w9_effect(w9_fire(t, &h, C, "press", "", "session_head", "back"), `"action":"show_no_session"`))
	testing.expect(t, w9_path(ct, "session_sheet") == 0, "Back clears the sheet before leaving")
	testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
}
