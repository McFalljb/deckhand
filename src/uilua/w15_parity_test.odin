package uilua

// W15 feature parity (the RC feature audit): what the Lua desk must still do that 643a9c1d did,
// over the bundled package, in both profiles. Requirements (docs/GUIDE.md, the audit's findings):
// - Deckhand's update bar and Settings › Updates send update_download, update_later, update_skip
//   and (once ready) update_install, each in the phase it belongs to and never in another; the
//   bar is its own component (an update offered re-renders neither the root nor the sidebar);
// - the navigator's All / Needs you, Sort, Hidden, project rename, and a session's Pin, Hide,
//   Mark as unread and Close session on the desktop (right-click any row) and the phone (…);
// - an exited pi or Claude tab offers Restart; a changed or outdated agent tab Reload; a tab's
//   right-click opens its menu and never closes the tab by itself (Close inside the menu does);
//   New tab opens Codex, Antigravity, Copilot and an app tab;
// - Continue elsewhere… sends pi_handoff with the row's own arguments; Settings › Machines sends
//   machine_connect, and the Mac-only machine_remove and machine_open_page;
// - the IDE's New file, New folder and Rename send create_file, create_dir and rename_path inside
//   the project; a pending comment's Edit sends comment_edit.
// Every action named or carried is a command of src/core/command_table.odin.

import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

@(private = "file")
W15_VIEWS := [?][2]string {
	{"workspaces", `{"selected":1,"items":[{"id":1,"label":"deckhand","name":"Deckhand","machine":0,"missing":false}],` +
		`"machines":[{"no":2,"name":"buildbox","status":"online","os":"linux"}],"docks":[],"dock_recipes":[]}`},
	{"sessions", `{"current":5,"view":"projects","sort":"recent","show_hidden":false,"open":[` +
		`{"id":4,"project":1,"title":"Fix the build","home":false,"machine":0,"pi_session_id":"pi-4","active_tab":40,"shown_at":100,"attention_rank":4,"sort_order":{"recent":2,"attention":3}},` +
		`{"id":5,"project":1,"title":"Ship it","home":false,"machine":0,"pi_session_id":"pi-5","active_tab":10,"shown_at":200,"attention_rank":3,"sort_order":{"recent":1,"attention":2},"working":true},` +
		`{"id":6,"project":1,"title":"Waiting one","home":false,"machine":0,"pi_session_id":"pi-6","active_tab":60,"attention_rank":1,"sort_order":{"recent":3,"attention":1},"waiting":true,"hidden":true}]}`},
	{"status", `{"current_session":5,"active_tab":10,"machine":0}`},
	{"tabs", `{"main_tab":10,"items":[` +
		`{"id":10,"session":5,"kind":"pi","title":"pi","harness":"pi","status":"running","pinned":false,"pane":1,"reload":"changed",` +
		`"handoff":[{"project_id":1,"pi_session_id":"pi-5","to_project_id":8589934593,"run":"run-7","folder":"/home/me/deckhand","machine":2,"label":"buildbox in deckhand"}]},` +
		`{"id":11,"session":5,"kind":"shell","title":"zsh","status":"running","pane":1},` +
		`{"id":12,"session":5,"kind":"claude","title":"claude","harness":"claude","status":"exited","pane":2},` +
		`{"id":13,"session":5,"kind":"pi","title":"old pi","harness":"pi","status":"exited","pinned":true,"pane":2},` +
		`{"id":14,"session":5,"kind":"browser","title":"docs","status":"running","pane":2,"comments":1,"comment_list":[{"id":77,"text":"Make it blue","resolved":false}]}]}`},
	{"panes", `{"sessions":[{"session":5,"focused":1,"zoomed":0,"active_kind":"pi","panes":[{"id":1,"active":10,"kind":"pi","slot":0,"right":2},{"id":2,"active":12,"kind":"claude","slot":1,"left":1}]}]}`},
	{"settings", `{"items":[],"machines":{"enabled":true,"reachable":true,"items":[{"no":2,"name":"buildbox","status":"online","version":"1.2","update":"button"},{"no":3,"name":"nuc","status":"offline","update":"command_only"}]},` +
		`"updates":{"current":"1.0","phase":"none","latest":"1.1","offered":true,"dismissed":false,"checks_off":false,"can_install":true,"cannot":"","message":"","effects":"","signed":true}}`},
	{"files", `{"filter":"","left_tab":"sessions","root":"/p/deckhand","entries":[{"path":"/p/deckhand/src","rel":"src","name":"src","dir":true,"expanded":true},{"path":"/p/deckhand/src/a.odin","rel":"src/a.odin","name":"a.odin","dir":false}]}`},
	{"client", `{"profile":"desktop","platform":"macos"}`},
}

@(private = "file")
w15_start :: proc(t: ^testing.T, h: ^Host, pkg: ^Package, views: [][2]string, platform := "") -> bool {
	testing.expect_value(t, package_read_bundled(pkg, UI_DIR), "")
	host_init(h)
	if platform != "" {
		delete(h.platform)
		h.platform = strings.clone(platform)
	}
	h.view_rev = 1
	for v in views do testing.expect(t, host_set_view(h, v[0], v[1]), v[0])
	ok := host_reload(h, pkg)
	testing.expectf(t, ok, "the package loads: %v", h.diags[:])
	if ok do host_activate(h, PROFILE_COMPACT)
	return ok
}

@(private = "file")
w15_under :: proc(t: ^uiir.Tree, i: u32, key: string) -> u32 {
	if i == 0 do return 0
	if uiir.str_get(t, t.nodes[i].key) == key do return i
	for c := t.nodes[i].first_child; c != 0; c = t.nodes[c].next_sibling {
		if f := w15_under(t, c, key); f != 0 do return f
	}
	return 0
}

@(private = "file")
w15_path :: proc(t: ^uiir.Tree, path: ..string) -> u32 {
	i := t.root
	for k in path do i = w15_under(t, i, k)
	return i
}

@(private = "file")
w15_has :: proc(h: ^Host, p: u8, path: ..string) -> bool {return w15_path(&h.profiles[p].tree, ..path) != 0}

// Fires event on the node at path (it must be there); the effects it made (cleared first).
@(private = "file")
w15_fire :: proc(t: ^testing.T, h: ^Host, p: u8, event: string, args: string, path: ..string) -> []Effect {
	host_effects_clear(h)
	tree := &h.profiles[p].tree
	i := w15_path(tree, ..path)
	if !testing.expectf(t, i != 0, "%s: %v is in the tree", uiir.PROFILE_NAMES[p], path) do return nil
	ok, err := host_event(h, p, tree.nodes[i].id, event, args, tree.generation)
	testing.expectf(t, ok, "%s on %v: %s", event, path, err)
	host_update(h)
	testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	testing.expect_value(t, uiir.uiir_check(&h.profiles[p].tree), "")
	return h.effects[:]
}

// Some effect carries every one of want.
@(private = "file")
w15_effect :: proc(effects: []Effect, want: ..string) -> bool {
	for e in effects {
		all := true
		for w in want do if !strings.contains(e.json, w) do all = false
		if all do return true
	}
	return false
}

@(private = "file")
w15_core_effects :: proc(effects: []Effect) -> int {
	n := 0
	for e in effects do if e.kind == "deck.actions.dispatch" do n += 1
	return n
}

@(private = "file")
w15_set :: proc(h: ^Host, sel, json: string) {
	h.view_rev += 1
	host_set_view(h, sel, json)
	host_update(h)
}

// Settings' section (compact: back to the list first when a section is open)
@(private = "file")
w15_section :: proc(t: ^testing.T, h: ^Host, p: u8, id: string) {
	key := fmt.tprintf("section:%s", id)
	if !w15_has(h, p, "deckhand.settings", key) do w15_fire(t, h, p, "press", "", "deckhand.settings", "done")
	w15_fire(t, h, p, "press", "", "deckhand.settings", key)
}

@(private = "file")
w15_updates :: proc(fields: string) -> string {
	return fmt.tprintf(`{{"items":[],"machines":{{"items":[]}},"updates":{{"current":"1.0","latest":"1.1","signed":true,%s}}}}`, fields)
}

// The update bar and Settings › Updates: each phase's buttons, each the exact command.
@(test)
w15_update_bar_and_settings :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		w15_set(&h, "settings", w15_updates(`"phase":"none","offered":true,"dismissed":false,"can_install":true`))
		if p == PROFILE_DESKTOP {
			w15_set(&h, "client", `{"platform":"macos"}`)
			w15_set(&h, "status", `{"current_session":5,"active_tab":10,"left_open":false,"machine":2}`)
			for component in ([]string{"deckhand.update_bar", "deckhand.handoff"}) {
				tree := &h.profiles[p].tree
				testing.expectf(t, tree.nodes[w15_path(tree, component)].layout.pad[3] >= 72, "%s clears traffic lights", component)
			}
		}
		bar := []string{"deckhand.update_bar"}
		for c in ([][2]string{{"download", "update_download"}, {"later", "update_later"}, {"skip", "update_skip"}}) {
			eff := w15_fire(t, &h, p, "press", "", ..append_elems(bar, c[0]))
			testing.expectf(t, w15_effect(eff, fmt.tprintf(`"action":"%s"`, c[1])), "%s: offered: %s sends %s: %v", uiir.PROFILE_NAMES[p], c[0], c[1], eff)
		}
		testing.expect(t, !w15_has(&h, p, "deckhand.update_bar", "install"), "offered: no Restart to update yet")
		// downloading: says so, no button
		w15_set(&h, "settings", w15_updates(`"phase":"downloading","offered":true,"can_install":true`))
		for k in ([]string{"download", "later", "skip", "install"}) do testing.expectf(t, !w15_has(&h, p, "deckhand.update_bar", k), "downloading: no %s", k)
		testing.expect(t, strings.contains(w15_texts(&h.profiles[p].tree, w15_path(&h.profiles[p].tree, "deckhand.update_bar")), "Downloading"), "downloading: says so")
		// ready: Restart to update and Later
		w15_set(&h, "settings", w15_updates(`"phase":"ready","offered":true,"can_install":true`))
		eff := w15_fire(t, &h, p, "press", "", "deckhand.update_bar", "install")
		testing.expectf(t, w15_effect(eff, `"action":"update_install"`), "ready: Restart to update: %v", eff)
		testing.expect(t, !w15_has(&h, p, "deckhand.update_bar", "download") && !w15_has(&h, p, "deckhand.update_bar", "skip"), "ready: no download or skip")
		// ready, then Later: hidden too
		w15_set(&h, "settings", w15_updates(`"phase":"ready","offered":true,"dismissed":true,"can_install":true`))
		rb := h.profiles[p].tree.nodes[w15_path(&h.profiles[p].tree, "deckhand.update_bar")]
		testing.expect(t, .Hidden in rb.flags && !w15_has(&h, p, "deckhand.update_bar", "install"), "ready, Later: the bar hides")
		// Later'd: hidden (toggle-off identity with nothing offered)
		w15_set(&h, "settings", w15_updates(`"phase":"none","offered":true,"dismissed":true`))
		bn := h.profiles[p].tree.nodes[w15_path(&h.profiles[p].tree, "deckhand.update_bar")]
		testing.expect(t, .Hidden in bn.flags, "Later: the bar hides")
		w15_set(&h, "settings", w15_updates(`"phase":"none","offered":false`))
		bn = h.profiles[p].tree.nodes[w15_path(&h.profiles[p].tree, "deckhand.update_bar")]
		testing.expect(t, .Hidden in bn.flags, "nothing offered: the bar hides")
	}
	// an update offered re-renders the bar only: never the root or the sidebar
	r0, s0 := host_renders(&h, PROFILE_DESKTOP, "deckhand.root"), host_renders(&h, PROFILE_DESKTOP, "deckhand.sidebar")
	w15_set(&h, "settings", w15_updates(`"phase":"none","offered":true`))
	testing.expect(t, host_renders(&h, PROFILE_DESKTOP, "deckhand.root") == r0 && host_renders(&h, PROFILE_DESKTOP, "deckhand.sidebar") == s0, "the root and the sidebar never read updates")
	// Settings › Updates, both profiles
	w15_set(&h, "status", `{"current_session":5,"active_tab":10,"machine":0,"focus_widget":"settings"}`)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		w15_section(t, &h, p, "appearance")
		w15_fire(t, &h, p, "press", "", "deckhand.settings", "sub:updates")
		w15_set(&h, "settings", w15_updates(`"phase":"none","offered":true,"can_install":true`))
		box := []string{"deckhand.settings", "update-status", "update_actions"}
		for c in ([][2]string{{"check", "update_check"}, {"download", "update_download"}, {"later", "update_later"}, {"skip", "update_skip"}}) {
			eff := w15_fire(t, &h, p, "press", "", ..append_elems(box, c[0]))
			testing.expectf(t, w15_effect(eff, fmt.tprintf(`"action":"%s"`, c[1])), "%s: Settings: %s: %v", uiir.PROFILE_NAMES[p], c[0], eff)
		}
		testing.expect(t, !w15_has(&h, p, ..append_elems(box, "install")), "offered: no Restart to update")
		w15_set(&h, "settings", w15_updates(`"phase":"ready","offered":true,"can_install":true`))
		eff := w15_fire(t, &h, p, "press", "", ..append_elems(box, "install"))
		testing.expectf(t, w15_effect(eff, `"action":"update_install"`), "Settings: ready: %v", eff)
		testing.expect(t, !w15_has(&h, p, ..append_elems(box, "download")), "ready: no Download")
		w15_set(&h, "settings", w15_updates(`"phase":"failed","offered":true,"message":"bad signature"`))
		testing.expect(t, strings.contains(w15_texts(&h.profiles[p].tree, w15_path(&h.profiles[p].tree, "deckhand.settings", "update-status")), "bad signature"), "failed: says why")
		testing.expect(t, w15_has(&h, p, ..append_elems(box, "download")), "failed: Download again")
	}
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
}

@(private = "file")
append_elems :: proc(a: []string, b: ..string) -> []string {
	out := make([dynamic]string, 0, len(a) + len(b), context.temp_allocator)
	append(&out, ..a)
	append(&out, ..b)
	return out[:]
}

@(private = "file")
w15_texts :: proc(t: ^uiir.Tree, i: u32) -> string {
	b := strings.builder_make(context.temp_allocator)
	walk :: proc(t: ^uiir.Tree, i: u32, b: ^strings.Builder) {
		n := &t.nodes[i]
		for s in ([]uiir.Str{n.text, n.sem.label, n.sem.desc}) {strings.write_string(b, uiir.str_get(t, s)); strings.write_byte(b, '\n')}
		for c := n.first_child; c != 0; c = t.nodes[c].next_sibling do walk(t, c, b)
	}
	if i != 0 do walk(t, i, &b)
	return strings.to_string(b)
}

// The navigator's view bar and a session's actions, desktop (right-click any row) and phone (…).
@(test)
bridge_menu_parity :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	D :: PROFILE_DESKTOP
	w15_set(&h, "workspaces", `{"selected":2,"items":[{"id":1,"name":"Repo","pinned":true,"pin_index":0,"pin_count":2,"targets":[{"project_id":8,"label":"New session on Build"}]},{"id":2,"name":"Other"},{"id":8,"name":"Repo","machine":2}],"machines":[{"no":2,"name":"Build","status":"online"}]}`)
	w15_set(&h, "sessions", `{"current":5,"open":[{"id":4,"project":1,"agent":"pi","pi_rename":true,"pi_session_id":"pi-4","pinned":true,"pin_index":1,"pin_count":2,"handoff":[{"project_id":1,"pi_session_id":"pi-4","to_project_id":8,"folder":"/remote/repo","run":"run7","label":"Build"}]},{"id":5,"project":2},{"id":6,"project":1}]}`)
	w15_set(&h, "settings", `{"harnesses":[{"id":"pi","installed":true},{"id":"codex","installed":true,"accounts":["home","work"]}]}`)
	for key in ([]string{"move_up", "continue:8", "rename"}) {
		w15_fire(t, &h, D, "context", "", "deckhand.sidebar", "session:4")
		e := w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "row_menu", key)
		switch key {
		case "move_up": testing.expect(t, w15_effect(e, `"action":"set_pinned"`, `"index":0`, `"pi_session_id":"pi-4"`))
		case "continue:8": testing.expect(t, w15_effect(e, `"action":"pi_handoff"`, `"pi_session_id":"pi-4"`, `"to_project_id":8`, `"run":"run7"`, `"folder":"/remote/repo"`))
		case "rename":
			e = w15_fire(t, &h, D, "submit", `{"value":"Ship"}`, "deckhand.sidebar", "rename_session", "name")
			testing.expect(t, w15_effect(e, `"action":"pi_rename"`, `"pi_session_id":"pi-4"`, `"name":"Ship"`))
		}
	}
	w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "group:project:1", "project_more")
	e := w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "project_menu", "move_down")
	testing.expect(t, w15_effect(e, `"action":"set_pinned"`, `"index":1`, `"project_id":1`))
	// Dismissing the menu retires its expensive selector, including if the
	// project still has open sessions and is then hidden in the library.
	for _, unit in h.cur.units[D] do if unit.component == "deckhand.picker" {
		testing.expectf(t, len(unit.deps) == 0, "dismissed picker still depends on %v", unit.deps)
	}
	w15_set(&h, "status", `{"current_session":5,"active_tab":11}`)
	ws := strings.clone(h.views["workspaces"].json, context.temp_allocator)
	w15_set(&h, "workspaces", `{"items":[{"id":1,"name":"Repo","hidden":true,"listed":false,"rank":0}],"machines":[{"no":2,"name":"Build","status":"online"}]}`)
	w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "group:project:1", "project_more")
	e = w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "project_menu", "hide")
	testing.expect(t, w15_effect(e, `"action":"set_hidden"`, `"hidden":false`, `"project_id":1`), "Show the hidden project")
	w15_set(&h, "workspaces", ws)
	for attempt in 1 ..= 2 {
		w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "group:project:1", "project_more")
		w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "project_menu", "job")
		if !testing.expectf(t, w15_path(&h.profiles[D].tree, "deckhand.sidebar", "form", "cancel") != 0, "sidebar job opening %d", attempt) do return
		if attempt == 2 {
			w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "form", "edit_note")
			w15_set(&h, "window", `{"last_result":{"seq":1,"command":"job_form_preview","ok":true,"data":{"note":"# Draft"}}}`)
			w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "form", "edit_note")
			w15_set(&h, "window", `{"last_result":{"seq":2,"command":"job_form_parse","ok":true,"data":{"form":{"name":"Draft","schedule":"manual","steps":[{"kind":1,"text":"Review"}]}}}}`)
		}
		w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "form", "cancel")
		if attempt == 2 {
			e = w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "form", "discard")
			testing.expect(t, w15_effect(e, `"action":"job_form_close"`), "retire the parsed project draft before switching Jobs pages")
			w15_set(&h, "window", `{"last_result":{"seq":3,"command":"job_form_close","ok":true}}`)
		}
	}
	w15_set(&h, "status", `{"focus_widget":"picker"}`)
	for key in ([]string{"new:codex:2", "remote:8", "flags:codex", "job"}) {
		w15_fire(t, &h, D, "context", "", "library", "deckhand.picker", "project:1")
		e = w15_fire(t, &h, D, "press", "", "library", "deckhand.picker", "project_menu", key)
		switch key {
		case "new:codex:2": testing.expect(t, w15_effect(e, `"action":"new_claude_tab"`, `"account":"work"`, `"project_id":1`))
		case "remote:8": testing.expect(t, w15_effect(e, `"action":"select_project"`, `"project_id":8`))
		case "flags:codex":
			w15_fire(t, &h, D, "change", `{"value":"--model sample"}`, "library", "deckhand.picker", "flags")
			e = w15_fire(t, &h, D, "press", "", "library", "deckhand.picker", "start")
			testing.expect(t, w15_effect(e, `"action":"new_claude_tab"`, `"harness":"codex"`, `"project_id":1`, `"args":["--model","sample"]`))
		case "job":
			w15_fire(t, &h, D, "change", `{"value":"Check"}`, "library", "deckhand.picker", "form", "name")
			w15_fire(t, &h, D, "change", `{"value":"Review"}`, "library", "deckhand.picker", "form", "prompt")
			e = w15_fire(t, &h, D, "press", "", "library", "deckhand.picker", "form", "create")
			// the Mac's full job form saves through the window's note writer, owned by the row clicked
			testing.expect(t, w15_effect(e, `"action":"job_form_save"`, `"project_id":1`, `"name":"Check"`, `"text":"Review"`))
		}
	}
}

// The palette, Bridge and phone use the same filter; Waiting never bypasses an explicit filter.
@(test)
bridge_filter_parity :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	w15_set(&h, "status", `{"current_session":0}`)
	{
		p :: PROFILE_DESKTOP
		bar :: "deckhand.sidebar"
		for key in ([]string{"working", "waiting", "pinned"}) {
			w15_fire(t, &h, p, "press", "", bar, "filters_more")
			e := w15_fire(t, &h, p, "press", "", bar, fmt.tprintf("view:%s", key))
			flag := key == "working" ? "running" : key
			testing.expectf(t, w15_effect(e, `"action":"set_filter"`, fmt.tprintf(`"%s":true`, flag)), "%s: %v", key, e)
		}
		e := w15_fire(t, &h, p, "change", `{"value":"parser"}`, bar, "filter")
		testing.expect(t, w15_effect(e, `"action":"set_filter","args":{"text":"parser"}`))
	}
	{
		ct := &h.profiles[PROFILE_COMPACT].tree
		testing.expect_value(t, uiir.uiir_check(ct), "")
		testing.expect(t, w15_has(&h, PROFILE_COMPACT, "deckhand.compact_home") && !w15_has(&h, PROFILE_COMPACT, "deckhand.sidebar"), "compact home owns no-session filtering")
	}
	w15_set(&h, "sessions", `{"filter":"parser","only_pinned":true}`)
	{
		e := w15_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "deckhand.sidebar", "filter")
		testing.expectf(t, w15_effect(e, `"action":"set_filter","args":{"text":""}`), "Esc keeps chips: %v", e)
	}
	for flags in 0 ..< 8 {
		r, w, pin := flags & 1 != 0, flags & 2 != 0, flags & 4 != 0
		w15_set(&h, "sessions", fmt.tprintf(`{{"filter":"","only_running":%v,"only_waiting":%v,"only_pinned":%v,"open":[{{"id":4,"pinned":true}},{{"id":5,"working":true}},{{"id":6,"waiting":true,"hidden":true}},{{"id":7,"working":true,"pinned":true}}]}}`, r, w, pin))
		for visible, i in ([]bool{!r && !w, (r || !w) && !pin, (w || !r) && !pin, r || !w}) {
			testing.expectf(t, w15_has(&h, PROFILE_DESKTOP, "deckhand.sidebar", fmt.tprintf("session:%d", 4+i)) == visible, "desktop flags %d session %d", flags, 4+i)
		}
		testing.expect_value(t, uiir.uiir_check(&h.profiles[PROFILE_COMPACT].tree), "")
		testing.expect(t, w15_has(&h, PROFILE_COMPACT, "deckhand.compact_home"), "compact home valid across filter flags")
	}
	w15_set(&h, "sessions", `{"filter":"deckhand","history":[{"id":"old","title":"parser","project_id":1}]}`)
	testing.expect(t, w15_has(&h, PROFILE_DESKTOP, "deckhand.sidebar", "project:1"))
	e := w15_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.sidebar", "resume:old")
	testing.expect(t, w15_effect(e, `"action":"open_session"`, `"pi_session_id":"old"`, `"project_id":1`))
	w15_set(&h, "sessions", `{"filter":"parser","history":[{"id":"old","title":"parser","project_id":1}]}`)
	e = w15_fire(t, &h, PROFILE_DESKTOP, "submit", `{"value":"parser"}`, "deckhand.sidebar", "filter")
	testing.expect(t, w15_effect(e, `"action":"open_session"`, `"pi_session_id":"old"`), "Enter resumes the matching saved session")
	w15_set(&h, "sessions", `{"filter":"","history":[{"id":"old","title":"parser","project_id":1}]}`)
	testing.expect(t, !w15_has(&h, PROFILE_DESKTOP, "deckhand.sidebar", "resume:old"), "external Clear filter restores open sessions")
	w15_set(&h, "workspaces", `{"items":[{"id":42,"label":"tempfixture","tidied":true,"listed":false},{"id":43,"label":"tempfixture missing","missing":true}]}`)
	w15_set(&h, "sessions", `{"filter":"tempfixture"}`)
	w15_set(&h, "status", `{"focus_widget":"palette"}`)
	w15_fire(t, &h, PROFILE_DESKTOP, "change", `{"value":"tempfixture"}`, "deckhand.palette", "query")
	for part in ([]string{"deckhand.sidebar", "deckhand.palette"}) {
		testing.expectf(t, w15_has(&h, PROFILE_DESKTOP, part, "project:42") && !w15_has(&h, PROFILE_DESKTOP, part, "project:43"), "%s finds temporary but not missing folders", part)
	}
}

// Switching views and sorting are independent preferences on web and phone too.
@(test)
bridge_web_views :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:], "web") do return
	w15_set(&h, "status", `{"current_session":0}`)
	{
		p :: PROFILE_DESKTOP
		bar :: "deckhand.sidebar"
		for src, i in ([]string{`{"view":"projects","sort":"attention"}`, `{"view":"attention","sort":"name"}`}) {
			w15_set(&h, "sessions", src)
			w15_fire(t, &h, p, "press", "", bar, "filters_more") // the views are in the filter menu
			tr := &h.profiles[p].tree
			testing.expect_value(t, .Selected in tr.nodes[w15_path(tr, bar, "view:attention")].flags, i == 1)
			e := w15_fire(t, &h, p, "press", "", bar, i == 0 ? "view:attention" : "view:all")
			testing.expectf(t, w15_effect(e, `"action":"set_sidebar_view"`, i == 0 ? `"view":"attention"` : `"view":"projects"`) && !w15_effect(e, `"action":"set_sort"`), "view only: %v", e)
		}
	}
	{
		ct := &h.profiles[PROFILE_COMPACT].tree
		testing.expect_value(t, uiir.uiir_check(ct), "")
		testing.expect(t, w15_has(&h, PROFILE_COMPACT, "deckhand.compact_home") && !w15_has(&h, PROFILE_COMPACT, "deckhand.session_actions"), "compact web home mounts compact_home")
		w15_fire(t, &h, PROFILE_COMPACT, "press", "", "deckhand.compact_home", "nav:spaces")
		testing.expect_value(t, uiir.uiir_check(ct), "")
		w15_fire(t, &h, PROFILE_COMPACT, "press", "", "deckhand.compact_home", "nav:now")
		testing.expect_value(t, uiir.uiir_check(ct), "")
		testing.expect_value(t, len(h.diags), 0)
	}
}

@(test)
w15_navigator_actions :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	w15_set(&h, "status", `{"current_session":5}`)
	D :: PROFILE_DESKTOP
	C :: PROFILE_COMPACT
	// a hidden session is not listed unless Hidden is on, except while it needs the user (session 6 waits)
	testing.expect(t, w15_has(&h, D, "deckhand.sidebar", "session:6"), "waiting work always shows, hidden or not")
	// Compact no-tab renders compact_home instead of desktop sidebar/session_actions.
	testing.expect_value(t, uiir.uiir_check(&h.profiles[C].tree), "")
	testing.expect(t, w15_has(&h, C, "deckhand.compact_home") && !w15_has(&h, C, "deckhand.session_actions"), "compact no-tab mounts compact_home")
	{
		p :: D
		bar := []string{"deckhand.sidebar", "view_bar"}
		views := []string{"deckhand.sidebar", "filter_menu"}
		w15_fire(t, &h, p, "press", "", "deckhand.sidebar", "filters_more")
		eff := w15_fire(t, &h, p, "press", "", ..append_elems(views, "view:attention"))
		testing.expectf(t, w15_effect(eff, `"action":"set_sidebar_view","args":{"view":"attention"}`), "Needs you: %v", eff)
		w15_fire(t, &h, p, "press", "", "deckhand.sidebar", "filters_more")
		eff = w15_fire(t, &h, p, "press", "", ..append_elems(views, "view:all"))
		testing.expectf(t, w15_effect(eff, `"action":"set_sidebar_view","args":{"view":"projects"}`), "All: %v", eff)
		eff = w15_fire(t, &h, p, "press", "", ..append_elems(bar, "sort"))
		testing.expect_value(t, len(eff), 0)
		tr := &h.profiles[p].tree
		testing.expect(t, .Selected in tr.nodes[w15_path(tr, bar[0], "sort_menu", "recent")].flags, "current order checked")
		eff = w15_fire(t, &h, p, "press", "", bar[0], "sort_menu", "name")
		testing.expect(t, !w15_has(&h, p, bar[0], "sort_menu"), "sort menu closes")
		testing.expectf(t, w15_effect(eff, `"action":"set_sort","args":{"by":"name","section":"sessions"}`), "Sort: recent → name: %v", eff)
		eff = w15_fire(t, &h, p, "press", "", ..append_elems(bar, "show_hidden"))
		testing.expectf(t, w15_effect(eff, `"action":"set_filter","args":{"show_hidden":true}`), "Hidden: %v", eff)
	}
	// desktop: right-click a row that is not the current one; each action closes the menu and sends its command
	desk := [][3]string{
		{"pin", `"action":"set_pinned","args":{"pi_session_id":"pi-4","pinned":true}`, ""},
		{"hide", `"action":"set_hidden","args":{"hidden":true,"pi_session_id":"pi-4"}`, ""},
		{"unread", `"action":"set_unread","args":{"tab_id":40,"unread":true}`, ""},
		{"close", `"action":"close_session","args":{"session":4}`, ""},
	}
	for c in desk {
		eff := w15_fire(t, &h, D, "context", "", "deckhand.sidebar", "session:4")
		testing.expect_value(t, w15_core_effects(eff), 0) // a right-click alone sends nothing
		testing.expect(t, w15_has(&h, D, "deckhand.sidebar", "row_menu"), "the row's menu opens")
		eff = w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "row_menu", c[0])
		testing.expectf(t, w15_effect(eff, c[1]), "desktop %s: %v", c[0], eff)
		testing.expect(t, !w15_has(&h, D, "deckhand.sidebar", "row_menu"), "the menu closes")
	}
	// Rename a project from its header or Projects.
	w15_fire(t, &h, D, "context", "", "deckhand.sidebar", "group:project:1", "fold")
	w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "project_menu", "rename")
	w15_fire(t, &h, D, "change", `{"value":"Harbor"}`, "deckhand.sidebar", "rename_form", "rename_name")
	eff := w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "rename_form", "rename_save")
	testing.expectf(t, w15_effect(eff, `"action":"rename_project","args":{"name":"Harbor","project_id":1}`), "desktop rename: %v", eff)
	testing.expect(t, !w15_has(&h, D, "deckhand.sidebar", "rename_form"), "the field closes")
	w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"projects"}`)
	w15_fire(t, &h, D, "context", "", "library", "deckhand.picker", "project:1")
	w15_fire(t, &h, D, "press", "", "library", "project_menu", "rename")
	w15_fire(t, &h, D, "change", `{"value":"Harbor"}`, "library", "rename", "name")
	eff = w15_fire(t, &h, D, "submit", `{"value":"Harbor"}`, "library", "rename", "name")
	testing.expect(t, w15_effect(eff, `"action":"rename_project","args":{"name":"Harbor","project_id":1}`))
	w15_set(&h, "status", `{"current_session":5}`)
	// Needs you: one list by what needs the user (session 6 waits, 5 works, 4 idles)
	w15_set(&h, "sessions", strings.concatenate({`{"current":5,"view":"attention",`, W15_VIEWS[1][1][len(`{"current":5,"view":"projects",`):]}, context.temp_allocator))
	tree := &h.profiles[D].tree
	needs, working, idle := w15_path(tree, "deckhand.sidebar", "tier:needs"), w15_path(tree, "deckhand.sidebar", "tier:working"), w15_path(tree, "deckhand.sidebar", "tier:idle")
	testing.expect(t, needs != 0 && w15_under(tree, needs, "session:6") != 0, "Needs you: the waiting one")
	testing.expect(t, working != 0 && w15_under(tree, working, "session:5") != 0, "Working")
	testing.expect(t, idle != 0 && w15_under(tree, idle, "session:4") != 0, "Idle")
	testing.expect(t, w15_path(tree, "deckhand.sidebar", "pinned") == 0 && w15_path(tree, "deckhand.sidebar", "group:project:1") == 0, "no tree")
	// a hidden session that needs nothing: gone, and back with Hidden on (toggle-off identity)
	hidden := `{{"current":5,"view":"projects","sort":"recent","show_hidden":%v,"open":[{{"id":4,"project":1,"title":"A","pi_session_id":"pi-4","hidden":true}},{{"id":5,"project":1,"title":"B","pi_session_id":"pi-5"}}]}}`
	w15_set(&h, "sessions", fmt.tprintf(hidden, false))
	testing.expect(t, !w15_has(&h, D, "deckhand.sidebar", "session:4") && w15_has(&h, D, "deckhand.sidebar", "session:5"), "desktop: hidden")
	testing.expect_value(t, uiir.uiir_check(&h.profiles[C].tree), "")
	testing.expect(t, w15_has(&h, C, "deckhand.compact_home"), "compact: compact_home valid")
	w15_set(&h, "sessions", fmt.tprintf(hidden, true))
	testing.expect(t, w15_has(&h, D, "deckhand.sidebar", "session:4"), "desktop: Hidden on shows it")
	testing.expect_value(t, uiir.uiir_check(&h.profiles[C].tree), "")
	testing.expect(t, w15_has(&h, C, "deckhand.compact_home", "done:4"), "compact: session shown")
	// A background tab can be the unread one. Clear the whole session, not only its active tab.
	w15_set(&h, "sessions", `{"current":5,"open":[{"id":5,"project":1,"title":"B","pi_session_id":"pi-5","active_tab":10,"unseen":true}]}`)
	w15_fire(t, &h, D, "context", "", "deckhand.sidebar", "session:5")
	read := w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "row_menu", "unread")
	testing.expectf(t, w15_effect(read, `"action":"set_unread","args":{"pi_session_id":"pi-5","unread":false}`), "Mark as read: %v", read)
	testing.expect_value(t, uiir.uiir_check(&h.profiles[C].tree), "")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
}

// Neither a focus change nor a refreshed file list affects the Bridge session list.
@(test)
sidebar_view_invalidation :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	w15_set(&h, "status", `{"current_session":5}`)
	before := host_renders(&h, PROFILE_DESKTOP, "deckhand.sidebar")
	testing.expect(t, before > 0)
	ch_unit :: "deckhand.compact_home@deckhand.root/compact_home"
	ch_before := host_renders(&h, PROFILE_COMPACT, ch_unit)
	testing.expect(t, ch_before > 0)
	testing.expect_value(t, uiir.uiir_check(&h.profiles[PROFILE_COMPACT].tree), "")
	w15_set(&h, "status", `{"current_session":5,"focus_widget":"palette"}`)
	w15_set(&h, "files", `{"root":"/p/deckhand","page":2}`)
	testing.expect_value(t, host_renders(&h, PROFILE_DESKTOP, "deckhand.sidebar"), before)
	ch_mid := host_renders(&h, PROFILE_COMPACT, ch_unit)
	w15_set(&h, "sessions", `{"current":5,"open":[{"id":5,"title":"Updated session"}]}`)
	testing.expect_value(t, host_renders(&h, PROFILE_DESKTOP, "deckhand.sidebar"), before+1)
	testing.expect_value(t, host_renders(&h, PROFILE_COMPACT, ch_unit), ch_mid+1)
	testing.expect_value(t, uiir.uiir_check(&h.profiles[PROFILE_COMPACT].tree), "")
	testing.expect_value(t, len(h.diags), 0)
}

// The same session's card and Bridge row must offer the same session actions,
// even when an id is missing, the toggle is reversed or the host denies info.
@(test)
deck_card_menu :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:], "web") do return
	D :: PROFILE_DESKTOP
	tr := &h.profiles[D].tree
	w15_set(&h, "status", `{}`)
	w15_set(&h, "settings", `{"harnesses":[{"id":"codex","installed":true,"accounts":["work","personal"]}]}`)
	w15_set(&h, "workspaces", `{"items":[{"id":1,"name":"Project","targets":[{"project_id":2,"label":"New session on Build"}]}],"allowed":{"reveal":false}}`)
	w15_set(&h, "sessions", `{"show_hidden":true,"open":[{"id":4,"project":1,"agent":"pi","pi_rename":true,"pi_session_id":"pi-4","active_tab":40,` +
		`"handoff":[{"to_project_id":2,"label":"Build","folder":"/p","run":"task"}]},` +
		`{"id":5,"project":1,"agent":"claude","pi_session_id":"c5","active_tab":50,"unseen":true,"pinned":true,"pin_index":1,"pin_count":3,"hidden":true},{"id":6,"project":1}]}`)
	for id in ([]string{"4", "5", "6"}) {
		w15_fire(t, &h, D, "context", "", "deckhand.sidebar", fmt.tprintf("session:%s", id))
		e := w15_fire(t, &h, D, "context", "", "deckhand.deck", fmt.tprintf("card:%s", id))
		testing.expect_value(t, w15_core_effects(e), 0)
		row, card := w15_path(tr, "deckhand.sidebar", "row_menu"), w15_path(tr, "deckhand.deck", "row_menu")
		if !testing.expect(t, row != 0 && card != 0 && row != card, "two independent menus") do return
		a, b := tr.nodes[row].first_child, tr.nodes[card].first_child
		for a != 0 && b != 0 {
			x, y := tr.nodes[a], tr.nodes[b]
			testing.expect_value(t, uiir.str_get(tr, y.key), uiir.str_get(tr, x.key))
			testing.expect_value(t, uiir.str_get(tr, y.sem.label), uiir.str_get(tr, x.sem.label))
			testing.expect_value(t, .Disabled in y.flags, .Disabled in x.flags)
			left, right := tr.actions[x.events[.Press]], tr.actions[y.events[.Press]]
			testing.expect_value(t, right.kind, left.kind)
			testing.expect_value(t, uiir.str_get(tr, right.id), uiir.str_get(tr, left.id))
			testing.expect_value(t, uiir.str_get(tr, right.args_json), uiir.str_get(tr, left.args_json))
			a, b = x.next_sibling, y.next_sibling
		}
		testing.expect(t, a == 0 && b == 0, "same number of menu items")
		// No new selectors while open, no projected views at all once dismissed.
		bridge := h.cur.units[D]["deckhand.sidebar"]
		testing.expect(t, "status" not_in bridge.deps)
		for _, unit in h.cur.units[D] do if unit.component == "deckhand.sidebar" && unit != bridge {
			for sel in unit.deps do testing.expect(t, sel in bridge.deps, sel)
		}
		w15_fire(t, &h, D, "toggle", "", "deckhand.sidebar", "row_menu")
		w15_fire(t, &h, D, "toggle", "", "deckhand.deck", "row_menu")
		for _, unit in h.cur.units[D] do if unit.component == "deckhand.sidebar" && unit != bridge {
			testing.expect_value(t, len(unit.deps), 0)
		}
	}
	w15_fire(t, &h, D, "context", "", "deckhand.deck", "card:4")
	w15_fire(t, &h, D, "press", "", "deckhand.deck", "row_menu", "peek")
	testing.expect_value(t, tr.nodes[w15_path(tr, "deckhand.deck", "peek_dialog", "mirror")].surface.view, u64(40))
	w15_fire(t, &h, D, "press", "", "deckhand.deck", "peek_dialog", "done")
	for item in ([][2]string{
		{"pin", `"action":"set_pinned","args":{"pi_session_id":"pi-4","pinned":true}`},
		{"hide", `"action":"set_hidden","args":{"hidden":true,"pi_session_id":"pi-4"}`},
		{"unread", `"action":"set_unread","args":{"tab_id":40,"unread":true}`},
		{"restart", `"action":"restart_session","args":{"session":4}`},
		{"rename", `"action":"pi_rename","args":{"name":"Ship","pi_session_id":"pi-4"}`},
		{"close", `"action":"close_session","args":{"session":4}`},
		{"continue:2", `"action":"pi_handoff","args":{"folder":"/p","pi_session_id":"pi-4","project_id":1,"run":"task","to_project_id":2}`},
		{"info", `"action":"session_info","args":{"pi_session_id":"pi-4","project_id":1}`},
	}) {
		w15_fire(t, &h, D, "context", "", "deckhand.deck", "card:4")
		e := w15_fire(t, &h, D, "press", "", "deckhand.deck", "row_menu", item[0])
		testing.expect(t, !w15_has(&h, D, "deckhand.deck", "row_menu"))
		if item[0] == "rename" do e = w15_fire(t, &h, D, "submit", `{"value":"Ship"}`, "deckhand.deck", "rename_session", "name")
		testing.expectf(t, w15_effect(e, item[1]), "%s: %v", item[0], e)
	}
	w15_set(&h, "web_result", `{"last_result":{"seq":1,"command":"session_info","data":{"id":"pi-4","text":"Session facts"}}}`)
	testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "deckhand.deck", "session_info")), "Session facts"))
	send := w15_fire(t, &h, D, "press", "", "deckhand.deck", "session_info", "send")
	testing.expect(t, w15_effect(send, `"action":"session_info","args":{"pi_session_id":"pi-4","project_id":1,"to":"agent"}`))
	w15_fire(t, &h, D, "context", "", "deckhand.deck", "card:4")
	w15_fire(t, &h, D, "press", "", "deckhand.deck", "row_menu", "info")
	w15_set(&h, "web_result", `{"last_result":{"seq":2,"command":"session_info","data":{"id":"pi-4","text":"Session facts"}}}`)
	testing.expect(t, w15_has(&h, D, "deckhand.deck", "session_info", "send"))
	w15_set(&h, "workspaces", `{"allowed":{"session_info":false}}`)
	testing.expect(t, !w15_has(&h, D, "deckhand.deck", "session_info"), "revoking access closes the dialog")
	w15_fire(t, &h, D, "context", "", "deckhand.deck", "card:4")
	testing.expect(t, !w15_has(&h, D, "deckhand.deck", "row_menu", "info"))
}

// Only the native window may supply Finder paths. A split's unfocused
// document receives the open, never the previously focused pane.
@(test)
desk_document_drops :: proc(t: ^testing.T) {
	for platform in ([]string{"macos", "web"}) {
		pkg: Package
		defer package_destroy(&pkg)
		h: Host
		defer host_destroy(&h)
		if !w15_start(t, &h, &pkg, W15_VIEWS[:], platform) do return
		w15_set(&h, "panes", `{"sessions":[{"session":5,"active_kind":"editor","panes":[{"id":1,"active":10,"kind":"editor"},{"id":2,"active":12,"kind":"markdown"}]}]}`)
		tr := &h.profiles[PROFILE_DESKTOP].tree
		for key, i in ([]string{"editor", "pane:2"}) {
			n := tr.nodes[w15_path(tr, "panes", key)]
			testing.expect(t, n.kind == .Surface, key)
			if !testing.expect(t, n.events[.Drop] != 0, key) do continue
			preset := uiir.str_get(tr, tr.actions[n.events[.Drop]].args_json)
			testing.expect(t, strings.contains(preset, `"accept_drag":true`))
			testing.expect(t, strings.contains(preset, `"accept_files":true`) == (platform == "macos"))
			file :: `{"file":"/p/deckhand/src/a.odin"}`
			host_effects_clear(&h)
			accepted, _ := host_event(&h, PROFILE_DESKTOP, n.id, "drop", file, tr.generation)
			testing.expect(t, !accepted && len(h.effects) == 0, "no client paths")
			if platform == "web" do continue
			ok, err := host_event(&h, PROFILE_DESKTOP, n.id, "drop", "", tr.generation, file)
			testing.expect(t, ok, err)
			testing.expect_value(t, len(h.effects), 1)
			args := i == 0 ? `"args":{"path":"/p/deckhand/src/a.odin"}` : `"args":{"pane":2,"path":"/p/deckhand/src/a.odin"}`
			testing.expect(t, w15_effect(h.effects[:], `"kind":"native"`, `"action":"drop_open"`, args))
		}
	}
}

// A main tab closes its session, never just the tab. Pinned tabs and Home's
// main tab have neither close action. A Files session has no main tab.
@(test)
tab_close_targets :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	w15_set(&h, "status", `{"current_session":5}`)
	for tc in ([]struct {kind, harness: string, main: int, pinned, home: bool}{
		{"pi", "pi", 10, false, false}, {"claude", "claude", 10, false, false}, {"claude", "codex", 10, false, false},
		{"pi", "pi", 10, true, false}, {"claude", "codex", 10, true, false}, {"pi", "pi", 10, false, true},
		{"editor", "", 0, false, false},
	}) {
		w15_set(&h, "tabs", fmt.tprintf(`{{"main_tab":%d,"home":%v,"files_only":%v,"items":[{{"id":10,"session":5,"kind":%q,"harness":%q,"pinned":%v,"title":"First","pane":1}}]}}`, tc.main, tc.home, tc.main == 0, tc.kind, tc.harness, tc.pinned))
		if tc.main == 0 {
			w15_set(&h, "status", `{"current_session":5,"active_tab":10,"left_tab":"files"}`)
			w15_set(&h, "docs", `{"items":[{"session":5,"tab":10,"kind":"editor","doc":4,"name":"First"}]}`)
		}
		for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
			if tc.main == 0 {
				if p == PROFILE_COMPACT {
					e := w15_fire(t, &h, p, "press", "", "deckhand.ide", "file:10")
					testing.expect(t, w15_effect(e, `"action":"focus_tab","args":{"tab_id":10}`))
					continue
				}
				e := w15_fire(t, &h, p, "press", "", "deckhand.ide", "tabs", "close:10")
				testing.expect(t, w15_effect(e, `"action":"close_tab","args":{"tab_id":10}`))
				continue
			}
			if p == PROFILE_COMPACT {
				testing.expect_value(t, uiir.uiir_check(&h.profiles[p].tree), "")
				testing.expect(t, w15_has(&h, p, "deckhand.compact_home") && !w15_has(&h, p, "deckhand.work"), "compact no-tab renders compact_home without desktop tab strip")
				continue
			}
			testing.expectf(t, w15_has(&h, p, "deckhand.work", "tabs", "close:10") == (tc.main == 0), "strip close: %v", tc)
			w15_fire(t, &h, p, "context", "", "deckhand.work", "tab:10")
			testing.expectf(t, w15_has(&h, p, "tab_menu", "close") == (tc.main == 0), "Close tab: %v", tc)
			close := w15_has(&h, p, "tab_menu", "close_session")
			testing.expectf(t, close == (tc.main != 0 && !tc.pinned && !tc.home), "Close session: %v", tc)
			if close {
				e := w15_fire(t, &h, p, "press", "", "tab_menu", "close_session")
				testing.expect(t, w15_effect(e, `"action":"close_session","args":{"session":5}`))
			} else do w15_fire(t, &h, p, "context", "", "deckhand.work", "tab:10")
		}
	}
}

// Exited tabs restart; a tab's right-click opens its menu (never closes it); Close in it does;
// New tab's harnesses and app tab; Reload; Continue elsewhere; comments edited.
@(test)
w15_tabs_restart_menu_handoff :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	// The active session's work strip is desktop-only. Compact uses the Tabs sheet.
	{
		p :: PROFILE_DESKTOP
		what := uiir.PROFILE_NAMES[p]
		// exited pi and Claude tabs: Restart
		for c in ([][2]string{{"13", `"action":"pi_restart","args":{"tab_id":13}`}, {"12", `"action":"claude_restart","args":{"tab_id":12}`}}) {
			w15_set(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":%s,"machine":0}}`, c[0]))
			eff := w15_fire(t, &h, p, "press", "", "deckhand.work", "tab_tools", "restart")
			testing.expectf(t, w15_effect(eff, c[1]), "%s: tab %s Restart: %v", what, c[0], eff)
		}
		// a running tab has no Restart
		w15_set(&h, "status", `{"current_session":5,"active_tab":11,"machine":0}`)
		testing.expect(t, !w15_has(&h, p, "deckhand.work", "tab_tools", "restart"), "a running tab: no Restart")
		// right-click: the menu, never a close; Close in it closes
		eff := w15_fire(t, &h, p, "context", "", "deckhand.work", "tab:11")
		testing.expectf(t, w15_core_effects(eff) == 0 && !w15_effect(eff, `"close_tab"`), "%s: right-click sends nothing: %v", what, eff)
		testing.expect(t, w15_has(&h, p, "deckhand.work", "tab_menu", "split_right") && w15_has(&h, p, "deckhand.work", "tab_menu", "move"), "the tab's menu")
		eff = w15_fire(t, &h, p, "press", "", "deckhand.work", "tab_menu", "close")
		testing.expectf(t, w15_effect(eff, `"action":"close_tab","args":{"tab_id":11}`), "%s: Close tab: %v", what, eff)
		testing.expect(t, !w15_has(&h, p, "deckhand.work", "tab_menu"), "the menu closes")
		w15_fire(t, &h, p, "context", "", "deckhand.work", "tab:11")
		eff = w15_fire(t, &h, p, "press", "", "deckhand.work", "tab_menu", "split_right")
		testing.expectf(t, w15_effect(eff, `"action":"split_pane","args":{"direction":"right","tab_id":11}`), "%s: Split right takes the tab: %v", what, eff)
		w15_fire(t, &h, p, "context", "", "deckhand.work", "tab:11")
		eff = w15_fire(t, &h, p, "press", "", "deckhand.work", "tab_menu", "move")
		testing.expectf(t, w15_effect(eff, `"action":"move_tab","args":{"pane":2,"tab_id":11}`), "%s: Move to next pane: %v", what, eff)
		// A directional move targets the clicked tab's neighbour, not the focused pane's.
		w15_fire(t, &h, p, "context", "", "deckhand.work", "tab:12")
		testing.expect(t, !w15_has(&h, p, "tab_menu", "move_right"))
		eff = w15_fire(t, &h, p, "press", "", "tab_menu", "move_left")
		testing.expect(t, w15_effect(eff, `"action":"move_tab","args":{"pane":1,"tab_id":12}`))
		// The main pi tab closes the session through the same command as the sidebar.
		w15_fire(t, &h, p, "context", "", "deckhand.work", "tab:10")
		testing.expect(t, w15_has(&h, p, "deckhand.work", "tab_menu") && !w15_has(&h, p, "deckhand.work", "tab_menu", "close"), "a pi tab's menu has no Close")
		eff = w15_fire(t, &h, p, "press", "", "tab_menu", "close_session")
		if testing.expect(t, w15_effect(eff, `"action":"close_session","args":{"session":5}`)) {
			close := strings.clone(eff[0].json, context.temp_allocator)
			w15_fire(t, &h, PROFILE_DESKTOP, "context", "", "deckhand.sidebar", "session:5")
			side := w15_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.sidebar", "row_menu", "close")
			testing.expect(t, w15_effect(side, close))
		}
		w15_fire(t, &h, p, "context", "", "deckhand.work", "tab:13")
		testing.expect(t, !w15_has(&h, p, "tab_menu", "close_session"))
		w15_fire(t, &h, p, "context", "", "deckhand.work", "tab:13")
		// New tab: Codex, Antigravity, Copilot, an app
		for c in ([][2]string{{"new:codex", "codex"}, {"new:agy", "agy"}, {"new:copilot", "copilot"}}) {
			w15_fire(t, &h, p, "press", "", "deckhand.work", "new")
			eff = w15_fire(t, &h, p, "press", "", "deckhand.work", "new_menu", c[0])
			testing.expectf(t, w15_effect(eff, `"action":"new_claude_tab"`, fmt.tprintf(`"harness":"%s"`, c[1]), `"session":5`), "%s: %s: %v", what, c[0], eff)
			testing.expect(t, !w15_has(&h, p, "deckhand.work", "new_menu"), "the New tab menu closes after selection")
		}
		// The two entry points ask for this session's apps. Nothing runs on lookup;
		// the selected name (not the displayed command or folder) goes back to core.
		W :: "deckhand.work"
		w15_set(&h, "window", `{}`) // the bundled Mac component has the private reply channel
		seq := 1
		reply := `{{"last_result":{{"seq":%d,"command":"app_declared","ok":true,"data":{{"session":%d,"apps":%s}}}}}}`
		w15_fire(t, &h, p, "press", "", W, "new")
		eff = w15_fire(t, &h, p, "press", "", W, "new_menu", "new:app")
		testing.expect(t, w15_core_effects(eff) == 1 && w15_effect(eff, `"action":"app_declared","args":{"session":5}`), "request declarations only")
		w15_set(&h, "window", fmt.tprintf(reply, seq, 4, `[{"name":"Wrong","argv":["other"]}]`))
		testing.expect(t, !w15_has(&h, p, W, "app_form", "app:1"), "ignore another session's reply")
		w15_set(&h, "window", fmt.tprintf(reply, seq+1, 5, `[{"name":"Viewer","argv":["preview"]},{"name":"Harbor","argv":["sample","--flag"],"cwd":"client"},{"name":"Harbor","argv":["shadowed"]}]`))
		testing.expect(t, w15_has(&h, p, W, "app_form", "app:1"))
		w15_fire(t, &h, p, "change", `{"value":" HAR "}`, W, "app_form", "app_command")
		testing.expect(t, !w15_has(&h, p, W, "app_form", "app:1"), "filter by name")
		tr := &h.profiles[p].tree
		testing.expect(t, .Selected in tr.nodes[w15_path(tr, W, "app_form", "app:2")].flags, "Enter target highlighted")
		testing.expect(t, !w15_has(&h, p, W, "app_form", "app:3"), "only the first declaration of a name can run")
		eff = w15_fire(t, &h, p, "submit", "", W, "app_form", "app_command")
		testing.expect(t, w15_core_effects(eff) == 1 && w15_effect(eff, `"action":"new_app_tab","args":{"name":"Harbor","session":5}`), "open by declared name only")
		testing.expect(t, !w15_has(&h, p, W, "app_form"), "choice closes the form")
		w15_set(&h, "status", `{"current_session":5,"active_tab":11,"focus_widget":"palette"}`)
		w15_fire(t, &h, p, "change", `{"value":"new app tab"}`, "deckhand.palette", "query")
		eff = w15_fire(t, &h, p, "submit", "", "deckhand.palette", "query")
		testing.expect(t, w15_effect(eff, `"action":"app_declared","args":{"session":5}`), "Quick switch requests the same apps")
		w15_set(&h, "status", `{"current_session":5,"active_tab":11}`)
		testing.expect(t, !w15_has(&h, p, W, "app_form", "app:2"), "no stale reply")
		w15_set(&h, "window", fmt.tprintf(reply, seq+2, 5, `[]`))
		w15_fire(t, &h, p, "change", `{"value":"npm run dev"}`, W, "app_form", "app_command")
		testing.expect(t, tr.nodes[w15_path(tr, W, "app_form", "app_command")].events[.Submit] == 0, "never run the filter as a command on Enter")
		eff = w15_fire(t, &h, p, "press", "", W, "app_form", "app_open")
		testing.expectf(t, w15_effect(eff, `"action":"new_app_tab","args":{"command":"npm run dev","session":5}`), "%s: app tab: %v", what, eff)
		testing.expect(t, !w15_has(&h, p, W, "app_form"))
		// the pi tab: Reload (a file it reads changed) and Continue elsewhere…
		w15_set(&h, "status", `{"current_session":5,"active_tab":10,"machine":0}`)
		eff = w15_fire(t, &h, p, "press", "", "deckhand.work", "tab_tools", "reload")
		testing.expectf(t, w15_effect(eff, `"action":"pi_reload","args":{"tab_id":10}`), "%s: Reload: %v", what, eff)
		w15_fire(t, &h, p, "press", "", "deckhand.work", "new")
		w15_fire(t, &h, p, "press", "", "deckhand.work", "tab_tools", "handoff")
		testing.expect(t, !w15_has(&h, p, "deckhand.work", "new_menu"), "handoff replaces New")
		eff = w15_fire(t, &h, p, "press", "", "deckhand.work", "handoff_menu", "to:8589934593")
		testing.expectf(t, w15_effect(eff, `"action":"pi_handoff","args":{"folder":"/home/me/deckhand","pi_session_id":"pi-5","project_id":1,"run":"run-7","to_project_id":8589934593}`), "%s: pi_handoff: %v", what, eff)
		testing.expect(t, !w15_has(&h, p, "deckhand.work", "handoff_menu"), "the choice closes the menu")
		// the browser tab's comment: Edit, then Save
		w15_set(&h, "status", `{"current_session":5,"active_tab":14,"machine":0}`)
		w15_fire(t, &h, p, "toggle", "", "deckhand.work", "tab_tools", "comment_list")
		w15_fire(t, &h, p, "press", "", "deckhand.work", "comment_list_rows", "comment:77", "edit")
		w15_fire(t, &h, p, "change", `{"value":"Make it red"}`, "deckhand.work", "comment_list_rows", "comment:77", "text")
		eff = w15_fire(t, &h, p, "press", "", "deckhand.work", "comment_list_rows", "comment:77", "save")
		testing.expectf(t, w15_effect(eff, `"action":"comment_edit","args":{"comment_id":77,"text":"Make it red"}`), "%s: comment_edit: %v", what, eff)
		eff = w15_fire(t, &h, p, "press", "", "deckhand.work", "comment_list_rows", "comment:77", "delete")
		testing.expectf(t, w15_effect(eff, `"action":"comment_delete","args":{"comment_id":77}`), "%s: comment_delete: %v", what, eff)
		w15_fire(t, &h, p, "toggle", "", "deckhand.work", "tab_tools", "comment_list")
	}
	// The core asks about the tab being closed, even from its menu while another is active.
	// Neither the first close nor dismissal chooses what to do with pending comments.
	{
		p :: PROFILE_DESKTOP
		W :: "deckhand.work"
		w15_set(&h, "status", `{"current_session":5,"active_tab":14}`)
		close := w15_fire(t, &h, p, "press", "", W, "tabs", "close:14")
		testing.expect(t, w15_core_effects(close) == 1 && w15_effect(close, `"action":"close_tab","args":{"tab_id":14}`))
		w15_set(&h, "status", `{"current_session":5,"active_tab":11}`)
		w15_fire(t, &h, p, "context", "", W, "tab:14")
		close = w15_fire(t, &h, p, "press", "", W, "tab_menu", "close")
		testing.expect(t, w15_core_effects(close) == 1 && w15_effect(close, `"action":"close_tab","args":{"tab_id":14}`))
		for kind in ([]string{"browser", "app"}) {
			w15_set(&h, "tabs", fmt.tprintf(`{{"items":[{{"id":11,"session":5,"kind":"shell"}},{{"id":14,"session":5,"kind":"%s","title":"target","comments":1,"comments_ask":true}}]}}`, kind))
			for choice in ([]string{"cancel", "send", "drop"}) {
				eff := w15_fire(t, &h, p, "press", "", W, "comments_ask:14", choice)
				want := choice == "cancel" ? `"action":"comments_ask_cancel"` : fmt.tprintf(`"action":"close_tab","args":{{"comments":"%s","tab_id":14}}`, choice)
				testing.expectf(t, w15_core_effects(eff) == 1 && w15_effect(eff, want), "%s %s: %v", kind, choice, eff)
			}
			dismiss := w15_fire(t, &h, p, "toggle", `{"value":false}`, W, "comments_ask:14")
			testing.expect(t, w15_core_effects(dismiss) == 1 && w15_effect(dismiss, `"action":"comments_ask_cancel"`))
			w15_set(&h, "tabs", W15_VIEWS[3][1])
			testing.expect(t, !w15_has(&h, p, W, "comments_ask:14"), "no dialog after core clears its request")
		}
	}
	// A background page names the agent on its own session. A closed page and a marker
	// request belong to the affected tab, not the shell next to it.
	desk := &h.profiles[PROFILE_DESKTOP].tree
	w15_set(&h, "status", `{"current_session":5,"active_tab":11,"machine":0}`)
	w15_set(&h, "window", `{"page_activity":{"5":"pi is using a page"},"closed_pages":{"14":"The page closed itself"}}`)
	for id in ([]string{"session:4", "session:5"}) {
		row := w15_path(desk, "deckhand.sidebar", id)
		testing.expect_value(t, strings.contains(w15_texts(desk, row), "pi is using a page"), id == "session:5")
	}
	testing.expect(t, !w15_has(&h, PROFILE_DESKTOP, "deckhand.work", "page_reload"))
	w15_set(&h, "status", `{"current_session":5,"active_tab":14,"machine":0}`)
	reload := w15_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.work", "page_reload")
	testing.expect(t, w15_effect(reload, `"action":"browser_reload","args":{"tab_id":14}`))
	w15_set(&h, "window", `{"request":{"id":"comment_edit","tab":14,"target":77,"serial":1}}`)
	testing.expect(t, w15_has(&h, PROFILE_DESKTOP, "comment:77", "save"))
	cancel := w15_fire(t, &h, PROFILE_DESKTOP, "toggle", `{"value":false}`, "comment:77", "text")
	testing.expect(t, w15_core_effects(cancel) == 0 && w15_has(&h, PROFILE_DESKTOP, "comment:77", "delete"))
	w15_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "deckhand.work", "tab_tools", "comment_list")
	testing.expect(t, !w15_has(&h, PROFILE_DESKTOP, "comment_list_rows"), "closing consumes the marker request")
	// the outdated kinds: Restart to update
	h.view_rev += 1
	tabs, _ := strings.replace(W15_VIEWS[3][1], `"reload":"changed"`, `"reload":"update"`, 1, context.temp_allocator)
	w15_set(&h, "tabs", tabs)
	w15_set(&h, "status", `{"current_session":5,"active_tab":10,"machine":0}`)
	eff := w15_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.work", "tab_tools", "reload")
	testing.expectf(t, w15_effect(eff, `"action":"pi_restart_updated"`), "pi update: %v", eff)
	// a changed Codex or Copilot tab: Reload restarts that harness's tabs, never Claude Code's
	for hn in ([]string{"codex", "copilot"}) {
		ht, _ := strings.replace(W15_VIEWS[3][1], `"harness":"claude","status":"exited"`, fmt.tprintf(`"harness":"%s","status":"running","reload":"changed"`, hn), 1, context.temp_allocator)
		w15_set(&h, "tabs", ht)
		w15_set(&h, "status", `{"current_session":5,"active_tab":12,"machine":0}`)
		eff = w15_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.work", "tab_tools", "reload")
		testing.expectf(t, w15_effect(eff, fmt.tprintf(`"action":"claude_restart_changed","args":{{"harness":"%s"}}`, hn)), "%s Reload: %v", hn, eff)
	}
	// a comment the browser sees shortened ("redacted"): Delete only, never an Edit that would clobber its paths
	rt, _ := strings.replace(W15_VIEWS[3][1], `"resolved":false}`, `"resolved":false,"redacted":true}`, 1, context.temp_allocator)
	w15_set(&h, "tabs", rt)
	w15_set(&h, "status", `{"current_session":5,"active_tab":14,"machine":0}`)
	w15_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "deckhand.work", "tab_tools", "comment_list")
	testing.expect(t, !w15_has(&h, PROFILE_DESKTOP, "deckhand.work", "comment_list_rows", "comment:77", "edit"), "redacted: no Edit")
	eff = w15_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.work", "comment_list_rows", "comment:77", "delete")
	testing.expectf(t, w15_effect(eff, `"action":"comment_delete","args":{"comment_id":77}`), "redacted: Delete: %v", eff)
	w15_set(&h, "tabs", `{"files_only":true}`)
	w15_fire(t, &h, PROFILE_DESKTOP, "press", "", "deckhand.work", "new")
	testing.expect(t, !w15_has(&h, PROFILE_DESKTOP, "deckhand.work", "new:app"), "no app launch in a Files session")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])

	// A browser has no private window replies. Keep its explicit command form on desktop web;
	// compact web mounts compact_home (no tab) and session_head (active tab).
	web: Host
	defer host_destroy(&web)
	wp: Package
	defer package_destroy(&wp)
	if !w15_start(t, &web, &wp, W15_VIEWS[:], "web") do return
	w15_set(&web, "status", `{"current_session":5}`)
	testing.expect_value(t, uiir.uiir_check(&web.profiles[PROFILE_COMPACT].tree), "")
	testing.expect(t, w15_has(&web, PROFILE_COMPACT, "deckhand.compact_home"), "compact web no-tab mounts compact_home")
	w15_fire(t, &web, PROFILE_DESKTOP, "press", "", "deckhand.work", "new")
	eff = w15_fire(t, &web, PROFILE_DESKTOP, "press", "", "deckhand.work", "new:app")
	testing.expect_value(t, w15_core_effects(eff), 0)
	w15_fire(t, &web, PROFILE_DESKTOP, "change", `{"value":"sample"}`, "deckhand.work", "app_form", "app_command")
	testing.expect(t, w15_has(&web, PROFILE_DESKTOP, "deckhand.work", "app_form", "app_open"))
	eff = w15_fire(t, &web, PROFILE_DESKTOP, "toggle", "", "deckhand.work", "app_form")
	testing.expect(t, w15_core_effects(eff) == 0 && !w15_has(&web, PROFILE_DESKTOP, "deckhand.work", "app_form"), "dismiss never launches")
	w15_set(&web, "status", `{"current_session":5,"active_tab":11}`)
	testing.expect_value(t, uiir.uiir_check(&web.profiles[PROFILE_COMPACT].tree), "")
	testing.expect(t, w15_has(&web, PROFILE_COMPACT, "session_head"), "compact web active session mounts session_head")
	testing.expect_value(t, len(web.diags), 0)
}

// Settings › Machines and the IDE's file commands.
@(test)
w15_machines_and_files :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	w15_fire(t, &h, PROFILE_DESKTOP, "context", "", "deckhand.sidebar", "machine:2")
	testing.expect(t, !w15_has(&h, PROFILE_DESKTOP, "machine_menu", "connect"), "no online sidebar reconnect")
	w15_fire(t, &h, PROFILE_DESKTOP, "toggle", "", "machine_menu")
	w15_set(&h, "status", `{"current_session":5,"active_tab":10,"machine":0,"focus_widget":"settings"}`)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		w15_section(t, &h, p, "machines")
		row := []string{"deckhand.settings", "machine-list", "machine:2"}
		eff := w15_fire(t, &h, p, "press", "", ..append_elems(row, "connect"))
		testing.expectf(t, w15_effect(eff, `"action":"machine_connect","args":{"no":2}`), "Connect: %v", eff)
		testing.expect(t, w15_has(&h, p, "deckhand.settings", "machine-list", "machine:2", "update", "tip"), "Update explains what happens to running sessions")
		eff = w15_fire(t, &h, p, "press", "", ..append_elems(row, "update"))
		testing.expectf(t, w15_effect(eff, `"action":"machine_install","args":{"no":2}`), "Update: %v", eff)
		testing.expect(t, !w15_has(&h, p, "deckhand.settings", "machine:3", "update"), "no one-click update for an external core")
		eff = w15_fire(t, &h, p, "press", "", ..append_elems(row, "remove"))
		testing.expectf(t, w15_effect(eff, `"action":"machine_remove","args":{"no":2}`), "Remove: %v", eff)
		if !w15_has(&h, p, ..append_elems(row, "page_form")) do w15_fire(t, &h, p, "press", "", ..append_elems(row, "page"))
		w15_fire(t, &h, p, "change", `{"value":"3000"}`, ..append_elems(row, "page_form", "port"))
		eff = w15_fire(t, &h, p, "press", "", ..append_elems(row, "page_form", "open"))
		testing.expectf(t, w15_effect(eff, `"action":"machine_open_page","args":{"no":2,"port":3000}`), "Open page: %v", eff)
		// digits only: hex, exponent, decimal, negative and padded ports leave Open disabled
		for bad in ([]string{"0x1F90", "1e3", "3000.5", "-1", " 3000 ", ""}) {
			w15_fire(t, &h, p, "change", fmt.tprintf(`{{"value":"%s"}}`, bad), ..append_elems(row, "page_form", "port"))
			pt := &h.profiles[p].tree
			testing.expectf(t, .Disabled in pt.nodes[w15_path(pt, ..append_elems(row, "page_form", "open"))].flags, "port %q: Open disabled", bad)
		}
		tree := &h.profiles[p].tree
		testing.expect(t, .Disabled in tree.nodes[w15_path(tree, "deckhand.settings", "machine:3", "page")].flags, "an offline machine: no page")
	}
	// A browser can reconnect, without any machine-management authority.
	{
		wp: Package
		defer package_destroy(&wp)
		w: Host
		defer host_destroy(&w)
		if w15_start(t, &w, &wp, W15_VIEWS[:], "web") {
			w15_set(&w, "status", `{"current_session":5,"active_tab":10,"machine":0,"focus_widget":"settings","host_name":"Studio","allowed":{"machine_connect":true,"machine_install":false,"machine_remove":false,"machine_rename":false,"machine_open_page":false}}`)
			w15_section(t, &w, PROFILE_DESKTOP, "machines")
			wt := &w.profiles[PROFILE_DESKTOP].tree
			eff := w15_fire(t, &w, PROFILE_DESKTOP, "press", "", "deckhand.settings", "machine:2", "connect")
			testing.expect(t, w15_effect(eff, `"action":"machine_connect"`, `"no":2`))
			for k in ([]string{"remove", "page", "update", "rename"}) do testing.expectf(t, .Disabled in wt.nodes[w15_path(wt, "deckhand.settings", "machine:2", k)].flags, "web: %s disabled", k)
			testing.expect(t, strings.contains(w15_texts(wt, w15_path(wt, "machine-list")), "at your Mac · Studio"))
		}
	}
	w15_set(&h, "status", `{"current_session":5,"active_tab":10,"machine":0}`)
	// the IDE: New file, New folder, Rename (a file's right-click), all inside the project
	w15_set(&h, "files", strings.concatenate({`{"left_tab":"files",`, W15_VIEWS[6][1][len(`{"filter":"","left_tab":"sessions",`):]}, context.temp_allocator))
	D :: PROFILE_DESKTOP
	testing.expect(t, w15_has(&h, D, "deckhand.ide", "project", "path:src/a.odin"), "the project's files")
	w15_fire(t, &h, D, "press", "", "deckhand.ide", "file_ops", "new_file")
	testing.expect(t, .Disabled in h.profiles[D].tree.nodes[w15_path(&h.profiles[D].tree, "deckhand.ide", "file_form", "file_go")].flags, "no name: nothing to create")
	w15_fire(t, &h, D, "change", `{"value":"src/b.odin"}`, "deckhand.ide", "file_form", "file_name")
	eff := w15_fire(t, &h, D, "press", "", "deckhand.ide", "file_form", "file_go")
	testing.expectf(t, w15_effect(eff, `"action":"create_file","args":{"path":"/p/deckhand/src/b.odin"}`), "New file: %v", eff)
	w15_fire(t, &h, D, "press", "", "deckhand.ide", "file_ops", "new_folder")
	w15_fire(t, &h, D, "change", `{"value":"docs"}`, "deckhand.ide", "file_form", "file_name")
	eff = w15_fire(t, &h, D, "press", "", "deckhand.ide", "file_form", "file_go")
	testing.expectf(t, w15_effect(eff, `"action":"create_dir","args":{"path":"/p/deckhand/docs"}`), "New folder: %v", eff)
	w15_fire(t, &h, D, "context", "", "deckhand.ide", "project", "path:src/a.odin")
	w15_fire(t, &h, D, "press", "", "deckhand.ide", "file_menu", "rename")
	w15_fire(t, &h, D, "change", `{"value":"src/c.odin"}`, "deckhand.ide", "file_form", "file_name")
	eff = w15_fire(t, &h, D, "press", "", "deckhand.ide", "file_form", "file_go")
	testing.expectf(t, w15_effect(eff, `"action":"rename_path","args":{"from":"/p/deckhand/src/a.odin","to":"/p/deckhand/src/c.odin"}`), "Rename: %v", eff)
	// out of the project: refused here (the core refuses too)
	w15_fire(t, &h, D, "change", `{"value":"../x"}`, "deckhand.ide", "file_form", "file_name")
	testing.expect(t, .Disabled in h.profiles[D].tree.nodes[w15_path(&h.profiles[D].tree, "deckhand.ide", "file_form", "file_go")].flags, "a name out of the project: disabled")
	// no root (a browser): no file commands
	w15_set(&h, "files", `{"left_tab":"files","entries":[]}`)
	testing.expect(t, !w15_has(&h, D, "deckhand.ide", "file_ops"), "no root: no New file")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
}

// Every deck.act the W15 files name, and every core action their trees carry, is a command.
@(test)
w15_actions_are_commands :: proc(t: ^testing.T) {
	src := #load("../core/command_table.odin", string)
	cmds := make(map[string]bool, 512, context.temp_allocator)
	rest := src
	for {
		i := strings.index(rest, `{type = "`)
		if i < 0 do break
		rest = rest[i + 9:]
		j := strings.index_byte(rest, '"')
		if j <= 0 do break
		cmds[rest[:j]] = true
	}
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	named := 0
	for f in ([]string{"update_bar.lua", "session_actions.lua", "sidebar.lua", "work.lua", "settings.lua", "ide.lua"}) {
		path := fmt.tprintf("deckhand/components/%s", f)
		found := false
		for x in pkg.files do if x.path == path {
			found = true
			r := x.source
			for {
				i := strings.index(r, `deck.act("`)
				if i < 0 do break
				r = r[i + 10:]
				j := strings.index_byte(r, '"')
				if j <= 0 do break
				testing.expectf(t, cmds[r[:j]], "%s: deck.act(%q) is a command", f, r[:j])
				named += 1
			}
		}
		testing.expectf(t, found, "%s is bundled", f)
	}
	testing.expect(t, named > 40, "the files name their commands")
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		tree := &h.profiles[p].tree
		testing.expect_value(t, uiir.uiir_check(tree), "")
		for a in tree.actions[1:] {
			if a.id.len == 0 || a.kind != 0 do continue
			testing.expectf(t, cmds[uiir.str_get(tree, a.id)], "the tree's action %q is a command", uiir.str_get(tree, a.id))
		}
	}
}

// The same chooser owns all five starts on the desktop and phone. A chat
// can be current, but it is never a project launch target.
@(test)
launch_flows :: proc(t: ^testing.T) {
	for platform in ([]string{"macos", "web"}) do for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		pkg: Package
		defer package_destroy(&pkg)
		h: Host
		defer host_destroy(&h)
		if !w15_start(t, &h, &pkg, W15_VIEWS[:], platform) do return
		w15_set(&h, "status", `{"current_session":0}`)
		w15_set(&h, "workspaces", fmt.tprintf(`{{"open_folder":%v,"selected":1,"host":"Studio","items":[{{"id":1,"name":"Harbor","branch":"fix/timeout","cwd":"/code/Harbor"}},{{"id":2,"group":"chats"}},{{"id":3,"machine":3,"name":"Harbor","cwd":"/work/Harbor"}}],"machines":[{{"no":3,"name":"Builder"}}],"recent_folders":[{{"id":"@42","label":"Beacon","path":"/code/Beacon"}}]}}`, platform == "macos"))
		w15_set(&h, "settings", fmt.tprintf(`{{"can_manage_tools":%v,"harnesses":[{{"id":"pi","installed":true}},{{"id":"codex","installed":true,"accounts":["personal","work"]}},{{"id":"agy","installed":false}}]}}`, platform == "macos"))
		w15_set(&h, "tools", `{"templates":{"items":[{"id":"review","name":"Review","harness":"codex"}]}}`)
		e: []Effect
		if p == PROFILE_DESKTOP {
			e = w15_fire(t, &h, p, "press", "", "deckhand.bridge", "open:picker")
			testing.expect(t, w15_effect(e, `"widget":"picker:new"`))
		} else {
			testing.expect_value(t, uiir.uiir_check(&h.profiles[p].tree), "")
			testing.expect(t, w15_has(&h, p, "deckhand.compact_home"), "compact home owns no-session launcher")
			w15_fire(t, &h, p, "press", "", "deckhand.compact_home", "new")
			testing.expect(t, w15_has(&h, p, "deckhand.compact_home", "sheet:new"), "compact + New sheet opens")
		}
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"new","session_project":2}`)
		tr := &h.profiles[p].tree
		row := tr.nodes[w15_path(tr, "new_menu", "results")].first_child
		for entry, i in ([][2]string{{"current", "New session…"}, {"chat", "New chat"}, {"dock", "New Dry Dock"}, {"add", "Add project…"}, {"folder", "Open in IDE…"}}) {
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[row].key), entry[0])
			text := w15_texts(tr, row)
			testing.expectf(t, strings.contains(text, entry[1]), "%s: %s", platform, text)
			if p == PROFILE_DESKTOP && .Disabled not_in tr.nodes[row].flags do testing.expect(t, strings.contains(text, fmt.tprintf("⌘%d", i+1)), text)
			row = tr.nodes[row].next_sibling
		}
		testing.expect_value(t, row, 0)
		e = w15_fire(t, &h, p, "press", "", "new_menu", "results", "folder")
		testing.expect(t, len(e) == 1 && w15_effect(e, `"widget":"picker:open_folder"`))
		e = w15_fire(t, &h, p, "press", "", "new_menu", "results", "current")
		testing.expect(t, w15_effect(e, `"widget":"picker:new_session"`))
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"new_session","session_project":2}`)
		testing.expect(t, !w15_has(&h, p, "deckhand.picker", "harness:agy") && !w15_has(&h, p, "deckhand.picker", "project:2"))
		w15_fire(t, &h, p, "press", "", "deckhand.picker", "harness:codex")
		w15_fire(t, &h, p, "press", "", "deckhand.picker", "accounts", "trigger")
		w15_fire(t, &h, p, "press", "", "deckhand.picker", "accounts", "option:2")
		for pair in ([][2]string{{"project:1", "Studio"}, {"project:1", "/code/Harbor"}, {"project:3", "Builder"}, {"project:3", "/work/Harbor"}}) {
			testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "deckhand.picker", pair[0])), pair[1]), pair[1])
		}
		w15_fire(t, &h, p, "press", "", "deckhand.picker", "flags_toggle")
		start := w15_path(tr, "deckhand.picker", "start")
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[start].sem.label), "Start Codex in Harbor · Studio")
		// The launch decision follows its inputs, including the last account and flags.
		prior: u32
		for k in ([]string{"project:1", "harness:codex", "accounts", "flags", "cancel", "start"}) {
			i := w15_path(tr, "deckhand.picker", k)
			testing.expectf(t, i > prior, "%s follows the prior launch choice", k)
			prior = i
		}
		if platform == "macos" {
			w15_fire(t, &h, p, "press", "", "deckhand.picker", "presets", "trigger")
			e = w15_fire(t, &h, p, "press", "", "deckhand.picker", "presets", "option:1")
			testing.expect_value(t, len(e), 0)
			e = w15_fire(t, &h, p, "press", "", "deckhand.picker", "apply_setup")
			testing.expect(t, len(e) == 1 && w15_effect(e, `"action":"setup_template_apply"`, `"template_id":"review"`, `"project_id":1`))
			// No template clears the choice: Apply is off again.
			w15_fire(t, &h, p, "press", "", "deckhand.picker", "presets", "trigger")
			w15_fire(t, &h, p, "press", "", "deckhand.picker", "presets", "option:0")
			testing.expect(t, .Disabled in tr.nodes[w15_path(tr, "deckhand.picker", "apply_setup")].flags, "No template turns Apply off")
		} else do testing.expect(t, .Disabled in tr.nodes[w15_path(tr, "deckhand.picker", "presets", "trigger")].flags)
		w15_fire(t, &h, p, "change", `{"value":"timeout"}`, "deckhand.picker", "filter")
		e = w15_fire(t, &h, p, "submit", "", "deckhand.picker", "filter")
		testing.expect(t, w15_effect(e, `"action":"new_claude_session"`, `"project_id":1`, `"account":"work"`) && !w15_effect(e, `"action":"setup_template_apply"`))
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"new_chat"}`)
		testing.expect(t, !w15_has(&h, p, "flags_toggle") && !w15_has(&h, p, "presets"))
		e = w15_fire(t, &h, p, "press", "", "chat_launch", "start")
		testing.expect(t, w15_effect(e, `"project_id":2`) && !w15_effect(e, `"args":[`))
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"add_project"}`)
		if platform == "macos" {
			e = w15_fire(t, &h, p, "press", "", "add_project", "recent:@42")
			testing.expect(t, w15_effect(e, `"action":"add_project"`, `"cwd":"/code/Beacon"`))
		} else {
			testing.expect(t, has(texts_in(&h.profiles[p].tree, "recent:@42", "secondary"), "Add at your Mac · Studio"))
		}
		e = w15_fire(t, &h, p, "submit", `{"value":"/tmp/folder"}`, "add_project", "path")
		testing.expect(t, w15_effect(e, `"action":"add_project"`, `"cwd":"/tmp/folder"`))
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"open_folder"}`)
		chooser := w15_path(tr, "open_folder")
		browse := w15_path(tr, "open_folder", "browse")
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[browse].sem.label), "Choose folder…")
		project, folder := w15_path(tr, "open_folder", "project:1"), w15_path(tr, "open_folder", "recent:@42")
		testing.expect(t, project != 0 && folder > project && w15_path(tr, "open_folder", "project:2") == 0)
		testing.expect(t, strings.contains(w15_texts(tr, project), "Harbor") && strings.contains(w15_texts(tr, folder), "Beacon"))
		e = w15_fire(t, &h, p, "submit", `{"value":""}`, "open_folder", "filter")
		if platform == "web" do testing.expect(t, w15_effect(e, `"action":"select_project"`, `"project_id":1`))
		else do testing.expect(t, w15_effect(e, `"action":"open_folder_browse"`))
		remote := w15_path(tr, "open_folder", "project:3")
		testing.expect(t, .Disabled in tr.nodes[remote].flags && strings.contains(w15_texts(tr, remote), "IDE isn't available for remote projects yet"))
		if platform == "web" {
			text := w15_texts(tr, chooser)
			testing.expect(t, !strings.contains(text, "/code/") && !strings.contains(text, "/work/"), text)
			for row in ([]u32{folder, browse}) do testing.expect(t, .Disabled in tr.nodes[row].flags && tr.nodes[row].events[.Press] == 0)
			testing.expect(t, strings.contains(w15_texts(tr, folder), "at your Mac · Studio") && strings.contains(w15_texts(tr, w15_path(tr, "open_folder", "here")), "at your Mac · Studio"))
		} else {
			e = w15_fire(t, &h, p, "press", "", "open_folder", "recent:@42")
			testing.expect(t, w15_effect(e, `"action":"open_workspace"`, `"path":"/code/Beacon"`))
			e = w15_fire(t, &h, p, "press", "", "open_folder", "browse")
			testing.expect(t, w15_effect(e, `"action":"open_folder_browse"`, `"kind":"native"`))
		}
		w15_set(&h, "status", `{"focus_widget":"palette"}`)
		e = w15_fire(t, &h, p, "press", "", "deckhand.palette", "quick:new_menu")
		testing.expect(t, w15_effect(e, `"widget":"picker:new"`))
		// An empty query pins only New…; searching still offers each launch command.
		for item in ([][2]string{{"new", "New session"}, {"chat", "New chat"}, {"dock", "Dry Dock"}, {"add", "Add project"}, {"folder", "Open in IDE"}}) {
			key := fmt.tprintf("quick:%s", item[0])
			w15_fire(t, &h, p, "change", `{"value":""}`, "deckhand.palette", "query")
			testing.expect(t, !w15_has(&h, p, "deckhand.palette", key), key)
			w15_fire(t, &h, p, "change", fmt.tprintf(`{{"value":%q}}`, item[1]), "deckhand.palette", "query")
			testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "deckhand.palette", key)), item[1]), key)
		}
		testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "deckhand.palette", "quick:folder")), "Open in IDE…"))
		e = w15_fire(t, &h, p, "press", "", "deckhand.palette", "quick:folder")
		testing.expect(t, len(e) == 1 && w15_effect(e, `"widget":"picker:open_folder"`))
		w15_fire(t, &h, p, "change", `{"value":"Beacon"}`, "deckhand.palette", "query")
		if platform == "web" {
			tr := &h.profiles[p].tree
			i := w15_path(tr, "deckhand.palette", "recent:@42")
			testing.expect(t, i != 0 && .Disabled in tr.nodes[i].flags && !strings.contains(w15_texts(tr, i), "/code/"))
		} else {
			e = w15_fire(t, &h, p, "press", "", "deckhand.palette", "recent:@42")
			testing.expect(t, w15_effect(e, `"action":"open_workspace"`, `"path":"/code/Beacon"`))
		}
	}
}

// Switching a project must never leave the prior project's tabs on screen,
// create a session or restart a stopped one. Files wins over recency.
@(test)
open_ide_projects :: proc(t: ^testing.T) {
	for platform in ([]string{"macos", "web"}) do for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		pkg: Package
		defer package_destroy(&pkg)
		h: Host
		defer host_destroy(&h)
		if !w15_start(t, &h, &pkg, W15_VIEWS[:], platform) do return
		w15_set(&h, "sessions", `{"current":10,"open":[{"id":10,"project":1},{"id":11,"project":1,"shown_at":10},{"id":20,"project":2,"agent":"files"},{"id":21,"project":2,"shown_at":12},{"id":31,"project":3,"shown_at":4},{"id":32,"project":3,"shown_at":5},{"id":33,"project":3,"shown_at":6}]}`)
		w15_set(&h, "tabs", `{"items":[{"id":60,"session":33,"kind":"pi","status":"not_started"}]}`)
		w15_set(&h, "workspaces", `{"items":[{"id":1,"name":"One"},{"id":2,"name":"Two"},{"id":3,"name":"Three"},{"id":4,"name":"Fresh"}],"recent_folders":[{"id":5,"label":"Offline","missing":true}]}`)
		if p == PROFILE_DESKTOP {
			e := w15_fire(t, &h, p, "press", "", "deckhand.projects", "open:folder")
			testing.expect(t, w15_effect(e, `"widget":"picker:open_folder"`))
		}
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"open_folder"}`)
		tr := &h.profiles[p].tree
		testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "open_folder", "recent:5")), "Missing"))
		for session, i in ([]int{10, 20, 32, 0}) {
			e := w15_fire(t, &h, p, "press", "", "open_folder", fmt.tprintf("project:%d", i+1))
			if !testing.expect_value(t, len(e), 4) do continue
			if session == 0 do testing.expect(t, w15_effect(e[:1], `"action":"show_no_session"`))
			else do testing.expect(t, w15_effect(e[:1], `"action":"focus_session"`, fmt.tprintf(`"session":%d`, session)) && !w15_effect(e, `"reopen":true`))
			testing.expect(t, w15_effect(e[1:2], `"action":"select_project"`, fmt.tprintf(`"project_id":%d`, i+1)))
			testing.expect(t, w15_effect(e[2:3], `"action":"set_left_tab"`, `"tab":"files"`, `"keep_layout":true`))
			testing.expect(t, w15_effect(e[3:], `"action":"set_focus"`, `"widget":""`))
		}
		w15_fire(t, &h, p, "change", `{"value":"TwO"}`, "open_folder", "filter")
		testing.expect(t, !w15_has(&h, p, "open_folder", "project:1") && !w15_has(&h, p, "open_folder", "recent:5"))
		e := w15_fire(t, &h, p, "submit", `{"value":"TwO"}`, "open_folder", "filter")
		testing.expect(t, w15_effect(e, `"action":"focus_session"`, `"session":20`))
	}
}

// Adding a folder is a list action, never a launch target, even with zero matches.
@(test)
launch_project_list :: proc(t: ^testing.T) {
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		pkg: Package
		defer package_destroy(&pkg)
		h: Host
		defer host_destroy(&h)
		if !w15_start(t, &h, &pkg, W15_VIEWS[:], "web") do return
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"new_session"}`)
		tr := &h.profiles[p].tree
		for query, i in ([]string{"", "deck", "absent", ""}) {
			if i == 3 do w15_set(&h, "workspaces", `{"items":[]}`)
			if i > 0 && w15_has(&h, p, "projects", "filter") do w15_fire(t, &h, p, "change", fmt.tprintf(`{{"value":%q}}`, query), "projects", "filter")
			testing.expect(t, !w15_has(&h, p, "library", "navigation") && w15_has(&h, p, "projects", "history"))
			add := w15_path(tr, "projects", "folder")
			testing.expect(t, add != 0, "Add project available")
			if add != 0 {
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[add].sem.label), "+ Add project…")
				e := w15_fire(t, &h, p, "press", "", "projects", "folder")
				testing.expect(t, len(e) == 1 && w15_effect(e, `"widget":"picker:add_project"`))
			}
			testing.expect(t, w15_has(&h, p, "projects", "project:1") == (i < 2))
			if i >= 2 {
				testing.expect(t, !w15_has(&h, p, "launch") && tr.nodes[w15_path(tr, "projects", "filter")].events[.Submit] == 0)
				if i == 2 do testing.expect(t, w15_has(&h, p, "projects", "no_projects", "clear"))
			}
		}
	}
}

@(test)
launch_history :: proc(t: ^testing.T) {
	for platform in ([]string{"macos", "web"}) do for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		pkg: Package
		defer package_destroy(&pkg)
		h: Host
		defer host_destroy(&h)
		if !w15_start(t, &h, &pkg, W15_VIEWS[:], platform) do return
		w15_set(&h, "workspaces", `{"selected":1,"items":[{"id":1,"name":"Harbor"},{"id":2,"group":"chats"},{"id":3,"name":"Beacon"}]}`)
		w15_set(&h, "sessions", `{"open":[{"id":4,"project":2,"agent":"pi","pi_session_id":"open","pi_rename":true,"title":"Ask"}],"chat_history":[{"project_id":2,"id":"plan","harness":"codex","title":"Plan","record":true}]}`)
		w15_set(&h, "library", `{"repositories":["/code/other"],"branches":{"3":"fix/timeout"},"history":[{"project_id":3,"id":"remote","title":"Rebuild","harness":"pi"},{"project_id":2,"id":"plan","memory_id":"sess_fedcba9876543210"},{"project_id":2,"indexed":true,"id":"old","hidden":true,"title":"Old"}]}`)
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"add_project"}`)
		if platform == "macos" {
			e := w15_fire(t, &h, p, "press", "", "add_project", "repo:1")
			testing.expect(t, w15_effect(e, `"action":"add_project"`, `"cwd":"/code/other"`))
		} else do testing.expect(t, !w15_has(&h, p, "repo:1"))
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"projects"}`)
		w15_fire(t, &h, p, "change", `{"value":"timeout"}`, "deckhand.picker", "filter")
		testing.expect(t, w15_has(&h, p, "deckhand.picker", "project:3") && !w15_has(&h, p, "deckhand.picker", "project:1"))
		w15_fire(t, &h, p, "press", "", "deckhand.picker", "history")
		w15_fire(t, &h, p, "change", `{"value":"plan"}`, "history_filter")
		e := w15_fire(t, &h, p, "submit", "", "history_filter")
		testing.expect(t, w15_effect(e, `"action":"open_session"`, `"project_id":2`, `"pi_session_id":"plan"`) && !w15_effect(e, `"action":"select_project"`))
		w15_set(&h, "status", `{"focus_widget":"palette"}`)
		w15_fire(t, &h, p, "change", `{"value":"beacon rebuild"}`, "deckhand.palette", "query")
		e = w15_fire(t, &h, p, "submit", "", "deckhand.palette", "query")
		testing.expect(t, w15_effect(e, `"action":"open_session"`, `"project_id":3`, `"pi_session_id":"remote"`))
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"chats"}`)
		testing.expect(t, !w15_has(&h, p, "deckhand.chats", "resume:old"))
		w15_fire(t, &h, p, "press", "", "deckhand.chats", "sort")
		e = w15_fire(t, &h, p, "press", "", "chat_sort", "show_hidden")
		testing.expect(t, !w15_effect(e, `"action":"set_filter"`) && w15_has(&h, p, "deckhand.chats", "resume:old"), "Chats visibility stays local")
		w15_fire(t, &h, p, "press", "", "deckhand.chats", "filter:codex")
		testing.expect(t, !w15_has(&h, p, "deckhand.chats", "open:4"))
		w15_fire(t, &h, p, "change", `{"value":"wind"}`, "deckhand.chats", "query")
		e = w15_fire(t, &h, p, "change", `{"value":"windmill"}`, "deckhand.chats", "query")
		testing.expect(t, w15_effect(e, `"action":"search_chats"`, `"project_id":2`, `"serial":2`))
		testing.expect(t, !w15_has(&h, p, "deckhand.chats", "resume:plan"))
		w15_set(&h, platform == "web" ? "web_result" : "window", `{"last_result":{"seq":4,"command":"search_chats","ok":true,"data":{"serial":1,"hits":[{"session_id":"sess_fedcba9876543210"}]}}}`)
		testing.expect(t, !w15_has(&h, p, "deckhand.chats", "resume:plan"), "older replies must not match newer text")
		w15_set(&h, platform == "web" ? "web_result" : "window", `{"last_result":{"seq":5,"command":"search_chats","ok":true,"data":{"serial":2,"hits":[{"session_id":"sess_fedcba9876543210"}]}}}`)
		e = w15_fire(t, &h, p, "submit", "", "deckhand.chats", "query")
		testing.expect(t, w15_effect(e, `"pi_session_id":"plan"`))
		w15_fire(t, &h, p, "press", "", "deckhand.chats", "more:plan")
		w15_fire(t, &h, p, "press", "", "chat_menu", "rename")
		e = w15_fire(t, &h, p, "submit", `{"value":"Revised"}`, "chat_name")
		testing.expect(t, w15_effect(e, `"action":"claude_rename"`, `"claude_session_id":"plan"`, `"title":"Revised"`))
		w15_fire(t, &h, p, "press", "", "deckhand.chats", "more:plan")
		e = w15_fire(t, &h, p, "press", "", "chat_menu", "hide")
		testing.expect(t, w15_effect(e, `"action":"set_hidden"`, `"hidden":true`, `"pi_session_id":"plan"`))
		// Reload replaces the Lua VM, not the host's last search reply.
		if !testing.expect(t, host_reload(&h, &pkg)) do return
		w15_fire(t, &h, p, "change", `{"value":"x"}`, "deckhand.chats", "query")
		w15_fire(t, &h, p, "change", `{"value":"xy"}`, "deckhand.chats", "query")
		testing.expect(t, !w15_has(&h, p, "deckhand.chats", "resume:plan"), "a fresh query must not reuse the pre-reload reply")
	}
}

@(test)
launch_targets :: proc(t: ^testing.T) {
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		pkg: Package
		defer package_destroy(&pkg)
		h: Host
		defer host_destroy(&h)
		if !w15_start(t, &h, &pkg, W15_VIEWS[:], "macos") do return
		w15_set(&h, "workspaces", `{"selected":1,"items":[{"id":1,"name":"Harbor"},{"id":2,"group":"chats"},{"id":3,"name":"Beacon","machine":1}],"machines":[{"no":1,"name":"Build","status":"online","harnesses":{"codex":true}}]}`)
		w15_set(&h, "settings", `{"harnesses":[{"id":"pi","installed":true},{"id":"codex","installed":false,"accounts":["default","personal"]}]}`)
		if p == PROFILE_DESKTOP do w15_fire(t, &h, p, "press", "", "deckhand.projects", "open:projects")
		w15_set(&h, "status", `{"focus_widget":"picker"}`)
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"new"}`)
		chat := w15_fire(t, &h, p, "press", "", "new_menu", "chat")
		testing.expect(t, w15_effect(chat, `"action":"new_chat"`, `"project_id":2`))
		current := w15_fire(t, &h, p, "press", "", "new_menu", "current")
		testing.expect(t, len(current) == 1 && w15_effect(current, `"widget":"picker:new_session"`), "even one harness opens the dialog")
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"new_session"}`)
		enter := w15_fire(t, &h, p, "submit", "", "deckhand.picker", "filter")
		testing.expect(t, w15_effect(enter, `"action":"new_chat"`, `"project_id":1`))
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"projects"}`)
		for key in ([]string{"navigation", "new_chat", "new", "dock", "open_folder"}) do testing.expect(t, !w15_has(&h, p, "library", key), key)
		testing.expect(t, w15_has(&h, p, "library", "footer", "chats") && w15_has(&h, p, "projects", "folder"))
		sole := w15_fire(t, &h, p, "press", "", "deckhand.picker", "create")
		testing.expect(t, w15_effect(sole, `"action":"new_chat"`, `"project_id":1`))
		w15_fire(t, &h, p, "press", "", "deckhand.picker", "options")
		testing.expect(t, w15_has(&h, p, "deckhand.picker", "flags_toggle") && !w15_has(&h, p, "library", "chats"))
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"choose"}`)
		w15_fire(t, &h, p, "press", "", "deckhand.picker", "project:3")
		testing.expect(t, !w15_has(&h, p, "deckhand.picker", "harness:pi") && w15_has(&h, p, "deckhand.picker", "harness:codex"))
		e := w15_fire(t, &h, p, "press", "", "deckhand.picker", "start")
		testing.expect(t, w15_effect(e, `"project_id":3`, `"harness":"codex"`) && !w15_effect(e, `"account":`))
		// Legacy choose and the merged route prefer the active project over the first row when Chats is selected.
		w15_set(&h, "workspaces", `{"selected":2,"items":[{"id":3,"name":"Beacon"},{"id":2,"group":"chats"},{"id":1,"name":"Harbor"}]}`)
		for target in ([]string{"new_session", "choose"}) {
			w15_set(&h, "status", `{}`)
			w15_set(&h, "status", fmt.tprintf(`{{"focus_widget":"picker","focus_target":%q,"session_project":1}}`, target))
			tr := &h.profiles[p].tree
			testing.expect(t, .Selected in tr.nodes[w15_path(tr, "deckhand.picker", "project:1")].flags, target)
			e = w15_fire(t, &h, p, "submit", "", "deckhand.picker", "filter")
			testing.expect(t, w15_effect(e, `"action":"new_chat"`, `"project_id":1`))
		}
		w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"add_project"}`)
		repos := strings.builder_make(context.temp_allocator)
		strings.write_string(&repos, `{"repositories":["/folder/0"`)
		for i in 1..=100 do fmt.sbprintf(&repos, `,"/folder/%d"`, i)
		strings.write_string(&repos, `]}`)
		w15_set(&h, "library", strings.to_string(repos))
		w15_fire(t, &h, p, "press", "", "add_project", "next")
		testing.expect(t, !w15_has(&h, p, "add_project", "repo:1"))
		e = w15_fire(t, &h, p, "press", "", "add_project", "repo:101")
		testing.expect(t, w15_effect(e, `"cwd":"/folder/100"`))
	}
}

@(test)
web_row_menus :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:], "web") do return
	D :: PROFILE_DESKTOP
	tr := &h.profiles[D].tree
	w15_set(&h, "workspaces", `{"selected":1,"host":"Studio","items":[{"id":1,"label":"Harbor"}],"machines":[{"no":2,"name":"buildbox","status":"online"}],"allowed":{"machine_connect":true,"machine_add":false,"reveal":false}}`)
	w15_set(&h, "status", `{"current_session":5,"session_project":1,"host_name":"Studio","allowed":{"worktree_cleanup":true,"files_set_root":true,"worktree_session":true,"new_claude_session":true,"new_shell_tab":true,"changes_open":true,"reveal_in_finder":false}}`)
	w15_fire(t, &h, D, "context", "", "deckhand.sidebar", "machine:2")
	testing.expect(t, !w15_has(&h, D, "machine_menu", "connect"), "no online sidebar reconnect")
	for pair in ([][2]string{{"taken", "Take back"}, {"offline", "Connect"}}) {
		w15_set(&h, "workspaces", fmt.tprintf(`{{"selected":1,"host":"Studio","items":[{{"id":1,"label":"Harbor"}}],"machines":[{{"no":2,"name":"buildbox","status":%q}}],"allowed":{{"machine_connect":true,"machine_add":false,"reveal":false}}}}`, pair[0]))
		i := w15_path(tr, "machine_menu", "connect")
		testing.expect(t, i != 0 && .Disabled not_in tr.nodes[i].flags && strings.contains(w15_texts(tr, i), pair[1]), pair[1])
	}
	e := w15_fire(t, &h, D, "press", "", "machine_menu", "connect")
	testing.expect(t, w15_effect(e, `"action":"machine_connect"`, `"no":2`))
	w15_fire(t, &h, D, "context", "", "deckhand.sidebar", "session:5")
	for key in ([]string{"info", "copy_path", "reveal"}) {
		i := w15_path(tr, "row_menu", key)
		testing.expectf(t, i != 0 && (.Disabled in tr.nodes[i].flags) == (key == "reveal"), "session: %s", key)
	}
	e = w15_fire(t, &h, D, "press", "", "row_menu", "info")
	testing.expect(t, w15_effect(e, `"action":"session_info"`, `"pi_session_id":"pi-5"`))
	w15_set(&h, "web_result", `{"last_result":{"seq":1,"command":"session_info","ok":true,"data":{"id":"pi-5","text":"Session facts"}}}`)
	testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "session_info")), "Session facts"))
	e = w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "session_info", "copy_info")
	testing.expect(t, w15_effect(e, `"action":"session_info","args":{"pi_session_id":"pi-5","project_id":1,"to":"clipboard"}`))
	w15_set(&h, "settings", `{"harnesses":[{"id":"pi","installed":true},{"id":"codex","installed":true},{"id":"agy","installed":false}]}`)
	w15_set(&h, "status", `{"left_tab":"files","current_session":5,"session_project":1,"host_name":"Studio","allowed":{"worktree_cleanup":true,"files_set_root":true,"worktree_session":true,"new_claude_session":true,"new_shell_tab":true,"changes_open":true,"reveal_in_finder":false}}`)
	w15_set(&h, "files", `{"worktrees":[{"branch":"review","path":"@abc","current":true,"cleanable":true,"ahead":2,"behind":1,"merged":true,"locked":true}],"worktree_branches":[{"name":"other","subject":"Pending fix"}]}`)
	for pair in ([][2]string{{"switch:1", `"action":"files_set_root","args":{"path":"@abc"}`}, {"terminal", `"action":"new_shell_tab","args":{"cwd":"@abc","session":5}`},
		{"changes", `"action":"changes_open","args":{"path":"@abc","session":5}`}, {"copy_path", `"action":"worktree_copy","args":{"path":"@abc"}`},
		{"copy_branch", `"action":"worktree_copy","args":{"branch":"review","path":"@abc"}`}, {"harness:pi", `"action":"worktree_session","args":{"path":"@abc","project_id":1}`},
		{"harness:codex", `"action":"new_claude_session","args":{"cwd":"@abc","harness":"codex","project_id":1}`}, {"cleanup:1", `"action":"worktree_cleanup","args":{"path":"@abc"}`}}) {
		w15_fire(t, &h, D, "press", "", "deckhand.ide", "picker")
		if pair[0] != "switch:1" && pair[0] != "cleanup:1" {
			w15_fire(t, &h, D, "press", "", "checkout_menu", "actions:1")
			if !testing.expect(t, w15_has(&h, D, "checkout_menu", "reveal")) do return
			i := w15_path(tr, "checkout_menu", "reveal")
			testing.expect(t, .Disabled in tr.nodes[i].flags && strings.contains(w15_texts(tr, i), "at your Mac · Studio"))
			if strings.has_prefix(pair[0], "harness:") {
				w15_fire(t, &h, D, "press", "", "checkout_menu", "session")
				testing.expect(t, !w15_has(&h, D, "checkout_menu", "harness:agy"))
			}
		}
		e = w15_fire(t, &h, D, "press", "", "checkout_menu", pair[0])
		testing.expectf(t, w15_effect(e, pair[1]), "%s uses a handle: %v", pair[0], e)
	}
	testing.expect(t, strings.contains(w15_texts(tr, tr.root), "Confirm at your Mac · Studio"))
}

// A subfolder still has row actions on the Mac, but can't switch Files to a sibling.
@(test)
worktree_picker :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	w15_set(&h, "status", `{"left_tab":"files","current_session":5,"session_project":1}`)
	w15_set(&h, "files", `{"worktree_switchable":false,"worktrees":[{"branch":"main","path":"/repo","ahead":2,"behind":1,"merged":true,"locked":true},{"path":"/gone","missing":true,"prunable":true}],"worktree_branches":[{"name":"other","subject":"Pending fix"}]}`)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		tr := &h.profiles[p].tree
		w15_fire(t, &h, p, "press", "", "deckhand.ide", "picker")
		for label in ([]string{"↑2", "↓1", "merged", "locked", "missing", "prunable", "top folder", "Branches without a worktree"}) do testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "checkout_menu")), label), label)
		testing.expect(t, .Disabled in tr.nodes[w15_path(tr, "checkout_menu", "switch:1")].flags)
		if !testing.expect(t, w15_has(&h, p, "checkout_menu", "filter")) do return
		w15_fire(t, &h, p, "change", `{"value":"PENDING"}`, "checkout_menu", "filter")
		testing.expect(t, !w15_has(&h, p, "checkout_menu", "switch:1") && w15_has(&h, p, "checkout_menu", "branch:1"))
		e := w15_fire(t, &h, p, "press", "", "checkout_menu", "branch:1")
		testing.expect(t, w15_effect(e, `"action":"worktree_copy","args":{"branch":"other"}`))
		w15_fire(t, &h, p, "press", "", "deckhand.ide", "picker")
		w15_fire(t, &h, p, "press", "", "checkout_menu", "actions:1")
		e = w15_fire(t, &h, p, "press", "", "checkout_menu", "reveal")
		testing.expect(t, w15_effect(e, `"action":"reveal_in_finder","args":{"path":"/repo"}`))
	}
}

// Resolve a drop exactly as the browser does: only the source node and coordinates cross the wire.
@(test)
desk_drag_consumers :: proc(t: ^testing.T) {
	for platform in ([]string{"macos", "web"}) {
		pkg: Package
		defer package_destroy(&pkg)
		h: Host
		defer host_destroy(&h)
		if !w15_start(t, &h, &pkg, W15_VIEWS[:], platform) do return
		D :: PROFILE_DESKTOP
		tr := &h.profiles[D].tree
		drag :: proc(t: ^testing.T, h: ^Host, from, to, zone: string) -> []Effect {
			tr := &h.profiles[PROFILE_DESKTOP].tree
			src := tr.nodes[w15_path(tr, from)].id
			args := fmt.tprintf(`{{"source":"0x%x","zone":"%s","alt":false}}`, u64(src), zone)
			return w15_fire(t, h, PROFILE_DESKTOP, "drop", args, to)
		}
		dirs := []string{"left", "right", "up", "down"}
		for zone, direction in ([]string{"left", "right", "top", "bottom"}) {
			e := drag(t, &h, "tab:11", "pane:2", zone)
			dir := dirs[direction]
			testing.expect(t, w15_effect(e, `"action":"split_pane"`, `"pane":2`, `"tab_id":11`, fmt.tprintf(`"direction":"%s"`, dir)), zone)
		}
		testing.expect(t, w15_effect(drag(t, &h, "tab:11", "pane:2", "center"), `"action":"move_tab"`, `"pane":2`, `"tab_id":11`))
		testing.expect_value(t, len(drag(t, &h, "tab:11", "terminal", "center")), 0)
		testing.expect(t, w15_effect(drag(t, &h, "tab:12", "tab:14", "right"), `"action":"move_tab"`, `"index":2`, `"pane":2`, `"tab_id":12`))
		testing.expect(t, w15_effect(drag(t, &h, "tab:14", "tab:12", "left"), `"index":0`, `"pane":2`, `"tab_id":14`))
		w15_set(&h, "panes", `{"sessions":[{"session":5,"focused":1,"active_kind":"pi","panes":[{"id":1,"active":10,"kind":"pi"}],"split_axes":{"1":{"1":"x","2":""}}}]}`)
		testing.expect_value(t, len(drag(t, &h, "tab:11", "terminal", "top")), 0)
		testing.expect_value(t, len(drag(t, &h, "tab:12", "terminal", "left")), 0)
		testing.expect(t, w15_effect(drag(t, &h, "tab:11", "terminal", "left"), `"action":"split_pane"`))
		root := platform == "web" ? "@ab" : "/p"
		w15_set(&h, "files", fmt.tprintf(`{{"left_tab":"files","root":"%s","visible":[{{"name":"a","path":"%s/a"}},{{"name":"b","path":"%s/b"}},{{"name":"dst","dir":true,"path":"%s/dst"}}]}}`, root, root, root, root))
		if platform == "web" do w15_set(&h, "status", `{"current_session":5,"active_tab":10,"session_project":1}`)
		drag(t, &h, "path:a", "dir:dst", "center")
		label := platform == "web" ? "deckhand" : root
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[w15_path(tr, "drop", "source")].text), fmt.tprintf("%s/a", label))
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[w15_path(tr, "drop", "destination")].text), fmt.tprintf("Into %s/dst/", label))
		w15_fire(t, &h, D, "press", "", "cancel_drop")
		w15_fire(t, &h, D, "context", "", "path:a")
		e := w15_fire(t, &h, D, "press", "", "file_menu", "insert_relative")
		testing.expect(t, w15_effect(e, `"action":"explorer_insert"`, `"relative":true`, `"tab_id":10`, fmt.tprintf(`"paths":["%s/a"]`, root)))
		w15_fire(t, &h, D, "toggle", "", "path:b")
		paths := fmt.tprintf(`"paths":["%s/a","%s/b"]`, root, root)
		e = drag(t, &h, "path:b", "mode:sessions", "center")
		testing.expectf(t, len(e) == 1 && w15_effect(e, `"action":"explorer_insert"`, `"tab_id":10`, paths), "insert both, no switch: %v", e)
		e = drag(t, &h, "path:a", "editor_empty", "center")
		testing.expectf(t, len(e) == 2 && w15_effect(e, `"action":"drop_open"`, `"pane":1`, fmt.tprintf(`"path":"%s/b"`, root)), "open both: %v", e)
		drag(t, &h, "path:b", "dir:dst", "center")
		testing.expect(t, w15_effect(w15_fire(t, &h, D, "press", "", "confirm_move"), `"action":"explorer_move"`, paths))
		w15_set(&h, "status", `{"current_session":5,"active_tab":12}`)
		w15_fire(t, &h, D, "context", "", "path:a")
		for key in ([]string{"insert", "insert_relative"}) {
			n := tr.nodes[w15_path(tr, "file_menu", key)]
			testing.expect(t, .Disabled in n.flags && n.events[.Press] == 0 && uiir.str_get(tr, n.sem.desc) != "", key)
		}
	}
}

// The Bridge must be useful before the first link exists. Folds keep waiting
// work visible, not history; only this Mac's fold survives a restart.
@(test)
bridge_machines :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	w15_set(&h, "status", `{"current_session":0}`)
	D :: PROFILE_DESKTOP
	C :: PROFILE_COMPACT
	tr := &h.profiles[D].tree
	for on in ([]bool{false, true}) {
		w15_set(&h, "workspaces", fmt.tprintf(`{{"host":"Studio","machines_enabled":%v,"machines":[],"items":[{{"id":1,"label":"local"}}]}}`, on))
		testing.expect(t, w15_has(&h, D, "deckhand.sidebar", "machine:0") == on)
		testing.expect(t, !w15_has(&h, D, "machine:0", "machine_project:1"), "project browsing belongs in Projects")
		if testing.expect(t, w15_has(&h, D, "deckhand.sidebar", "add_machine"), "Add with no machines") {
			e := w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "add_machine")
			testing.expect(t, w15_effect(e, on ? `"widget":"settings:machine_add"` : `"widget":"settings:machines"`))
		}
	}
	w15_set(&h, "workspaces", `{"host":"Studio","machines_enabled":true,"selected":8,"items":[{"id":1,"label":"local"},{"id":8,"machine":2,"label":"API"}],"machines":[{"no":2,"name":"nuc","status":"online","hub_add_project":true},{"no":3,"name":"box","status":"online","hub_add_project":true},{"no":4,"name":"lab","status":"not_installed","label":"Install failed","action":"Retry"}]}`)
	sessions := `{"current":5,"open":[{"id":4,"title":"Bug","machine":2,"project":8,"pinned":true,"waiting":true},{"id":5,"title":"Desk","project":1},{"id":6,"title":"Fix","machine":2,"project":8,"shown_at":42,"working":true}],"history":[{"id":"old","title":"Prior work","project_id":8}]}`
	w15_set(&h, "sessions", sessions)
	for path in ([][2]string{{"machine:0", "Studio"}, {"machine:0", "this Mac"}, {"machine:2", "Online"}, {"machine:4", "Install failed"}, {"pinned", "nuc"}, {"recent", "nuc"}}) {
		testing.expectf(t, strings.contains(w15_texts(tr, w15_path(tr, "deckhand.sidebar", path[0])), path[1]), "%v", path)
	}
	testing.expect(t, w15_has(&h, D, "machine:2", "dot"))
	// Each heading names its machine on the Mac; compact home renders validly with remote machines.
	w15_set(&h, "sessions", `{"current":5,"open":[{"id":5,"title":"Desk","project":1},{"id":7,"title":"Lab","machine":2,"project":8}]}`)
	{
		tree := &h.profiles[D].tree
		for m in ([][2]string{{"machine:0", "Studio"}, {"machine:2", "nuc"}}) {
			testing.expectf(t, strings.contains(w15_texts(tree, w15_path(tree, "deckhand.sidebar", m[0], "heading")), m[1]), "desktop %v", m)
		}
		testing.expect_value(t, uiir.uiir_check(&h.profiles[C].tree), "")
		testing.expect(t, w15_has(&h, C, "deckhand.compact_home"), "compact home valid with remote sessions")
	}
	w15_set(&h, "sessions", sessions)
	for m in ([]string{"machine:0", "machine:2"}) do testing.expect(t, !w15_has(&h, D, m, "counts"), m)
	for key in ([]string{"group:projects:2", "project_row:8", "machine_session:old"}) do testing.expect(t, !w15_has(&h, D, "machine:2", key), key)
	w15_set(&h, "status", `{"focus_widget":"picker","focus_target":"projects"}`)
	for key in ([]string{"project:1", "project:8", "resume:old"}) do testing.expect(t, w15_has(&h, D, "deckhand.picker", key), key)
	w15_set(&h, "status", `{"current_session":5,"active_tab":10}`)
	w15_set(&h, "workspaces", `{"host":"Studio","machines_enabled":true,"selected":1,"items":[{"id":1,"label":"local"},{"id":8,"machine":2,"label":"API"}],"machines":[{"no":2,"name":"nuc","status":"online"}]}`)
	testing.expect(t, !w15_has(&h, D, "machine:0", "machine_project:1") && !w15_has(&h, D, "machine:0", "new:1"), "no duplicate selected project")
	w15_set(&h, "workspaces", `{"host":"Studio","machines_enabled":true,"selected":8,"items":[{"id":1,"label":"local"},{"id":8,"machine":2,"label":"API"}],"machines":[{"no":2,"name":"nuc","status":"online","hub_add_project":true},{"no":3,"name":"box","status":"online","hub_add_project":true},{"no":4,"name":"lab","status":"not_installed","label":"Install failed","action":"Retry"}]}`)
	testing.expect(t, w15_has(&h, D, "machine:3", "add_folder"))
	if testing.expect(t, w15_has(&h, D, "machine:4", "action")) {
		e := w15_fire(t, &h, D, "press", "", "machine:4", "action")
		testing.expect(t, w15_effect(e, `"action":"machine_install"`, `"no":4`))
	}
	w15_fire(t, &h, D, "context", "", "deckhand.sidebar", "machine:2")
	for key in ([]string{"folder", "page", "rename", "remove", "settings"}) do testing.expect(t, w15_has(&h, D, "machine_menu", key), key)
	e := w15_fire(t, &h, D, "press", "", "machine_menu", "settings")
	testing.expect(t, w15_effect(e, `"widget":"settings:machines"`))
	if testing.expect(t, w15_has(&h, D, "machine:2", "machine_fold")) {
		w15_fire(t, &h, D, "press", "", "machine:2", "machine_fold")
		testing.expect(t, w15_has(&h, D, "pinned", "session:4") && !w15_has(&h, D, "machine:2", "session:4") && !w15_has(&h, D, "machine:2", "session:6") && !w15_has(&h, D, "machine:2", "new:8"))
		testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "machine:2")), "2 open"))
		w15_fire(t, &h, D, "press", "", "machine:0", "machine_fold")
		testing.expect(t, host_reload(&h, nil))
		testing.expect(t, !w15_has(&h, D, "machine:2", "new:8") && !w15_has(&h, D, "machine:0", "session:5"), "both folds survive a reload")
		saved := host_state_json(&h, context.temp_allocator)
		testing.expect(t, strings.contains(saved, `"local_fold":true`) && !strings.contains(saved, "machine:2"))
	}
	w15_set(&h, "sessions", `{"view":"attention","filter":"nuc","open":[{"id":4,"title":"Bug","machine":2,"waiting":true,"attention_rank":1}]}`)
	testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "tier:needs", "session:4")), "nuc"))
	w15_set(&h, "workspaces", `{"host":"Studio","machines_enabled":true,"allowed":{"machine_add":false,"machine_rename":false,"machine_login":false},"machines":[{"no":2,"name":"nuc","status":"needs_login","action":"Log in…"}]}`)
	w15_set(&h, "sessions", `{"open":[]}`)
	{
		tree := &h.profiles[D].tree
		for key in ([]string{"add_machine", "action"}) {
			i := w15_path(tree, "deckhand.sidebar", "sessions", key)
			testing.expectf(t, i != 0 && .Disabled in tree.nodes[i].flags && strings.contains(w15_texts(tree, i), "at your Mac · Studio"), "desktop: %s", key)
		}
		testing.expect_value(t, uiir.uiir_check(&h.profiles[C].tree), "")
		testing.expect(t, w15_has(&h, C, "session_head"), "compact active session renders session_head")
		w15_set(&h, "status", `{"current_session":0}`)
		testing.expect_value(t, uiir.uiir_check(&h.profiles[C].tree), "")
		testing.expect(t, w15_has(&h, C, "deckhand.compact_home"), "compact home valid when machine actions are disallowed")
		testing.expect_value(t, len(h.diags), 0)
	}
}

// Job IDs are scoped to a machine. A same-named remote job is never
// interactive, even with the local job open in the inspector.
@(test)
bridge_machine_destinations :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	w15_set(&h, "workspaces", `{"host":"Studio","machines_enabled":true,"items":[{"id":8,"machine":2,"label":"Harbor"}],"machines":[{"no":2,"name":"nuc","status":"online"}]}`)
	w15_set(&h, "sessions", `{"open":[{"id":4,"title":"Bug","machine":2,"project":8}]}`)
	w15_set(&h, "status", `{"focus_widget":"palette"}`)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		tr := &h.profiles[p].tree
		for k in ([]string{"project:8", "session:4"}) do testing.expectf(t, strings.contains(w15_texts(tr, w15_path(tr, "deckhand.palette", k)), "on nuc"), "palette %s", k)
	}
	w15_set(&h, "jobs", `{"items":[{"id":"same","name":"Here","owner_kind":"other"}],"remote":[{"id":"same","name":"There","owner":"Harbor","owner_kind":"project","machine":2,"last_status":"needs_you","needs_you":["Check result"]}]}`)
	w15_set(&h, "status", `{"left_tab":"all_jobs"}`)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		tr := &h.profiles[p].tree
		if !testing.expect(t, w15_has(&h, p, "deckhand.jobs", "machine:2")) do continue
		remote := w15_path(tr, "deckhand.jobs", "remote:2:same")
		testing.expect(t, strings.contains(w15_texts(tr, remote), "Check result") && w15_under(tr, remote, "run") == 0)
		w15_fire(t, &h, p, "press", "", "deckhand.jobs", "machine:2")
		testing.expect(t, host_reload(&h, nil))
		testing.expect(t, !w15_has(&h, p, "deckhand.jobs", "remote:2:same") && w15_has(&h, p, "deckhand.jobs", "job:same"))
		w15_fire(t, &h, p, "press", "", "deckhand.jobs", "machine:2")
	}
}

@(test)
bridge_machine_actions :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	D :: PROFILE_DESKTOP
	tr := &h.profiles[D].tree
	for a in ([][2]string{{"Connect", "machine_connect"}, {"Take back", "machine_connect"}, {"Try again", "machine_connect"}, {"Log in…", "machine_login"}, {"Keep running…", "machine_linger"}, {"Install…", "machine_install"}, {"Retry", "machine_install"}, {"Update", "machine_install"}, {"Cancel", "machine_install"}}) {
		w15_set(&h, "workspaces", fmt.tprintf(`{{"machines":[{{"no":7,"name":"nuc","status":"offline","action":%q}}]}}`, a[0]))
		e := w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "machine:7", "action")
		testing.expectf(t, w15_effect(e, fmt.tprintf(`"action":"%s"`, a[1]), `"no":7`) && w15_effect(e, `"cancel":true`) == (a[0] == "Cancel"), "%s dispatch", a[0])
	}
	ws :: `{"selected":1,"host":"Studio","allowed":{"pi_handoff":false},"machines":[{"no":7,"name":"nuc","status":"online","harnesses":{"pi":true}}],"items":[{"id":1,"label":"api","targets":[{"project_id":8,"label":"New session on nuc in api","can_continue":true},{"project_id":0,"label":"and 4 more on nuc"}]},{"id":8,"machine":7,"label":"api","launch_revision":"r1"}]}`
	w15_set(&h, "workspaces", ws)
	w15_set(&h, "sessions", `{"current":4,"open":[{"id":4,"project":1,"agent":"pi","pi_session_id":"local"}],"history":[{"id":"previous","project_id":1,"harness":"pi"}]}`)
	w15_set(&h, "status", `{"current_session":4,"focus_widget":"palette","allowed":{"pi_handoff":false}}`)
	testing.expect(t, w15_has(&h, D, "deckhand.palette", "remote:8") && .Disabled in tr.nodes[w15_path(tr, "deckhand.palette", "continue:8")].flags)
	w15_set(&h, "status", `{"current_session":4}`)
	w15_set(&h, "sessions", `{"filter":"api","current":4,"open":[{"id":4,"project":1,"agent":"pi","pi_session_id":"local"}],"history":[{"id":"previous","project_id":1,"harness":"pi"}]}`)
	w15_fire(t, &h, D, "context", "", "deckhand.sidebar", "resume:previous")
	testing.expect(t, .Disabled in tr.nodes[w15_path(tr, "row_menu", "continue:8")].flags)
	w15_fire(t, &h, D, "context", "", "deckhand.sidebar", "session:4")
	handoff := w15_path(tr, "row_menu", "continue:8")
	testing.expect(t, handoff != 0 && .Disabled in tr.nodes[handoff].flags && strings.contains(w15_texts(tr, handoff), "at your Mac · Studio"))
	w15_fire(t, &h, D, "toggle", "", "deckhand.sidebar", "row_menu")
	// The matching remote project starts a revision-bound launch, not a handoff.
	e := w15_fire(t, &h, D, "press", "", "deckhand.sidebar", "project:8")
	testing.expect(t, w15_effect(e, `"action":"select_project"`, `"project_id":8`) && w15_has(&h, D, "deckhand.sidebar", "deckhand.picker", "start"))
	testing.expect(t, host_reload(&h, nil))
	testing.expect(t, w15_has(&h, D, "deckhand.sidebar", "deckhand.picker", "start"), "pending launch survives reload")
	changed, _ := strings.replace_all(ws, "r1", "r2", context.temp_allocator)
	w15_set(&h, "workspaces", changed)
	testing.expect(t, w15_has(&h, D, "deckhand.sidebar", "deckhand.picker", "message") && !w15_has(&h, D, "deckhand.sidebar", "deckhand.picker", "start"), "never retarget the pending launch")
	w15_fire(t, &h, D, "toggle", "", "deckhand.sidebar", "deckhand.picker")
	w15_set(&h, "status", `{"current_session":4,"focus_widget":"picker","focus_target":"new_session"}`)
	w15_fire(t, &h, D, "press", "", "library", "deckhand.picker", "project:8")
	e = w15_fire(t, &h, D, "press", "", "library", "deckhand.picker", "start")
	testing.expect(t, w15_effect(e, `"action":"new_chat"`, `"project_id":8`, `"launch_revision":"r2"`))
	w15_set(&h, "status", `{"focus_widget":"settings","focus_target":"machine_add"}`)
	w15_set(&h, "settings", `{"machines":{"enabled":false},"items":[{"id":"machines","section":"machines","label":"Machines"},{"id":"machine_add","section":"machines","label":"Add a machine…"}]}`)
	testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "deckhand.settings")), "Machines over SSH is off") && !w15_has(&h, D, "machine-form"))
	w15_set(&h, "settings", `{"machines":{"enabled":true},"items":[{"id":"machine_add","section":"machines","label":"Add a machine…"}]}`)
	e = w15_fire(t, &h, D, "submit", `{"value":"nuc"}`, "machine-form", "input:target")
	testing.expect(t, w15_effect(e, `"action":"machine_add"`, `"target":"nuc"`) && !w15_effect(e, `"action":"set_focus"`), "wait for acceptance")
	node := tr.nodes[w15_path(tr, "machine-form", "input:target")].id
	host_effects_clear(&h)
	testing.expect(t, host_window_intent(&h, node, "machine_result", `{"ok":false,"error":"Already registered"}`))
	host_update(&h)
	testing.expect(t, len(h.effects) == 0 && strings.contains(w15_texts(tr, w15_path(tr, "machine-form")), "Already registered"))
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[w15_path(tr, "machine-form", "input:target")].text), "nuc")
	w15_fire(t, &h, D, "submit", `{"value":"another"}`, "machine-form", "input:target")
	host_effects_clear(&h)
	testing.expect(t, host_window_intent(&h, node, "machine_result", `{"ok":true}`))
	host_update(&h)
	testing.expect(t, w15_effect(h.effects[:], `"action":"set_focus"`, `"widget":""`), "close only after success")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[w15_path(tr, "machine-form", "input:target")].text), "")
}

@(test)
ide_shared_document_and_phone :: proc(t: ^testing.T) {
	for platform in ([]string{"macos", "web"}) {
		pkg: Package
		defer package_destroy(&pkg)
		h: Host
		defer host_destroy(&h)
		if !w15_start(t, &h, &pkg, W15_VIEWS[:], platform) do return
		D :: PROFILE_DESKTOP
		C :: PROFILE_COMPACT
		w15_set(&h, "tabs", `{"items":[{"session":5,"id":10,"kind":"shell","title":"shell"},{"session":5,"id":11,"kind":"editor","title":"README.md","pane":3,"preview":true,"set":"ide"},{"session":5,"id":12,"kind":"markdown","title":"README.md","pane":4,"set":"ide"},{"session":5,"id":13,"kind":"changes","title":"Changes","pane":3,"set":"ide"}]}`)
		w15_set(&h, "docs", `{"items":[{"session":5,"tab":11,"kind":"editor","name":"README.md","doc":8,"preview":true},{"session":5,"tab":12,"kind":"markdown","name":"README.md","doc":8},{"session":5,"tab":13,"kind":"changes","name":"","title":"Changes","doc":0}]}`)
		w15_set(&h, "files", `{"root":"@abc","filter":"wkl","visible":[{"path":"@abc/work.lua","rel":"work.lua","name":"work.lua"}],"changes":{"selected":13,"files":[{"selected":true,"path":"a","status":"M","diff":"+one"}]}}`)
		for id in 11 ..= 13 {
			w15_set(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":%d,"left_tab":"files"}}`, id))
			if id == 13 && platform == "web" {
				testing.expect(t, w15_has(&h, C, "deckhand.ide", "selected_diff"), "phone unified diff")
			} else {
				tr := &h.profiles[C].tree
				n := tr.nodes[w15_path(tr, "deckhand.ide", id == 13 ? "diff" : "editor")]
				testing.expect(t, n.kind == .Surface && n.surface.view_kind == 1 && n.surface.view == u64(id), "phone content follows its selected tab")
			}
		}
		w15_set(&h, "status", `{"current_session":5,"active_tab":11,"left_tab":"files"}`)
		testing.expect(t, !w15_has(&h, D, "deckhand.inspector", "file:11"), "no duplicate list")
		phone := &h.profiles[C].tree
		testing.expect(t, strings.contains(w15_texts(phone, w15_path(phone, "file:11")), "Preview"), "phone marks the replaceable row")
		testing.expect(t, w15_effect(w15_fire(t, &h, C, "press", "", "files", "close:12"), `"action":"close_tab"`, `"tab_id":12`), "close an inactive file on phone")
		testing.expect(t, w15_has(&h, D, "explorer", "path:work.lua"), "trust the core fuzzy match")
		testing.expect(t, w15_effect(w15_fire(t, &h, D, "submit", `{"value":"wkl"}`, "explorer", "filter"), `"action":"explorer_filter_submit"`, `"text":"wkl"`), "Enter uses the full fuzzy query")
		w15_set(&h, "panes", `{"sessions":[{"session":5,"active":10,"ide":{"active":11,"focused":3,"panes":[{"id":3,"active":11,"right":4},{"id":4,"active":12,"left":3}],"layout":{"split":5,"dir":"right","a":{"pane":3},"b":{"pane":4}}}}]}`)
		tr := &h.profiles[D].tree
		if !testing.expectf(t, len(h.diags) == 0 && !h.profiles[D].recovery, "same document in two tabs: %v", h.diags[:]) do continue
		for id in 11 ..= 12 {
			pane := fmt.tprintf("pane:%d", id-8)
			n := tr.nodes[w15_path(tr, pane, "editor")]
			testing.expect(t, n.kind == .Surface && n.surface.view_kind == 1 && n.surface.view == u64(id))
			testing.expect(t, w15_has(&h, D, pane, "tabs", fmt.tprintf("tab:%d", id)))
		}
		testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "tab:11")), "Preview"))
		w15_fire(t, &h, D, "context", "", "tab:11")
		for k in ([]string{"split_right", "split_down", "move", "keep", "close"}) do testing.expect(t, w15_has(&h, D, "tab_menu", k), k)
		testing.expect(t, w15_effect(w15_fire(t, &h, D, "press", "", "tab_menu", "keep"), `"action":"keep_tab"`, `"tab_id":11`))
		from := tr.nodes[w15_path(tr, "tab:11")].id
		for zone in ([]string{"center", "top", "right"}) {
			args := fmt.tprintf(`{{"source":"0x%x","zone":"%s","alt":false}}`, u64(from), zone)
			if zone == "right" {
				testing.expect(t, w15_effect(w15_fire(t, &h, D, "drop", args, "tab:13"), `"action":"move_tab"`, `"pane":3`, `"index":1`))
			} else {
				e := w15_fire(t, &h, D, "drop", args, "pane:4", "editor")
				testing.expect(t, w15_effect(e, zone == "center" ? `"action":"move_tab"` : `"action":"split_pane"`, `"pane":4`, `"tab_id":11`))
			}
		}
	}
}

@(test)
phone_machine_navigation :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	w15_set(&h, "status", `{"current_session":0}`)
	C :: PROFILE_COMPACT
	w15_set(&h, "workspaces", `{"selected":1,"machines_enabled":true,"items":[{"id":1,"label":"api"},{"id":8,"label":"api","machine":2,"launch_revision":"r1"}],"machines":[{"no":2,"name":"nuc","status":"online"}]}`)
	// On left_tab="sessions" with no session, compact renders compact_home (not session_actions).
	testing.expect_value(t, uiir.uiir_check(&h.profiles[C].tree), "")
	testing.expect(t, w15_has(&h, C, "deckhand.compact_home") && !w15_has(&h, C, "deckhand.session_actions"), "compact no-session renders compact_home")
	// On non-session tabs where workspace.navigator mounts session_actions, Machines navigation still works.
	w15_set(&h, "status", `{"current_session":5,"left_tab":"jobs"}`)
	for key in ([]string{"session:5", "add_machine", "settings", "new:8"}) {
		if !w15_has(&h, C, "machine_tree") do w15_fire(t, &h, C, "press", "", "deckhand.session_actions", "machines")
		if key == "settings" do w15_fire(t, &h, C, "press", "", "machine_tree", "machine:2", "machine_more")
		w15_fire(t, &h, C, "press", "", "machine_tree", key)
		testing.expectf(t, !w15_has(&h, C, "machine_tree"), "%s leaves Machines", key)
	}
	testing.expect(t, w15_has(&h, C, "deckhand.session_actions", "deckhand.picker", "start"), "the remote picker remains")
	testing.expect_value(t, uiir.uiir_check(&h.profiles[C].tree), "")
	testing.expect_value(t, len(h.diags), 0)
}

@(test)
ide_diff_palette_and_pending_filter :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:], "web") do return
	D :: PROFILE_DESKTOP
	w15_set(&h, "tabs", `{"items":[{"session":5,"id":11,"kind":"editor","title":"main.odin ↔ HEAD","pane":3,"set":"ide"}]}`)
	w15_set(&h, "docs", `{"items":[{"session":5,"tab":11,"kind":"editor","name":"main.odin","doc":8}]}`)
	w15_set(&h, "status", `{"current_session":5,"active_tab":11,"left_tab":"files"}`)
	tr := &h.profiles[D].tree
	testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "tabs", "tab:11")), "HEAD"), "comparison tab keeps its full title")
	w15_set(&h, "status", `{"current_session":5,"active_tab":11,"left_tab":"files","focus_widget":"palette"}`)
	w15_fire(t, &h, D, "change", `{"value":"HEAD"}`, "deckhand.palette", "query")
	testing.expect(t, w15_has(&h, D, "deckhand.palette", "tab:11"), "the cached view still contains HEAD")
	w15_set(&h, "status", `{"current_session":5,"active_tab":11,"left_tab":"files"}`)
	w15_set(&h, "files", `{"root":"@abc","visible":[{"path":"@abc/domain.txt","name":"domain.txt"},{"path":"@abc/other","name":"other"}]}`)
	filter := tr.nodes[w15_path(tr, "explorer", "filter")]
	testing.expect(t, filter.events[.Toggle] != 0, "web live search and Escape")
	w15_fire(t, &h, D, "change", `{"value":"main"}`, "explorer", "filter")
	for pending in ([]bool{false, true}) {
		if pending do w15_set(&h, "files", `{"root":"@abc","filter":"main","filter_pending":true,"visible":[{"path":"@abc/domain.txt","name":"domain.txt"},{"path":"@abc/other","name":"other"}]}`)
		testing.expect(t, w15_has(&h, D, "explorer", "path:domain.txt") && !w15_has(&h, D, "explorer", "path:other"), "local filtering while waiting")
		testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "explorer")), "Searching…"))
		e := w15_fire(t, &h, D, "submit", `{"value":"main"}`, "explorer", "filter")
		testing.expect(t, w15_effect(e, `"action":"explorer_filter_submit"`, `"text":"main"`) && !w15_effect(e, `"action":"open_file"`), "never submit the stale shallow row")
	}
	w15_fire(t, &h, D, "change", `{"value":"new"}`, "explorer", "filter")
	testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "project_empty")), "Searching…"))
	testing.expect(t, w15_effect(w15_fire(t, &h, D, "submit", `{"value":"new"}`, "explorer", "filter"), `"action":"explorer_filter_submit"`, `"text":"new"`))
}

// Incomplete selector snapshots must not invent values or permissions.
@(test)
review_settings_and_explorer :: proc(t: ^testing.T) {
	for platform in ([]string{"macos", "web"}) {
		pkg: Package
		h: Host
		defer package_destroy(&pkg)
		defer host_destroy(&h)
		if !w15_start(t, &h, &pkg, W15_VIEWS[:], platform) do return
		D :: PROFILE_DESKTOP
		tr := &h.profiles[D].tree
		w15_set(&h, "attention", `{"waiting":2,"confirmations":[{"id":7,"summary":"Close tab"}]}`)
		for mode in ([]string{"files", "jobs", "tools", "changes"}) {
			w15_set(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":10,"left_tab":%q}}`, mode))
			testing.expect(t, w15_path(tr, "deckhand.inspector", "attention") == 0 && w15_path(tr, "deckhand.inspector", "confirm:7") != 0, mode)
		}
		w15_set(&h, "attention", `{}`)
		w15_set(&h, "settings", `{"items":[{"id":"permission_level","label":"Permission level","command":"set_permission_level","this_mac_only":true}],"safety":{"permission_level":"balanced"}}`)
		w15_set(&h, "status", `{"focus_widget":"settings","host_name":"Studio"}`)
		w15_section(t, &h, D, "safety")
		if platform == "web" do testing.expect(t, strings.contains(w15_texts(tr, w15_path(tr, "setting:permission_level")), "Current: Balanced"), "disabled choices still show their value without relying on fill")
		for level in ([]string{"strict", "balanced", "free"}) {
			i := w15_path(tr, "setting:permission_level", fmt.tprintf("permission_level:%s", level))
			testing.expectf(t, i != 0 && (.Selected in tr.nodes[i].flags) == (level == "balanced") && (.Disabled in tr.nodes[i].flags) == (platform == "web"), "%s permission_level %s", platform, level)
		}
		w15_set(&h, "files", `{"left_tab":"files","root":"@abc","entries":[]}`)
		w15_set(&h, "status", `{"current_session":5,"left_tab":"files"}`)
		testing.expect(t, !strings.contains(w15_texts(tr, w15_path(tr, "editor_empty")), "Choose a file"), "empty project does not suggest an Explorer entry")
		// The Mac, desktop web and the phone name an empty editor the same way.
		for p in ([]u8{D, PROFILE_COMPACT}) {
			tree := &h.profiles[p].tree
			testing.expectf(t, strings.contains(w15_texts(tree, w15_path(tree, "deckhand.ide")), "No file open"), "%s %d: No file open", platform, p)
		}
		w15_fire(t, &h, D, "change", `{"value":"absent"}`, "explorer", "filter")
		e := w15_fire(t, &h, D, "press", "", "project_scroll", "clear")
		testing.expect(t, w15_effect(e, `"action":"set_files_filter","args":{"text":""}`) && !w15_has(&h, D, "project_scroll", "clear"), "clear the file-name filter")
		w15_set(&h, "docs", `{"items":[{"session":5,"tab":10,"kind":"editor","name":"cart.ts"}]}`)
		w15_set(&h, "files", `{"left_tab":"files","root":"@abc","outline_symbols":[{"name":"cart","line":3}]}`)
		w15_set(&h, "status", `{"current_session":5,"active_tab":10,"left_tab":"files"}`)
		w15_fire(t, &h, D, "toggle", "", "doc_bar", "outline")
		testing.expect(t, w15_has(&h, D, "deckhand.ide", "symbol:1") && !w15_has(&h, D, "deckhand.inspector", "symbol:1"), "one outline list")
		w15_set(&h, "docs", `{"items":[{"session":5,"tab":10,"kind":"changes","title":"Changes"}]}`)
		w15_set(&h, "status", `{"current_session":5,"active_tab":10,"left_tab":"files"}`)
		w15_set(&h, "files", `{"left_tab":"files","changes":{"selected":10,"loading":true,"files":[{"path":"cart.ts","status":"M","unstaged":true,"selected":true}]}}`)
		compact := &h.profiles[PROFILE_COMPACT].tree
		testing.expect(t, w15_path(compact, "file:10") != 0 && w15_path(compact, "checkout", "changes") == 0, "one Changes tab")
		testing.expect(t, w15_path(tr, "deckhand.changes", "navigation", "path") == 0, "no repeated selected file")
		testing.expect(t, w15_path(tr, "deckhand.changes", "head", "loading") != 0, "refresh status stays in the header")
	}
}

@(test)
sidebar_recent_folders :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !w15_start(t, &h, &pkg, W15_VIEWS[:]) do return
	w15_set(&h, "status", `{"current_session":0}`)
	{
		p :: PROFILE_DESKTOP
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		w15_set(&h, "workspaces", `{"items":[],"recent_folders":[]}`)
		testing.expect(t, !w15_has(&h, p, "folders_fold"))
		for allowed in ([]bool{false, true}) {
			w15_set(&h, "workspaces", fmt.tprintf(`{{"items":[],"host":"Studio","open_folder":%v,"recent_folders":[{{"id":"@4","label":"Sketch","path":"/host/Sketch"}},{{"id":"@5","label":"Archive","path":"/host/Archive","missing":true}}]}}`, allowed))
			at := w15_path(tr, "folder:@4", "folder_open")
			if !testing.expect(t, at != 0, "sidebar shows recent folders") do continue
			testing.expect_value(t, .Disabled in tr.nodes[at].flags, !allowed)
			testing.expect_value(t, w15_has(&h, p, "folder:@4", "folder_more"), allowed)
			for id, i in ([]string{"folder:@4", "folder:@5"}) {
				secondary := w15_path(tr, id, "secondary")
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[secondary].text), !allowed ? "Open at your Mac · Studio" : i == 0 ? "/host" : "Missing")
			}
			if !allowed do continue
			w15_fire(t, &h, p, "press", "", "folders_fold")
			testing.expect(t, !w15_has(&h, p, "folder:@4"))
			w15_fire(t, &h, p, "press", "", "folders_fold")
			e := w15_fire(t, &h, p, "press", "", "folder:@4", "folder_open")
			testing.expect(t, w15_effect(e, `"action":"open_workspace"`, `"path":"/host/Sketch"`))
			w15_fire(t, &h, p, "press", "", "folder:@5", "folder_more")
			for key in ([]string{"add_project", "reveal_in_finder"}) do testing.expect(t, .Disabled in tr.nodes[w15_path(tr, "folder_menu", key)].flags)
			e = w15_fire(t, &h, p, "press", "", "folder_menu", "forget_workspace")
			testing.expect(t, w15_effect(e, `"action":"forget_workspace"`, `"path":"/host/Archive"`))
			for action in ([]string{"add_project", "forget_workspace", "reveal_in_finder"}) {
				w15_fire(t, &h, p, "press", "", "folder:@4", "folder_more")
				e = w15_fire(t, &h, p, "press", "", "folder_menu", action)
				testing.expect(t, w15_effect(e, fmt.tprintf(`"action":"%s"`, action), action == "add_project" ? `"cwd":"/host/Sketch"` : `"path":"/host/Sketch"`))
			}
		}
	}
	{
		host_activate(&h, PROFILE_COMPACT)
		ct := &h.profiles[PROFILE_COMPACT].tree
		for allowed in ([]bool{false, true}) {
			w15_set(&h, "workspaces", fmt.tprintf(`{{"items":[],"host":"Studio","open_folder":%v,"recent_folders":[{{"id":"@4","label":"Sketch","path":"/host/Sketch"}},{{"id":"@5","label":"Archive","path":"/host/Archive","missing":true}}]}}`, allowed))
			testing.expect_value(t, uiir.uiir_check(ct), "")
			testing.expect(t, w15_has(&h, PROFILE_COMPACT, "deckhand.compact_home") && !w15_has(&h, PROFILE_COMPACT, "deckhand.sidebar"), "compact home owns no-session view")
		}
		testing.expect_value(t, len(h.diags), 0)
	}
}
