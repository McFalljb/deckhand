package uilua

// Lane 2: press controls in the real desk. A staged and unstaged path can be
// the same file. Discard still needs confirmation and Commit needs both inputs.
import "core:strings"
import "core:testing"
import "../uiir"

@(private = "file")
work_node :: proc(tr: ^uiir.Tree, parent, key: string) -> u32 {
	for n, i in tr.nodes do if uiir.str_get(tr, n.key) == key {
		for p := n.parent; p != 0; p = tr.nodes[p].parent do if uiir.str_get(tr, tr.nodes[p].key) == parent do return u32(i)
	}
	return 0
}

@(private = "file")
work_event :: proc(t: ^testing.T, h: ^Host, parent, key: string, event := "press", args := "") -> string {
	tr := &h.profiles[PROFILE_DESKTOP].tree
	i := work_node(tr, parent, key)
	if !testing.expectf(t, i != 0, "%s/%s", parent, key) do return ""
	host_effects_clear(h)
	ok, err := host_event(h, PROFILE_DESKTOP, tr.nodes[i].id, event, args)
	testing.expectf(t, ok, "%s/%s: %s", parent, key, err)
	host_update(h)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		testing.expect_value(t, uiir.uiir_check(&h.profiles[p].tree), "")
		testing.expectf(t, !h.profiles[p].recovery && len(h.profiles[p].tree.diags) == 0, "%v", h.diags[:])
	}
	return len(h.effects) == 0 ? "" : h.effects[len(h.effects)-1].json
}

@(private = "file")
work_expect :: proc(t: ^testing.T, effect, want: string) {
	testing.expectf(t, strings.contains(effect, want), "%s in %s", want, effect)
}

@(test)
waveb_work :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	h.view_rev = 1
	for v in FIXTURE_SMALL do assert(host_set_view(&h, v[0], v[1]))
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"changes","title":"Changes"}]}`))
	assert(host_set_view(&h, "files", `{"changes":{"selected":7,"repos":[{"tab_id":7,"root":"/p"},{"tab_id":9,"root":"/q"}],"files":[{"path":"a.txt","status":"M","scope":"uncommitted","staged":true,"unstaged":true,"additions":3,"deletions":1}]}}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	C :: "deckhand.changes"
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		testing.expect(t, work_node(&h.profiles[p].tree, C, "stage") != 0, "mounted under the active Changes tab")
	}
	work_expect(t, work_event(t, &h, C, "repo:9"), `"action":"focus_tab","args":{"tab_id":9}`)
	work_expect(t, work_event(t, &h, C, "stage"), `"action":"changes_stage","args":{"path":"a.txt","status":"M","tab_id":7}`)
	testing.expect_value(t, work_event(t, &h, C, "discard"), "")
	work_expect(t, work_event(t, &h, C, "confirm_discard"), `"action":"changes_discard","args":{"path":"a.txt","status":"M","tab_id":7}`)
	work_event(t, &h, C, "staged")
	work_expect(t, work_event(t, &h, C, "unstage"), `"action":"changes_unstage","args":{"path":"a.txt","status":"M","tab_id":7}`)
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, C, "commit")].flags)
	work_event(t, &h, C, "message", "change", `{"value":"Ship it"}`)
	work_expect(t, work_event(t, &h, C, "commit"), `"action":"changes_commit","args":{"message":"Ship it","tab_id":7}`)
	assert(host_set_view(&h, "files", `{"left_tab":"changes","changes":{"selected":7,"files":[]}}`))
	host_update(&h)
	work_event(t, &h, C, "message", "change", `{"value":"Nothing staged"}`)
	testing.expect(t, work_node(tr, "deckhand.ide", C) != 0 && .Disabled in tr.nodes[work_node(tr, C, "commit")].flags)

	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"holder_lost":true}`))
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"claude","title":"Claude","held_texts":{"count":2,"who":"Atlas"},"harness_warnings":["No hooks reported"]}]}`))
	assert(host_set_view(&h, "files", `{"worktrees":[{"path":"/q","branch":"review","dirty":2}]}`))
	host_update(&h)
	W :: "deckhand.work"
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, W, "warning:1")].text), "No hooks reported")
	work_expect(t, work_event(t, &h, W, "send_now"), `"action":"claude_held","args":{"op":"send","tab_id":7}`)
	work_expect(t, work_event(t, &h, W, "drop"), `"action":"claude_held","args":{"op":"drop","tab_id":7}`)
	work_expect(t, work_event(t, &h, W, "recover"), `"action":"holder_recover"`)
	work_event(t, &h, W, "tab:7", "context")
	testing.expect(t, work_node(tr, "tab_menu", "cancel") == 0)
	work_expect(t, work_event(t, &h, "tab_menu", "restart"), `"action":"restart_session","args":{"session":5,"tab_id":7}`)
	work_event(t, &h, "tab_row", "new")
	for k in ([]string{"new:pi", "new:editor", "new:markdown"}) do testing.expect(t, work_node(tr, "new_menu", k) != 0)
	work_event(t, &h, "new_menu", "new:markdown")
	work_event(t, &h, "open_file", "path", "change", `{"value":"notes.md"}`)
	work_expect(t, work_event(t, &h, "open_file", "open"), `"action":"markdown_open","args":{"path":"notes.md","session":5}`)
	work_event(t, &h, W, "checkout")
	work_expect(t, work_event(t, &h, W, "switch:1"), `"action":"files_set_root","args":{"path":"/q"}`)

	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"/p","entries":[{"path":"/p/a.txt","rel":"a.txt","name":"a.txt"}],"show_ignored":false,"outline_symbols":[{"name":"Ship","line":12,"depth":1,"kind":"proc"}],"search_results":[{"path":"/p/a.txt","line":9,"text":"the search hit"}]}`))
	assert(host_set_view(&h, "docs", `{"items":[{"session":5,"tab":7,"kind":"editor","name":"a.txt","doc":8}]}`))
	host_update(&h)
	I :: "deckhand.ide"
	work_event(t, &h, "doc_bar", "outline", "toggle")
	work_expect(t, uiir.str_get(tr, tr.nodes[work_node(tr, I, "symbol:1")].sem.label), "Ship")
	work_expect(t, work_event(t, &h, I, "symbol:1"), `"action":"goto","args":{"line":12,"tab_id":7}`)
	work_expect(t, work_event(t, &h, I, "show_ignored", "toggle"), `"action":"set_files_hide_ignored","args":{"hide":false}`)
	work_event(t, &h, I, "path:a.txt", "context")
	work_expect(t, work_event(t, &h, I, "duplicate"), `"action":"fs_copy","args":{"from":"/p/a.txt","to":"/p/a.txt","unique":true}`)
	work_expect(t, work_event(t, &h, I, "reveal"), `"action":"reveal_in_finder","args":{"path":"/p/a.txt"}`)
	work_event(t, &h, I, "copy")
	work_expect(t, work_event(t, &h, I, "paste"), `"action":"fs_copy","args":{"from":"/p/a.txt","to":"/p/a.txt","unique":true}`)
	work_event(t, &h, I, "path:a.txt", "context")
	work_expect(t, work_event(t, &h, I, "trash"), `"action":"delete_path","args":{"path":"/p/a.txt","undoable":true}`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"ok":true,"command":"delete_path","data":{"restore":[{"path":"/p/a.txt","id":"r"}]}}}`))
	host_update(&h)
	work_expect(t, work_event(t, &h, I, "undo"), `"action":"restore_path","args":{"id":"r"}`)
	work_expect(t, work_event(t, &h, I, "project_search"), `"action":"search_project"`)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"focus_widget":"project_search"}`))
	host_update(&h)
	S :: "deckhand.project_search"
	e := work_event(t, &h, S, "query", "change", `{"value":"hit"}`)
	work_expect(t, e, `"action":"search_project","args":{"text":"hit"}`)
	work_expect(t, e, `"kind":"native"`)
	work_expect(t, uiir.str_get(tr, tr.nodes[work_node(tr, S, "match:1")].sem.label), "the search hit")
	work_expect(t, work_event(t, &h, S, "match:1"), `"action":"open_file","args":{"line":9,"path":"/p/a.txt"}`)
	testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
}

@(test)
waveb_work_jobs_and_inspector :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	h.view_rev = 1
	for v in FIXTURE_SMALL do assert(host_set_view(&h, v[0], v[1]))
	assert(host_set_view(&h, "files", `{"left_tab":"jobs"}`))
	assert(host_set_view(&h, "jobs", `{"items":[{"id":"a","name":"Review","owner_kind":"project","owner_project":1,"owner":"Harbor","schedule":"manual","running":true,"enabled":true},{"id":"b","name":"Docs","owner_kind":"atlas","schedule":"manual","enabled":true}],"workspaces":[{"id":1,"label":"Harbor"}]}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	J :: "deckhand.jobs"
	work_event(t, &h, "scope", "all")
	testing.expect(t, work_node(tr, J, "metrics") != 0 && work_node(tr, J, "job:b") != 0)
	work_event(t, &h, J, "search", "change", `{"value":"harbor"}`)
	testing.expect(t, work_node(tr, J, "job:a") != 0 && work_node(tr, J, "job:b") == 0)
	work_event(t, &h, J, "search", "change", `{"value":""}`)
	work_event(t, &h, "scope", "atlas")
	testing.expect(t, work_node(tr, J, "job:a") == 0 && work_node(tr, J, "job:b") != 0)
	work_event(t, &h, J, "new")
	testing.expect(t, work_node(tr, J, "deckhand.job_sheet") != 0)
	work_event(t, &h, "form", "name", "change", `{"value":"Check"}`)
	work_event(t, &h, "form", "schedule", "change", `{"value":"every 30m"}`)
	work_event(t, &h, "form", "prompt", "change", `{"value":"Review changes"}`)
	work_event(t, &h, "form", "folder", "change", `{"value":"/src"}`)
	work_event(t, &h, "form", "for:1")
	work_expect(t, work_event(t, &h, "form", "create"), `"action":"job_create","args":{"folder":"/src","name":"Check","project_id":1,"prompt":"Review changes","schedule":"every 30m"}`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"ok":false,"command":"job_create","error":"Invalid schedule"}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "deckhand.job_sheet") != 0, "keep the draft on refusal")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"ok":true,"command":"job_create","data":{"path":"/notes/check.md"}}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "deckhand.job_sheet") == 0, "close after creation")
	work_expect(t, work_event(t, &h, "job_details", "edit"), `"action":"job_open","args":{"job":"a","what":"note"}`)
	assert(host_set_view(&h, "files", `{}`))
	assert(host_set_view(&h, "agents", `{"items":[{"session":5,"tab":7,"harness":"pi","state":"working","action_items":[{"id":"q","rev":3,"status":"open","title":"Ship?","context":"Review","mode":"single","free_text":true,"options":[{"label":"Yes"},{"label":"No"}]}],"panels":[{"id":"crew","rows":[{"id":"a","text":"Alpha"},{"id":"b","text":"Beta"},{"id":"c","text":"Gamma"},{"id":"d","text":"Delta"}]},{"id":"shells","rows":[{"id":"shell","text":"Build"}]}]}]}`))
	host_update(&h)
	work_event(t, &h, "q:7:q", "answer")
	testing.expect_value(t, work_event(t, &h, "answer_dialog", "choice:2"), "")
	work_expect(t, work_event(t, &h, "answer_dialog", "submit"), `"action":"action_item_answer","args":{"item_id":"q","rev":3,"selected":[1],"tab_id":7}`)
	testing.expect(t, work_node(tr, "section:crew", "row:d") == 0)
	work_event(t, &h, "section:crew", "view_all")
	testing.expect(t, work_node(tr, "drill", "row:d") != 0)
	work_event(t, &h, "drill", "back")
	work_event(t, &h, "row:shell", "inspect")
	testing.expect(t, work_node(tr, "drill", "row:shell") != 0)
	work_event(t, &h, "drill", "back")
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"home_open":true}`))
	assert(host_set_view(&h, "atlas", `{"status":{"model":"Sonnet","learning_on":true,"pending_proposals":4}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "address", "title")].text), "Atlas status")
	work_expect(t, work_event(t, &h, "atlas_health", "inbox"), `"action":"atlas_tab_inbox"`)
	work_expect(t, work_event(t, &h, "deckhand.work", "back"), `"action":"set_home","args":{"open":false}`)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"session_project":1}`))
	assert(host_set_view(&h, "workspaces", `{"selected":1,"docks":[{"project":1,"id":"d","name":"Port","resources":[{"alias":"api","method":"clone"}]}]}`))
	host_update(&h)
	testing.expect(t, work_node(tr, "deckhand.inspector", "folder:api") != 0)
	testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
}
