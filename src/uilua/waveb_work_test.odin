package uilua

// Lane 2: press controls in the real desk. A staged and unstaged path can be
// the same file. Discard still needs confirmation and Commit needs both inputs.
import "core:fmt"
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
work_event :: proc(t: ^testing.T, h: ^Host, parent, key: string, event := "press", args := "", local_drop := "") -> string {
	tr := &h.profiles[PROFILE_DESKTOP].tree
	i := work_node(tr, parent, key)
	if !testing.expectf(t, i != 0, "%s/%s", parent, key) do return ""
	host_effects_clear(h)
	ok, err := host_event(h, PROFILE_DESKTOP, tr.nodes[i].id, event, args, tr.generation, local_drop)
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

// Selecting a diff identifies the listed entry, not just its path. Moving to a
// credential or a committed entry must not offer Open or mutations respectively.
@(test)
changes_navigation :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	h.view_rev = 1
	for v in FIXTURE_SMALL do assert(host_set_view(&h, v[0], v[1]))
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"changes","title":"Changes"}]}`))
	assert(host_set_view(&h, "files", `{"changes":{"selected":7,"count":2,"files":[` +
		`{"path":"a.txt","status":"M","scope":"uncommitted","unstaged":true,"selected":true},` +
		`{"path":".env","status":"untracked","scope":"uncommitted","unstaged":true,"credential":true},` +
		`{"path":"a.txt","status":"M","scope":"committed"}]}}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	work_expect(t, work_event(t, &h, "tab_row", "new"), `"action":"changes_count"`)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "new:changes", "tip")].text), "Changes in this checkout: 2 files")
	work_event(t, &h, "tab_row", "new")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "stage", "tip")].text), "Stage this file (git add)")
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, "navigation", "previous")].flags)
	work_expect(t, work_event(t, &h, "navigation", "open"), `"action":"changes_open_hunk","args":{"path":"a.txt","scope":"uncommitted","status":"M","tab_id":7}`)
	next := work_event(t, &h, "navigation", "next")
	work_expect(t, next, `"action":"changes_select","args":{"path":".env","scope":"uncommitted","status":"untracked","tab_id":7}`)
	testing.expect_value(t, work_event(t, &h, "7:untracked:.env", "path"), next)
	assert(host_set_view(&h, "files", `{"changes":{"selected":7,"files":[` +
		`{"path":".env","status":"untracked","scope":"uncommitted","unstaged":true,"credential":true,"selected":true},` +
		`{"path":"a.txt","status":"M","scope":"committed"}]}}`))
	host_update(&h)
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, "navigation", "open")].flags)
	work_expect(t, work_event(t, &h, "navigation", "next"), `"action":"changes_select","args":{"path":"a.txt","scope":"committed","status":"M","tab_id":7}`)
	for key in ([]string{"stage", "unstage", "discard"}) do testing.expect_value(t, work_node(tr, "files", key), u32(0))
	work_expect(t, work_event(t, &h, "files", "path"), `"scope":"committed"`)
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
	assert(host_set_view(&h, "files", `{"changes":{"selected":7,"repos":[{"tab_id":7,"root":"/p"},{"tab_id":9,"root":"/q"}],"files":[{"path":"a.txt","status":"M","scope":"uncommitted","staged":true,"unstaged":true,"selected":true,"additions":3,"deletions":1}]}}`))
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
	work_expect(t, work_event(t, &h, C, "staged"), `"action":"changes_select","args":{"path":"a.txt","scope":"uncommitted","staged":true,"status":"M","tab_id":7}`)
	work_expect(t, work_event(t, &h, C, "unstage"), `"action":"changes_unstage","args":{"path":"a.txt","status":"M","tab_id":7}`)
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, C, "commit")].flags)
	work_event(t, &h, C, "message", "change", `{"value":"Ship it"}`)
	work_expect(t, work_event(t, &h, C, "commit"), `"action":"changes_commit","args":{"message":"Ship it","tab_id":7}`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"ok":false,"command":"changes_commit","error":"Hook refused"}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, C, "commit_error")].text), "Hook refused")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, C, "message")].text), "Ship it")
	work_event(t, &h, C, "commit")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"ok":true,"command":"changes_commit"}}`))
	host_update(&h)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":3,"ok":true,"command":"fs_copy"}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, C, "message")].text), "")
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, C, "commit")].flags)
	assert(host_set_view(&h, "files", `{"changes":{"selected":9,"files":[{"path":"b.txt","status":"M","staged":true}]}}`))
	host_update(&h)
	work_event(t, &h, C, "message", "change", `{"value":"Second checkout"}`)
	work_expect(t, work_event(t, &h, C, "commit"), `"action":"changes_commit","args":{"message":"Second checkout","tab_id":9}`)
	assert(host_set_view(&h, "files", `{"changes":{"selected":7,"files":[]}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, C, "message")].text), "")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":4,"ok":true,"command":"changes_commit"}}`))
	host_update(&h)
	work_event(t, &h, C, "message", "change", `{"value":"Nothing staged"}`)
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, C, "commit")].flags)

	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"holder_lost":true}`))
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"claude","title":"Claude","harness":"claude","model":"opus","hooks_silent":true,"held_texts":{"count":2,"who":"Atlas"},"harness_warnings":["No hooks reported"]}]}`))
	assert(host_set_view(&h, "workspaces", `{"selected":1,"items":[{"id":1,"label":"Harbor","cwd":"/p"}]}`))
	assert(host_set_view(&h, "files", `{"worktrees":[{"path":"/q","branch":"review","dirty":2}]}`))
	host_update(&h)
	W :: "deckhand.work"
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "tab:7", "tip")].text), "Claude Code · model opus")
	work_event(t, &h, "tab_row", "new")
	work_expect(t, work_event(t, &h, "new_menu", "new:claude"), `"action":"new_claude_tab","args":{"session":5}`)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, W, "warning:1")].text), "No hooks reported")
	work_expect(t, work_event(t, &h, "status_actions", "settings"), `"action":"claude_status_settings","args":{"tab_id":7},"kind":"native"`)
	work_expect(t, work_event(t, &h, "status_actions", "dismiss"), `"action":"claude_status_dismiss","args":{"tab_id":7},"kind":"native"`)
	work_expect(t, work_event(t, &h, W, "send_now"), `"action":"claude_held","args":{"op":"send","tab_id":7}`)
	work_expect(t, work_event(t, &h, W, "drop"), `"action":"claude_held","args":{"op":"drop","tab_id":7}`)
	work_expect(t, work_event(t, &h, W, "recover"), `"action":"holder_recover"`)
	work_event(t, &h, W, "tab:7", "context")
	testing.expect(t, work_node(tr, "tab_menu", "cancel") == 0)
	work_expect(t, work_event(t, &h, "tab_menu", "restart"), `"action":"restart_session","args":{"session":5,"tab_id":7}`)
	work_event(t, &h, "tab_row", "new")
	for k in ([]string{"new:pi", "new:editor", "new:markdown"}) do testing.expect(t, work_node(tr, "new_menu", k) != 0)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "new_menu", "new:pi")].sem.label), "New pi session")
	work_expect(t, work_event(t, &h, "new_menu", "new:pi"), `"action":"new_chat","args":{"project_id":1}`)
	testing.expect_value(t, len(h.effects), 1)
	work_event(t, &h, "address", "pane_actions")
	for k in ([]string{"split_right", "split_down", "zoom"}) do testing.expect(t, uiir.str_get(tr, tr.nodes[work_node(tr, "pane_menu", k)].text) != "")
	work_expect(t, work_event(t, &h, "pane_menu", "split_down"), `"action":"split_pane","args":{"direction":"down"}`)
	work_event(t, &h, "tab_row", "new")
	work_event(t, &h, "new_menu", "new:markdown")
	work_event(t, &h, "open_file", "path", "change", `{"value":"notes.md"}`)
	work_expect(t, work_event(t, &h, "open_file", "open"), `"action":"markdown_open","args":{"path":"notes.md","session":5}`)
	work_event(t, &h, W, "checkout")
	work_expect(t, work_event(t, &h, W, "switch:1"), `"action":"files_set_root","args":{"path":"/q"}`)
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"claude","harness":"codex","title":"Codex","model":"gpt-5.5"}],"claude_reload":{"message":"Settings changed","can":true,"files":["~/CLAUDE.md"]}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "tab:7", "tip")].text), "Codex · model gpt-5.5")
	work_event(t, &h, "claude_reload", "details")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "claude_reload", "file:1")].text), "~/CLAUDE.md")
	work_expect(t, work_event(t, &h, "claude_reload", "restart"), `"action":"claude_restart_changed"`)
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"claude","title":"Claude","status":"exited","pick_model":true}]}`))
	host_update(&h)
	work_expect(t, work_event(t, &h, "tab_tools", "restart_model"), `"action":"claude_restart","args":{"pick_model":true,"tab_id":7}`)

	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"/p","entries":[{"path":"/p/a.txt","rel":"a.txt","name":"a.txt"}],"show_ignored":false,"outline_symbols":[{"name":"Ship","line":12,"depth":1,"kind":"proc"}],"search_results":[{"path":"/p/a.txt","line":9,"text":"the search hit"}]}`))
	assert(host_set_view(&h, "docs", `{"items":[{"session":5,"tab":7,"kind":"editor","name":"a.txt","doc":8}]}`))
	host_update(&h)
	I :: "deckhand.ide"
	work_expect(t, work_event(t, &h, "checkout", "changes"), `"action":"set_left_tab","args":{"keep_layout":true,"tab":"sessions"}`)
	if testing.expect_value(t, len(h.effects), 2) do work_expect(t, h.effects[0].json, `"action":"changes_open","args":{"path":"/p","session":5}`)
	work_expect(t, work_event(t, &h, W, "recover"), `"action":"holder_recover"`)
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
	testing.expect_value(t, work_event(t, &h, I, "trash"), "")
	testing.expect_value(t, work_event(t, &h, I, "cancel_trash"), "")
	testing.expect(t, work_node(tr, I, "confirm_trash") == 0)
	work_event(t, &h, I, "trash")
	work_expect(t, work_event(t, &h, I, "confirm_trash"), `"action":"delete_path","args":{"path":"/p/a.txt","undoable":true}`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":5,"ok":true,"command":"delete_path","data":{"restore":[{"path":"/p/a.txt","id":"r"}]}}}`))
	host_update(&h)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":6,"ok":true,"command":"fs_copy"}}`))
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

// Cut is a one-shot move within the checkout, never a copy or overwrite.
// Cleanup asks the core to check the named worktree, never supplying approval.
@(test)
waveb_work_files :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	h.view_rev = 1
	for v in FIXTURE_SMALL do assert(host_set_view(&h, v[0], v[1]))
	assert(host_set_view(&h, "files", `{"worktrees":[{"path":"/p","branch":"main","dirty":0,"current":true},{"path":"/q","branch":"merged","dirty":0,"cleanable":true},{"path":"/r","branch":"busy","dirty":0,"cleanable":true,"cleanup":"checking"}]}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	work_event(t, &h, "address", "checkout")
	testing.expect(t, work_node(tr, "checkout_menu", "cleanup:1") == 0)
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, "checkout_menu", "cleanup:3")].flags)
	work_expect(t, work_event(t, &h, "checkout_menu", "cleanup:2"), `"action":"worktree_cleanup","args":{"path":"/q"}`)
	testing.expect_value(t, len(h.effects), 1)
	testing.expect(t, work_node(tr, "deckhand.work", "checkout_menu") == 0)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"ok":false,"command":"worktree_cleanup","error":"needs_confirmation"}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, "deckhand.work", "cleanup_failure") == 0, "the protected bar owns confirmation")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"ok":false,"command":"worktree_cleanup","error":"a session runs in it"}}`))
	host_update(&h)
	work_expect(t, uiir.str_get(tr, tr.nodes[work_node(tr, "cleanup_failure", "error")].text), "a session runs in it")
	work_event(t, &h, "cleanup_failure", "dismiss")
	testing.expect(t, work_node(tr, "deckhand.work", "cleanup_failure") == 0)

	I :: "deckhand.ide"
	// The live tree, unlike the palette's index, includes collapsed empty folders
	// and paths outside the first breadth-first page.
	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"/p","entries":[],"visible":[{"path":"/p/empty","rel":"empty","name":"empty","dir":true,"expanded":false}],"page":0,"pages":2}`))
	host_update(&h)
	if !testing.expect(t, work_node(tr, I, "dir:empty") != 0, "Explorer lost a folder outside the palette index") do return
	work_expect(t, work_event(t, &h, I, "dir:empty"), `"action":"files_expand","args":{"expanded":true,"path":"/p/empty"}`)
	work_expect(t, work_event(t, &h, I, "next_page"), `"action":"explorer_page","args":{"page":1}`)
	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"/p","entries":[{"path":"/p/src","rel":"src","name":"src","dir":true},{"path":"/p/src/lib","rel":"src/lib","name":"lib","dir":true},{"path":"/p/src/a","rel":"src/a","name":"a"},{"path":"/p/docs","rel":"docs","name":"docs","dir":true},{"path":"/p/docs/b","rel":"docs/b","name":"b"},{"path":"/p/a","rel":"a","name":"a"}]}`))
	host_update(&h)
	// External paths never arrive in client args. A local drop is a proposal, not a copy or move.
	finder := `{"file":"/outside/a"}`
	row := `{"row":{"root":"/p","path":"/p/src/a"}}`
	testing.expect_value(t, work_event(t, &h, I, "dir:docs", "drop", finder), "")
	testing.expect(t, work_node(tr, I, "confirm_copy") == 0)
	testing.expect_value(t, work_event(t, &h, I, "dir:docs", "drop", local_drop = finder), "")
	testing.expect(t, work_node(tr, I, "confirm_move") == 0)
	testing.expect_value(t, work_event(t, &h, I, "cancel_drop"), "")
	testing.expect(t, work_node(tr, I, "confirm_copy") == 0)
	work_event(t, &h, I, "dir:docs", "drop", local_drop = finder)
	work_expect(t, work_event(t, &h, I, "confirm_copy"), `"action":"fs_copy","args":{"from":"/outside/a","to":"/p/docs/a","unique":true}`)
	work_expect(t, work_event(t, &h, I, "drop_open", "drop", local_drop = row), `"action":"open_file","args":{"path":"/p/src/a"}`)
	testing.expect_value(t, work_event(t, &h, I, "dir:src", "drop", local_drop = row), "")
	testing.expect(t, work_node(tr, I, "confirm_move") == 0, "already in src")
	work_event(t, &h, I, "cancel_drop")
	testing.expect(t, work_event(t, &h, I, "drop_open", "drop", row) == "", "a client cannot forge a row")
	testing.expect_value(t, work_event(t, &h, I, "dir:docs", "drop", local_drop = `{"row":{"root":"/old","path":"/old/a"}}`), "")
	testing.expect(t, work_node(tr, I, "confirm_copy") == 0, "no cross-checkout row drops")
	testing.expect_value(t, work_event(t, &h, I, "dir:docs", "drop", local_drop = row), "")
	work_expect(t, work_event(t, &h, I, "confirm_move"), `"action":"rename_path","args":{"from":"/p/src/a","to":"/p/docs/a"}`)
	testing.expect(t, work_node(tr, I, "confirm_move") == 0)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":3,"ok":false,"command":"fs_copy","error":"not allowed"}}`))
	host_update(&h)
	work_expect(t, uiir.str_get(tr, tr.nodes[work_node(tr, I, "copy_error")].text), "not allowed")
	work_event(t, &h, I, "dir:src", "context")
	if !testing.expect(t, work_node(tr, I, "cut") != 0) do return
	testing.expect_value(t, work_event(t, &h, I, "cut"), "")
	work_event(t, &h, I, "dir:src/lib")
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, I, "paste")].flags, "a folder cannot move into itself")
	testing.expect_value(t, work_event(t, &h, I, "cancel_cut"), "")
	testing.expect(t, work_node(tr, I, "paste") == 0)
	work_expect(t, work_event(t, &h, I, "path:src/a"), `"action":"open_file","args":{"path":"/p/src/a"}`)
	testing.expect(t, .Selected in tr.nodes[work_node(tr, I, "path:src/a")].flags)
	work_event(t, &h, I, "file_actions")
	work_event(t, &h, I, "cut")
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, I, "paste")].flags, "a already exists at the root")
	work_event(t, &h, I, "dir:src")
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, I, "paste")].flags, "already in src")
	work_event(t, &h, I, "path:docs/b", "context")
	work_expect(t, work_event(t, &h, I, "paste"), `"action":"rename_path","args":{"from":"/p/src/a","to":"/p/docs/a"}`)
	testing.expect_value(t, len(h.effects), 1)
	testing.expect(t, work_node(tr, I, "paste") == 0)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":4,"ok":false,"command":"rename_path","error":"the new name already exists"}}`))
	host_update(&h)
	work_expect(t, uiir.str_get(tr, tr.nodes[work_node(tr, I, "move_error")].text), "already exists")
	work_event(t, &h, I, "filter", "change", `{"value":"docs/b"}`)
	work_expect(t, work_event(t, &h, I, "filter", "submit", `{"value":"docs/b"}`), `"action":"open_file","args":{"path":"/p/docs/b"}`)
	work_event(t, &h, I, "file_actions")
	work_event(t, &h, I, "file_name", "change", `{"value":"docs/c"}`)
	work_expect(t, work_event(t, &h, I, "file_name", "submit", `{"value":"docs/c"}`), `"action":"rename_path","args":{"from":"/p/docs/b","to":"/p/docs/c"}`)
	work_event(t, &h, I, "filter", "change", `{"value":""}`)
	work_event(t, &h, I, "dir:docs", "context")
	work_event(t, &h, I, "cut")
	work_event(t, &h, I, "dir:docs", "drop", local_drop = finder)
	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"/p/other","entries":[]}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "paste") == 0, "cut cannot move across checkouts")
	testing.expect(t, work_node(tr, I, "confirm_copy") == 0, "drop expired with the checkout")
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
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"jobs","holder_lost":true}`))
	assert(host_set_view(&h, "jobs", `{"items":[{"id":"a","name":"Review","owner_kind":"project","owner_project":1,"owner":"Harbor","schedule":"manual","running":true,"enabled":true},{"id":"b","name":"Docs","owner_kind":"atlas","schedule":"manual","enabled":true},{"id":"c","name":"Sweep","owner_kind":"other","owner":"Other","folder":"/src","schedule":"manual"}],"workspaces":[{"id":1,"label":"Harbor"}]}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	J :: "deckhand.jobs"
	work_expect(t, work_event(t, &h, "deckhand.work", "recover"), `"action":"holder_recover"`)
	work_event(t, &h, "scope", "all")
	testing.expect(t, work_node(tr, "job:c", "owner") == 0 || tr.nodes[work_node(tr, "job:c", "owner")].kind != .Badge)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "job:c", "schedule")].text), "manual")
	testing.expect(t, work_node(tr, J, "metrics") != 0 && work_node(tr, J, "job:b") != 0)
	work_event(t, &h, J, "search", "change", `{"value":"harbor"}`)
	testing.expect(t, work_node(tr, J, "job:a") != 0 && work_node(tr, J, "job:b") == 0)
	work_event(t, &h, J, "search", "change", `{"value":""}`)
	work_event(t, &h, "scope", "atlas")
	testing.expect(t, work_node(tr, J, "job:a") == 0 && work_node(tr, J, "job:b") != 0)
	work_expect(t, uiir.str_get(tr, tr.nodes[work_node(tr, "hero", "title")].text), "Atlas")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "metrics", "total")].text), "1 total")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "metrics", "running")].text), "0 running")
	work_event(t, &h, J, "new")
	testing.expect(t, work_node(tr, "actions", "cancel") != 0 && work_node(tr, "actions", "create") != 0)
	work_expect(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "harness")].text), "Limits: Settings › Job defaults")
	testing.expect(t, work_node(tr, J, "form") != 0)
	work_event(t, &h, "form", "name", "change", `{"value":"Check"}`)
	work_event(t, &h, "form", "schedule", "change", `{"value":"every 30m"}`)
	work_event(t, &h, "form", "prompt", "change", `{"value":"Review changes"}`)
	work_event(t, &h, "form", "folder", "change", `{"value":"/src"}`)
	work_event(t, &h, "form", "for:1")
	work_expect(t, work_event(t, &h, "form", "create"), `"action":"job_create","args":{"folder":"/src","name":"Check","project_id":1,"prompt":"Review changes","schedule":"every 30m"}`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"ok":true,"command":"fs_copy"}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "name")].text), "Check")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"ok":false,"command":"job_create","error":"Invalid schedule"}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "form") != 0, "keep the draft on refusal")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "error")].text), "Invalid schedule")
	work_event(t, &h, "form", "create")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":3,"ok":true,"command":"job_create","data":{"path":"/notes/check.md"}}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "form") == 0, "close after creation")
	work_expect(t, work_event(t, &h, "job_details", "edit"), `"action":"job_open","args":{"job":"a","what":"note"}`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":4,"ok":true,"command":"changes_commit"}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "form") == 0, "an unrelated reply cannot resurrect a submitted draft")
	// The three Bridge destinations used to reopen project modes. Follow the
	// global page and check that its inspector edits the row the user picked.
	work_expect(t, work_event(t, &h, "deckhand.navigation", "library"), `"widget":"settings_tools"`)
	work_expect(t, work_event(t, &h, "deckhand.navigation", "tools"), `"tab":"inventory"`)
	work_expect(t, work_event(t, &h, "deckhand.navigation", "jobs"), `"tab":"all_jobs"`)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"all_jobs"}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "job:a") != 0 && work_node(tr, J, "job:b") != 0 && work_node(tr, "deckhand.work", "modes") == 0)
	work_event(t, &h, "job:b", "name")
	work_event(t, &h, "detail", "Note")
	work_expect(t, work_event(t, &h, "details", "edit"), `"action":"job_open","args":{"job":"b","what":"note"}`)
	work_event(t, &h, J, "search", "change", `{"value":"harbor"}`)
	work_expect(t, work_event(t, &h, "details", "edit"), `"action":"job_open","args":{"job":"a","what":"note"}`)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"tools","holder_lost":true}`))
	host_update(&h)
	work_expect(t, work_event(t, &h, "deckhand.work", "recover"), `"action":"holder_recover"`)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"session_project":1}`))
	assert(host_set_view(&h, "workspaces", `{"selected":2,"docks":[{"project":1,"id":"d","name":"Port","resources":[{"alias":"api","method":"clone"}]}]}`))
	assert(host_set_view(&h, "agents", `{"items":[{"session":5,"tab":7,"harness":"pi","state":"working","action_items":[{"id":"q","rev":3,"status":"open","title":"Ship?","context":"Review","mode":"single","free_text":true,"options":[{"label":"Yes"},{"label":"No"}]}],"panels":[{"id":"todos","rows":[{"id":"todo","text":"Test"}]},{"id":"extra","title":"Extra","rows":[{"id":"info","text":"Info"}]},{"id":"crew","rows":[{"id":"a","text":"Alpha"},{"id":"b","text":"Beta"},{"id":"c","text":"Gamma"},{"id":"d","text":"Delta"}]},{"id":"shells","rows":[{"id":"shell","text":"Build"}]}]},{"session":5,"tab":8,"harness":"claude","state":"idle","panels":[{"id":"subagents","rows":[{"id":"task","title":"Plan","chips":["Read","Todos 1/3"]}]}]}]}`))
	host_update(&h)
	I :: "deckhand.inspector"
	for k in ([]string{"folder:api", "section:questions", "q:7:q", "answer", "section:todos", "section:crew", "section:shells", "section:panels", "section:context", "section:notices", "section:usage"}) do testing.expectf(t, work_node(tr, I, k) != 0, "Dry Dock: %s", k)
	work_event(t, &h, "q:7:q", "answer")
	testing.expect(t, work_node(tr, "answer_dialog", "fallback") == 0)
	testing.expect_value(t, work_event(t, &h, "answer_dialog", "choice:2"), "")
	work_expect(t, work_event(t, &h, "answer_dialog", "submit"), `"action":"action_item_answer","args":{"item_id":"q","rev":3,"selected":[1],"tab_id":7}`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":5,"ok":true,"command":"fs_copy"}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "answer_dialog") != 0)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":6,"ok":false,"command":"action_item_answer","error":"The agent changed this question"}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "answer_dialog", "error")].text), "The agent changed this question")
	work_event(t, &h, "answer_dialog", "submit")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":7,"ok":true,"command":"action_item_answer"}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "answer_dialog") == 0)
	testing.expect(t, work_node(tr, "section:crew", "row:d") == 0)
	work_event(t, &h, "section:crew", "view_all")
	testing.expect(t, work_node(tr, "drill", "row:d") != 0)
	work_event(t, &h, "drill", "back")
	work_event(t, &h, "row:shell", "inspect")
	testing.expect(t, work_node(tr, "drill", "row:shell") != 0)
	work_event(t, &h, "drill", "back")
	for id in ([]int{7, 8, 9, 7}) {
		assert(host_set_view(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":%d,"session_project":1}}`, id)))
		host_update(&h)
		testing.expect(t, (work_node(tr, I, "panel:8:subagents") != 0) == (id != 7), "agent panels follow focus, other tabs aggregate")
		testing.expect(t, work_node(tr, I, "q:7:q") != 0, "questions stay visible across tabs")
		if id == 8 do testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "chips", "chip:2")].text), "Todos 1/3")
	}
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"home_open":true,"holder_lost":true}`))
	assert(host_set_view(&h, "atlas", `{"status":{"model":"Sonnet","learning_on":true,"pending_proposals":4}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "address", "title")].text), "Atlas status")
	work_expect(t, work_event(t, &h, "deckhand.work", "recover"), `"action":"holder_recover"`)
	work_expect(t, work_event(t, &h, "atlas_health", "inbox"), `"action":"atlas_tab_inbox"`)
	testing.expect(t, work_node(tr, "deckhand.work", "address") == 0, "Atlas owns the address and back action")
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"session_project":1}`))
	assert(host_set_view(&h, "workspaces", `{"selected":1,"docks":[{"project":1,"id":"d","name":"Port","resources":[{"alias":"api","method":"clone"}]}]}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "folder:api") != 0 && work_node(tr, "q:7:q", "answer") != 0 && work_node(tr, I, "section:usage") != 0)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"session_project":0,"left_tab":"sessions"}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "folder:api") == 0 && work_node(tr, I, "section:todos") != 0)
	renders := host_renders(&h, PROFILE_DESKTOP, I)
	assert(host_set_view(&h, "files", `{"entries":[]}`))
	assert(host_set_view(&h, "workspaces", `{"selected":2}`))
	host_update(&h)
	testing.expect_value(t, host_renders(&h, PROFILE_DESKTOP, I), renders)
	testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
}

@(test)
waveb_work_web :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	delete(h.platform)
	h.platform = strings.clone("web")
	h.view_rev = 1
	for v in FIXTURE_SMALL do assert(host_set_view(&h, v[0], v[1]))
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"session_project":1,"holder_lost":true}`))
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"changes","title":"Changes"}]}`))
	assert(host_set_view(&h, "files", `{"changes":{"selected":7,"files":[{"path":"a","status":"M","staged":true}]}}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, work_node(tr, "deckhand.work", "recover") == 0)
	testing.expect_value(t, work_event(t, &h, "tab_row", "new"), "")
	work_expect(t, work_event(t, &h, "new_menu", "new:pi"), `"action":"new_chat","args":{"project_id":1}`)
	testing.expect_value(t, len(h.effects), 1)
	work_event(t, &h, "commit_bar", "message", "change", `{"value":"Web commit"}`)
	work_expect(t, work_event(t, &h, "commit_bar", "commit"), `"action":"changes_commit"`)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "commit_bar", "message")].text), "")
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"jobs"}`))
	host_update(&h)
	work_event(t, &h, "deckhand.jobs", "new")
	work_event(t, &h, "form", "name", "change", `{"value":"Check"}`)
	work_event(t, &h, "form", "prompt", "change", `{"value":"Review"}`)
	work_expect(t, work_event(t, &h, "form", "create"), `"action":"job_create"`)
	testing.expect(t, work_node(tr, "deckhand.jobs", "form") == 0)
	work_event(t, &h, "deckhand.jobs", "new")
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, "form", "create")].flags)
	work_event(t, &h, "form", "cancel")
	testing.expect(t, work_node(tr, "deckhand.jobs", "form") == 0)
}
