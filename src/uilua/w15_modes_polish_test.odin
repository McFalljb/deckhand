package uilua

// Study 06: secondary pages must keep their populated rows, commands and stable sibling
// identities on a phone as well as on the desktop. Filtering tools must be reversible.
import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

@(test)
w15_modes_polish :: proc(t: ^testing.T) {
	views := [][2]string{
		{"workspaces", `{"selected":7,"docks":[{"id":"harbor","name":"Harbor","project":7,"resources":[{"alias":"api","method":"worktree","branch":"review","live_write":true,"live_write_warning":"Shared Git data"}]},{"id":"beacon","name":"Beacon","project":8,"resources":[]}]}`},
		{"status", `{"current_session":5,"active_tab":10}`},
		{"docs", `{"items":[{"session":5,"tab":10,"doc":4,"kind":"editor","name":"main.odin"}]}`},
		{"files", `{"root":"/project","entries":[{"name":"main.odin","rel":"main.odin","path":"/project/main.odin"}]}`},
		{"window", `{"atlas_section":"inbox","atlas_serial":1}`},
		{"atlas", `{"tab":42,"safety":{"mods_paused":true},"inbox":{"items":[{"id":"p1","kind":"customization","summary":"Update instructions","scope":"Harbor"}]},"log":{"items":[{"change_id":9,"ts":1709251200,"actor":"atlas","kind":"customization","action":"approved","entry":"Update instructions","undoable":true}]}}`},
		{"tools", `{"project":{"id":7,"label":"Harbor","harness":"pi"},"adapters":[{"id":"pi","name":"pi"}],"caps":[{"harness":"pi","kind":"skills","ops":["local_activate"]}],` +
			`"catalog":{"items":[{"id":"skill:review","kind":"skills","name":"Review","here":{"on":true,"source":"workspace","runtime":"confirmed_loaded"}},{"id":"skill:lint","kind":"skills","name":"Lint","here":{"on":true,"source":"workspace","runtime":"pending_reload"}}]},` +
			`"templates":{"items":[{"id":"base","name":"Base","rev":1,"harness":"pi","selections":[{"id":"skill:lint","mode":"on"}]}]},` +
			`"instructions":{"shared":{"present":true,"doc":7},"plans":[{"harness":"pi","evidence":"fresh","apply":"reload","layers":[{"kind":"shared","present":true,"delivery":"managed"}]}]}}`},
		{"agents", `{"access":{"grants":[{"id":1,"harness":"pi","profile":"work","state":"active","duration":"session","last_used_ts":1709251199,"actions":["mod_source"],"targets":[{"kind":"project","label":"Harbor"}]}],"groups":[{"id":3,"grant":1,"target":{"kind":"project","label":"Harbor"},"commits":2,"state":"closed"}]}}`},
	}
	// Place the eight real components together, independent of the window's active mode.
	root :: `return ui.component{id="deckhand.root",render=function() return ui.column{key="modes",
		ui.use("deckhand.atlas",{key="atlas"}),ui.use("deckhand.ide",{key="ide"}),
		ui.use("deckhand.agent_setup",{key="project:7"}),ui.use("deckhand.templates",{key="templates"}),
		ui.use("deckhand.instructions",{key="instructions"}),ui.use("deckhand.agent_access",{key="access"}),
		ui.use("deckhand.edit_ui",{key="edit"}),ui.use("deckhand.dry_dock_workspace",{key="dock"})} end}`
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	for &f in pkg.files do if f.path == "deckhand/root.lua" {
		delete(f.source, pkg.files.allocator)
		f.source = strings.clone(root, pkg.files.allocator)
	}
	package_seal(&pkg)
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	h.view_rev = 1
	for v in views do testing.expect(t, host_set_view(&h, v[0], v[1]), v[0])
	if !testing.expectf(t, host_reload(&h, &pkg), "load: %v", h.diags[:]) do return
	lookup :: proc(tree: ^uiir.Tree, key: string) -> u32 {
		for n, i in tree.nodes do if uiir.str_get(tree, n.key) == key do return u32(i)
		return 0
	}
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		host_activate(&h, p)
		tree := &h.profiles[p].tree
		for key in ([]string{"card:p1", p == PROFILE_DESKTOP ? "tab:10" : "file:10", "tool:skill:review", "tool:skill:lint", "template:base", "plan:pi", "grant:1", "group:3", "comp:deckhand.ide", "res:api", "dock:beacon"}) {
			testing.expectf(t, lookup(tree, key) != 0, "%d: populated %s", p, key)
		}
		if p == PROFILE_DESKTOP {
			// The native menus scene addresses the rename action by its direct key path.
			file := lookup(tree, "path:main.odin")
			ok, err := host_event(&h, p, tree.nodes[file].id, "context", "")
			testing.expect(t, ok, err)
			host_update(&h)
			rename := lookup(tree, "rename")
		testing.expect(t, tree.nodes[rename].parent == lookup(tree, "file_menu"))
			ok, err = host_event(&h, p, tree.nodes[rename].id, "press", "")
			testing.expect(t, ok, err)
			host_update(&h)
			form := lookup(tree, "file_form")
			testing.expect(t, form != 0 && tree.nodes[lookup(tree, "file_go")].parent == form, "file_form/file_go")
		}
		used := lookup(tree, "used")
		testing.expect_value(t, uiir.str_get(tree, tree.nodes[used].text), "Last use: 2024-02-29 · 23:59 UTC")
		for query in ([]string{"rEVieW", ""}) {
			i := lookup(tree, "tool_search")
			if !testing.expect(t, i != 0, "tool search") do break
			ok, err := host_event(&h, p, tree.nodes[i].id, "change", fmt.tprintf(`{{"value":"%s"}}`, query))
			testing.expect(t, ok, err)
			host_update(&h)
			testing.expect(t, lookup(tree, "tool:skill:review") != 0 && (lookup(tree, "tool:skill:lint") == 0) == (query != ""), "filter and clear")
		}
		for tab in ([]string{"section:log", "section:memory", "section:inbox"}) {
			i := lookup(tree, tab)
			if !testing.expect(t, i != 0, tab) do break
			ok, err := host_event(&h, p, tree.nodes[i].id, "press", "")
			testing.expect(t, ok, err)
			host_update(&h)
			if tab == "section:log" {
				stamp := lookup(tree, "time")
				testing.expect_value(t, uiir.str_get(tree, tree.nodes[stamp].text), "2024-03-01 · 00:00 UTC")
			}
			testing.expect_value(t, uiir.uiir_check(tree), "")
			testing.expect(t, !h.profiles[p].recovery && len(tree.diags) == 0, "clean render")
			for n in tree.nodes[1:] {
				key := uiir.str_get(tree, n.key)
				for j := n.next_sibling; j != 0; j = tree.nodes[j].next_sibling {
					testing.expectf(t, key != uiir.str_get(tree, tree.nodes[j].key), "%d: duplicate sibling %s", p, key)
				}
				if n.kind == .Row && (key == "actions" || key == "controls" || key == "methods") do testing.expectf(t, .Wrap in n.flags, "%s wraps", key)
			}
			for a in tree.actions[1:] {
				id := uiir.str_get(tree, a.id)
				if id == "" || a.kind == 2 do continue
				known := strings.contains(#load("../core/command_table.odin", string), fmt.tprintf(`type = "%s"`, id))
				if a.kind == 1 do known = strings.contains(#load("../actions.odin", string), fmt.tprintf(`id = "%s"`, id)) || strings.contains(#load("../ui_host_bridge.odin", string), fmt.tprintf(`case "%s":`, id))
				testing.expectf(t, known, "known command %s", id)
			}
		}
	}
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
}
