package uilua

// Drive the stock root, private result channel and real intents in both profiles.
// A preview must follow its request; an old or mismatched result must never arm it.
import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

@(private = "file")
wb_update :: proc(t: ^testing.T, h: ^Host, selector, value: string) {
	h.view_rev += 1
	testing.expect(t, host_set_view(h, selector, value), selector)
	host_update(h)
}

@(private = "file")
wb_sent :: proc(t: ^testing.T, h: ^Host, action: string, parts: ..string) {
	for e in h.effects {
		if !strings.contains(e.json, fmt.tprintf(`"action":%q`, action)) do continue
		for part in parts do testing.expectf(t, strings.contains(e.json, part), "%s: expected %s", action, part)
		host_effects_clear(h)
		return
	}
	testing.expectf(t, false, "%s not dispatched", action)
}

@(private = "file")
wb_token :: proc(t: ^testing.T, tree: ^uiir.Tree, token: uiir.Token, want: string) {
	if !testing.expect(t, token > 0, want) do return
	testing.expect_value(t, uiir.str_get(tree, tree.theme.tokens[int(token)-1].name), want)
}

@(private = "file")
WB_ATLAS :: `{"name":"Atlas","tab":42,"status":{"learning_on":true,"pending_proposals":3},"notes_warning":"Notes pending","receipts_warning":"Check receipts",
"cases":{"items":[{"id":"c1","title":"Build failed","status":"open","group":"open","fix_session":true,"fix_isolated":true,"evidence_refs":["build.log"],"expected":"green","actual":"red","what_tried":"rebuilt","suggested_fix":"check dependencies"}]},
"findings":{"items":[{"id":"f1","v":4,"title":"A repair","status":"open","actions":["merge_preview"]}]},
"memory":{"has_more":true,"next_cursor":"pos:2","recent":[{"id":"a","tier":"loaded","kind":"fact","version":5,"title":"Project","body":"First note","date":"2025","source":"user","project":"Harbor"},{"id":"b","tier":"recall","kind":"lesson","version":2,"title":"Testing","body":"Other note","locked":true},{"id":"masked","tier":"loaded","kind":"fact","version":1,"body":"Private [REDACTED] note"}]},
"log":{"items":[{"change_id":7,"ts":1709251200,"actor":"user","kind":"memory","action":"edit","entry":"a","summary":"Updated","undoable":true}]},
"dismissed_log":[{"id":"d1","summary":"Old policy","reason":"Not useful","created_ts":1709251200}]}`

// Atlas can keep running behind another canvas. Only the visible destination owns
// the Bridge selection and address, and a dialog must not replace its canvas.
@(test)
waveb_atlas_destinations :: proc(t: ^testing.T) {
	pkg := dd_pkg(t)
	defer package_destroy(&pkg)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		defer host_destroy(&h)
		if !dd_start(t, &h, &pkg) do continue
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		if p == PROFILE_COMPACT do dd_fire(t, &h, p, "press", "", "deckhand.bridge", "menu")
		wb_update(t, &h, "status", `{"home_open":true,"focus_widget":"atlas"}`)
		dd_fire(t, &h, p, "press", "", "deckhand.bridge", "atlas")
		wb_sent(t, &h, "set_home", `"open":false`)
		for tab in ([]string{"files", "changes", "tools", "jobs", "docks", "inventory", "all_jobs"}) {
			wb_update(t, &h, "status", fmt.tprintf(`{{"home_open":true,"left_tab":%q}}`, tab))
			atlas := dd_under(tr, dd_under(tr, tr.root, "deckhand.bridge"), "atlas")
			testing.expect(t, atlas != 0 && .Selected not_in tr.nodes[atlas].flags && dd_under(tr, tr.root, "deckhand.atlas") == 0, tab)
			if p == PROFILE_DESKTOP {
				address := dd_texts(tr, dd_under(tr, tr.root, "deckhand.location"))
				testing.expectf(t, address != "" && !strings.contains(address, "Atlas"), "%s: %q", tab, address)
			}
			dd_fire(t, &h, p, "press", "", "deckhand.bridge", "atlas")
			wb_sent(t, &h, "set_home", `"open":true`)
		}
		for route in ([][4]string{{"docks", "dry_dock", "dry_docks", "back_session"}, {"inventory", "settings_tools", "overview", "library"}, {"all_jobs", "", "all_jobs", "back"}}) {
			tab, widget, page, back := route[0], route[1], route[2], route[3]
			wb_update(t, &h, "status", `{"home_open":true}`)
			if tab == "docks" {
				dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_reopen", p == PROFILE_DESKTOP ? "open_docks" : "toggle")
			} else {
				dd_fire(t, &h, p, "press", "", "deckhand.atlas", "section:log")
				dd_fire(t, &h, p, "press", "", "deckhand.atlas", tab == "inventory" ? "tools_link" : "jobs_link")
			}
			wb_sent(t, &h, "set_left_tab", fmt.tprintf(`"tab":%q`, tab), `"keep_layout":true`)
			if widget != "" {
				wb_update(t, &h, "status", fmt.tprintf(`{{"left_tab":%q,"focus_widget":%q}}`, tab, widget))
				testing.expect(t, dd_under(tr, tr.root, page) != 0, "canvas remains behind dialog")
				if widget == "dry_dock" {
					testing.expect(t, dd_under(tr, dd_under(tr, tr.root, "overlay:dry_dock"), "setup") != 0)
					dd_fire(t, &h, p, "toggle", "", "overlay:dry_dock")
				} else {
					dd_fire(t, &h, p, "press", "", "deckhand.settings", "esc")
				}
				wb_sent(t, &h, "set_focus", `"widget":""`)
			}
			wb_update(t, &h, "status", fmt.tprintf(`{{"left_tab":%q}}`, tab))
			dd_fire(t, &h, p, "press", "", page, back)
			wb_sent(t, &h, "set_left_tab", `"tab":"sessions"`, `"keep_layout":true`)
		}
		testing.expect_value(t, uiir.uiir_check(tr), "")
		testing.expectf(t, !h.profiles[p].recovery && len(h.diags) == 0, "%v", h.diags[:])
	}
}

@(test)
waveb_atlas_replies_and_browsing :: proc(t: ^testing.T) {
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		pkg := dd_pkg(t)
		defer package_destroy(&pkg)
		h: Host
		defer host_destroy(&h)
		if !dd_start(t, &h, &pkg) do continue
		host_activate(&h, p)
		wb_update(t, &h, "atlas", WB_ATLAS)
		wb_update(t, &h, "status", `{"home_open":true,"current_session":5,"active_tab":7}`)
		tr := &h.profiles[p].tree
		// The navigator also has a button named atlas. Locate the actual page by its strip.
		strip := dd_under(tr, tr.root, "sections")
		if !testing.expect(t, strip != 0, "Atlas strip") do continue
		a := tr.nodes[strip].parent
		header := dd_under(tr, a, "header")
		wb_token(t, tr, tr.nodes[header].style.bg, "atlas_bg")
		wb_token(t, tr, tr.nodes[header].style.border, "atlas_line")
		wb_token(t, tr, tr.nodes[dd_under(tr, header, "name")].style.fg, "atlas_accent")
		for key in ([]string{"terminal", "notes_warning", "receipts_warning", "pending"}) do testing.expect(t, dd_under(tr, a, key) != 0, key)
		// On desktop learning status belongs to the Inspector, not a second address bar.
		testing.expect(t, dd_under(tr, tr.root, "learning") != 0)
		for key in ([]string{"section:jobs", "section:mods", "section:tools", "section:controls"}) do testing.expect(t, dd_under(tr, a, key) == 0, key)
		for key in ATLAS_SECTIONS do testing.expect(t, dd_under(tr, strip, fmt.tprintf("section:%s", key)) != 0, key)
		dd_fire(t, &h, p, "press", "", "deckhand.atlas", "header", "back")
		wb_sent(t, &h, "set_home", `"open":false`)
		wb_update(t, &h, "status", `{"focus_widget":"atlas"}`)
		dd_fire(t, &h, p, "press", "", "deckhand.atlas", "header", "back")
		wb_sent(t, &h, "set_focus", `"widget":""`)
		dd_fire(t, &h, p, "press", "", "section:insights")
		dd_fire(t, &h, p, "press", "", "case:c1", "details")
		panel := dd_texts(tr, dd_under(tr, tr.root, "evidence_panel"))
		for x in ([]string{"build.log", "green", "red", "rebuilt", "check dependencies"}) do testing.expect(t, strings.contains(panel, x), x)
		wb_update(t, &h, "window", `{"last_result":{"seq":1,"command":"atlas_fix_session_preview","ok":true,"data":{"case_id":"c1","project_id":7,"prompt_hash":"stale","prompt":"Old"}}}`)
		dd_fire(t, &h, p, "press", "", "case:c1", "fix")
		wb_sent(t, &h, "atlas_fix_session_preview", `"case_id":"c1"`)
		testing.expect(t, dd_under(tr, tr.root, "open_fix") == 0, "reject a preexisting reply")
		wb_update(t, &h, "window", `{"last_result":{"seq":2,"command":"atlas_fix_session_preview","ok":true,"data":{"case_id":"other","project_id":7,"prompt_hash":"wrong","prompt":"Wrong"}}}`)
		testing.expect(t, dd_under(tr, tr.root, "open_fix") == 0, "reject the wrong case")
		wb_update(t, &h, "window", `{"last_result":{"seq":3,"command":"atlas_fix_session_preview","ok":true,"data":{"case_id":"c1","project_id":0,"projects":[{"project_id":7,"label":"Harbor"}],"prompt_hash":"initial","prompt":"Read logs"}}}`)
		testing.expect(t, .Disabled in tr.nodes[dd_under(tr, tr.root, "open_fix")].flags, "pick a project first")
		dd_fire(t, &h, p, "press", "", "fix_preview", "project:7")
		wb_sent(t, &h, "atlas_fix_session_preview", `"project_id":7`)
		wb_update(t, &h, "window", `{"last_result":{"seq":4,"command":"atlas_fix_session_preview","ok":true,"data":{"case_id":"c1","project_id":7,"target_name":"Harbor","prompt_hash":"reviewed","prompt":"Read logs"}}}`)
		testing.expect(t, strings.contains(dd_texts(tr, dd_under(tr, tr.root, "fix_preview")), "Read logs"))
		dd_fire(t, &h, p, "press", "", "fix_preview", "open_fix")
		wb_sent(t, &h, "atlas_fix_session_open", `"case_id":"c1"`, `"project_id":7`, `"expected_prompt_hash":"reviewed"`)
		wb_update(t, &h, "window", `{"last_result":{"seq":4,"command":"atlas_fix_session_open","ok":false,"error":"Stale refusal"}}`)
		testing.expect(t, !strings.contains(dd_texts(tr, tr.root), "Stale refusal"), "ignore non-newer replies")
		wb_update(t, &h, "window", `{"last_result":{"seq":5,"command":"atlas_fix_session_open","ok":false,"error":"Prompt hash changed"}}`)
		testing.expect(t, strings.contains(dd_texts(tr, dd_under(tr, tr.root, "insights")), "Prompt hash changed"), "show refused Fix Session")
		dd_fire(t, &h, p, "press", "", "insights", "dismiss")
		testing.expect(t, !strings.contains(dd_texts(tr, tr.root), "Prompt hash changed"), "dismiss refusal")
		dd_fire(t, &h, p, "press", "", "case:c1", "fix_isolated")
		wb_update(t, &h, "window", `{"last_result":{"seq":6,"command":"atlas_fix_session_preview","ok":true,"data":{"case_id":"c1","project_id":7,"prompt_hash":"blocked","prompt":"Read logs","isolate":{"ready":false,"reason":"Busy"}}}}`)
		testing.expect(t, .Disabled in tr.nodes[dd_under(tr, tr.root, "open_fix")].flags, "isolation must be ready")
		dd_fire(t, &h, p, "press", "", "case:c1", "issue")
		wb_sent(t, &h, "atlas_case_issue_draft", `"case_id":"c1"`)
		wb_update(t, &h, "window", `{"last_result":{"seq":7,"command":"atlas_case_issue_draft","ok":true,"data":{"case_id":"c1","title":"Example","body":"## Details"}}}`)
		draft := dd_under(tr, tr.root, "draft")
		testing.expect(t, strings.contains(dd_texts(tr, draft), "## Details") && tr.nodes[dd_under(tr, draft, "body")].kind == .Markdown, "Markdown draft")
		dd_fire(t, &h, p, "press", "", "draft", "close")
		testing.expect(t, dd_under(tr, tr.root, "draft") == 0, "closed reply stays closed")
		dd_fire(t, &h, p, "press", "", "finding:f1", "act:merge_preview")
		wb_sent(t, &h, "loop_finding_merge_preview", `"id":"f1"`, `"v":4`)
		testing.expect(t, dd_under(tr, tr.root, "confirm_merge") == 0, "wait for completion")
		wb_update(t, &h, "window", `{"last_result":{"seq":8,"command":"loop_finding_merge_preview","ok":true,"data":{"outcome":"preview_ready","merge_token":"test-only","repo":"org/repo","pr_number":51,"files":["readme.md"],"ci_state":"passing"}}}`)
		testing.expect(t, strings.contains(dd_texts(tr, dd_under(tr, tr.root, "merge_preview")), "readme.md"), "review the files")
		testing.expect(t, !strings.contains(host_state_json(&h, context.temp_allocator), "test-only"), "no persisted token")
		dd_fire(t, &h, p, "press", "", "confirm_merge")
		wb_sent(t, &h, "loop_finding_merge_confirm", `"id":"f1"`, `"v":4`, `"merge_token":"test-only"`)
		testing.expect(t, dd_under(tr, tr.root, "confirm_merge") == 0, "one-shot confirmation")
		wb_update(t, &h, "window", `{"last_result":{"seq":9,"command":"loop_finding_merge_confirm","ok":true,"data":{"ok":false,"status":"ambiguous","reason":"Check the pull request before retrying"}}}`)
		outcome := dd_texts(tr, dd_under(tr, tr.root, "insights"))
		testing.expect(t, strings.contains(outcome, "ambiguous") && strings.contains(outcome, "Check the pull request before retrying"), "show ambiguous merge even on transport success")
		dd_fire(t, &h, p, "press", "", "insights", "dismiss")
		testing.expect(t, !strings.contains(dd_texts(tr, tr.root), "ambiguous"), "dismiss merge outcome")
		dd_fire(t, &h, p, "press", "", "finding:f1", "act:merge_preview")
		wb_sent(t, &h, "loop_finding_merge_preview")
		wb_update(t, &h, "window", `{"last_result":{"seq":10,"command":"loop_finding_merge_preview","ok":true,"data":{"outcome":"preview_ready","merge_token":"renewed","repo":"org/repo","pr_number":51}}}`)
		dd_fire(t, &h, p, "press", "", "confirm_merge")
		wb_sent(t, &h, "loop_finding_merge_confirm", `"merge_token":"renewed"`)
		testing.expect(t, strings.contains(dd_texts(tr, tr.root), "Confirming merge"), "wait for merge receipt")
		wb_update(t, &h, "window", `{"last_result":{"seq":11,"command":"loop_finding_merge_confirm","ok":true,"data":{"ok":true,"status":"merged"}}}`)
		testing.expect(t, !strings.contains(dd_texts(tr, tr.root), "Confirming merge") && dd_under(tr, tr.root, "outcome") == 0, "success clears the pending UI")
		dd_fire(t, &h, p, "press", "", "section:memory")
		dd_fire(t, &h, p, "press", "", "tier:loaded")
		testing.expect(t, dd_under(tr, tr.root, "note:a") != 0 && dd_under(tr, tr.root, "note:b") == 0, "loaded only")
		dd_fire(t, &h, p, "press", "", "kind:lesson")
		testing.expect(t, dd_under(tr, tr.root, "note:a") == 0 && dd_under(tr, tr.root, "note:b") == 0, "intersect filters")
		dd_fire(t, &h, p, "press", "", "tier:all")
		testing.expect(t, dd_under(tr, tr.root, "note:b") != 0, "lesson restored")
		dd_fire(t, &h, p, "press", "", "kind:all")
		dd_fire(t, &h, p, "press", "", "note:a", "lock")
		wb_sent(t, &h, "memory_curate", `"op":"lock"`, `"version":5`)
		dd_fire(t, &h, p, "press", "", "note:a", "expand")
		dd_fire(t, &h, p, "press", "", "note:a", "archive")
		wb_sent(t, &h, "memory_curate", `"op":"archive"`, `"id":"a"`, `"version":5`)
		dd_fire(t, &h, p, "press", "", "note:a", "edit")
		dd_fire(t, &h, p, "change", `{"value":"Note [REDACTED JWT]"}`, "edit_body")
		save := dd_under(tr, tr.root, "save_note")
		testing.expect(t, .Disabled in tr.nodes[save].flags && tr.nodes[save].events[.Press] == 0, "no masked updates")
		dd_fire(t, &h, p, "change", `{"value":"Revised"}`, "edit_body")
		dd_fire(t, &h, p, "press", "", "save_note")
		wb_sent(t, &h, "memory_write", `"op":"update"`, `"version":5`, `"text":"Revised"`)
		dd_fire(t, &h, p, "press", "", "note:masked", "expand")
		masked := dd_under(tr, tr.root, "note:masked")
		edit := dd_under(tr, masked, "edit")
		testing.expect(t, .Disabled in tr.nodes[edit].flags && tr.nodes[edit].events[.Press] == 0, "a masked note cannot start an update")
		testing.expect(t, strings.contains(dd_texts(tr, masked), "Contains redacted text"), "explain why edit is disabled")
		testing.expect(t, dd_under(tr, masked, "save_note") == 0 && len(h.effects) == 0, "no masked write")
		dd_fire(t, &h, p, "press", "", "memory", "more")
		wb_sent(t, &h, "memory_list", `"after":"pos:2"`)
		wb_update(t, &h, "window", `{"last_result":{"seq":12,"command":"memory_list","ok":true,"data":{"items":[{"id":"c","version":1,"tier":"recall","kind":"lesson","preview":"Next page","text":"Read more"}],"has_more":false}}}`)
		testing.expect(t, dd_under(tr, tr.root, "note:c") != 0 && dd_under(tr, tr.root, "note:a") != 0, "next page and original notes")
		dd_fire(t, &h, p, "press", "", "section:log")
		dd_fire(t, &h, p, "press", "", "change:7", "undo")
		wb_sent(t, &h, "ledger_undo", `"change_id":7`)
		dd_fire(t, &h, p, "press", "", "change:7", "since")
		testing.expect_value(t, len(h.effects), 0)
		row := dd_under(tr, tr.root, "change:7")
		testing.expect(t, strings.contains(dd_texts(tr, row), "This can't be redone."), "inline bulk undo warning")
		dd_fire(t, &h, p, "press", "", "change:7", "cancel")
		testing.expect(t, len(h.effects) == 0 && dd_under(tr, tr.root, "confirm_undo") == 0, "cancel leaves changes alone")
		dd_fire(t, &h, p, "press", "", "change:7", "since")
		confirm := dd_under(tr, tr.root, "confirm_undo")
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[confirm].sem.label), "Confirm Undo")
		dd_fire(t, &h, p, "press", "", "change:7", "confirm_undo")
		wb_sent(t, &h, "ledger_undo", `"since_ts":1709251200`)
		testing.expect(t, dd_under(tr, tr.root, "confirm_undo") == 0, "confirmation is one-shot")
		dd_fire(t, &h, p, "toggle", "", "log", "dismissed")
		testing.expect(t, strings.contains(dd_texts(tr, dd_under(tr, tr.root, "dismissed:1")), "Not useful"))
		testing.expect_value(t, uiir.uiir_check(tr), "")
		testing.expectf(t, !h.profiles[p].recovery && len(h.diags) == 0 && len(tr.diags) == 0, "clean profile %d: %v", p, h.diags[:])
	}
}

@(test)
waveb_web_bulk_undo_disabled :: proc(t: ^testing.T) {
	pkg := dd_pkg(t)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !dd_start(t, &h, &pkg) do return
	delete(h.platform)
	h.platform = strings.clone("web")
	wb_update(t, &h, "atlas", WB_ATLAS)
	wb_update(t, &h, "status", `{"focus_widget":"atlas"}`)
	dd_fire(t, &h, PROFILE_DESKTOP, "press", "", "section:log")
	tr := &h.profiles[PROFILE_DESKTOP].tree
	since := dd_under(tr, dd_under(tr, tr.root, "change:7"), "since")
	testing.expect(t, .Disabled in tr.nodes[since].flags && tr.nodes[since].events[.Press] == 0, "bulk undo is Mac-only")
}

@(test)
waveb_dock_close_discards_review :: proc(t: ^testing.T) {
	pkg := dd_pkg(t, DD_PLACE_CREATE)
	defer package_destroy(&pkg)
	h: Host
	defer host_destroy(&h)
	if !dd_start(t, &h, &pkg) do return
	p :: PROFILE_DESKTOP
	tr := &h.profiles[p].tree
	for direct in ([]bool{false, true}) {
		for attempt in 0 ..< 2 {
			if direct {
				wb_update(t, &h, "status", `{"focus_widget":"dry_dock"}`)
			} else {
				dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_reopen", "open_docks")
				wb_sent(t, &h, "set_left_tab", `"tab":"docks"`)
				dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "new")
			}
			form := dd_under(tr, tr.root, "deckhand.dry_dock_create")
			testing.expect(t, form != 0 && tr.nodes[form].layout.w.kind == .Grow, "wizard fits its parent dialog")
			testing.expect(t, dd_under(tr, form, "setup") != 0 && dd_under(tr, form, "row:1") == 0 && dd_under(tr, form, "create") == 0, "fresh setup, no abandoned rows or creation")
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[dd_under(tr, form, "name")].text), "")
			dd_fire(t, &h, p, "change", `{"value":"Abandoned"}`, "setup", "name")
			dd_fire(t, &h, p, "press", "", "setup", "project:7", "add_project")
			dd_fire(t, &h, p, "press", "", "row:1", "method:symlink")
			dd_fire(t, &h, p, "press", "", "setup", "review")
			testing.expect(t, .Selected not_in tr.nodes[dd_under(tr, tr.root, "ack")].flags && .Disabled in tr.nodes[dd_under(tr, tr.root, "create")].flags, "new review starts unacknowledged")
			if attempt == 0 {
				dd_fire(t, &h, p, "toggle", "", "ack")
				testing.expect(t, .Disabled not_in tr.nodes[dd_under(tr, tr.root, "create")].flags, "armed before close")
			}
			if direct {
				dd_fire(t, &h, p, "toggle", "", "overlay:dry_dock")
				wb_sent(t, &h, "set_focus", `"widget":""`)
				wb_update(t, &h, "status", `{"focus_widget":""}`)
			} else {
				dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "close")
			}
			testing.expect(t, dd_under(tr, tr.root, "dry_dock_wizard") == 0 && len(h.effects) == 0, "closed without creating")
		}
	}
}

@(test)
waveb_dock_review_and_routing :: proc(t: ^testing.T) {
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		pkg := dd_pkg(t, DD_PLACE_CREATE)
		defer package_destroy(&pkg)
		h: Host
		defer host_destroy(&h)
		if !dd_start(t, &h, &pkg) do continue
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		bar := dd_under(tr, tr.root, "deckhand.dry_dock_workspace")
		wb_token(t, tr, tr.nodes[bar].style.bg, "dock_bg")
		wb_token(t, tr, tr.nodes[bar].style.border, "dock_line")
		wb_token(t, tr, tr.nodes[dd_under(tr, bar, "name")].style.fg, "dock_accent")
		testing.expect(t, dd_under(tr, bar, "add") == 0 && dd_under(tr, bar, "res:web") != 0, "compact mount strip")
		for tab in ([][2]string{{"view:ide", "files"}, {"view:jobs", "jobs"}, {"view:tools", "tools"}}) {
			dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_workspace", tab[0])
			wb_sent(t, &h, "set_left_tab", fmt.tprintf(`"tab":%q`, tab[1]))
		}
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_reopen", p == PROFILE_DESKTOP ? "open_docks" : "toggle")
		wb_sent(t, &h, "set_left_tab", `"tab":"docks"`)
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "recipes")
		dd_fire(t, &h, p, "press", "", "recipe:r1")
		testing.expect(t, len(h.effects) == 0 && dd_under(tr, tr.root, "row:1") != 0, "recipe only prefills")
		dd_fire(t, &h, p, "press", "", "setup", "cancel")
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "new")
		testing.expect(t, .Disabled in tr.nodes[dd_under(tr, tr.root, "review")].flags, "empty setup")
		dd_fire(t, &h, p, "change", `{"value":"Redesign"}`, "setup", "name")
		dd_fire(t, &h, p, "press", "", "setup", "project:7", "add_project")
		dd_fire(t, &h, p, "press", "", "row:1", "method:symlink")
		dd_fire(t, &h, p, "press", "", "setup", "review")
		testing.expect(t, len(h.effects) == 0 && strings.contains(dd_texts(tr, dd_under(tr, tr.root, "mount:1")), "/src/a"), "tree before commit")
		create := dd_under(tr, tr.root, "create")
		testing.expect(t, .Disabled in tr.nodes[create].flags && tr.nodes[create].events[.Press] == 0, "live link requires acknowledgement")
		dd_fire(t, &h, p, "toggle", "", "ack")
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "back")
		dd_fire(t, &h, p, "press", "", "setup", "review")
		testing.expect(t, .Disabled in tr.nodes[dd_under(tr, tr.root, "create")].flags, "Back resets acknowledgement")
		dd_fire(t, &h, p, "toggle", "", "ack")
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_create", "create")
		wb_sent(t, &h, "dry_dock_create", `"name":"Redesign"`, `"source_path":"/src/a"`, `"alias":"Harbor"`, `"method":"symlink"`, `"open":true`)
		testing.expect(t, dd_under(tr, tr.root, "dry_dock_wizard") == 0, "create closes the wizard")
		if p == PROFILE_DESKTOP {
			wb_update(t, &h, "status", `{"focus_widget":"dry_dock"}`)
			root := dd_under(tr, tr.root, "overlay:dry_dock")
			testing.expect(t, dd_under(tr, root, "setup") != 0, "direct overlay opens at step one")
			count := 0
			for n in tr.nodes do if n.kind == .Dialog do count += 1
			testing.expect_value(t, count, 1)
		}
		testing.expect_value(t, uiir.uiir_check(tr), "")
		testing.expectf(t, !h.profiles[p].recovery && len(h.diags) == 0 && len(tr.diags) == 0, "clean profile %d: %v", p, h.diags[:])
	}
}

@(private = "file")
dock_resume_sent :: proc(t: ^testing.T, h: ^Host, middle: string) {
	defer host_effects_clear(h)
	if !testing.expectf(t, len(h.effects) == 3, "resume only, never also open New session: %v", h.effects[:]) do return
	for want, i in ([3]string{
		`{"action":"select_project","args":{"project_id":7},"kind":"core"}`,
		middle,
		`{"action":"set_left_tab","args":{"keep_layout":true,"tab":"sessions"},"kind":"core"}`,
	}) {
		testing.expect_value(t, h.effects[i].json, want)
	}
}

// The stock yard routes by the dock's project, never the current unrelated tab.
// Resume prioritizes the live session, then newest visible history, then the picker.
@(test)
dry_dock_yard_sessions :: proc(t: ^testing.T) {
	pkg := dd_pkg(t)
	defer package_destroy(&pkg)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) do for web in ([]bool{false, true}) {
		h: Host
		defer host_destroy(&h)
		if !dd_start(t, &h, &pkg) do continue
		if web {delete(h.platform); h.platform = strings.clone("web")}
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		wb_update(t, &h, "workspaces", `{"selected":7,"host":"harbor-mac","docks_active":true,"items":[{"id":7,"name":"Harbor"},{"id":8,"name":"Beacon"}],` +
			`"docks":[{"id":"harbor","name":"Harbor","project":7,"recipe":"r1","resources":[{"alias":"api","method":"worktree","live_write":true,"live_write_warning":"Live: a worktree shares the source repository's Git data. Commits, branches and stashes made here are in the source repository."}]},` +
			`{"id":"beacon","name":"Beacon","project":8,"resources":[]}],"dock_recipes":[{"id":"r1","description":"Guest checkout","name":"Store","resources":[]}]}`)
		wb_update(t, &h, "tools", `{"compare":{"workspaces":[{"project":7}],"rows":[{"id":"a","cells":[{"on":true}]}]},"catalog":{"items":[{"id":"a","kind":"skill","global":{"on":false}}]}}`)
		history :: `"history":[{"id":"old","project_id":7,"updated_ts":1,"title":"Old","harness":"pi"},{"id":"latest","project_id":7,"updated_ts":4,"title":"Payment","harness":"codex"},{"id":"lost","project_id":7,"updated_ts":5,"gone":true}]}`
		wb_update(t, &h, "sessions", `{"current":5,"open":[{"id":5,"project":7,"title":"Review","harness":"claude"}],` + history)
		wb_update(t, &h, "status", `{"left_tab":"docks","right_open":true}`)
		yard := dd_key(tr, "dry_docks")
		testing.expect(t, dd_under(tr, yard, "discover") == 0 && .Selected in tr.nodes[dd_under(tr, dd_key(tr, "deckhand.dry_dock_reopen"), p == PROFILE_DESKTOP ? "open_docks" : "toggle")].flags, "no simulated discovery; Bridge shows the active yard")
		detail := dd_under(tr, yard, "dock_inspector")
		for text in ([]string{"Guest checkout", "Open session", "Live: a worktree shares the source repository's Git data. Commits, branches and stashes made here are in the source repository."}) do testing.expect(t, strings.contains(dd_texts(tr, detail), text), text)
		testing.expect(t, !strings.contains(dd_texts(tr, dd_under(tr, detail, "folder:api")), "Edits affect the original."), "worktree files are separate")
		for key in ([]string{"resources", "tools"}) do testing.expect(t, strings.contains(uiir.str_get(tr, tr.nodes[dd_under(tr, detail, key)].sem.desc), "1"), key)
		dd_fire(t, &h, p, "change", `{"value":"API codex"}`, "dry_docks", "query")
		testing.expect(t, dd_key(tr, "dock:harbor") != 0 && dd_key(tr, "dock:beacon") == 0, "search includes other sessions' agents")
		dd_fire(t, &h, p, "change", `{"value":""}`, "dry_docks", "query")
		card := dd_key(tr, "card:dock:harbor")
		for text in ([]string{"Claude Code", "api", "Review", "Payment", "Resume"}) do testing.expect(t, strings.contains(dd_texts(tr, card), text), text)
		dd_fire(t, &h, p, "press", "", "dock_inspector", "resume")
		dock_resume_sent(t, &h, `{"action":"focus_session","args":{"session":5},"kind":"core"}`)
		latest :: `{"action":"open_session","args":{"pi_session_id":"latest","project_id":7},"kind":"core"}`
		dd_fire(t, &h, p, "press", "", "card:dock:harbor", "recent:latest")
		dock_resume_sent(t, &h, latest)
		wb_update(t, &h, "sessions", `{"open":[],` + history)
		dd_fire(t, &h, p, "press", "", "dock_inspector", "resume")
		dock_resume_sent(t, &h, latest)
		dd_fire(t, &h, p, "press", "", "card:dock:beacon", "load_recent")
		wb_sent(t, &h, "select_project", `"project_id":8`)
		dd_fire(t, &h, p, "press", "", "dock:beacon")
		testing.expectf(t, len(h.effects) == 3 && strings.contains(h.effects[0].json, `"project_id":8`) && strings.contains(h.effects[1].json, `"tab":"sessions"`) && strings.contains(h.effects[2].json, `"widget":"picker:new_session"`), "idle dock starts in its own picker: %v", h.effects[:])
		host_effects_clear(&h)
		wb_update(t, &h, "workspaces", `{"selected":8,"items":[{"id":7,"name":"Harbor"},{"id":8,"name":"Beacon"}]}`)
		wb_update(t, &h, "status", `{"focus_widget":"picker","focus_target":"new_session"}`)
		testing.expect(t, strings.contains(dd_texts(tr, dd_key(tr, "start")), "Beacon"), "New session targets the idle dock")
		testing.expect_value(t, uiir.uiir_check(tr), "")
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}

// The selected listing belongs to a different project. The library worker
// supplies this dock's pi history on both hosts; never launch while it loads.
@(test)
dry_dock_unselected_pi :: proc(t: ^testing.T) {
	pkg := dd_pkg(t)
	defer package_destroy(&pkg)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) do for web in ([]bool{false, true}) {
		h: Host
		defer host_destroy(&h)
		if !dd_start(t, &h, &pkg) do continue
		if web {delete(h.platform); h.platform = strings.clone("web")}
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		wb_update(t, &h, "workspaces", `{"selected":8,"items":[{"id":7,"name":"Harbor"},{"id":8,"name":"Other"}],"docks":[{"id":"harbor","name":"Harbor","project":7,"resources":[]}]}`)
		wb_update(t, &h, "sessions", `{"current":6,"open":[{"id":6,"project":8,"title":"Other"}],"history":[{"project_id":8,"id":"other","updated_ts":99}]}`)
		wb_update(t, &h, "library", `{"loading":true}`)
		wb_update(t, &h, "status", `{"left_tab":"docks","right_open":true}`)
		for k in ([]string{"dock:harbor", "resume"}) {
			button := dd_under(tr, dd_key(tr, "dry_docks"), k)
			testing.expect(t, button != 0 && .Disabled in tr.nodes[button].flags && tr.nodes[button].events[.Press] == 0, "no premature New session picker")
		}
		testing.expect(t, strings.contains(dd_texts(tr, dd_key(tr, "dry_docks")), "Loading recent sessions…"))
		library :: `{"branches":{},"repositories":[],"history":[` +
			`{"indexed":true,"id":"pi-id","project_id":7,"harness":"pi","title":"Indexed work","memory_id":"sess_handle","updated_ts":4},` +
			`{"indexed":true,"id":"gone","project_id":7,"harness":"pi","title":"Stale","updated_ts":10},` +
			`{"indexed":true,"id":"other","project_id":8,"harness":"pi","title":"Other","updated_ts":99}]}`
		wb_update(t, &h, "sessions", `{"open":[],"history":[{"project_id":7,"id":"gone","gone":true},{"project_id":7,"id":"older","harness":"claude","updated_ts":1}]}`)
		wb_update(t, &h, "library", library)
		testing.expect(t, dd_key(tr, "recent:pi-id") != 0 && dd_key(tr, "recent:gone") == 0 && dd_key(tr, "recent:other") == 0, "only available sessions in that dock")
		for k in ([]string{"dock:harbor", "resume"}) {
			if k == "resume" do dd_fire(t, &h, p, "press", "", "dock_inspector", k)
			else do dd_fire(t, &h, p, "press", "", k)
			dock_resume_sent(t, &h, `{"action":"open_session","args":{"pi_session_id":"pi-id","project_id":7},"kind":"core"}`)
		}
		wb_update(t, &h, "sessions", `{"open":[{"id":5,"project":7,"agent":"pi","pi_session_id":"pi-id","title":"Live"}],"history":[{"project_id":7,"id":"gone","hidden":true}]}`)
		testing.expect(t, dd_key(tr, "recent:pi-id") == 0 && dd_key(tr, "recent:gone") == 0, "index never duplicates a live or hidden listing")
		dd_fire(t, &h, p, "press", "", "dock:harbor")
		dock_resume_sent(t, &h, `{"action":"focus_session","args":{"session":5},"kind":"core"}`)
		dd_fire(t, &h, p, "press", "", "dry_docks", "recipes")
		yard :: "deckhand.dry_dock_create@deckhand.root/yard"
		before := host_renders(&h, p, yard)
		wb_update(t, &h, "library", `{"history":[]}`)
		testing.expect(t, before > 0 && host_renders(&h, p, yard) == before, "templates do not subscribe to indexed sessions")
		testing.expect_value(t, uiir.uiir_check(tr), "")
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}

// Template descriptions are authored notes, not a session title or folder count.
@(test)
dry_dock_save_note :: proc(t: ^testing.T) {
	pkg := dd_pkg(t)
	defer package_destroy(&pkg)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		defer host_destroy(&h)
		if !dd_start(t, &h, &pkg) do continue
		host_activate(&h, p)
		wb_update(t, &h, "status", `{"left_tab":"docks"}`)
		dd_fire(t, &h, p, "press", "", "dock_inspector", "more")
		for expected, i in ([3]string{"", "", "api only"}) {
			if i == 1 do wb_update(t, &h, "sessions", `{"open":[]}`)
			if i == 2 {
				ws, _ := strings.replace(DD_WORKSPACES, `"recipe":""`, `"recipe":"r1"`, 1, context.temp_allocator)
				wb_update(t, &h, "workspaces", ws)
			}
			dd_fire(t, &h, p, "press", "", "dock_inspector", "save_template")
			wb_sent(t, &h, "dry_dock_recipe_save", fmt.tprintf(`"description":%q`, expected))
		}
	}
}

@(test)
dry_dock_example_and_host :: proc(t: ^testing.T) {
	pkg := dd_pkg(t)
	defer package_destroy(&pkg)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) do for web in ([]bool{false, true}) {
		h: Host
		defer host_destroy(&h)
		if !dd_start(t, &h, &pkg) do continue
		if web {delete(h.platform); h.platform = strings.clone("web")}
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		wb_update(t, &h, "sessions", `{"open":[]}`)
		wb_update(t, &h, "workspaces", `{"host":"harbor-mac","items":[{"id":7,"name":"Harbor","cwd":"/src/a","repo":true},{"id":8,"name":"Docs","cwd":"/src/b","repo":false}]}`)
		wb_update(t, &h, "status", `{"session_count":0,"focus_widget":"picker"}`)
		dd_fire(t, &h, p, "press", "", "deckhand.projects", "library", "dock")
		wb_sent(t, &h, "set_focus", `"widget":"dry_dock"`)
		wb_update(t, &h, "status", `{"session_count":0,"focus_widget":"palette"}`)
		dd_fire(t, &h, p, "press", "", "deckhand.palette", "quick:dock")
		wb_sent(t, &h, "set_focus", `"widget":"dry_dock"`)
		wb_update(t, &h, "status", `{"session_count":0,"focus_widget":"dry_dock"}`)
		testing.expect(t, (dd_key(tr, "setup") != 0) == !(web && p == PROFILE_COMPACT), "entry routes use the same wizard or phone handoff")
		dd_fire(t, &h, p, "toggle", "", "overlay:dry_dock")
		wb_sent(t, &h, "set_focus", `"widget":""`)
		wb_update(t, &h, "status", `{"session_count":0}`)
		dd_fire(t, &h, p, "press", "", "welcome", "docks")
		wb_sent(t, &h, "set_left_tab", `"tab":"docks"`)
		wb_update(t, &h, "status", `{"left_tab":"docks"}`)
		testing.expect(t, strings.contains(dd_texts(tr, dd_key(tr, "banner")), "One session, multiple folders."))
		if web {
			testing.expect(t, strings.contains(dd_texts(tr, dd_key(tr, "banner")), "harbor-mac"), "browser names host")
			if p == PROFILE_COMPACT {
				dd_fire(t, &h, p, "press", "", "dry_docks", "new")
				testing.expect(t, dd_key(tr, "setup") == 0 && strings.contains(dd_texts(tr, dd_key(tr, "dialog")), "desktop"), "phone hands assembly to desktop")
				testing.expect(t, len(h.effects) == 0 && len(h.diags) == 0)
				testing.expect_value(t, uiir.uiir_check(tr), "")
				continue
			}
		}
		dd_fire(t, &h, p, "press", "", "dry_docks", "example")
		if !testing.expect(t, dd_key(tr, "row:2") != 0 && len(h.effects) == 0, "an example without recipes just prefills two folders") do continue
		for m in ([][2]string{{"copy", "snapshot"}, {"clone", "repository"}, {"symlink", "original"}, {"worktree", "Git"}}) {
			dd_fire(t, &h, p, "press", "", "row:1", fmt.tprintf("method:%s", m[0]))
			testing.expect(t, strings.contains(dd_texts(tr, dd_under(tr, dd_key(tr, "row:1"), "explain")), m[1]), m[0])
		}
		dd_fire(t, &h, p, "change", `{"value":"bad branch"}`, "row:1", "branch")
		testing.expect(t, dd_under(tr, dd_key(tr, "row:1"), "error") != 0 && tr.nodes[dd_under(tr, dd_key(tr, "setup"), "name")].events[.Submit] == 0, "invalid branch blocks Enter")
		dd_fire(t, &h, p, "change", `{"value":""}`, "row:1", "branch")
		dd_fire(t, &h, p, "submit", "", "setup", "name")
		testing.expect(t, dd_key(tr, "mount:2") != 0 && dd_key(tr, "ack") != 0 && .Disabled in tr.nodes[dd_key(tr, "create")].flags, "Enter reviews; a worktree needs acknowledgement too")
		dd_fire(t, &h, p, "toggle", "", "ack")
		testing.expect(t, (.Disabled in tr.nodes[dd_key(tr, "create")].flags) == web, "acknowledgement never grants browser writes")
		dd_fire(t, &h, p, "toggle", "", "dialog")
		testing.expect(t, len(h.effects) == 0 && dd_key(tr, "dry_dock_wizard") == 0, "Escape discards the preview without effects")
		testing.expect_value(t, uiir.uiir_check(tr), "")
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}

// Search runs before paging. Only visible cards and project choices consume IR.
@(test)
dry_dock_paging_and_resources :: proc(t: ^testing.T) {
	pkg := dd_pkg(t)
	defer package_destroy(&pkg)
	docks, projects := strings.builder_make(context.temp_allocator), strings.builder_make(context.temp_allocator)
	for i in 1 ..= 85 {
		if i > 1 {strings.write_byte(&docks, ','); strings.write_byte(&projects, ',')}
		fmt.sbprintf(&docks, `{{"id":"d%d","name":"Dock %d","project":%d,"resources":[]}}`, i, i, i)
		fmt.sbprintf(&projects, `{{"id":%d,"name":"Source %d","cwd":"/projects/%d"}}`, i, i, i)
	}
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		defer host_destroy(&h)
		if !dd_start(t, &h, &pkg) do continue
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		wb_update(t, &h, "workspaces", fmt.tprintf(`{{"items":[%s],"docks":[%s]}}`, strings.to_string(projects), strings.to_string(docks)))
		wb_update(t, &h, "status", `{"left_tab":"docks"}`)
		testing.expect(t, dd_key(tr, "dock_next") != 0 && dd_key(tr, "dock:d85") == 0, "bounded yard")
		dd_fire(t, &h, p, "change", `{"value":"Dock 85"}`, "dry_docks", "query")
		testing.expect(t, dd_key(tr, "dock:d85") != 0, "search beyond first page")
		dd_fire(t, &h, p, "press", "", "dry_docks", "new")
		testing.expect(t, dd_key(tr, "project_next") != 0 && dd_key(tr, "project:85") == 0, "bounded picker")
		dd_fire(t, &h, p, "change", `{"value":"85"}`, "setup", "search")
		testing.expect(t, dd_key(tr, "project:85") != 0, "folder beyond first page")
		dd_fire(t, &h, p, "toggle", "", "dialog")
		delete(h.platform); h.platform = strings.clone("web")
		wb_update(t, &h, "workspaces", `{"host":"harbor-mac","selected":7,"docks":[{"id":"harbor","name":"Harbor","project":7,"resources":[{"alias":"api","method":"clone"}]}]}`)
		wb_update(t, &h, "status", `{"left_tab":"sessions"}`)
		dd_fire(t, &h, p, "press", "", "deckhand.dry_dock_workspace", "view:resources")
		area := dd_key(tr, "deckhand.dry_dock_workspace")
		testing.expect(t, strings.contains(dd_texts(tr, area), "harbor-mac"), "name the host in Resources too")
		for k in ([]string{"remove", "add_button"}) {
			i := dd_under(tr, area, k)
			testing.expect(t, i != 0 && .Disabled in tr.nodes[i].flags && tr.nodes[i].events[.Press] == 0, k)
		}
		testing.expect_value(t, uiir.uiir_check(tr), "")
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}

// A valid 32-folder setup may exceed the IR's 16 KiB per string. The manifest,
// use/duplicate and Save as template still work without serializing paths into buttons.
@(test)
dry_dock_large_template :: proc(t: ^testing.T) {
	pkg := dd_pkg(t)
	defer package_destroy(&pkg)
	rows := strings.builder_make(context.temp_allocator)
	for i in 1 ..= 32 {
		if i > 1 do strings.write_byte(&rows, ',')
		fmt.sbprintf(&rows, `{{"alias":"a%d","method":"copy","source":"/projects/%s/%d"}}`, i, strings.repeat("long/", 115, context.temp_allocator), i)
	}
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		defer host_destroy(&h)
		if !dd_start(t, &h, &pkg) do continue
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		wb_update(t, &h, "workspaces", fmt.tprintf(`{{"docks":[{{"id":"a","name":"A","root":"/docks/a","project":7,"resources":[%s]}}],"dock_recipes":[{{"id":"b","name":"B","resources":[%s]}}]}}`, strings.to_string(rows), strings.to_string(rows)))
		wb_update(t, &h, "status", `{"left_tab":"docks","right_open":false}`)
		before := host_renders(&h, p, "deckhand.dry_dock_reopen")
		wb_update(t, &h, "status", `{"left_tab":"docks","right_open":true}`)
		testing.expect(t, before > 0 && host_renders(&h, p, "deckhand.dry_dock_reopen") == before, "inspector layout does not rerender the Bridge link")
		dd_fire(t, &h, p, "press", "", "dock_inspector", "more")
		if !testing.expectf(t, dd_key(tr, "reveal") != 0, "all options fit: %v", h.diags[:]) do continue
		dd_fire(t, &h, p, "press", "", "dock_inspector", "reveal")
		wb_sent(t, &h, "reveal_in_finder", `"path":"/docks/a"`)
		dd_fire(t, &h, p, "press", "", "dock_inspector", "manifest")
		testing.expect(t, strings.contains(dd_texts(tr, dd_key(tr, "manifest_dialog")), "a32/"))
		dd_fire(t, &h, p, "press", "", "manifest_dialog", "done")
		dd_fire(t, &h, p, "press", "", "dock_inspector", "duplicate")
		testing.expect(t, dd_key(tr, "row:32") != 0 && len(h.effects) == 0)
		dd_fire(t, &h, p, "toggle", "", "dialog")
		dd_fire(t, &h, p, "press", "", "dry_docks", "recipes")
		dd_fire(t, &h, p, "press", "", "recipe:b")
		testing.expect(t, dd_key(tr, "row:32") != 0 && len(h.effects) == 0)
		dd_fire(t, &h, p, "press", "", "setup", "review")
		dd_fire(t, &h, p, "press", "", "save_recipe")
		wb_sent(t, &h, "dry_dock_recipe_save", `"alias":"a32"`)
		testing.expect_value(t, uiir.uiir_check(tr), "")
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}
