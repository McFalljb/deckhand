package uilua

// W11 automation components (ui/deckhand/components: atlas, jobs) over the bundled package, as
// deck.view's "atlas" and "jobs" projections (core/ui_view.odin) shape them. Requirements
// (Release-Plan D10-D11; W00 §2 and §3.6):
// - each renders a tree uiir_check accepts, in the desktop and the compact profile, in every
//   section, with no diagnostic, and the compact one is never wider than a phone;
// - Atlas: Chat is Atlas's terminal surface (or Start Atlas); the Inbox approves, dismisses,
//   previews and undoes customization requests; Memory and the Ship's Log send their commands;
//   Tools, Jobs and Settings are links, not duplicate pages;
// - Jobs: Project lists the focused workspace's own jobs, All every job; the kill switch is
//   jobs_pause / jobs_resume with no `on`; Reassign owner is job_owner_reassign and never names a
//   folder or run_dir; the run history and the running run's log show;
// - every command a component sends is in src/core/command_table.odin, with only its argument keys.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "../uiir"

@(private = "file")
COMMAND_TABLE_SRC :: #directory + "/../core/command_table.odin"
@(private = "file")
COMPONENTS_DIR :: #directory + "/../../ui/deckhand/components"

@(private = "file")
W11_ATLAS :: `{"pending":3,"memory_indexing":false,"unread":0,"open":false,"name":"Atlas","session":9,"tab":42,"gathered":true,
"safety":{"dial_mods":"balanced","dial_atlas_memory":"balanced","dial_atlas_skills":"strict","mods_enabled":true,"mods_paused":false},
"inbox":{"error":"","count":3,"items":[
 {"id":"p1","kind":"customization","retired":false,"summary":"Use the Warm look","custom":"set_theme","preview":""},
 {"id":"p2","kind":"customization","retired":false,"summary":"Use the Warm look","custom":"set_theme","preview":""},
 {"id":"p4","kind":"customization","retired":false,"summary":"Use the Warm look","custom":"set_theme","preview":""}]},
"undo":{"change_id":77},
"memory":{"indexing":false,"prompt_recall":true,"fts_retention_days":365,"error":"","total":2,
 "capacities":{"user_used":10,"user_cap":1500},
 "recent":[{"id":"mem_1","version":3,"tier":"loaded","kind":"fact","preview":"The build uses odin dev-2026-09","locked":false},{"id":"mem_2","version":1,"tier":"recall","kind":"lesson","preview":"Run scenes with --changed","locked":true}]},
"log":{"error":"","rejected":false,"items":[
 {"change_id":41,"ts":100,"actor":"atlas","kind":"memory","action":"recorded","entry":"memory:USER.md","summary":"added a fact","undoable":true},
 {"change_id":40,"ts":90,"actor":"user","kind":"skill","action":"approved","entry":"skill:p0","summary":"","undoable":false}],
 "adoptions_error":"","adoptions":[{"id":"a1","kind":"skill","harness":"claude","name":"review","ts":5,"restored":false}]},
"mods":{"enabled":true,"paused":false,"dial":"balanced","error":"","items":[
 {"id":"compact","name":"Compact","status":"pending_approval","hash":"abc123","waiting_approval":true,"needs_you":true,"pending_caps":["display"],"caps":[],"errors":0},
 {"id":"bad","name":"Bad","status":"disabled_blame","hash":"def","waiting_approval":true,"needs_you":true,"pending_caps":[],"caps":["display"],"errors":3,"last_error":"init.lua:3: boom"}]}}`

@(private = "file")
W11_JOBS :: `{"unread":1,"limit_reached":false,"other_machines":0,"paused":false,"limits":{"timeout":0,"concurrency":2,"max_turns":0},
"items":[
 {"id":"nightly","name":"Nightly","schedule":"daily 09:00","enabled":true,"running":true,"queued":false,"paused":false,"broken":false,"unread":1,"last_status":"ok","last_headline":"built","owner":"deckhand","owner_kind":"project","owner_project":1,
  "history":["ok: built","needs_you: one question"],"last_run":"r1","harness":"pi","model":"anthropic/x","prompt":"Check the build","timeout":600,"steps":1,"folder":"/Users/x/deckhand"},
 {"id":"weekly","name":"Weekly","schedule":"weekly","enabled":false,"running":false,"owner":"harbor","owner_kind":"project","owner_project":2,"history":[],"harness":"pi"},
 {"id":"digest","name":"Digest","schedule":"manual","enabled":true,"running":false,"owner":"Atlas","owner_kind":"atlas","owner_project":0,"history":[],"harness":"pi"}],
"runs":[{"id":"r2","job_id":"nightly","status":"running","started_at":100,"duration":95,"turns":4,"exit_code":0,"log_tail":"compiling the core"}]}`

@(private = "file")
w11_root :: proc(uses: ..string) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `return ui.component{id = "deckhand.root", render = function(p, st, ctx) return ui.column{key = "shell", grow = 1, `)
	for u in uses do fmt.sbprintf(&b, `ui.use(%q, {{key = %q}}), `, u, u)
	strings.write_string(&b, `} end}`)
	return strings.to_string(b)
}

@(private = "file")
w11_start :: proc(t: ^testing.T, h: ^Host, pkg: ^Package, platform: string, uses: ..string) -> bool {
	p: Package
	err := package_read_bundled(&p, UI_DIR)
	testing.expectf(t, err == "", "the bundled package reads: %s", err)
	for &x in p.files do if x.path == "deckhand/root.lua" {
		delete(x.source, p.files.allocator)
		x.source = strings.clone(w11_root(..uses), p.files.allocator)
	}
	package_seal(&p)
	pkg^ = p
	host_init(h)
	h.view_rev = 1
	for v in FIXTURE_SMALL do assert(host_set_view(h, v[0], v[1]), v[0])
	assert(host_set_view(h, "sessions", `{"current":5,"home":9,"open":[{"id":4,"project":1,"title":"Fix the build","home":false},{"id":5,"project":1,"title":"Ship it","home":false},{"id":9,"project":0,"title":"Atlas","home":true}]}`))
	assert(host_set_view(h, "atlas", W11_ATLAS))
	assert(host_set_view(h, "jobs", W11_JOBS))
	assert(host_set_view(h, "workspaces", `{"selected":1,"items":[{"id":1,"label":"deckhand"},{"id":2,"label":"harbor"}]}`))
	delete(h.platform)
	h.platform = strings.clone(platform)
	ok := host_reload(h, pkg)
	testing.expectf(t, ok, "the package loads: %v", h.diags[:])
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
	return ok
}

@(private = "file")
w11_keyed :: proc(tr: ^uiir.Tree, key: string) -> []u32 {
	out := make([dynamic]u32, context.temp_allocator)
	for i in 1 ..< len(tr.nodes) do if uiir.str_get(tr, tr.nodes[i].key) == key do append(&out, u32(i))
	return out[:]
}

@(private = "file")
w11_first :: proc(tr: ^uiir.Tree, key: string) -> u32 {
	k := w11_keyed(tr, key)
	return len(k) > 0 ? k[0] : 0
}

// The node with key under an ancestor with key ancestor (0: none).
@(private = "file")
w11_in :: proc(tr: ^uiir.Tree, ancestor, key: string) -> u32 {
	for i in w11_keyed(tr, key) {
		for p := tr.nodes[i].parent; p != 0; p = tr.nodes[p].parent do if uiir.str_get(tr, tr.nodes[p].key) == ancestor do return i
	}
	return 0
}

@(private = "file")
w11_press :: proc(t: ^testing.T, h: ^Host, p: u8, i: u32, what: string, event := "press", args := "") -> bool {
	if i == 0 {
		testing.expectf(t, false, "%s: no such node", what)
		return false
	}
	ok, err := host_event(h, p, h.profiles[p].tree.nodes[i].id, event, args)
	testing.expectf(t, ok, "%s: %s", what, err)
	host_update(h)
	return ok
}

// Presses ancestor › key in profile p (the tree read fresh).
@(private = "file")
w11_tap :: proc(t: ^testing.T, h: ^Host, p: u8, ancestor, key: string, event := "press", args := "") -> bool {
	tr := &h.profiles[p].tree
	return w11_press(t, h, p, ancestor == "" ? w11_first(tr, key) : w11_in(tr, ancestor, key), fmt.tprintf("%s › %s", ancestor, key), event, args)
}

// The last effect naming this action ("" if none).
@(private = "file")
w11_effect :: proc(h: ^Host, action: string) -> string {
	key := fmt.tprintf(`"action":%q`, action)
	for i := len(h.effects) - 1; i >= 0; i -= 1 do if strings.contains(h.effects[i].json, key) do return h.effects[i].json
	return ""
}

@(private = "file")
w11_sent :: proc(t: ^testing.T, h: ^Host, action: string, parts: ..string) {
	e := w11_effect(h, action)
	testing.expectf(t, e != "", "%s was sent: %v", action, h.effects[:])
	for p in parts do testing.expectf(t, strings.contains(e, p), "%s has %s: %s", action, p, e)
}

@(private = "file")
w11_narrow :: proc(t: ^testing.T, tr: ^uiir.Tree, what: string) {
	for i in 1 ..< len(tr.nodes) {
		n := tr.nodes[i]
		if n.layout.w.kind == .Fixed && n.layout.w.v > 360 do testing.expectf(t, false, "%s: %s is %v wide on a phone", what, uiir.str_get(tr, n.key), n.layout.w.v)
	}
}

// type -> its argument names (command_table.odin's own text; "?" dropped). temp.
@(private = "file")
w11_commands :: proc(t: ^testing.T) -> map[string][]string {
	data, err := os.read_entire_file(COMMAND_TABLE_SRC, context.temp_allocator)
	testing.expectf(t, err == nil, "reads %s", COMMAND_TABLE_SRC)
	out := make(map[string][]string, context.temp_allocator)
	for line in strings.split_lines(string(data), context.temp_allocator) {
		i := strings.index(line, `{type = "`)
		if i < 0 do continue
		rest := line[i + len(`{type = "`):]
		name := rest[:strings.index_byte(rest, '"')]
		args := make([dynamic]string, context.temp_allocator)
		if a := strings.index(rest, `args = "`); a >= 0 {
			list := rest[a + len(`args = "`):]
			list = list[:strings.index_byte(list, '"')]
			for x in strings.split(list, ",", context.temp_allocator) {
				for y in strings.split(x, "|", context.temp_allocator) {
					k := strings.trim(strings.trim_space(y), "?")
					if k != "" do append(&args, k)
				}
			}
		}
		out[name] = args[:]
	}
	return out
}

// Every effect sent so far is a known command with only its own argument keys.
@(private = "file")
w11_effects_known :: proc(t: ^testing.T, h: ^Host, cmds: map[string][]string) -> int {
	n := 0
	for e in h.effects {
		if !strings.contains(e.json, `"action":`) do continue
		j := strings.index(e.json, `"action":"`)
		if j < 0 do continue
		rest := e.json[j + len(`"action":"`):]
		action := rest[:strings.index_byte(rest, '"')]
		if action == "set_focus" do continue // a window action
		if action == "job_schedule" || action == "job_form_validate" || action == "job_form_save" || action == "job_form_load" {
			testing.expectf(t, strings.contains(e.json, `"kind":"native"`), "local form operation: %s", e.json)
			n += 1
			continue
		}
		spec, known := cmds[action]
		testing.expectf(t, known, "%s is a core command", action)
		a := strings.index(e.json, `"args":{`)
		if a < 0 || !known do continue
		args := e.json[a + len(`"args":{`):]
		// Intent dispatches do not include provenance. Stop at the end of args in either envelope.
		// each top-level key ("key":)
		depth, k := 0, 0
		for k < len(args) && depth >= 0 {
			c := args[k]
			switch {
			case c == '{' || c == '[': depth += 1
			case c == '}' || c == ']': depth -= 1
			case c == '"':
				end := k + 1
				for end < len(args) && args[end] != '"' do end += args[end] == '\\' ? 2 : 1
				if depth == 0 && end + 1 < len(args) && args[end + 1] == ':' {
					key := args[k + 1:end]
					ok := false
					for s in spec do if s == key do ok = true
					testing.expectf(t, ok, "%s: %q is one of its arguments %v", action, key, spec)
				}
				k = end
			}
			k += 1
		}
		n += 1
	}
	return n
}

ATLAS_SECTIONS :: [?]string{"chat", "inbox", "memory", "log"}

@(test)
w11_components_render_in_both_profiles :: proc(t: ^testing.T) {
	for platform in ([]string{"macos", "web"}) {
		pkg: Package
		h: Host
		defer package_destroy(&pkg)
		defer host_destroy(&h)
		if !w11_start(t, &h, &pkg, platform, "deckhand.atlas", "deckhand.jobs") do continue
		for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
			host_activate(&h, p)
			for c in ([]string{"deckhand.atlas", "deckhand.jobs"}) {
				tr := &h.profiles[p].tree
				slot: u32
				for i in w11_keyed(tr, c) do if tr.nodes[i].kind == .Slot && slot == 0 do slot = i
				root := slot != 0 ? tr.nodes[slot].first_child : 0
				testing.expectf(t, slot != 0 && tr.nodes[slot].kind == .Slot && root != 0 && tr.nodes[root].kind == .Column, "%s %d: %s renders (%d %v %v)", platform, p, c, slot, tr.nodes[slot].kind, root != 0 ? tr.nodes[root].kind : nil)
			}
			for sid in ATLAS_SECTIONS {
				if !w11_tap(t, &h, p, "deckhand.atlas", fmt.tprintf("section:%s", sid)) do continue
				tr := &h.profiles[p].tree
				testing.expectf(t, uiir.uiir_check(tr) == "", "%s %d %s: %s", platform, p, sid, uiir.uiir_check(tr))
				testing.expect(t, !h.profiles[p].recovery, "not the recovery tree")
				tab := tr.nodes[w11_in(tr, "deckhand.atlas", fmt.tprintf("section:%s", sid))]
				testing.expectf(t, .Selected in tab.flags, "%s is the selected section", sid)
				testing.expect(t, w11_in(tr, "deckhand.atlas", "model_picker") == 0, "Model button is not in Atlas's tab bar")
				if p == PROFILE_DESKTOP {
					if sid == "chat" {
						host_effects_clear(&h)
						w11_tap(t, &h, p, "deckhand.atlas", "inspect_ui")
						if platform == "macos" {
							w11_sent(t, &h, "inspect_ui")
						} else {
							testing.expectf(t, w11_effect(&h, "inspect_ui") == "", "web inspect_ui stays local to the browser: %v", h.effects[:])
						}
						host_effects_clear(&h)
						w11_tap(t, &h, p, "deckhand.atlas", "restart")
						w11_sent(t, &h, "restart_session", `"session":9`, `"tab_id":42`)
					}
				} else {
					testing.expect(t, w11_in(tr, "deckhand.atlas", "inspect_ui") == 0, "compact Atlas header omits inspect_ui")
					testing.expect(t, w11_in(tr, "deckhand.atlas", "restart") == 0, "compact Atlas tab bar omits restart")
					w11_narrow(t, tr, sid)
				}
			}
		}
		testing.expectf(t, len(h.diags) == 0, "%s: no diagnostics: %v", platform, h.diags[:])
	}
}

@(test)
w11_atlas_sections :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w11_start(t, &h, &pkg, "macos", "deckhand.atlas") do return
	cmds := w11_commands(t)
	D :: PROFILE_DESKTOP
	A :: "deckhand.atlas"
	// Chat: Atlas's own terminal
	tr := &h.profiles[D].tree
	term := w11_in(tr, A, "terminal")
	testing.expect(t, term != 0 && tr.nodes[term].kind == .Surface && tr.nodes[term].surface.kind == .Terminal && tr.nodes[term].surface.view == 42 && tr.nodes[term].surface.view_kind == 1,
		"Chat is Atlas's terminal surface (tab:42)")
	for boot in ([]string{"first", "second"}) {
		assert(host_set_view(&h, "window", fmt.tprintf(`{{"boot":"%s","atlas_section":"inbox","atlas_serial":1}}`, boot)))
		assert(host_reload(&h, &pkg))
		testing.expect(t, w11_in(tr, A, "card:p1") != 0, "a new window can reuse a consumed Atlas serial")
		w11_tap(t, &h, D, A, "section:chat")
	}
	// Inbox: active cards act; retired ones only dismiss
	w11_tap(t, &h, D, A, "section:inbox")
	tr = &h.profiles[D].tree
	for id in ([]string{"p1", "p2", "p4"}) {
		card := fmt.tprintf("card:%s", id)
		testing.expectf(t, w11_in(tr, card, "approve") == 0 && w11_in(tr, card, "preview") != 0, "%s: review before approval", id)
		w11_tap(t, &h, D, card, "preview")
		testing.expect(t, w11_in(tr, card, "approve") != 0 && w11_in(tr, card, "defer") != 0, "expanded triage")
		for pair in ([][2]string{{"approve", "a"}, {"dismiss", "d"}, {"defer", "x"}}) {
			n := tr.nodes[w11_in(tr, card, pair[0])]
			testing.expect_value(t, uiir.SHORTCUT_NAMES[n.focus.shortcut], pair[1])
		}
	}
	w11_tap(t, &h, D, "card:p4", "defer")
	w11_sent(t, &h, "proposal_dismiss", `"id":"p4"`)
	testing.expect(t, !strings.contains(w11_effect(&h, "proposal_dismiss"), "remember"), "Defer doesn't suppress future proposals")
	w11_tap(t, &h, D, "card:p1", "preview")
	w11_tap(t, &h, D, "card:p1", "approve")
	w11_sent(t, &h, "proposal_approve", `"id":"p1"`)
	w11_tap(t, &h, D, "card:p2", "dismiss")
	w11_sent(t, &h, "proposal_dismiss", `"id":"p2"`, `"remember":true`)
	w11_tap(t, &h, D, "inbox", "undo")
	w11_sent(t, &h, "ledger_undo", `"change_id":77`)
	// Memory
	h.view_rev += 1
	assert(host_set_view(&h, "status", `{"allowed":{"set_atlas_learns":true,"set_prompt_recall":true}}`))
	host_update(&h)
	w11_tap(t, &h, D, A, "section:memory")
	testing.expect(t, .Disabled in tr.nodes[w11_first(tr, "recall")].flags && w11_first(tr, "recall-hint") != 0, "recall requires Agent memory")
	w11_tap(t, &h, D, "memory", "agent-memory", "toggle")
	w11_sent(t, &h, "set_atlas_learns", `"on":true`)
	testing.expect(t, w11_first(&h.profiles[D].tree, "note:mem_1") != 0 && w11_first(&h.profiles[D].tree, "note:mem_2") != 0, "the newest notes")
	w11_tap(t, &h, D, "note:mem_1", "lock")
	w11_sent(t, &h, "memory_curate", `"op":"lock"`, `"id":"mem_1"`, `"version":3`)
	w11_tap(t, &h, D, "note:mem_1", "expand")
	w11_tap(t, &h, D, "note:mem_1", "move")
	w11_sent(t, &h, "memory_curate", `"op":"move"`, `"to":"recall"`)
	w11_tap(t, &h, D, "timelines", "pending")
	w11_sent(t, &h, "memory_timeline", `"pending_only":true`)
	h.view_rev += 1
	assert(host_set_view(&h, "window", `{"last_result":{"command":"memory_timeline","seq":1,"ok":true,"data":{"total_pending":0,"scopes":[]}}}`))
	host_update(&h)
	w11_tap(t, &h, D, "timelines", "project:2")
	w11_sent(t, &h, "memory_timeline", `"project_id":2`)
	h.view_rev += 1
	assert(host_set_view(&h, "window", `{"last_result":{"command":"memory_timeline","seq":2,"ok":true,"data":{"scope":"/harbor","lines":[{"lo":0,"hi":1,"width":2,"kind":"summary","text":"Ready"},{"lo":2,"hi":3,"width":2,"kind":"preview","text":"Preview"}]}}}`))
	host_update(&h)
	testing.expect(t, w11_in(tr, "block:2", "zoom") != 0 && w11_in(tr, "block:2", "forget_block") == 0, "previews can be opened but have no summary to forget")
	h.view_rev += 1
	assert(host_set_view(&h, "status", `{"allowed":{"memory_forget_block":false}}`))
	host_update(&h)
	testing.expect(t, w11_in(tr, "block:0", "zoom") != 0 && w11_in(tr, "block:0", "forget_block") == 0, "summary invalidation requires permission")
	h.view_rev += 1
	assert(host_set_view(&h, "status", `{"allowed":{"memory_forget_block":true}}`))
	host_update(&h)
	w11_tap(t, &h, D, "block:0", "forget_block")
	w11_sent(t, &h, "memory_forget_block", `"scope":"/harbor"`, `"lo":0`, `"width":2`)
	w11_tap(t, &h, D, "memory", "search", "change", `{"value":"scenes"}`)
	testing.expect(t, w11_first(&h.profiles[D].tree, "note:mem_1") == 0 && w11_first(&h.profiles[D].tree, "note:mem_2") != 0, "a search narrows them")
	w11_tap(t, &h, D, "memory", "rebuild")
	w11_sent(t, &h, "memory_rebuild", `"async":true`)
	w11_tap(t, &h, D, "note:mem_2", "lock")
	w11_sent(t, &h, "memory_curate", `"op":"unlock"`, `"id":"mem_2"`, `"version":1`)
	w11_tap(t, &h, D, "remember", "text", "change", `{"value":"Prefer rg"}`)
	w11_tap(t, &h, D, "remember", "save")
	w11_sent(t, &h, "remember", `"text":"Prefer rg"`)
	// Ship's Log
	w11_tap(t, &h, D, A, "section:log")
	tr = &h.profiles[D].tree
	testing.expect(t, w11_in(tr, "change:41", "undo") != 0 && w11_in(tr, "change:40", "undo") == 0, "Undo only where the ledger can")
	w11_tap(t, &h, D, "change:41", "undo")
	w11_sent(t, &h, "ledger_undo", `"change_id":41`)
	w11_tap(t, &h, D, "log", "check")
	w11_sent(t, &h, "ledger_check")
	w11_tap(t, &h, D, "adoption:a1", "restore")
	w11_sent(t, &h, "adoption_restore", `"id":"a1"`)
	w11_tap(t, &h, D, "kinds", "kind:skill")
	tr = &h.profiles[D].tree
	testing.expect(t, w11_first(tr, "change:40") != 0 && w11_first(tr, "change:41") == 0, "a kind filter")
	// Real destinations, without embedding duplicate workspaces.
	w11_tap(t, &h, D, A, "settings")
	w11_sent(t, &h, "set_focus", `"widget":"settings"`)
	w11_tap(t, &h, D, A, "tools_link")
	w11_sent(t, &h, "set_left_tab", `"tab":"inventory"`)
	w11_tap(t, &h, D, A, "jobs_link")
	w11_sent(t, &h, "set_left_tab", `"tab":"all_jobs"`)
	testing.expect(t, w11_effects_known(t, &h, cmds) == 18, "every command sent is the core's")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])

	// no Atlas tab: Start Atlas
	h.view_rev += 1
	none, _ := strings.replace(W11_ATLAS, `"tab":42`, `"tab":0`, 1, context.temp_allocator)
	assert(host_set_view(&h, "atlas", none))
	host_update(&h)
	w11_tap(t, &h, D, A, "section:chat")
	testing.expect(t, w11_in(&h.profiles[D].tree, A, "terminal") == 0, "no terminal without Atlas")
	testing.expect(t, w11_in(&h.profiles[D].tree, A, "restart") == 0, "no restart button without Atlas")
	w11_tap(t, &h, D, "start", "start")
	w11_sent(t, &h, "start_home")
}

// Only actionable decisions count. The same queue is inspectable in a paired browser,
// even when an unrelated web capability (skill_write) would allow an agent-style write.
@(test)
w11_atlas_unified_inbox :: proc(t: ^testing.T) {
	atlas :: `{"status":{"pending_proposals":1},"inbox":{"items":[{"id":"p","kind":"customization","summary":"Change theme"}]},
		"mods":{"items":[{"id":"fresh","name":"Fresh","hash":"new","waiting_approval":true,"pending_caps":["exec"]},
		{"id":"changed","name":"Changed","hash":"after","approved_hash":"before","waiting_approval":true},
		{"id":"same","hash":"a","approved_hash":"a"},{"id":"off","hash":"b","waiting_approval":true,"hold":"disabled"}]}}`
	settings :: `{"skills":[{"name":"draft","source":"deckhand","status":"draft","trusted":true,"version":8},
		{"name":"bundle","source":"deckhand","status":"active","trusted":false,"version":4},
		{"name":"old","source":"deckhand","status":"archived","trusted":false},
		{"name":"native","source":"native","trusted":false}],"subagent_native":[{"name":"scout"}],
		"harness_overlays":[{"id":"rule","status":"pending","harness":"pi","row_id":"pi","content":{"min_version":"2.4"}},
		{"id":"ok","status":"active"}]}`
	for platform in ([]string{"macos", "web"}) {
		pkg: Package
		h: Host
		defer package_destroy(&pkg)
		defer host_destroy(&h)
		if !w11_start(t, &h, &pkg, platform, "deckhand.bridge", "deckhand.atlas") do continue
		web := platform == "web"
		profile := web ? PROFILE_COMPACT : PROFILE_DESKTOP
		host_activate(&h, profile)
		tr := &h.profiles[profile].tree
		// The sidebar badge lives on the desktop, not in the compact drawer.
		host_activate(&h, PROFILE_DESKTOP)
		desktop := &h.profiles[PROFILE_DESKTOP].tree
		h.view_rev += 1
		assert(host_set_view(&h, "attention", `{"pending_proposals":1,"inbox_pending":6}`))
		host_update(&h)
		testing.expect(t, has(texts_in(desktop, "atlas", "unread"), "6"), "Bridge needs only attention, not the Settings inventory")
		h.view_rev += 1
		assert(host_set_view(&h, "atlas", atlas))
		assert(host_set_view(&h, "settings", settings))
		assert(host_set_view(&h, "status", `{"home_open":true,"allowed":{"skill_write":true}}`))
		host_update(&h)
		testing.expect(t, has(texts_in(desktop, "atlas", "unread"), "6") && has(texts_in(tr, "tab_bar", "pending"), "6"), "Bridge and Inbox agree across all five categories")
		w11_tap(t, &h, profile, "deckhand.atlas", "section:inbox")
		if !testing.expect(t, w11_in(tr, "drafts", "draft:draft") != 0, "draft review") do continue
		w11_tap(t, &h, profile, "card:p", "preview")
		for row in ([][3]string{{"proposals", "card:p", "settings:safety"}, {"drafts", "draft:draft", "settings:skills"},
			{"assets", "assets:bundle", "settings:skills"}, {"mods", "mod:fresh", "settings_mods"}, {"mods", "mod:changed", "settings_mods"},
			{"overlays", "overlay:rule", "settings:overlays"}}) {
			testing.expect(t, w11_in(tr, row[0], row[1]) != 0, row[1])
			host_effects_clear(&h)
			w11_tap(t, &h, profile, row[1], "settings")
			w11_sent(t, &h, "set_focus", fmt.tprintf(`"widget":%q`, row[2]))
		}
		testing.expect(t, strings.contains(dd_texts(tr, w11_first(tr, "mod:fresh")), "exec"))
		testing.expect(t, strings.contains(dd_texts(tr, w11_first(tr, "overlay:rule")), "2.4"))
		for action in ([][5]string{
			{"card:p", "approve", "proposal_approve", `"id":"p"`, ""},
			{"draft:draft", "activate", "skill_graduate", `"name":"draft"`, `"expected_version":8`},
			{"draft:draft", "archive", "skill_write", `"op":"archive"`, `"expected_version":8`},
			{"assets:bundle", "trust", "skill_trust_assets", `"name":"bundle"`, ""},
			{"mod:changed", "approve", "mod_approve", `"id":"changed"`, `"hash":"after"`},
			{"mod:fresh", "disable", "mod_disable", `"id":"fresh"`, ""},
			{"overlay:rule", "approve", "harness_overlay_approve", `"overlay_id":"rule"`, ""},
			{"overlay:rule", "remove", "harness_overlay_remove", `"overlay_id":"rule"`, ""},
		}) {
			if web {
				i := w11_in(tr, action[0], action[1])
				testing.expect(t, i != 0 && .Disabled in tr.nodes[i].flags && tr.nodes[i].events[.Press] == 0, action[2])
			} else {
				host_effects_clear(&h)
				w11_tap(t, &h, profile, action[0], action[1])
				if action[1] == "trust" {
					testing.expect(t, w11_effect(&h, action[2]) == "", "inspect before trusting")
					w11_tap(t, &h, profile, action[0], "confirm")
					// Trust succeeds, then the same skill's siblings change without leaving Inbox.
					for view in ([]string{`{"skills":[]}`, settings}) {
						h.view_rev += 1
						assert(host_set_view(&h, "settings", view))
						host_update(&h)
					}
					testing.expect(t, w11_in(tr, action[0], "trust") != 0 && w11_in(tr, action[0], "confirm") == 0, "changed files require a new inspection")
				}
				w11_sent(t, &h, action[2], action[3], action[4])
			}
		}
		if !web {
			host_effects_clear(&h)
			w11_tap(t, &h, profile, "assets:bundle", "ignore")
			testing.expect(t, len(h.effects) == 0 && has(texts_in(tr, "tab_bar", "pending"), "5"), "ignore without trusting")
			w11_tap(t, &h, profile, "deckhand.atlas", "section:chat")
			testing.expect(t, has(texts_in(tr, "tab_bar", "pending"), "6"), "ignore lasts only this visit")
			w11_tap(t, &h, profile, "deckhand.atlas", "section:inbox")
		}
		h.view_rev += 1
		assert(host_set_view(&h, "settings", `{"skills":[{"source":"native","trusted":false}],"subagent_native":[{"name":"scout"}]}`))
		assert(host_set_view(&h, "atlas", `{}`))
		assert(host_set_view(&h, "attention", `{"pending_proposals":0,"inbox_pending":0}`))
		host_update(&h)
		testing.expect(t, w11_in(desktop, "atlas", "unread") == 0 && w11_in(tr, "tab_bar", "pending") == 0 && w11_in(tr, "inbox", "empty") != 0, "native discoveries alone are quiet")
		testing.expectf(t, len(h.diags) == 0, "%s: %v", platform, h.diags[:])
	}
}

// A browser: what only this Mac's user may send is disabled (and says so); a retired card still
// has no Approve; the isolated worktree is not offered (the projection leaves it false there).
@(test)
w11_atlas_in_a_browser :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w11_start(t, &h, &pkg, "web", "deckhand.atlas") do return
	host_activate(&h, PROFILE_COMPACT)
	C :: PROFILE_COMPACT
	w11_tap(t, &h, C, "deckhand.atlas", "section:inbox")
	w11_tap(t, &h, C, "card:p1", "preview")
	tr := &h.profiles[C].tree
	ap := w11_in(tr, "card:p1", "approve")
	testing.expect(t, ap != 0 && .Disabled in tr.nodes[ap].flags && w11_in(tr, "card:p1", "at_mac") != 0, "Approve is at the Mac")
	w11_narrow(t, tr, "inbox")
	w11_tap(t, &h, C, "deckhand.atlas", "section:memory")
	h.view_rev += 1
	assert(host_set_view(&h, "status", `{"allowed":{"memory_curate":false,"memory_list":true}}`))
	assert(host_set_view(&h, "atlas", `{"memory":{"has_more":true,"next_cursor":"pos:1"}}`))
	host_update(&h)
	testing.expect(t, w11_first(tr, "timelines") == 0, "no private timeline results in the browser")
	w11_tap(t, &h, C, "memory", "more")
	w11_sent(t, &h, "memory_list", `"after":"pos:1"`)
	h.view_rev += 1
	assert(host_set_view(&h, "web_result", `{"last_result":{"command":"memory_list","ok":true,"seq":2,"data":{"items":[{"id":"extra","version":4,"kind":"fact","tier":"loaded","body":"hello"}]}}}`))
	host_update(&h)
	w11_tap(t, &h, C, "note:extra", "expand")
	testing.expect(t, has(texts_in(tr, "note:extra", "write_reason"), "Agent memory is off"))
	testing.expect(t, .Disabled in tr.nodes[w11_in(tr, "note:extra", "edit")].flags)
	h.view_rev += 1
	assert(host_set_view(&h, "status", `{"allowed":{"memory_curate":false,"memory_write":true,"memory_list":true}}`))
	assert(host_set_view(&h, "atlas", `{"safety":{"dial_atlas_memory":"strict"},"memory":{"atlas_learns":true,"recent":[{"id":"recall","version":1,"tier":"recall","kind":"fact","body":"remember"}]}}`))
	host_update(&h)
	testing.expect(t, .Disabled in tr.nodes[w11_in(tr, "note:extra", "edit")].flags, "Strict blocks loaded notes even on Load more pages")
	testing.expect(t, has(texts_in(tr, "note:extra", "write_reason"), "Strict Safety Dial: approve loaded memory edits at your Mac"))
	w11_tap(t, &h, C, "note:recall", "expand")
	testing.expect(t, .Disabled not_in tr.nodes[w11_in(tr, "note:recall", "edit")].flags, "Strict still permits recall edits")
	w11_tap(t, &h, C, "note:extra", "expand")
	h.view_rev += 1
	assert(host_set_view(&h, "atlas", `{"safety":{"dial_atlas_memory":"balanced"},"memory":{"atlas_learns":true}}`))
	host_update(&h)
	testing.expect(t, has(texts_in(tr, "note:extra", "write_reason"), "Saved as an agent write"))
	for key in ([]string{"lock", "archive", "move"}) do testing.expect(t, .Disabled in tr.nodes[w11_in(tr, "note:extra", key)].flags, key)
	if !testing.expect(t, .Disabled not_in tr.nodes[w11_in(tr, "note:extra", "edit")].flags, "browser edit enabled") do return
	w11_tap(t, &h, C, "note:extra", "edit")
	w11_tap(t, &h, C, "note:extra", "edit_body", "change", `{"value":"new text"}`)
	w11_tap(t, &h, C, "note:extra", "save_note")
	w11_sent(t, &h, "memory_write", `"version":4`, `"text":"new text"`)
}

@(test)
w11_memory_capability :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w11_start(t, &h, &pkg, "linux", "deckhand.atlas") do return
	w11_tap(t, &h, PROFILE_DESKTOP, "deckhand.atlas", "section:memory")
	for allowed in ([]bool{false, true}) {
		h.view_rev += 1
		assert(host_set_view(&h, "status", fmt.tprintf(`{{"host_name":"Studio","allowed":{{"set_atlas_learns":%v,"set_prompt_recall":%v}}}}`, allowed, allowed)))
		host_update(&h)
		tr := &h.profiles[PROFILE_DESKTOP].tree
		switch_ := w11_first(tr, "agent-memory")
		testing.expect(t, switch_ != 0 && (.Disabled in tr.nodes[switch_].flags) != allowed)
		testing.expect_value(t, has(texts_in(tr, "switches", "here"), "Edit at your Mac · Studio"), !allowed)
	}
}

// All jobs must open a usable draft even with a large workspace library.
@(test)
all_jobs_new_large_library :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w11_start(t, &h, &pkg, "macos", "deckhand.jobs") do return
	D :: PROFILE_DESKTOP
	owners := strings.builder_make(context.temp_allocator)
	strings.write_string(&owners, `{"items":[`)
	for i in 1 ..= uiir.MAX_NODES_PER_COMPONENT {
		if i > 1 do strings.write_byte(&owners, ',')
		fmt.sbprintf(&owners, `{{"id":%d,"label":"Workspace %d"}}`, i, i)
	}
	strings.write_string(&owners, `]}`)
	h.view_rev += 1
	assert(host_set_view(&h, "status", `{"left_tab":"all_jobs"}`))
	assert(host_set_view(&h, "workspaces", strings.to_string(owners)))
	host_update(&h)
	w11_tap(t, &h, D, "deckhand.job_sheet", "new")
	w11_sent(t, &h, "job_form_new")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"command":"job_form_new","ok":true,"data":{"for_project":"none","folder":""}}}`))
	host_update(&h)
	tr := &h.profiles[D].tree
	if !testing.expectf(t, w11_in(tr, "form", "name") != 0, "New job opens an editable draft: %v", h.diags[:]) do return
	w11_tap(t, &h, D, "form", "name", "change", `{"value":"Lint"}`)
	w11_tap(t, &h, D, "form", "prompt", "change", `{"value":"Check the build"}`)
	last := uiir.MAX_NODES_PER_COMPONENT
	w11_tap(t, &h, D, "select:owner", "pick")
	w11_tap(t, &h, D, "form", "filter", "change", fmt.tprintf(`{{"value":"Workspace %d"}}`, last))
	w11_tap(t, &h, D, "form", fmt.tprintf("for:%d", last))
	w11_tap(t, &h, D, "form", "create")
	w11_sent(t, &h, "job_form_save", `"name":"Lint"`, fmt.tprintf(`"project_id":%d`, last))
}

@(test)
w11_jobs :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w11_start(t, &h, &pkg, "macos", "deckhand.jobs") do return
	cmds := w11_commands(t)
	D :: PROFILE_DESKTOP
	J :: "deckhand.jobs"
	count :: proc(tr: ^uiir.Tree) -> (n: int) {
		for i in 1 ..< len(tr.nodes) do if strings.has_prefix(uiir.str_get(tr, tr.nodes[i].key), "job:") do n += 1
		return
	}
	// Project: the focused workspace's (session 5, project 1) own jobs; All: every job
	tr := &h.profiles[D].tree
	testing.expect_value(t, count(tr), 1)
	for parent in ([]string{"deckhand.jobs", "job:nightly"}) {
		testing.expectf(t, .Wrap in tr.nodes[w11_in(tr, parent, "head")].flags, "%s wraps on narrow screens", parent)
	}
	testing.expect(t, w11_first(tr, "job:nightly") != 0, "project 1's job")
	w11_tap(t, &h, D, "scope", "all")
	tr = &h.profiles[D].tree
	testing.expect_value(t, count(tr), 3)
	testing.expect(t, w11_in(tr, "job:digest", "owner") != 0, "All shows each job's owner")
	w11_tap(t, &h, D, "scope", "project")
	testing.expect_value(t, count(&h.profiles[D].tree), 1)
	// the kill switch: jobs_pause, then (paused) jobs_resume; never an `on`
	w11_tap(t, &h, D, "kill", "pause")
	pause := w11_effect(&h, "jobs_pause")
	testing.expectf(t, pause != "" && strings.contains(pause, `"args":{}`), "Pause all: jobs_pause with no args: %s", pause)
	h.view_rev += 1
	paused, _ := strings.replace(W11_JOBS, `"paused":false,"limits"`, `"paused":true,"limits"`, 1, context.temp_allocator)
	assert(host_set_view(&h, "jobs", paused))
	host_update(&h)
	tr = &h.profiles[D].tree
	testing.expect(t, w11_in(tr, "kill", "pause") == 0, "paused: no Pause all")
	run := w11_in(tr, "job:nightly", "stop")
	testing.expect(t, run != 0, "a running job: Stop")
	w11_tap(t, &h, D, "kill", "resume")
	resume := w11_effect(&h, "jobs_resume")
	testing.expectf(t, resume != "" && strings.contains(resume, `"args":{}`), "Resume all: jobs_resume with no args: %s", resume)
	for e in h.effects do testing.expectf(t, !(strings.contains(e.json, "jobs_pause") || strings.contains(e.json, "jobs_resume")) || !strings.contains(e.json, `"on"`), "never an on: %s", e.json)
	// Pause and running coexist. Stop must neither resemble nor dispatch a pause.
	h.view_rev += 1
	both, _ := strings.replace(W11_JOBS, `"paused":false,"broken"`, `"paused":true,"broken"`, 1, context.temp_allocator)
	assert(host_set_view(&h, "jobs", both))
	host_update(&h)
	for item in ([][3]string{{"stop", "Stop run", "stop"}, {"resume", "Resume job", "play"}, {"running", "Running", "mark_working"}, {"paused", "Paused", "pause"}}) {
		n := tr.nodes[w11_in(tr, "job:nightly", item[0])]
		testing.expect_value(t, uiir.str_get(tr, n.sem.label), item[1])
		testing.expect_value(t, uiir.str_get(tr, n.icon), item[2])
	}
	w11_tap(t, &h, D, "job:nightly", "resume")
	w11_sent(t, &h, "jobs_resume", `"job":"nightly"`)
	h.view_rev += 1
	assert(host_set_view(&h, "jobs", W11_JOBS))
	host_update(&h)
	// a job's own actions
	w11_tap(t, &h, D, "job:nightly", "stop")
	w11_sent(t, &h, "job_stop", `"job":"nightly"`)
	w11_tap(t, &h, D, "job:nightly", "name")
	w11_tap(t, &h, D, "job:nightly", "enabled", "toggle")
	w11_sent(t, &h, "job_set_enabled", `"job":"nightly"`, `"on":false`)
	w11_tap(t, &h, D, "job:nightly", "pause_one")
	w11_sent(t, &h, "jobs_pause", `"job":"nightly"`)
	w11_tap(t, &h, D, "job:nightly", "edit")
	w11_sent(t, &h, "job_form_load", `"raw":true`)
	// Owners come from the same available, local projects as the desk. Older
	// windows can still send missing entries; neither owner picker may offer them.
	h.view_rev += 1
	assert(host_set_view(&h, "workspaces", `{"items":[{"id":1,"label":"deckhand"},{"id":2,"label":"harbor"},{"id":3,"label":"Gone","missing":true},{"id":4,"label":"Hidden","hidden":true,"listed":false},{"id":5,"label":"Temporary","tidied":true,"listed":false},{"id":6,"label":"Remote","machine":2},{"id":7,"label":"Chats","group":"chats"}]}`))
	host_update(&h)
	// Reassign owner: only the owner moves; never a folder or run_dir
	w11_tap(t, &h, D, "job:nightly", "owner")
	for id in 3 ..= 7 do testing.expect(t, w11_in(tr, "reassign", fmt.tprintf("to:%d", id)) == 0)
	w11_tap(t, &h, D, "reassign", "to:2")
	w11_sent(t, &h, "job_owner_reassign", `"job":"nightly"`, `"project_id":2`)
	w11_tap(t, &h, D, "reassign", "to:atlas")
	w11_sent(t, &h, "job_owner_reassign", `"owner":"atlas"`)
	for e in h.effects do if strings.contains(e.json, "job_owner_reassign") {
		testing.expectf(t, !strings.contains(e.json, "run_dir") && !strings.contains(e.json, "folder"), "a reassign names no folder: %s", e.json)
	}
	// the run history and the running run's log
	tr = &h.profiles[D].tree
	testing.expect(t, w11_in(tr, "history", "run:2") != 0, "the run history")
	tail := w11_in(tr, "log", "tail")
	testing.expect(t, tail != 0 && uiir.str_get(tr, tr.nodes[tail].text) == "compiling the core", "the running run's log")
	testing.expect(t, w11_in(tr, "job:nightly", "facts") != 0, "its model and timeout")
	// New job: name, schedule, prompt, owner
	w11_tap(t, &h, D, "head", "new")
	for id in 3 ..= 7 do testing.expect(t, w11_in(tr, "form", fmt.tprintf("for:%d", id)) == 0)
	w11_tap(t, &h, D, "form", "name", "change", `{"value":"Lint"}`)
	w11_tap(t, &h, D, "form", "custom")
	w11_tap(t, &h, D, "form", "schedule", "change", `{"value":"daily 08:00"}`)
	w11_tap(t, &h, D, "form", "prompt", "change", `{"value":"Run the linter"}`)
	w11_tap(t, &h, D, "select:owner", "pick")
	w11_tap(t, &h, D, "form", "for:1")
	w11_tap(t, &h, D, "form", "create")
	w11_sent(t, &h, "job_form_save", `"name":"Lint"`, `"schedule":"daily 08:00"`, `"text":"Run the linter"`, `"project_id":1`)
	testing.expect(t, !strings.contains(w11_effect(&h, "job_form_save"), "for_project"), "a workspace by its id, never its label (two may share a name)")
	w11_tap(t, &h, D, "job:nightly", "delete")
	testing.expect(t, .Disabled in h.profiles[D].tree.nodes[w11_in(&h.profiles[D].tree, "job:nightly", "delete")].flags, "a running job is not deleted")
	w11_tap(t, &h, D, "scope", "all")
	w11_tap(t, &h, D, "job:weekly", "name")
	w11_tap(t, &h, D, "job:weekly", "delete")
	w11_sent(t, &h, "job_delete", `"job":"weekly"`)
	// Core records a user stop as a failed run with a specific headline.
	stopped, _ := strings.replace(W11_JOBS, `"running":true`, `"running":false`, 1, context.temp_allocator)
	stopped, _ = strings.replace(stopped, `"last_status":"ok","last_headline":"built"`, `"last_status":"failed","last_headline":"stopped by the user"`, 1, context.temp_allocator)
	h.view_rev += 1
	assert(host_set_view(&h, "jobs", stopped))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[w11_in(tr, "job:nightly", "status")].sem.label), "Stopped")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[w11_in(tr, "job:nightly", "schedule")].text), "daily 09:00")
	nk := w11_effects_known(t, &h, cmds)
	testing.expectf(t, nk >= 10, "every command sent is the core's (%d): %v", nk, h.effects[:])
	// compact: the same, never wider than a phone
	host_activate(&h, PROFILE_COMPACT)
	testing.expect_value(t, uiir.uiir_check(&h.profiles[PROFILE_COMPACT].tree), "")
	w11_narrow(t, &h.profiles[PROFILE_COMPACT].tree, "jobs")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
}

// Every deck.act in atlas.lua and jobs.lua names a core command (command_table.odin), read from
// the components' own source.
@(test)
w11_every_act_is_a_command :: proc(t: ^testing.T) {
	cmds := w11_commands(t)
	testing.expect(t, len(cmds) > 400, "the command table")
	n := 0
	for f in ([]string{"atlas.lua", "jobs.lua"}) {
		data, err := os.read_entire_file(fmt.tprintf("%s/%s", COMPONENTS_DIR, f), context.temp_allocator)
		testing.expectf(t, err == nil, "reads %s", f)
		text := string(data)
		for {
			i := strings.index(text, `deck.act(`)
			if i < 0 do break
			text = text[i + len(`deck.act(`):]
			if !strings.has_prefix(text, `"`) do continue // a name from a table (FINDING_ACTS: checked below)
			name := text[1:strings.index_byte(text[1:], '"') + 1]
			testing.expectf(t, name in cmds, "%s: deck.act(%q) is a core command", f, name)
			n += 1
		}
	}
	testing.expect(t, n >= 30, "the components' acts were read")
}

@(private = "file")
slice_has :: proc(xs: []string, x: string) -> bool {
	for y in xs do if y == x do return true
	return false
}

// Atlas's own session (Home: no workspace focused) opens Jobs on All jobs, never on an empty,
// disabled Project tab; and a job's Run now, Stop and Delete follow its row's running, whichever
// moment the runs list is from (a run the row has not yet, or no more, says).
@(test)
w11_jobs_scope_and_running :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w11_start(t, &h, &pkg, "macos", "deckhand.jobs") do return
	D :: PROFILE_DESKTOP
	count :: proc(tr: ^uiir.Tree) -> (n: int) {
		for i in 1 ..< len(tr.nodes) do if strings.has_prefix(uiir.str_get(tr, tr.nodes[i].key), "job:") do n += 1
		return
	}
	// no workspace focused (current_session names no open session)
	h.view_rev += 1
	assert(host_set_view(&h, "status", `{"current_session":0}`))
	host_update(&h)
	tr := &h.profiles[D].tree
	testing.expect_value(t, count(tr), 3)
	all := w11_in(tr, "scope", "all")
	proj := w11_in(tr, "scope", "project")
	testing.expect(t, all != 0 && .Selected in tr.nodes[all].flags, "All jobs is the tab shown")
	testing.expect(t, proj != 0 && .Disabled in tr.nodes[proj].flags && .Selected not_in tr.nodes[proj].flags, "Project: disabled, not shown")
	testing.expect(t, w11_first(tr, "job:digest") != 0, "Atlas's own job is there")
	// the row says running, the runs list does not have it yet: Stop, no Run now, no Delete
	h.view_rev += 1
	lag, _ := strings.replace(W11_JOBS, `"runs":[{"id":"r2"`, `"runs":[{"id":"r2x","job_id":"other"},{"id":"r2"`, 1, context.temp_allocator)
	lag, _ = strings.replace(lag, `"job_id":"nightly","status":"running"`, `"job_id":"gone","status":"running"`, 1, context.temp_allocator)
	// and the other way: weekly is in the runs list, its row says it stopped
	lag, _ = strings.replace(lag, `"runs":[`, `"runs":[{"id":"r9","job_id":"weekly","status":"running","duration":3},`, 1, context.temp_allocator)
	assert(host_set_view(&h, "jobs", lag))
	host_update(&h)
	tr = &h.profiles[D].tree
	for id in ([]string{"nightly", "weekly", "digest"}) {
		row := fmt.tprintf("job:%s", id)
		running := id == "nightly"
		testing.expectf(t, (w11_in(tr, row, "stop") != 0) == running && (w11_in(tr, row, "run") != 0) == !running, "%s: Stop iff its row runs, Run now iff not", id)
		badge := w11_in(tr, row, "running") != 0
		testing.expectf(t, badge == running, "%s: the running badge", id)
		w11_tap(t, &h, D, row, "name")
		del := w11_in(tr, row, "delete")
		testing.expectf(t, del != 0 && (.Disabled in tr.nodes[del].flags) == running, "%s: Delete disabled iff it runs", id)
	}
	w11_tap(t, &h, D, "job:weekly", "name")
	testing.expect(t, w11_in(&h.profiles[D].tree, "job:weekly", "log") == 0, "no running log for a row that does not run")
}
