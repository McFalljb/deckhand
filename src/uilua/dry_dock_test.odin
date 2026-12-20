package uilua

// The Dry Dock components (ui/deckhand/components/dry_dock_*.lua) over the bundled package, in
// both profiles. Requirements (Release-Plan D12, core/dry_dock.odin): every tree passes
// uiir_check; a Worktree or Symlink resource shows a live-write mark and the warning, a Clone or
// Copy one never does (toggle-off identity: switching back removes it); a duplicate alias (any
// case or spacing) is marked and Create is disabled until it is fixed; the reopen list filters by
// every word of its query and reopens a dock by selecting its project.

import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

DD_WORKSPACES :: `{"selected":7,"items":[{"id":7,"label":"harbor","name":"Harbor","cwd":"/src/a","missing":false}],` +
	`"docks":[{"id":"harbor","name":"Harbor","workspace":3,"project":7,"recipe":"","created_at":1,"last_opened_at":1,"resources":[` +
	`{"alias":"api","method":"clone","branch":"","live_write":false,"live_write_warning":""},` +
	`{"alias":"snap","method":"copy","branch":"","live_write":false,"live_write_warning":""},` +
	`{"alias":"wt","method":"worktree","branch":"dock/x","live_write":true,"live_write_warning":"Live: a worktree shares the source repository's Git data."},` +
	`{"alias":"web","method":"symlink","branch":"","live_write":true,"live_write_warning":"Live: this is a link to the original."}]},` +
	`{"id":"beacon","name":"Beacon","workspace":4,"project":0,"recipe":"r1","created_at":1,"last_opened_at":0,"resources":[]}],` +
	`"dock_recipes":[{"id":"r1","name":"Review","description":"api only","tools":0,"resources":[{"alias":"api","method":"clone","source":"/src/a","branch":"","live_write":false}]}]}`

// Mount the Yard independently of root routing, in both profiles. Direct focus belongs to the stock overlay.
DD_PLACE_CREATE :: `return ui.component{id = "user.dd_place", slot = "workspace.navigator", order = 50,
select = function(v) return {direct = (v.status or {}).focus_widget == "dry_dock"} end,
render = function(p) return p.direct and ui.row{key = "hidden", hidden = true} or ui.use("deckhand.dry_dock_create", {key = "yard"}) end}`

dd_start :: proc(t: ^testing.T, h: ^Host, pkg: ^Package) -> bool {
	host_init(h)
	h.view_rev = 1
	views := [][2]string{
		{"workspaces", DD_WORKSPACES},
		{"sessions", `{"current":5,"open":[{"id":5,"project":7,"title":"Ship it","home":false}]}`},
		{"status", `{"current_session":5}`},
		{"attention", `{"confirmations":[],"waiting":0}`},
		{"notifications", `{"unread":0,"items":[]}`},
	}
	for v in views do testing.expect(t, host_set_view(h, v[0], v[1]), v[0])
	ok := host_reload(h, pkg)
	testing.expectf(t, ok, "the package loads: %v", h.diags[:])
	return ok
}

dd_pkg :: proc(t: ^testing.T, extra := "") -> Package {
	p: Package
	testing.expect_value(t, package_read_bundled(&p, UI_DIR), "")
	if extra != "" do testing.expect_value(t, package_add(&p, "user/components/dd_place.lua", USER_PROVIDER, .User, extra), "")
	package_seal(&p)
	return p
}

// The first node with key under (and including) node i; 0 if none.
dd_under :: proc(t: ^uiir.Tree, i: u32, key: string) -> u32 {
	if i == 0 do return 0
	if uiir.str_get(t, t.nodes[i].key) == key do return i
	for c := t.nodes[i].first_child; c != 0; c = t.nodes[c].next_sibling {
		if f := dd_under(t, c, key); f != 0 do return f
	}
	return 0
}

dd_key :: proc(t: ^uiir.Tree, key: string) -> u32 {return dd_under(t, t.root, key)}

dd_texts :: proc(t: ^uiir.Tree, i: u32) -> string {
	b := strings.builder_make(context.temp_allocator)
	walk :: proc(t: ^uiir.Tree, i: u32, b: ^strings.Builder) {
		strings.write_string(b, uiir.str_get(t, t.nodes[i].text))
		strings.write_byte(b, '\n')
		for c := t.nodes[i].first_child; c != 0; c = t.nodes[c].next_sibling do walk(t, c, b)
	}
	if i != 0 do walk(t, i, &b)
	return strings.to_string(b)
}

// Fires event on the node with key under the subtree at path (each a key under the previous).
dd_fire :: proc(t: ^testing.T, h: ^Host, p: u8, event: string, args: string, path: ..string) {
	tree := &h.profiles[p].tree
	i := tree.root
	for k in path do i = dd_under(tree, i, k)
	if !testing.expectf(t, i != 0, "%v is in the tree", path) do return
	ok, err := host_event(h, p, tree.nodes[i].id, event, args, tree.generation)
	testing.expectf(t, ok, "%s on %v: %s", event, path, err)
	host_update(h)
}

// The workspace header and Resources view, and the reopen list, in both profiles.
@(test)
dry_dock_workspace_and_reopen :: proc(t: ^testing.T) {
	pkg := dd_pkg(t, DD_PLACE_CREATE)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !dd_start(t, &h, &pkg) do return
	tree := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, uiir.uiir_check(tree), "")
	// the header: the selected project is the dock
	ws := dd_key(tree, "deckhand.dry_dock_workspace")
	testing.expect(t, ws != 0 && dd_under(tree, ws, "header") != 0 && dd_under(tree, ws, "views") != 0, "the dock's header and views")
	for v in ([]string{"view:resources", "view:ide", "view:jobs", "view:tools"}) do testing.expectf(t, dd_under(tree, ws, v) != 0, "%s", v)
	testing.expect(t, dd_under(tree, ws, "add") == 0, "Resources starts collapsed")
	dd_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.dry_dock_workspace", "view:resources")
	ws = dd_key(tree, "deckhand.dry_dock_workspace")
	// live marks: worktree and symlink only
	for alias in ([]string{"api", "snap", "wt", "web"}) {
		row := dd_under(tree, ws, fmt.tprintf("resource:%s", alias))
		live := alias == "wt" || alias == "web"
		testing.expectf(t, row != 0, "%s is listed", alias)
		testing.expectf(t, (dd_under(tree, row, "live") != 0) == live, "%s: live badge %v", alias, live)
		testing.expectf(t, (dd_under(tree, row, "warning") != 0) == live, "%s: warning %v", alias, live)
		testing.expect(t, dd_under(tree, row, "remove") != 0, "a remove action")
	}
	testing.expect(t, strings.contains(dd_texts(tree, dd_under(tree, ws, "resource:web")), "link to the original"), "the core's warning text")
	// the add form: a duplicate alias of the dock's own (any case) is marked, Add disabled
	dd_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":" API "}`, "deckhand.dry_dock_workspace", "add", "alias")
	dd_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"/src/x"}`, "deckhand.dry_dock_workspace", "add", "source")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	add := dd_under(tree, dd_key(tree, "deckhand.dry_dock_workspace"), "add")
	testing.expect(t, dd_under(tree, add, "duplicate") != 0, "a duplicate is marked")
	testing.expect(t, .Disabled in tree.nodes[dd_under(tree, add, "add_button")].flags, "Add is off")
	dd_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"docs"}`, "deckhand.dry_dock_workspace", "add", "alias")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	add = dd_under(tree, dd_key(tree, "deckhand.dry_dock_workspace"), "add")
	testing.expect(t, dd_under(tree, add, "duplicate") == 0 && .Disabled not_in tree.nodes[dd_under(tree, add, "add_button")].flags, "fixed: Add is on")
	// a worktree (or clone) can be given a branch (else it is detached), and Add sends it
	testing.expect(t, dd_under(tree, add, "branch") != 0, "clone: a branch field")
	dd_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.dry_dock_workspace", "add", "method:worktree")
	dd_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":" dock/docs "}`, "deckhand.dry_dock_workspace", "add", "branch")
	host_effects_clear(&h)
	dd_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.dry_dock_workspace", "add", "add_button")
	testing.expectf(t, len(h.effects) == 1 && strings.contains(h.effects[0].json, `"action":"dry_dock_add_resource"`) && strings.contains(h.effects[0].json, `"branch":"dock/docs"`) && strings.contains(h.effects[0].json, `"method":"worktree"`), "add sent with its branch: %v", h.effects[:])
	dd_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.dry_dock_workspace", "add", "method:copy")
	tree = &h.profiles[PROFILE_DESKTOP].tree
	add = dd_under(tree, dd_key(tree, "deckhand.dry_dock_workspace"), "add")
	testing.expect(t, dd_under(tree, add, "branch") == 0, "copy: no branch field")
	host_effects_clear(&h)
	dd_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.dry_dock_workspace", "add", "add_button")
	testing.expectf(t, len(h.effects) == 1 && !strings.contains(h.effects[0].json, `"branch"`), "a copy sends no branch: %v", h.effects[:])
	host_effects_clear(&h)
	// The Bridge enters a canvas, never a modal; inspecting a row does not open a project.
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		yard :: "deckhand.dry_dock_create"
		if p == PROFILE_DESKTOP {
			dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_reopen", "open_docks")
			testing.expectf(t, len(h.effects) == 1 && strings.contains(h.effects[0].json, `"action":"set_left_tab"`) && strings.contains(h.effects[0].json, `"tab":"docks"`) && strings.contains(h.effects[0].json, `"keep_layout":true`), "docks route: %v", h.effects[:])
			host_effects_clear(&h)
		} else {
			testing.expect_value(t, uiir.uiir_check(tr), "")
			testing.expect(t, dd_key(tr, "deckhand.compact_home") != 0, "compact home owns no-tab phone view")
			assert(host_set_view(&h, "status", `{"current_session":5,"left_tab":"docks"}`))
			host_update(&h)
		}
		y := dd_key(tr, yard)
		for k in ([]string{"dock:harbor", "dock:beacon", "recipes", "new", "query", "back_session"}) do testing.expectf(t, dd_under(tr, y, k) != 0, "%s listed", k)
		testing.expect(t, dd_under(tr, y, "dialog") == 0 && .Selected in tr.nodes[dd_under(tr, y, "pick:harbor")].flags, "the selected dock is inspected on the canvas")
		testing.expect(t, .Disabled in tr.nodes[dd_under(tr, y, "dock:beacon")].flags, "no project and no path: cannot open here")
		testing.expect(t, strings.contains(dd_texts(tr, dd_under(tr, y, "back_session")), "Harbor · Ship it"), "named return to the active session")
		dd_fire(t, &h, p, "press", "", yard, "pick:beacon")
		testing.expect(t, len(h.effects) == 0 && strings.contains(dd_texts(tr, dd_under(tr, y, "dock_inspector")), "Beacon"), "selection changes only the Inspector")
		dd_fire(t, &h, p, "change", `{"value":"HARBOR web"}`, yard, "query")
		y = dd_key(tr, yard)
		testing.expect(t, dd_under(tr, y, "dock:harbor") != 0 && dd_under(tr, y, "dock:beacon") == 0 && dd_under(tr, y, "recipe:r1") == 0, "narrowed")
		testing.expect(t, strings.contains(dd_texts(tr, dd_under(tr, dd_under(tr, y, "dock_inspector"), "folder:web")), "Live: this is a link to the original."), "inspector follows filtered selection and warns about symlinks")
		dd_fire(t, &h, p, "press", "", yard, "dock:harbor")
		testing.expectf(t, len(h.effects) == 3 && strings.contains(h.effects[0].json, `"action":"select_project","args":{"project_id":7}`) && strings.contains(h.effects[1].json, `"action":"focus_session","args":{"reopen":true,"session":5}`) && strings.contains(h.effects[2].json, `"tab":"sessions"`), "reopen the selected session: %v", h.effects[:])
		host_effects_clear(&h)
		dd_fire(t, &h, p, "press", "", yard, "back_session")
		testing.expectf(t, len(h.effects) == 1 && strings.contains(h.effects[0].json, `"action":"set_left_tab"`) && strings.contains(h.effects[0].json, `"tab":"sessions"`) && strings.contains(h.effects[0].json, `"keep_layout":true`), "sessions route: %v", h.effects[:])
		host_effects_clear(&h)
		testing.expect_value(t, uiir.uiir_check(tr), "")
		host_state_reset(&h, yard)
		host_update(&h)
	}
	testing.expect_value(t, len(h.diags), 0)
}

// The create form: the live-write callout follows the methods; a duplicate alias disables Create.
@(test)
dry_dock_create_form :: proc(t: ^testing.T) {
	pkg := dd_pkg(t, DD_PLACE_CREATE)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !dd_start(t, &h, &pkg) do return
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		host_activate(&h, p)
		if p == PROFILE_COMPACT {
			// Compact enters the Dry Dock Yard canvas via left_tab="docks" (no-tab sessions shows compact_home).
			assert(host_set_view(&h, "status", `{"current_session":5,"left_tab":"docks"}`))
		}
		host_state_reset(&h, "deckhand.dry_dock_create") // each profile starts from the defaults
		host_update(&h)
		form :: proc(h: ^Host, p: u8) -> (^uiir.Tree, u32) {
			tree := &h.profiles[p].tree
			return tree, dd_key(tree, "deckhand.dry_dock_create")
		}
		tree, f := form(&h, p)
		testing.expect_value(t, uiir.uiir_check(tree), "")
		if !testing.expectf(t, f != 0, "profile %d: the form is placed: %v", p, h.diags[:]) do continue
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "new")
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "project:7", "add_project")
		tree, f = form(&h, p)
		// one Clone row: isolated, no callout
		testing.expect(t, dd_under(tree, f, "live_warning") == 0 && dd_under(tree, f, "isolated") != 0, "clone: isolated")
		for m in ([]string{"symlink", "worktree"}) {
			dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "row:1", fmt.tprintf("method:%s", m))
			tree, f = form(&h, p)
			testing.expectf(t, dd_under(tree, f, "live_warning") != 0 && dd_under(tree, dd_under(tree, f, "row:1"), "live") != 0, "%s: live callout and badge", m)
			testing.expect(t, strings.contains(dd_texts(tree, dd_under(tree, f, "live_warning")), "live"), "it says live")
			testing.expect_value(t, uiir.uiir_check(tree), "")
		}
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "row:1", "method:copy")
		tree, f = form(&h, p)
		testing.expect(t, dd_under(tree, f, "live_warning") == 0 && dd_under(tree, f, "live") == 0, "copy: back to isolated")
		// two rows with the same alias in another case and spacing
		dd_fire(t, &h, p, "change", `{"value":"Dock"}`, "deckhand.dry_dock_create", "name")
		dd_fire(t, &h, p, "change", `{"value":"api"}`, "deckhand.dry_dock_create", "row:1", "alias")
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "folders")
		dd_fire(t, &h, p, "change", `{"value":" API "}`, "deckhand.dry_dock_create", "folder_alias")
		dd_fire(t, &h, p, "change", `{"value":"/src/b"}`, "deckhand.dry_dock_create", "folder_source")
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "add_row")
		tree, f = form(&h, p)
		err := dd_under(tree, dd_under(tree, f, "row:2"), "error")
		testing.expect(t, err != 0 && strings.contains(dd_texts(tree, err), "Duplicate alias"), "the duplicate is marked")
		testing.expect(t, dd_under(tree, dd_under(tree, f, "row:1"), "error") == 0, "the first is fine")
		testing.expect(t, .Disabled in tree.nodes[dd_under(tree, f, "review")].flags && tree.nodes[dd_under(tree, f, "review")].events[.Press] == 0, "Create is off")
		dd_fire(t, &h, p, "change", `{"value":"web"}`, "deckhand.dry_dock_create", "row:2", "alias")
		tree, f = form(&h, p)
		testing.expect(t, dd_under(tree, dd_under(tree, f, "row:2"), "error") == 0 && .Disabled not_in tree.nodes[dd_under(tree, f, "review")].flags, "fixed: Create is on")
		host_effects_clear(&h)
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "review")
		testing.expect(t, len(h.effects) == 0, "review does not create")
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "back")
		// a path or .. in an alias is marked too
		dd_fire(t, &h, p, "change", `{"value":"../x"}`, "deckhand.dry_dock_create", "row:2", "alias")
		tree, f = form(&h, p)
		testing.expect(t, dd_under(tree, dd_under(tree, f, "row:2"), "error") != 0, "traversal marked")
		dd_fire(t, &h, p, "change", `{"value":"web"}`, "deckhand.dry_dock_create", "row:2", "alias")
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "review")
		host_effects_clear(&h)
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "create")
		testing.expectf(t, len(h.effects) == 2 && strings.contains(h.effects[1].json, `"tab":"sessions"`) && strings.contains(h.effects[0].json, `"action":"dry_dock_create"`) && strings.contains(h.effects[0].json, `"alias":"web"`), "create sent: %v", h.effects[:])
		// a recipe loads its rows
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "recipes")
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "recipe:r1")
		tree, f = form(&h, p)
		testing.expect(t, dd_under(tree, f, "row:1") != 0 && dd_under(tree, f, "row:2") == 0, "the recipe's one row")
		testing.expect_value(t, uiir.uiir_check(tree), "")
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "row:1", "remove")
	}
	testing.expect_value(t, len(h.diags), 0)
}

@(test)
dry_dock_web_promotion :: proc(t: ^testing.T) {
	pkg := dd_pkg(t, DD_PLACE_CREATE)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !dd_start(t, &h, &pkg) do return
	delete(h.platform)
	h.platform = strings.clone("web")
	h.view_rev += 1
	assert(host_set_view(&h, "status", `{"allowed":{"add_project":true}}`))
	host_update(&h)
	dd_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.dry_dock_create", "dock:beacon")
	testing.expect(t, len(h.effects) > 0 && strings.contains(h.effects[0].json, `"folder_id":"beacon"`) && !strings.contains(h.effects[0].json, `"cwd"`))
}
