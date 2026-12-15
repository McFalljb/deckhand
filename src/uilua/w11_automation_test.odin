package uilua

// W11 automation components (ui/deckhand/components: atlas, jobs) over the bundled package, as
// deck.view's "atlas" and "jobs" projections (core/ui_view.odin) shape them. Requirements
// (Release-Plan D10-D11; W00 §2 and §3.6):
// - each renders a tree uiir_check accepts, in the desktop and the compact profile, in every
//   section, with no diagnostic, and the compact one is never wider than a phone;
// - Atlas: Chat is Atlas's terminal surface (or Start Atlas); the Inbox approves, dismisses,
//   previews and undoes the active kinds (fix_brief, policy, customization) and only dismisses any
//   other (a retired #619-#621 card: no Approve); Insights mutes, unmutes, resolves, investigates
//   and previews a Fix Session (ordinary, isolated); Memory and the Ship's Log send their commands;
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
LOOP_FINDINGS_SRC :: #directory + "/../core/loop_findings.odin"
@(private = "file")
COMPONENTS_DIR :: #directory + "/../../ui/deckhand/components"

@(private = "file")
W11_ATLAS :: `{"pending":3,"memory_indexing":false,"paused":false,"unread":0,"open":false,"name":"Atlas","session":9,"tab":42,"gathered":true,
"health":{"paused":false,"model":"","error":""},
"safety":{"dial_mods":"balanced","dial_atlas_memory":"balanced","dial_atlas_skills":"strict","atlas_learns":true,"learning_paused":false,"mods_enabled":true,"mods_paused":false},
"inbox":{"error":"","count":5,"items":[
 {"id":"p1","kind":"policy","retired":false,"summary":"Stop retry loops","why":"3 sessions","scope":"","seen_sessions":3,"provenance":"atlas","preview":"block the same call","policy":{"kind":"exact_retry_blocker","rule":"block","threshold":3,"would_fire":4,"sessions":30}},
 {"id":"p2","kind":"fix_brief","retired":false,"summary":"Fix bash","case_id":"case_a","provenance":"case","preview":"","fix":{"target_kind":"tool","target_name":"bash","cause":"cd fails","core_stamped":true},"case":{"id":"case_a","title":"Bash fails","status":"observed","tier":2}},
 {"id":"p3","kind":"skill","retired":true,"summary":"An old skill","preview":""},
 {"id":"p4","kind":"customization","retired":false,"summary":"Use the Warm look","custom":"set_theme","preview":""},
 {"id":"p5","kind":"pattern_rule","retired":true,"summary":"A pattern rule","preview":""}]},
"undo":{"change_id":77},
"cases":{"error":"","total":3,"muted":1,"items":[
 {"id":"case_a","title":"Bash fails","status":"observed","group":"open","tier":2,"occurrences":5,"sessions":3,"friction_minutes":12,"evidence_summary":"exit 1","fix_session":true,"fix_isolated":true,"breakage":false,"muted":false},
 {"id":"case_t1","title":"MCP down","status":"observed","group":"open","tier":1,"occurrences":2,"sessions":2,"fix_session":false,"fix_isolated":false,"breakage":true,"muted":false},
 {"id":"case_b","title":"Slow tests","status":"observed","group":"muted","tier":3,"muted":true},
 {"id":"case_c","title":"Old","status":"resolved","group":"closed","tier":4,"muted":false}]},
"findings":{"error":"","items":[{"id":"f1","v":2,"title":"Retry loop","status":"open","group":"active","actions":["fix","later"],"attempts":0}]},
"memory":{"indexing":false,"atlas_learns":true,"learning_paused":false,"prompt_recall":true,"cross_project":false,"fts_retention_days":365,"error":"","total":2,
 "capacities":{"user_used":10,"user_cap":1500,"memory_used":20,"memory_cap":4000},
 "recent":[{"id":"mem_1","version":3,"tier":"loaded","kind":"fact","preview":"The build uses odin dev-2026-09","locked":false},{"id":"mem_2","version":1,"tier":"recall","kind":"lesson","preview":"Run scenes with --changed","locked":true}]},
"log":{"error":"","rejected":false,"items":[
 {"change_id":41,"ts":100,"actor":"atlas","kind":"memory","action":"recorded","entry":"memory:MEMORY.md","summary":"added a fact","undoable":true},
 {"change_id":40,"ts":90,"actor":"user","kind":"policy","action":"approved","entry":"policy:p0","summary":"","undoable":false}],
 "adoptions_error":"","adoptions":[{"id":"a1","kind":"skill","harness":"claude","name":"review","ts":5,"restored":false}]},
"mods":{"enabled":true,"paused":false,"dial":"balanced","error":"","items":[
 {"id":"compact","name":"Compact","status":"pending_approval","hash":"abc123","pending_caps":["display"],"caps":[],"errors":0},
 {"id":"bad","name":"Bad","status":"disabled_blame","hash":"def","pending_caps":[],"caps":["display"],"errors":3,"last_error":"init.lua:3: boom"}]}}`

@(private = "file")
W11_JOBS :: `{"unread":1,"limit_reached":false,"other_machines":0,"paused":false,"limits":{"timeout":0,"concurrency":2,"max_turns":0},
"items":[
 {"id":"nightly","name":"Nightly","schedule":"daily 09:00","enabled":true,"running":true,"queued":false,"paused":false,"broken":false,"unread":1,"last_status":"ok","last_headline":"built","owner":"deckhand","owner_kind":"project","owner_project":1,
  "history":["ok: built","needs_you: one question"],"last_run":"r1","harness":"pi","model":"anthropic/x","prompt":"Check the build","timeout":600,"steps":1,"folder":"/Users/x/deckhand"},
 {"id":"weekly","name":"Weekly","schedule":"weekly","enabled":false,"running":false,"owner":"harbor","owner_kind":"project","owner_project":2,"history":[],"harness":"pi"},
 {"id":"digest","name":"Digest","schedule":"manual","enabled":true,"running":false,"owner":"Atlas","owner_kind":"atlas","owner_project":0,"history":[],"harness":"pi"}],
"runs":[{"id":"r2","job_id":"nightly","status":"running","started_at":100,"duration":95,"turns":4,"exit_code":0,"log_tail":"compiling the core"}],
"workspaces":[{"id":1,"label":"deckhand","missing":false},{"id":2,"label":"harbor","missing":false}]}`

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
	assert(host_set_view(h, "atlas", W11_ATLAS))
	assert(host_set_view(h, "jobs", W11_JOBS))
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
		if action == "job_schedule" || action == "job_form_validate" || action == "job_form_save" {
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

ATLAS_SECTIONS :: [?]string{"chat", "inbox", "memory", "insights", "log"}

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
				if p == PROFILE_COMPACT do w11_narrow(t, tr, sid)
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
	for id in ([]string{"p3", "p5"}) {
		card := fmt.tprintf("card:%s", id)
		testing.expectf(t, w11_in(tr, card, "approve") == 0 && w11_in(tr, card, "never") == 0 && w11_in(tr, card, "preview") == 0, "%s (retired): no Approve", id)
		testing.expectf(t, w11_in(tr, card, "dismiss") != 0 && w11_in(tr, card, "retired") != 0, "%s: Dismiss only, saying it is retired", id)
		testing.expectf(t, w11_in(tr, "retired", card) != 0, "%s is under Retired", id)
	}
	w11_tap(t, &h, D, "card:p4", "defer")
	w11_sent(t, &h, "proposal_dismiss", `"id":"p4"`)
	testing.expect(t, !strings.contains(w11_effect(&h, "proposal_dismiss"), "remember"), "Defer doesn't suppress future proposals")
	w11_tap(t, &h, D, "card:p1", "preview")
	w11_tap(t, &h, D, "card:p1", "approve")
	w11_sent(t, &h, "proposal_approve", `"id":"p1"`)
	w11_tap(t, &h, D, "card:p3", "dismiss")
	w11_sent(t, &h, "proposal_dismiss", `"id":"p3"`)
	w11_tap(t, &h, D, "card:p2", "dismiss")
	w11_sent(t, &h, "proposal_dismiss", `"id":"p2"`, `"remember":true`)
	testing.expect(t, w11_in(&h.profiles[D].tree, "card:p1", "check") != 0, "Preview shows the policy's check")
	w11_tap(t, &h, D, "inbox", "undo")
	w11_sent(t, &h, "ledger_undo", `"change_id":77`)
	// Insights: Cases
	w11_tap(t, &h, D, A, "section:insights")
	tr = &h.profiles[D].tree
	testing.expect(t, w11_in(tr, "case:case_t1", "mute") == 0 && w11_in(tr, "case:case_a", "mute") != 0, "breakage (tier 1) is never muted")
	w11_tap(t, &h, D, "case:case_a", "mute")
	w11_sent(t, &h, "atlas_case_mute", `"case_id":"case_a"`, `"days":30`)
	w11_tap(t, &h, D, "case:case_a", "resolve")
	w11_sent(t, &h, "atlas_case_resolve", `"case_id":"case_a"`)
	w11_tap(t, &h, D, "case:case_a", "investigate")
	w11_sent(t, &h, "atlas_investigate", `"case_id":"case_a"`)
	w11_tap(t, &h, D, "case:case_a", "fix")
	w11_sent(t, &h, "atlas_fix_session_preview", `"case_id":"case_a"`)
	testing.expect(t, !strings.contains(w11_effect(&h, "atlas_fix_session_preview"), "isolate"), "the ordinary Fix Session")
	w11_tap(t, &h, D, "case:case_a", "fix_isolated")
	w11_sent(t, &h, "atlas_fix_session_preview", `"isolate":true`)
	w11_tap(t, &h, D, "case:case_a", "issue")
	w11_sent(t, &h, "atlas_case_issue_draft", `"case_id":"case_a"`)
	w11_tap(t, &h, D, "finding:f1", "act:fix")
	w11_sent(t, &h, "loop_finding_fix", `"id":"f1"`, `"v":2`, `"action":"fix"`)
	w11_tap(t, &h, D, "finding:f1", "act:later")
	w11_sent(t, &h, "loop_finding_decide", `"kind":"later"`)
	w11_tap(t, &h, D, "filters", "filter:muted")
	tr = &h.profiles[D].tree
	testing.expect(t, w11_first(tr, "case:case_b") != 0 && w11_first(tr, "case:case_a") == 0, "Muted: the muted Case only")
	w11_tap(t, &h, D, "case:case_b", "unmute")
	w11_sent(t, &h, "atlas_case_unmute", `"case_id":"case_b"`)
	w11_tap(t, &h, D, "filters", "filter:closed")
	tr = &h.profiles[D].tree
	testing.expect(t, w11_first(tr, "case:case_c") != 0 && w11_in(tr, "case:case_c", "resolve") == 0, "Closed: resolved, nothing to resolve")
	// Memory
	w11_tap(t, &h, D, A, "section:memory")
	testing.expect(t, w11_first(&h.profiles[D].tree, "note:mem_1") != 0 && w11_first(&h.profiles[D].tree, "note:mem_2") != 0, "the newest notes")
	w11_tap(t, &h, D, "note:mem_1", "lock")
	w11_sent(t, &h, "memory_curate", `"op":"lock"`, `"id":"mem_1"`, `"version":3`)
	w11_tap(t, &h, D, "memory", "search", "change", `{"value":"scenes"}`)
	testing.expect(t, w11_first(&h.profiles[D].tree, "note:mem_1") == 0 && w11_first(&h.profiles[D].tree, "note:mem_2") != 0, "a search narrows them")
	w11_tap(t, &h, D, "memory", "rebuild")
	w11_sent(t, &h, "memory_rebuild", `"async":true`)
	w11_tap(t, &h, D, "memory", "cross", "toggle")
	w11_sent(t, &h, "set_memory_cross_project", `"on":true`)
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
	w11_tap(t, &h, D, "log", "learning", "toggle")
	w11_sent(t, &h, "set_learning_paused", `"paused":true`)
	w11_tap(t, &h, D, "log", "check")
	w11_sent(t, &h, "ledger_check")
	w11_tap(t, &h, D, "adoption:a1", "restore")
	w11_sent(t, &h, "adoption_restore", `"id":"a1"`)
	w11_tap(t, &h, D, "kinds", "kind:policy")
	tr = &h.profiles[D].tree
	testing.expect(t, w11_first(tr, "change:40") != 0 && w11_first(tr, "change:41") == 0, "a kind filter")
	// Real destinations, without embedding duplicate workspaces.
	w11_tap(t, &h, D, A, "settings")
	w11_sent(t, &h, "set_focus", `"widget":"settings"`)
	w11_tap(t, &h, D, A, "tools_link")
	w11_sent(t, &h, "set_left_tab", `"tab":"inventory"`)
	w11_tap(t, &h, D, A, "jobs_link")
	w11_sent(t, &h, "set_left_tab", `"tab":"all_jobs"`)
	testing.expect(t, w11_effects_known(t, &h, cmds) >= 25, "every command sent is the core's")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])

	// no Atlas tab: Start Atlas
	h.view_rev += 1
	none, _ := strings.replace(W11_ATLAS, `"tab":42`, `"tab":0`, 1, context.temp_allocator)
	assert(host_set_view(&h, "atlas", none))
	host_update(&h)
	w11_tap(t, &h, D, A, "section:chat")
	testing.expect(t, w11_in(&h.profiles[D].tree, A, "terminal") == 0, "no terminal without Atlas")
	w11_tap(t, &h, D, "start", "start")
	w11_sent(t, &h, "start_home")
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
	testing.expect(t, w11_in(tr, "card:p3", "approve") == 0, "a retired card: never Approve")
	w11_narrow(t, tr, "inbox")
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
	// a job's own actions
	w11_tap(t, &h, D, "job:nightly", "stop")
	w11_sent(t, &h, "job_stop", `"job":"nightly"`)
	w11_tap(t, &h, D, "job:nightly", "enabled", "toggle")
	w11_sent(t, &h, "job_set_enabled", `"job":"nightly"`, `"on":false`)
	w11_tap(t, &h, D, "job:nightly", "pause_one")
	w11_sent(t, &h, "jobs_pause", `"job":"nightly"`)
	w11_tap(t, &h, D, "job:nightly", "edit")
	w11_sent(t, &h, "job_open", `"what":"note"`)
	// Reassign owner: only the owner moves; never a folder or run_dir
	w11_tap(t, &h, D, "job:nightly", "owner")
	w11_tap(t, &h, D, "reassign", "to:2")
	w11_sent(t, &h, "job_owner_reassign", `"job":"nightly"`, `"project_id":2`)
	w11_tap(t, &h, D, "reassign", "to:atlas")
	w11_sent(t, &h, "job_owner_reassign", `"owner":"atlas"`)
	for e in h.effects do if strings.contains(e.json, "job_owner_reassign") {
		testing.expectf(t, !strings.contains(e.json, "run_dir") && !strings.contains(e.json, "folder"), "a reassign names no folder: %s", e.json)
	}
	// the run history and the running run's log
	w11_tap(t, &h, D, "job:nightly", "more")
	tr = &h.profiles[D].tree
	testing.expect(t, w11_in(tr, "history", "run:2") != 0, "the run history")
	tail := w11_in(tr, "log", "tail")
	testing.expect(t, tail != 0 && uiir.str_get(tr, tr.nodes[tail].text) == "compiling the core", "the running run's log")
	testing.expect(t, w11_in(tr, "job:nightly", "facts") != 0, "its model and timeout")
	// New job: name, schedule, prompt, owner
	w11_tap(t, &h, D, "head", "new")
	w11_tap(t, &h, D, "form", "name", "change", `{"value":"Lint"}`)
	w11_tap(t, &h, D, "form", "schedule", "change", `{"value":"daily 08:00"}`)
	w11_tap(t, &h, D, "form", "prompt", "change", `{"value":"Run the linter"}`)
	w11_tap(t, &h, D, "form", "for:1")
	w11_tap(t, &h, D, "form", "create")
	w11_sent(t, &h, "job_form_save", `"name":"Lint"`, `"schedule":"daily 08:00"`, `"text":"Run the linter"`, `"project_id":1`)
	testing.expect(t, !strings.contains(w11_effect(&h, "job_form_save"), "for_project"), "a workspace by its id, never its label (two may share a name)")
	w11_tap(t, &h, D, "job:nightly", "delete")
	testing.expect(t, .Disabled in h.profiles[D].tree.nodes[w11_in(&h.profiles[D].tree, "job:nightly", "delete")].flags, "a running job is not deleted")
	w11_tap(t, &h, D, "scope", "all")
	w11_tap(t, &h, D, "job:weekly", "delete")
	w11_sent(t, &h, "job_delete", `"job":"weekly"`)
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
		// the names in tables (Loop v4 Finding actions)
		for name in ([]string{"loop_finding_fix", "loop_finding_merge_preview", "loop_finding_decide"}) {
			if f == "atlas.lua" do testing.expectf(t, strings.contains(string(data), fmt.tprintf("%q", name)) && name in cmds, "%s is a core command", name)
		}
	}
	testing.expect(t, n >= 30, "the components' acts were read")
}

// Every action the core lists for a Loop v4 Finding (loop_findings.odin: its appends and the
// decisions it tries) has a button in Atlas › Insights that sends a core command with only its own
// arguments; "Not this" carries one of the core's reasons.
@(test)
w11_every_finding_action_has_a_button :: proc(t: ^testing.T) {
	src, err := os.read_entire_file(LOOP_FINDINGS_SRC, context.temp_allocator)
	testing.expectf(t, err == nil, "reads %s", LOOP_FINDINGS_SRC)
	text := string(src)
	names := make([dynamic]string, context.temp_allocator)
	rest := text
	for {
		i := strings.index(rest, `append(&actions, "`)
		if i < 0 do break
		rest = rest[i + len(`append(&actions, "`):]
		name := rest[:strings.index_byte(rest, '"')]
		if !slice_has(names[:], name) do append(&names, name)
	}
	// the decisions: Loop_Decide's kinds ("" = restore)
	DECIDE :: `for kind in ([]string{"later", "not_this", "", "keep", "untracked"})`
	testing.expectf(t, strings.contains(text, DECIDE) && strings.contains(text, `kind == "" ? "restore" : kind`), "the core's decisions are %s", DECIDE)
	for k in ([]string{"later", "not_this", "restore", "keep", "untracked"}) do append(&names, k)
	testing.expectf(t, len(names) >= 9 && slice_has(names[:], "merge_preview") && slice_has(names[:], "stop"), "the core's actions: %v", names[:])
	testing.expect(t, strings.contains(text, `LOOP_REASONS := []string{"not_a_problem",`), "not_this's reason is one of LOOP_REASONS")

	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w11_start(t, &h, &pkg, "macos", "deckhand.atlas") do return
	all := strings.builder_make(context.temp_allocator)
	for n, i in names do fmt.sbprintf(&all, `%s"%s"`, i > 0 ? "," : "", n)
	view, _ := strings.replace(W11_ATLAS, `"actions":["fix","later"]`, fmt.tprintf(`"actions":[%s]`, strings.to_string(all)), 1, context.temp_allocator)
	h.view_rev += 1
	assert(host_set_view(&h, "atlas", view))
	host_update(&h)
	D :: PROFILE_DESKTOP
	w11_tap(t, &h, D, "deckhand.atlas", "section:insights")
	for n in names {
		act := fmt.tprintf("act:%s", n)
		testing.expectf(t, w11_in(&h.profiles[D].tree, "finding:f1", act) != 0, "%s has a button", n)
	}
	w11_tap(t, &h, D, "finding:f1", "act:not_this")
	w11_sent(t, &h, "loop_finding_decide", `"kind":"not_this"`, `"reason":"not_a_problem"`, `"id":"f1"`, `"v":2`)
	testing.expect(t, w11_effects_known(t, &h, w11_commands(t)) >= 1, "a core command with its own arguments")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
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
		del := w11_in(tr, row, "delete")
		testing.expectf(t, del != 0 && (.Disabled in tr.nodes[del].flags) == running, "%s: Delete disabled iff it runs", id)
	}
	w11_tap(t, &h, D, "job:weekly", "more")
	testing.expect(t, w11_in(&h.profiles[D].tree, "job:weekly", "log") == 0, "no running log for a row that does not run")
}
