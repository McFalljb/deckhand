package uilua

// Contract tests for M2: Compact 4-Tab Home Navigation (Now | Spaces | Atlas | Jobs) in Lua.
import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

@(private = "file")
ch_pkg :: proc(t: ^testing.T) -> Package {
	pkg: Package
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	package_seal(&pkg)
	return pkg
}

@(private = "file")
ch_find :: proc(tr: ^uiir.Tree, key: string, under: u32 = 0) -> u32 {
	for i in 1 ..< u32(len(tr.nodes)) {
		if uiir.str_get(tr, tr.nodes[i].key) != key do continue
		if under == 0 do return i
		for j := tr.nodes[i].parent; j != 0; j = tr.nodes[j].parent do if j == under do return i
	}
	return 0
}

@(private = "file")
ch_texts :: proc(tr: ^uiir.Tree, root: u32) -> string {
	b := strings.builder_make(context.temp_allocator)
	walk :: proc(tr: ^uiir.Tree, b: ^strings.Builder, i: u32) {
		if i == 0 do return
		n := &tr.nodes[i]
		for s in ([]uiir.Str{n.text, n.sem.label, n.sem.desc}) {
			if s.len > 0 {
				if strings.builder_len(b^) > 0 do strings.write_byte(b, '\n')
				strings.write_string(b, uiir.str_get(tr, s))
			}
		}
		for c := n.first_child; c != 0; c = tr.nodes[c].next_sibling do walk(tr, b, c)
	}
	walk(tr, &b, root)
	return strings.to_string(b)
}

@(private = "file")
ch_check :: proc(t: ^testing.T, h: ^Host, p: u8 = PROFILE_COMPACT) {
	tr := &h.profiles[p].tree
	testing.expect_value(t, uiir.uiir_check(tr), "")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
	for a in tr.actions[1:] {
		if a.kind != 0 || a.id.len == 0 do continue
		cmd := uiir.str_get(tr, a.id)
		testing.expectf(t, strings.contains(#load("../core/command_table.odin", string), fmt.tprintf(`{{type = %q`, cmd)), "unknown command: %s", cmd)
	}
	if p == PROFILE_COMPACT {
		for i in 1 ..< u32(len(tr.nodes)) {
			n := &tr.nodes[i]
			if n.layout.w.kind == .Fixed do testing.expectf(t, n.layout.w.v <= 340, "narrow w on %s: %v", uiir.str_get(tr, n.key), n.layout.w.v)
			if n.layout.w.min > 0 do testing.expectf(t, n.layout.w.min <= 340, "narrow min_w on %s: %v", uiir.str_get(tr, n.key), n.layout.w.min)
		}
	}
}

@(private = "file")
ch_fire :: proc(t: ^testing.T, h: ^Host, key: string, under: u32 = 0, event := "press", args := "") -> []Effect {
	tr := &h.profiles[PROFILE_COMPACT].tree
	i := ch_find(tr, key, under)
	if !testing.expectf(t, i != 0, "node %q missing under %d", key, under) do return nil
	host_effects_clear(h)
	ok, err := host_event(h, PROFILE_COMPACT, tr.nodes[i].id, event, args, tr.generation)
	testing.expectf(t, ok, "event %s on %s: %s", event, key, err)
	host_update(h)
	ch_check(t, h, PROFILE_COMPACT)
	return h.effects[:]
}

@(private = "file")
ch_has_effect :: proc(eff: []Effect, parts: ..string) -> bool {
	for e in eff {
		ok := true
		for p in parts do if !strings.contains(e.json, p) { ok = false; break }
		if ok do return true
	}
	return false
}

@(private = "file")
ch_token_name :: proc(tr: ^uiir.Tree, idx: uiir.Token) -> string {
	n := int(idx)
	if n == 0 || n > len(tr.theme.tokens) do return ""
	return uiir.str_get(tr, tr.theme.tokens[n - 1].name)
}

@(private = "file")
CH_WORKSPACES :: `{"host":"Studio","selected":1,"items":[` +
	`{"id":1,"kind":"project","listed":true,"name":"keel","display":"keel","cwd":"/Users/test/Projects/keel","repo":true,"branch":"fix/sync-gap"},` +
	`{"id":2,"kind":"project","listed":true,"name":"deckhand","display":"deckhand","cwd":"/Users/test/Projects/deckhand","repo":true,"branch":"feat/mobile"},` +
	`{"id":3,"kind":"project","listed":false,"hidden":true,"name":"hidden-repo","display":"hidden-repo","cwd":"/Users/test/Projects/hidden"},` +
	`{"id":4,"kind":"chat","group":"chats","listed":false,"name":"Chats","display":"Chats","cwd":"/Users/test/Deckhand/chats"},` +
	`{"id":5,"kind":"dry_dock","listed":true,"name":"game-dev","display":"game-dev","cwd":"/Users/test/Deckhand/docks/game-dev"},` +
	`{"id":6,"kind":"project","listed":true,"name":"cold-repo","display":"cold-repo","cwd":"/Users/test/Projects/cold-repo","repo":true,"branch":"main"}` +
	`],"machines":[{"no":2,"name":"Builder","status":"online","label":"Online"},{"no":3,"name":"Lab","status":"offline","label":"Offline"}],` +
	`"docks":[{"id":"dock-1","name":"game-dev","project":5,"tools":4,"resources":[` +
	`{"alias":"engine","method":"worktree","branch":"main","live_write":true},` +
	`{"alias":"assets","method":"symlink","live_write":true},` +
	`{"alias":"docs","method":"copy","live_write":false}]}],` +
	`"dock_recipes":[{"id":"rec-1","name":"Game integration","description":"Engine + shared assets","tools":3,"resources":[` +
	`{"alias":"engine","method":"worktree","live_write":true},` +
	`{"alias":"docs","method":"clone","live_write":false}]}]}`

@(private = "file")
CH_SESSIONS :: `{"home":99,"open":[` +
	`{"id":10,"project":1,"title":"Cursor migration","harness":"claude","agent":"claude","waiting":true,"attention_tier":"needs_you","attention_rank":1,"sort_order":{"attention":2}},` +
	`{"id":20,"project":2,"title":"Mobile shell error","harness":"pi","agent":"pi","error":true,"attention_tier":"needs_you","attention_rank":1,"sort_order":{"attention":1}},` +
	`{"id":30,"project":5,"title":"Shader pass","harness":"pi","agent":"pi","working":true,"attention_tier":"working","attention_rank":3,"sort_order":{"attention":3}},` +
	`{"id":31,"project":4,"title":"Steam roadmap","harness":"codex","agent":"claude","working":true,"attention_tier":"working","attention_rank":3,"sort_order":{"attention":4}},` +
	`{"id":40,"project":1,"title":"Benchmark complete","harness":"pi","agent":"pi","done":true,"attention_tier":"done","attention_rank":4,"sort_order":{"attention":5}}` +
	`],"history":[` +
	`{"id":"hist-dock-1","project_id":5,"title":"Older dock run","harness":"pi","resume_id":"pi-dock-1"}` +
	`],"chat_history":[` +
	`{"id":"chat-old-1","project_id":4,"title":"Shader notes","harness":"claude","resume_id":"claude-chat-1"}` +
	`]}`

@(private = "file")
CH_AGENTS :: `{"items":[` +
	`{"session":10,"tab":101,"harness":"claude","waiting":true,"action_items":[{"id":"ai-1","title":"Allow cursor migration?","status":"open"}]},` +
	`{"session":30,"tab":102,"harness":"pi","panels":[{"id":"subagents","title":"Crew","rows":[{"id":"w1","text":"Worker 1"},{"id":"w2","text":"Worker 2"}]}]}` +
	`]}`

@(private = "file")
CH_ATLAS :: `{"name":"Atlas","session":99,"tab":990,` +
	`"inbox":{"items":[` +
	`{"id":"prop-1","kind":"customization","summary":"Tighten retry rule","why":"Seen in 3 sessions","target":"AGENTS.md","preview":"@@ -1,2 +1,2 @@\n-old retry\n+new retry"},` +
	`{"id":"prop-retired","kind":"customization","retired":true,"summary":"Old retired item"}` +
	`]},` +
	`"mods":{"items":[` +
	`{"id":"mod-1","name":"CI Watcher","waiting_approval":true,"hash":"deadbeef","pending_caps":["exec"]},` +
	`{"id":"mod-disabled","name":"Disabled Mod","waiting_approval":true,"hold":"disabled","hash":"abcd"},` +
	`{"id":"mod-ok","name":"Approved Mod","waiting_approval":false,"hash":"1234"}` +
	`]},` +
	`"memory":{"total":4,"indexing":false,"capacities":{"user_used":12,"user_cap":50},"recent":[` +
	`{"id":"m1","project":"Atlas","tier":"loaded","kind":"fact","date":"2026-12-19","title":"Read overnight jobs","body":"Read overnight jobs"},` +
	`{"id":"m2","project":"Atlas","tier":"recall","kind":"lesson","date":"2026-12-19","title":"Indexed vault notes","body":"Indexed vault notes"},` +
	`{"id":"m3","project":"Atlas","tier":"recall","kind":"fact","date":"2026-12-20","title":"Filed digest","body":"Filed digest"},` +
	`{"id":"m4","project":"keel","tier":"loaded","kind":"fact","date":"2026-12-20","title":"Benchmarked index","body":"Composite index won"}` +
	`]}}`

@(private = "file")
CH_SETTINGS :: `{"theme":"study06","appearance":"dark","looks":[{"id":"study06","name":"Study 06","current":true}],` +
	`"harnesses":[{"id":"pi","installed":true},{"id":"claude","installed":true},{"id":"codex","installed":true}],` +
	`"skills":[{"name":"pr-ci-ship","source":"deckhand","status":"draft","trusted":true,"description":"Ship PR checks"},` +
	`{"name":"asset-tool","source":"deckhand","status":"active","trusted":false,"path":"skills/asset-tool/SKILL.md"}],` +
	`"harness_overlays":[{"id":"ov-1","harness":"codex","row_id":"codex-cli","status":"pending","content":{"min_version":"1.2.0"}}]}`

@(private = "file")
CH_JOBS :: `{"paused":false,"items":[` +
	`{"id":"nightly","name":"Nightly triage","schedule":"Daily at 03:00","enabled":true,"running":true,"progress":"Scanning PRs…","last_status":"ok","last_headline":"All green","history":["2026-12-19 03:00 ok 12s — Clean"]},` +
	`{"id":"digest","name":"Morning digest","schedule":"Weekdays at 07:30","enabled":true,"running":false,"last_status":"ok","last_headline":"Filed 3 notes","history":["2026-12-20 07:30 ok 4s — Filed 3 notes"]},` +
	`{"id":"backup","name":"Paused sync","schedule":"Manual","enabled":false,"paused":true,"running":false,"last_status":"","last_headline":""},` +
	`{"id":"never","name":"Never run job","schedule":"Daily at 09:00","enabled":true,"running":false,"last_status":"","last_headline":""},` +
	`{"id":"lint","name":"CI audit","schedule":"Hourly","enabled":true,"running":false,"last_status":"failed","last_headline":"Lint error in web"},` +
	`{"id":"err","name":"Error job","schedule":"Hourly","enabled":true,"running":false,"last_status":"error","last_headline":"Unexpected failure"},` +
	`{"id":"loop","name":"Loop job","schedule":"Hourly","enabled":true,"running":false,"last_status":"looping","last_headline":"stopped: same tool call 5 times"},` +
	`{"id":"stall","name":"Stall job","schedule":"Hourly","enabled":true,"running":false,"last_status":"stalled","last_headline":"stopped: no event from pi"},` +
	`{"id":"limit","name":"Limit job","schedule":"Hourly","enabled":true,"running":false,"last_status":"over_limit","last_headline":"stopped: over a per-run limit"},` +
	`{"id":"cancel","name":"Cancelled job","schedule":"Hourly","enabled":true,"running":false,"last_status":"cancelled","last_headline":"Cancelled"},` +
	`{"id":"stopped","name":"Stopped job","schedule":"Hourly","enabled":true,"running":false,"last_status":"stopped (quit)","last_headline":"stopped: Deckhand quit"},` +
	`{"id":"needs","name":"Needs attention","schedule":"Hourly","enabled":true,"running":false,"last_status":"needs_you","last_headline":"Confirm deploy"}` +
	`],"runs":[{"id":"run-99","job_id":"nightly","status":"running","duration":42,"turns":3,"log_tail":"Checking 14 open PRs...\n2 need review"}]}`

@(private = "file")
CH_USAGE :: `{"totals":{"today":{"tokens":14200,"cost":1.25}},"items":[{"source":"claude","bars":[{"name":"5h","known":true,"used":38,"window_mins":300}]}]}`

@(private = "file")
ch_start :: proc(t: ^testing.T, h: ^Host, pkg: ^Package) -> bool {
	host_init(h)
	delete(h.platform)
	h.platform = strings.clone("web")
	h.view_rev = 1
	for v in ([][2]string{
		{"workspaces", CH_WORKSPACES},
		{"sessions", CH_SESSIONS},
		{"agents", CH_AGENTS},
		{"atlas", CH_ATLAS},
		{"settings", CH_SETTINGS},
		{"jobs", CH_JOBS},
		{"usage", CH_USAGE},
		{"status", `{"current_session":0,"active_tab":0,"left_tab":"sessions","host_name":"Studio"}`},
	}) {
		if !testing.expect(t, host_set_view(h, v[0], v[1]), v[0]) do return false
	}
	if !testing.expectf(t, host_reload(h, pkg), "%v", h.diags[:]) do return false
	host_activate(h, PROFILE_DESKTOP)
	host_activate(h, PROFILE_COMPACT)
	ch_check(t, h, PROFILE_DESKTOP)
	ch_check(t, h, PROFILE_COMPACT)
	return true
}

@(test)
compact_home_routing :: proc(t: ^testing.T) {
	pkg := ch_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !ch_start(t, &h, &pkg) do return

	// Desktop keeps Deck/Welcome and never mounts compact_home.
	testing.expect(t, ch_find(&h.profiles[PROFILE_DESKTOP].tree, "deckhand.compact_home") == 0, "desktop never mounts compact_home")
	testing.expect(t, ch_find(&h.profiles[PROFILE_COMPACT].tree, "deckhand.compact_home") != 0, "compact mounts compact_home when no session is active")

	// Active session canvas takes over on compact.
	h.view_rev += 1
	host_set_view(&h, "panes", `{"sessions":[{"session":10,"active":101,"active_kind":"claude","panes":[{"id":1,"active":101,"kind":"claude"}]}]}`)
	host_set_view(&h, "status", `{"current_session":10,"active_tab":101,"left_tab":"sessions","host_name":"Studio"}`)
	host_update(&h)
	ch_check(t, &h, PROFILE_COMPACT)
	testing.expect(t, ch_find(&h.profiles[PROFILE_COMPACT].tree, "deckhand.compact_home") == 0, "active session replaces compact_home")

	// Atlas home_open takes over when Terminal is opened.
	h.view_rev += 1
	host_set_view(&h, "status", `{"current_session":0,"active_tab":0,"left_tab":"sessions","home_open":true,"host_name":"Studio"}`)
	host_update(&h)
	ch_check(t, &h, PROFILE_COMPACT)
	testing.expect(t, ch_find(&h.profiles[PROFILE_COMPACT].tree, "deckhand.compact_home") == 0, "home_open Atlas replaces compact_home")
	testing.expect(t, ch_find(&h.profiles[PROFILE_COMPACT].tree, "deckhand.atlas") != 0, "Atlas renders when home_open is true")
}

@(test)
compact_home_now_and_triage :: proc(t: ^testing.T) {
	pkg := ch_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !ch_start(t, &h, &pkg) do return

	tr := &h.profiles[PROFILE_COMPACT].tree
	home := ch_find(tr, "deckhand.compact_home")
	testing.expect(t, ch_find(tr, "bottom_nav", home) != 0, "pinned bottom nav present")
	testing.expect(t, ch_find(tr, "waiting_dot", ch_find(tr, "nav:now", home)) != 0, "amber waiting dot when needs_you > 0")

	// Needs you tickets sorted by U1 sort_order.attention: session 20 (rank 1) before session 10 (rank 2).
	tickets := ch_find(tr, "tickets", ch_find(tr, "section:needs_you", home))
	testing.expect(t, tickets != 0, "needs_you tickets list")
	first := tr.nodes[tickets].first_child
	second := first != 0 ? tr.nodes[first].next_sibling : 0
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[first].key), "ticket:20")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[second].key), "ticket:10")
	testing.expect(t, strings.contains(ch_texts(tr, second), "Allow cursor migration?"), "action_item preview badge shown")

	// Tapping a ticket opens the session.
	eff := ch_fire(t, &h, "ticket:10", home)
	testing.expect(t, ch_has_effect(eff, `"action":"focus_session"`, `"session":10`, `"reopen":true`), "ticket opens session")

	// Working shows Dry Dock label + crew count and Chat badge.
	working := ch_find(tr, "section:working", home)
	w_dock := ch_find(tr, "working:30", working)
	w_chat := ch_find(tr, "working:31", working)
	testing.expect(t, strings.contains(ch_texts(tr, w_dock), "Dry Dock · game-dev"), "dry dock label on working row")
	testing.expect(t, strings.contains(ch_texts(tr, w_dock), "2 workers"), "crew count badge on working row")
	testing.expect(t, strings.contains(ch_texts(tr, w_chat), "Chat"), "Chat badge on working row")

	// Finished row present and opens session.
	eff = ch_fire(t, &h, "done:40", home)
	testing.expect(t, ch_has_effect(eff, `"action":"focus_session"`, `"session":40`), "finished row opens session")

	// Filter segmented control: Needs you | Working | Finished | All.
	ch_fire(t, &h, "seg:working", ch_find(tr, "now_filters", home))
	testing.expect(t, ch_find(tr, "section:needs_you", home) == 0 && ch_find(tr, "section:working", home) != 0 && ch_find(tr, "section:done", home) == 0, "working filter")
	ch_fire(t, &h, "seg:done", ch_find(tr, "now_filters", home))
	testing.expect(t, ch_find(tr, "section:done", home) != 0 && ch_find(tr, "section:working", home) == 0, "finished filter")
	ch_fire(t, &h, "seg:all", ch_find(tr, "now_filters", home))

	// Paired Mac connection sheet.
	ch_fire(t, &h, "connection", home)
	sheet := ch_find(tr, "sheet:connection", home)
	testing.expect(t, sheet != 0 && strings.contains(ch_texts(tr, sheet), "Study 06") && strings.contains(ch_texts(tr, sheet), "Builder"), "connection sheet shows theme and machines")
	eff = ch_fire(t, &h, "seg:light", ch_find(tr, "appearance_tabs", sheet))
	testing.expect(t, ch_has_effect(eff, `"action":"set_appearance"`, `"mode":"light"`), "appearance toggle dispatches set_appearance")
	ch_fire(t, &h, "sheet:connection", home, "toggle")
	testing.expect(t, ch_find(tr, "sheet:connection", home) == 0, "sheet closes cleanly")

	// Empty Needs you clears amber dot and shows "All caught up."
	h.view_rev += 1
	host_set_view(&h, "sessions", `{"open":[{"id":40,"project":1,"title":"Benchmark complete","harness":"pi","done":true,"attention_tier":"done","sort_order":{"attention":1}}]}`)
	host_update(&h)
	ch_check(t, &h, PROFILE_COMPACT)
	testing.expect(t, ch_find(tr, "waiting_dot", ch_find(tr, "nav:now", home)) == 0, "amber dot gone when caught up")
	testing.expect(t, strings.contains(ch_texts(tr, ch_find(tr, "section:needs_you", home)), "All caught up."), "empty state copy")
}

@(test)
compact_home_spaces :: proc(t: ^testing.T) {
	pkg := ch_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !ch_start(t, &h, &pkg) do return

	tr := &h.profiles[PROFILE_COMPACT].tree
	home := ch_find(tr, "deckhand.compact_home")
	ch_fire(t, &h, "nav:spaces", home)

	// Projects sub-tab: visible projects listed, hidden excluded, + Session pre-targets project.
	testing.expect(t, ch_find(tr, "project:1", home) != 0 && ch_find(tr, "project:2", home) != 0, "listed projects shown")
	testing.expect(t, ch_find(tr, "project:3", home) == 0, "unlisted/hidden project omitted")
	ch_fire(t, &h, "add_session:2", home)
	new_sheet := ch_find(tr, "sheet:new", home)
	testing.expect(t, new_sheet != 0 && .Selected in tr.nodes[ch_find(tr, "pick_project:2", new_sheet)].flags, "+ Session pre-targets project 2")
	ch_fire(t, &h, "sheet:new", home, "toggle")

	// Chats sub-tab: ~/Deckhand/chats, + New chat, Open & Recent.
	ch_fire(t, &h, "seg:chats", ch_find(tr, "space_tabs", home))
	chats := ch_find(tr, "chats_view", home)
	testing.expect(t, strings.contains(ch_texts(tr, chats), "~/Deckhand/chats"), "chats path subtitle")
	eff := ch_fire(t, &h, "new_chat", chats)
	testing.expect(t, ch_has_effect(eff, `"action":"new_chat"`, `"project_id":4`), "+ New chat dispatches new_chat")
	eff = ch_fire(t, &h, "chat_open:31", chats)
	testing.expect(t, ch_has_effect(eff, `"action":"focus_session"`, `"session":31`), "open chat focuses session")
	eff = ch_fire(t, &h, "chat_recent:chat-old-1", chats)
	testing.expect(t, ch_has_effect(eff, `"action":"open_session"`, `"project_id":4`, `"pi_session_id":"claude-chat-1"`), "recent chat resumes session")

	// Dry Docks sub-tab: teal tokens, folder alias + method + Live badges, Create Dry Dock Mac-only sheet.
	ch_fire(t, &h, "seg:docks", ch_find(tr, "space_tabs", home))
	docks := ch_find(tr, "docks_view", home)
	card := ch_find(tr, "dock:dock-1", docks)
	testing.expect(t, card != 0, "dry dock card rendered")
	testing.expect_value(t, ch_token_name(tr, tr.nodes[card].style.bg), "dock_bg")
	testing.expect_value(t, ch_token_name(tr, tr.nodes[card].style.border), "dock_line")
	card_text := ch_texts(tr, card)
	for want in ([]string{"Dry Dock", "engine", "worktree", "Live", "assets", "symlink", "docs", "copy", "3 resources · 4 tools"}) {
		testing.expectf(t, strings.contains(card_text, want), "dock card missing %q", want)
	}
	eff = ch_fire(t, &h, "open_dock:dock-1", card)
	testing.expect(t, ch_has_effect(eff, `"action":"focus_session"`, `"session":30`), "primary Open session focuses active dock session")
	eff = ch_fire(t, &h, "dock_recent:hist-dock-1", card)
	testing.expect(t, ch_has_effect(eff, `"action":"open_session"`, `"project_id":5`, `"pi_session_id":"pi-dock-1"`), "dock recent resumes")

	// Create Dry Dock Mac-only sheet with saved read-only templates.
	ch_fire(t, &h, "create_dry_dock", docks)
	dock_sheet := ch_find(tr, "sheet:create_dock", home)
	testing.expect(t, dock_sheet != 0, "Create Dry Dock sheet opens")
	sheet_text := ch_texts(tr, dock_sheet)
	testing.expect(t, strings.contains(sheet_text, "Create or edit Dry Docks at your Mac (Studio)"), "honest Mac-only message")
	testing.expect(t, strings.contains(sheet_text, "Game integration") && strings.contains(sheet_text, "worktree") && strings.contains(sheet_text, "Live"), "saved template details rendered")
}

@(test)
compact_home_atlas :: proc(t: ^testing.T) {
	pkg := ch_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !ch_start(t, &h, &pkg) do return

	tr := &h.profiles[PROFILE_COMPACT].tree

	// Seed deckhand.atlas persisted section to "memory" first to verify Terminal overrides it directly to PTY.
	h.view_rev += 1
	host_set_view(&h, "status", `{"current_session":0,"active_tab":0,"left_tab":"sessions","home_open":true,"host_name":"Studio"}`)
	host_update(&h)
	ch_fire(t, &h, "section:memory", ch_find(tr, "deckhand.atlas"))
	testing.expect(t, ch_find(tr, "memory", ch_find(tr, "deckhand.atlas")) != 0, "atlas persisted on memory")
	h.view_rev += 1
	host_set_view(&h, "status", `{"current_session":0,"active_tab":0,"left_tab":"sessions","home_open":false,"host_name":"Studio"}`)
	host_update(&h)

	home := ch_find(tr, "deckhand.compact_home")
	ch_fire(t, &h, "nav:atlas", home)

	// Active Atlas nav tab uses purple atlas_accent / atlas_sel tokens.
	nav_atlas := ch_find(tr, "nav:atlas", home)
	testing.expect_value(t, ch_token_name(tr, tr.nodes[nav_atlas].style.bg), "atlas_sel")
	testing.expect_value(t, ch_token_name(tr, tr.nodes[nav_atlas].style.fg), "atlas_accent")

	// Terminal opens Atlas PTY directly via set_home -> focus_tab -> set_focus(atlas:chat) LAST.
	eff := ch_fire(t, &h, "seg:terminal", ch_find(tr, "atlas_tabs", home))
	testing.expect(t, len(eff) == 3, "expected 3 ordered effects for Terminal")
	if len(eff) == 3 {
		testing.expect(t, strings.contains(eff[0].json, `"action":"set_home"`) && strings.contains(eff[0].json, `"open":true`), "1st effect: set_home")
		testing.expect(t, strings.contains(eff[1].json, `"action":"focus_tab"`) && strings.contains(eff[1].json, `"tab_id":990`), "2nd effect: focus_tab")
		testing.expect(t, strings.contains(eff[2].json, `"action":"set_focus"`) && strings.contains(eff[2].json, `"widget":"atlas:chat"`), "3rd effect (last): set_focus atlas:chat")
	}

	// Applying set_home + set_focus("atlas:chat") renders the Atlas PTY surface instead of persisted Memory.
	h.view_rev += 1
	host_set_view(&h, "status", `{"current_session":99,"active_tab":990,"left_tab":"sessions","home_open":true,"focus_widget":"atlas","focus_target":"chat","host_name":"Studio"}`)
	host_update(&h)
	ch_check(t, &h, PROFILE_COMPACT)
	atlas_node := ch_find(tr, "deckhand.atlas")
	term_node := ch_find(tr, "terminal", atlas_node)
	testing.expect(t, term_node != 0 && tr.nodes[term_node].kind == .Surface && tr.nodes[term_node].surface.view == 990, "Atlas PTY surface rendered directly")
	testing.expect(t, ch_find(tr, "memory", atlas_node) == 0, "persisted Memory section did not hijack Terminal")

	// Return to compact home for Unified Inbox & Memory assertions.
	h.view_rev += 1
	host_set_view(&h, "status", `{"current_session":0,"active_tab":0,"left_tab":"sessions","home_open":false,"focus_widget":"","host_name":"Studio"}`)
	host_update(&h)
	home = ch_find(tr, "deckhand.compact_home")

	// Unified Inbox renders real #674 categories + excludes retired proposals and disabled/approved mods.
	inbox := ch_find(tr, "atlas_inbox", home)
	testing.expect(t, strings.contains(ch_texts(tr, ch_find(tr, "lock_note", inbox)), "Approve at Mac"), "lock banner shown")
	for key in ([]string{"inbox:proposal:prop-1", "inbox:draft:pr-ci-ship", "inbox:asset:asset-tool", "inbox:mod:mod-1", "inbox:overlay:ov-1"}) {
		testing.expectf(t, ch_find(tr, key, inbox) != 0, "inbox item present: %s", key)
	}
	for key in ([]string{"inbox:proposal:prop-retired", "inbox:mod:mod-disabled", "inbox:mod:mod-ok"}) {
		testing.expectf(t, ch_find(tr, key, inbox) == 0, "non-actionable item excluded: %s", key)
	}

	// Inspect change sheet + Not now defer + Bring back deferred items.
	ch_fire(t, &h, "inbox:proposal:prop-1", inbox)
	sheet := ch_find(tr, "sheet:inspect", home)
	testing.expect(t, sheet != 0 && ch_find(tr, "diff", sheet) != 0, "Inspect change sheet renders unified diff")
	ch_fire(t, &h, "defer", sheet)
	testing.expect(t, ch_find(tr, "sheet:inspect", home) == 0, "defer closes sheet")
	testing.expect(t, ch_find(tr, "inbox:proposal:prop-1", home) == 0, "deferred item hidden")
	testing.expect(t, ch_find(tr, "restore_deferred", home) != 0, "restore button visible")
	ch_fire(t, &h, "restore_deferred", home)
	testing.expect(t, ch_find(tr, "inbox:proposal:prop-1", home) != 0, "deferred item restored")

	// Memory sub-tab: scope selector + zoomable/collapsible OptMem timeline tree.
	ch_fire(t, &h, "seg:memory", ch_find(tr, "atlas_tabs", home))
	mem := ch_find(tr, "atlas_memory", home)
	testing.expect(t, ch_find(tr, "range:1:3", mem) != 0, "root range for 3 Atlas memory entries")
	testing.expect(t, ch_find(tr, "leaf:1", mem) == 0, "children collapsed initially")
	ch_fire(t, &h, "toggle:1:3", mem)
	testing.expect(t, ch_find(tr, "range:1:2", mem) != 0 && ch_find(tr, "leaf:3", mem) != 0, "zoom splits range into halves")
	ch_fire(t, &h, "toggle:1:3", mem)
	testing.expect(t, ch_find(tr, "range:1:2", mem) == 0, "second tap collapses range")

	// Switch scope to project keel.
	ch_fire(t, &h, "scope:project:1", ch_find(tr, "memory_scopes", mem))
	testing.expect(t, strings.contains(ch_texts(tr, ch_find(tr, "memory_tree", home)), "Benchmarked index"), "project memory scope shown")
}

@(test)
compact_home_jobs_and_new_launcher :: proc(t: ^testing.T) {
	pkg := ch_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !ch_start(t, &h, &pkg) do return

	tr := &h.profiles[PROFILE_COMPACT].tree
	home := ch_find(tr, "deckhand.compact_home")

	// Tab 4: Jobs.
	ch_fire(t, &h, "nav:jobs", home)
	stats := ch_find(tr, "job_stats", home)
	stats_text := ch_texts(tr, stats)
	testing.expect(t, strings.contains(stats_text, "38% of limit") && strings.contains(stats_text, "$1.25 today") && strings.contains(stats_text, "2 online"), "usage & machines stats")

	// Verify accurate status badges across all real jobs.odin statuses (never mislabeling as Passed).
	status_of :: proc(tr: ^uiir.Tree, home: u32, id: string) -> (label: string, fg: string) {
		card := ch_find(tr, fmt.tprintf("job:%s", id), home)
		badge := ch_find(tr, "status", card)
		if badge == 0 do return "", ""
		return uiir.str_get(tr, tr.nodes[badge].text), ch_token_name(tr, tr.nodes[badge].style.fg)
	}
	for tc in ([][3]string{
		{"nightly", "Running", "running"},
		{"digest", "Passed", "done"},
		{"backup", "Paused", "text_secondary"},
		{"never", "Ready", "text_secondary"},
		{"lint", "Failed", "error"},
		{"err", "Error", "error"},
		{"loop", "Looping", "error"},
		{"stall", "Stalled", "error"},
		{"limit", "Over limit", "error"},
		{"cancel", "Cancelled", "text_secondary"},
		{"stopped", "Stopped", "text_secondary"},
		{"needs", "Needs you", "waiting"},
	}) {
		lbl, fg := status_of(tr, home, tc[0])
		testing.expectf(t, lbl == tc[1] && fg == tc[2], "job %s: got (%q, %q), want (%q, %q)", tc[0], lbl, fg, tc[1], tc[2])
	}

	// Run now disabled on running job + dispatches job_run_now on idle job.
	testing.expect(t, .Disabled in tr.nodes[ch_find(tr, "run_now:nightly", home)].flags, "running job disables Run now")
	eff := ch_fire(t, &h, "run_now:digest", home)
	testing.expect(t, ch_has_effect(eff, `"action":"job_run_now"`, `"job":"digest"`), "Run now dispatches job_run_now")

	// Last run sheet shows live log tail from v.jobs.runs + Run now.
	ch_fire(t, &h, "last_run:nightly", home)
	run_sheet := ch_find(tr, "sheet:last_run", home)
	testing.expect(t, run_sheet != 0 && strings.contains(ch_texts(tr, run_sheet), "Checking 14 open PRs"), "Last run shows log_tail")
	ch_fire(t, &h, "sheet:last_run", home, "toggle")

	// + New Launcher sheet: Project session, Chat, Dry Dock session, harness choices.
	ch_fire(t, &h, "nav:now", home)
	ch_fire(t, &h, "new", home)
	sheet := ch_find(tr, "sheet:new", home)
	testing.expect(t, sheet != 0, "+ New launcher opens")

	// Project session with Claude Code -> new_claude_session.
	ch_fire(t, &h, "pick_project:1", sheet)
	ch_fire(t, &h, "harness:claude", sheet)
	eff = ch_fire(t, &h, "start_new", sheet)
	testing.expect(t, ch_has_effect(eff, `"action":"new_claude_session"`, `"project_id":1`, `"harness":"claude"`), "starts Claude project session")

	// Shell harness on project WITH an open session -> new_shell_tab + focus_session.
	ch_fire(t, &h, "new", home)
	sheet = ch_find(tr, "sheet:new", home)
	ch_fire(t, &h, "pick_project:1", sheet)
	ch_fire(t, &h, "harness:shell", sheet)
	testing.expect(t, .Disabled not_in tr.nodes[ch_find(tr, "start_new", sheet)].flags, "Shell enabled with open session")

	// Switching to project 6 (no open session) disables Shell and Start (never silently launches pi via new_chat).
	ch_fire(t, &h, "pick_project:6", sheet)
	testing.expect(t, .Disabled in tr.nodes[ch_find(tr, "harness:shell", sheet)].flags, "Shell disabled when target has no open session")
	testing.expect(t, .Disabled in tr.nodes[ch_find(tr, "start_new", sheet)].flags, "Start disabled while Shell is selected on cold project")
	testing.expect(t, ch_find(tr, "shell_hint", sheet) != 0, "explains Shell requires an open session")

	// Switch back to project 1 and open the Shell tab.
	ch_fire(t, &h, "pick_project:1", sheet)
	eff = ch_fire(t, &h, "start_new", sheet)
	testing.expect(t, ch_has_effect(eff, `"action":"new_shell_tab"`, `"session":10`), "starts shell tab in open project session")
	testing.expect(t, !ch_has_effect(eff, `"action":"new_chat"`), "Shell never dispatches new_chat")

	// Chat mode -> new_chat on Chats project.
	ch_fire(t, &h, "new", home)
	sheet = ch_find(tr, "sheet:new", home)
	ch_fire(t, &h, "seg:chat", ch_find(tr, "new_modes", sheet))
	eff = ch_fire(t, &h, "start_new", sheet)
	testing.expect(t, ch_has_effect(eff, `"action":"new_chat"`, `"project_id":4`), "starts standalone chat")

	// Dry Dock session mode with Codex -> new_claude_session on dock project.
	ch_fire(t, &h, "new", home)
	sheet = ch_find(tr, "sheet:new", home)
	ch_fire(t, &h, "seg:dock", ch_find(tr, "new_modes", sheet))
	ch_fire(t, &h, "harness:codex", sheet)
	eff = ch_fire(t, &h, "start_new", sheet)
	testing.expect(t, ch_has_effect(eff, `"action":"new_claude_session"`, `"project_id":5`, `"harness":"codex"`), "starts Codex session in Dry Dock")
}

// 1,600-project + 1,600-history workload: every tab and sheet stays bounded well below MAX_NODES_PER_COMPONENT.
@(test)
compact_home_1600_stress :: proc(t: ^testing.T) {
	pkg := ch_pkg(t)
	defer package_destroy(&pkg)

	ws_b := strings.builder_make(context.temp_allocator)
	strings.write_string(&ws_b, `{"host":"Studio","selected":1,"items":[{"id":9999,"kind":"chat","group":"chats","name":"Chats","display":"Chats","cwd":"/Users/test/Deckhand/chats"}`)
	for i in 1 ..= 1600 {
		fmt.sbprintf(&ws_b, `,{{"id":%d,"kind":"project","listed":true,"name":"proj-%d","display":"proj-%d","cwd":"/Users/test/Projects/proj-%d","repo":true,"branch":"main"}}`, i, i, i, i)
	}
	strings.write_string(&ws_b, `],"docks":[`)
	for i in 1 ..= 60 {
		if i > 1 do strings.write_byte(&ws_b, ',')
		fmt.sbprintf(&ws_b, `{{"id":"d-%d","name":"Dock %d","project":%d,"resources":[{{"alias":"app","method":"worktree","live_write":true}}]}}`, i, i, i)
	}
	strings.write_string(&ws_b, `]}`)

	ss_b := strings.builder_make(context.temp_allocator)
	strings.write_string(&ss_b, `{"open":[`)
	for i in 1 ..= 120 {
		if i > 1 do strings.write_byte(&ss_b, ',')
		tier := i <= 40 ? "needs_you" : i <= 80 ? "working" : "done"
		fmt.sbprintf(&ss_b, `{{"id":%d,"project":%d,"title":"Session %d","harness":"pi","waiting":%v,"working":%v,"done":%v,"attention_tier":"%s","sort_order":{{"attention":%d}}}}`,
			i, (i % 50) + 1, i, i <= 40, i > 40 && i <= 80, i > 80, tier, i)
	}
	strings.write_string(&ss_b, `],"chat_history":[`)
	for i in 1 ..= 1600 {
		if i > 1 do strings.write_byte(&ss_b, ',')
		fmt.sbprintf(&ss_b, `{{"id":"ch-%d","project_id":9999,"title":"Chat %d","harness":"pi","resume_id":"ch-%d"}}`, i, i, i)
	}
	strings.write_string(&ss_b, `]}`)

	at_b := strings.builder_make(context.temp_allocator)
	strings.write_string(&at_b, `{"name":"Atlas","session":99,"tab":990,"inbox":{"items":[`)
	for i in 1 ..= 120 {
		if i > 1 do strings.write_byte(&at_b, ',')
		fmt.sbprintf(&at_b, `{{"id":"p-%d","kind":"customization","summary":"Proposal %d","why":"Repeated pattern"}}`, i, i)
	}
	strings.write_string(&at_b, `]},"memory":{"total":120,"recent":[`)
	for i in 1 ..= 120 {
		if i > 1 do strings.write_byte(&at_b, ',')
		fmt.sbprintf(&at_b, `{{"id":"mem-%d","project":"Atlas","tier":"recall","kind":"fact","title":"Memory %d","body":"Detail %d"}}`, i, i, i)
	}
	strings.write_string(&at_b, `]}}`)

	jb_b := strings.builder_make(context.temp_allocator)
	strings.write_string(&jb_b, `{"paused":false,"items":[`)
	for i in 1 ..= 120 {
		if i > 1 do strings.write_byte(&jb_b, ',')
		fmt.sbprintf(&jb_b, `{{"id":"job-%d","name":"Job %d","schedule":"Hourly","enabled":true,"last_status":"ok","last_headline":"Done"}}`, i, i)
	}
	strings.write_string(&jb_b, `]}`)

	h: Host
	host_init(&h)
	defer host_destroy(&h)
	delete(h.platform)
	h.platform = strings.clone("web")
	h.view_rev = 1
	testing.expect(t, host_set_view(&h, "workspaces", strings.to_string(ws_b)))
	testing.expect(t, host_set_view(&h, "sessions", strings.to_string(ss_b)))
	testing.expect(t, host_set_view(&h, "atlas", strings.to_string(at_b)))
	testing.expect(t, host_set_view(&h, "jobs", strings.to_string(jb_b)))
	testing.expect(t, host_set_view(&h, "status", `{"current_session":0,"active_tab":0,"left_tab":"sessions","host_name":"Studio"}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)

	tr := &h.profiles[PROFILE_COMPACT].tree
	assert_bounded :: proc(t: ^testing.T, h: ^Host, label: string) {
		ch_check(t, h, PROFILE_COMPACT)
		n := len(h.profiles[PROFILE_COMPACT].tree.nodes)
		testing.expectf(t, n < uiir.MAX_NODES_PER_COMPONENT / 2, "%s: %d nodes must stay well under budget", label, n)
	}

	home := ch_find(tr, "deckhand.compact_home")
	assert_bounded(t, &h, "Now (120 open)")
	testing.expect(t, ch_find(tr, "next:needs_you", home) != 0, "Now pager present")
	ch_fire(t, &h, "next:needs_you", home)
	testing.expect(t, ch_find(tr, "ticket:21", home) != 0 && ch_find(tr, "ticket:1", home) == 0, "Now paged to page 2")

	// Spaces -> Projects (1,600 projects), Chats (1,600 chat_history), Dry Docks (60 docks).
	ch_fire(t, &h, "nav:spaces", home)
	assert_bounded(t, &h, "Spaces/Projects (1600 projects)")
	testing.expect(t, ch_find(tr, "project:1", home) != 0 && ch_find(tr, "project:1600", home) == 0, "Projects bounded to page 1")
	ch_fire(t, &h, "next:projects", home)
	testing.expect(t, ch_find(tr, "project:16", home) != 0 && ch_find(tr, "project:1", home) == 0, "Projects advances to page 2")

	ch_fire(t, &h, "seg:chats", ch_find(tr, "space_tabs", home))
	assert_bounded(t, &h, "Spaces/Chats (1600 history)")
	testing.expect(t, ch_find(tr, "next:chat_recent", home) != 0, "Chats recent pager present")

	ch_fire(t, &h, "seg:docks", ch_find(tr, "space_tabs", home))
	assert_bounded(t, &h, "Spaces/Dry Docks (60 docks)")
	testing.expect(t, ch_find(tr, "next:docks", home) != 0, "Dry Docks pager present")

	// Atlas -> Unified Inbox (120 proposals) & Memory (1,600+ scopes, 120 entries).
	ch_fire(t, &h, "nav:atlas", home)
	assert_bounded(t, &h, "Atlas/Inbox (120 items)")
	testing.expect(t, ch_find(tr, "next:inbox", home) != 0, "Inbox pager present")

	ch_fire(t, &h, "seg:memory", ch_find(tr, "atlas_tabs", home))
	assert_bounded(t, &h, "Atlas/Memory (1600 scopes + 120 entries)")
	testing.expect(t, ch_find(tr, "next:memory_scopes", home) != 0, "Memory scopes pager present")
	testing.expect(t, ch_find(tr, "next:memory_entries", home) != 0, "Memory entries pager present")

	// Jobs (120 jobs).
	ch_fire(t, &h, "nav:jobs", home)
	assert_bounded(t, &h, "Jobs (120 jobs)")
	testing.expect(t, ch_find(tr, "next:jobs", home) != 0, "Jobs pager present")

	// + New sheet (1,600 projects).
	ch_fire(t, &h, "nav:now", home)
	ch_fire(t, &h, "new", home)
	assert_bounded(t, &h, "+ New sheet (1600 projects)")
	testing.expect(t, ch_find(tr, "next:new_projects", ch_find(tr, "sheet:new", home)) != 0, "+ New target pager present")
}
