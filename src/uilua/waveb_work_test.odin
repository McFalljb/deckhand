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
	work_event(t, &h, "commit_bar", "message", "change", `{"value":"Ship it"}`)
	work_expect(t, work_event(t, &h, C, "commit"), `"action":"changes_commit","args":{"message":"Ship it","tab_id":7}`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"ok":false,"command":"changes_commit","error":"Hook refused"}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, C, "commit_error")].text), "Hook refused")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "commit_bar", "message")].text), "Ship it")
	work_event(t, &h, C, "commit")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"ok":true,"command":"changes_commit"}}`))
	host_update(&h)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":3,"ok":true,"command":"fs_copy"}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "commit_bar", "message")].text), "")
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, C, "commit")].flags)
	assert(host_set_view(&h, "files", `{"changes":{"selected":9,"files":[{"path":"b.txt","status":"M","staged":true}]}}`))
	host_update(&h)
	work_event(t, &h, "commit_bar", "message", "change", `{"value":"Second checkout"}`)
	work_expect(t, work_event(t, &h, C, "commit"), `"action":"changes_commit","args":{"message":"Second checkout","tab_id":9}`)
	assert(host_set_view(&h, "files", `{"changes":{"selected":7,"files":[]}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "commit_bar", "message")].text), "")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":4,"ok":true,"command":"changes_commit"}}`))
	host_update(&h)
	work_event(t, &h, "commit_bar", "message", "change", `{"value":"Nothing staged"}`)
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, C, "commit")].flags)

	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"holder_lost":true}`))
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"claude","title":"Claude","harness":"claude","model":"opus","hooks_silent":true,"held_texts":{"count":2,"who":"Atlas"},"harness_warnings":["No hooks reported"]}]}`))
	assert(host_set_view(&h, "workspaces", `{"selected":1,"items":[{"id":1,"label":"Harbor","cwd":"/p"}]}`))
	assert(host_set_view(&h, "files", `{"worktrees":[{"path":"/q","branch":"review","dirty":2}]}`))
	host_update(&h)
	W :: "deckhand.work"
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "tab:7", "tip")].text), "Claude Code · model opus")
	work_event(t, &h, "tab_row", "new")
	for pair in ([][2]string{{"new:shell", "New shell tab ⌘T"}, {"atlas", "Toggle Atlas ⌘J"}}) {
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, pair[0], "tip")].text), pair[1])
	}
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
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"files"}`))
	host_update(&h)
	work_event(t, &h, "deckhand.ide", "picker")
	work_expect(t, work_event(t, &h, "checkout_menu", "switch:1"), `"action":"files_set_root","args":{"path":"/q"}`)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"holder_lost":true}`))
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"claude","harness":"codex","title":"Codex","model":"gpt-5.5"}],"claude_reload":{"message":"Settings changed","can":true,"files":["~/CLAUDE.md"]}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "tab:7", "tip")].text), "Codex · model gpt-5.5")
	work_event(t, &h, "claude_reload", "details")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "claude_reload", "file:1")].text), "~/CLAUDE.md")
	work_expect(t, work_event(t, &h, "claude_reload", "restart"), `"action":"claude_restart_changed"`)
	// A shell in front must not hide changed pi tabs, or turn a scoped reload into Reload all.
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"shell"}],"pi_reload":{"message":"pi settings changed","can":true,"details":["~/AGENTS.md"]},"pi_update":{"message":"pi updated","can":true}}`))
	host_update(&h)
	work_event(t, &h, "pi_reload", "details")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "pi_reload", "line:1")].text), "~/AGENTS.md")
	work_expect(t, work_event(t, &h, "pi_reload", "reload"), `"action":"pi_reload_all","args":{"only_changed":true}`)
	work_expect(t, work_event(t, &h, "pi_update", "restart"), `"action":"pi_restart_updated"`)
	work_expect(t, work_event(t, &h, "pi_update", "later"), `"action":"pi_reload_later","args":{"restart":true}`)
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"claude","title":"Claude","status":"exited","pick_model":true}]}`))
	host_update(&h)
	work_expect(t, work_event(t, &h, "tab_tools", "restart_model"), `"action":"claude_restart","args":{"pick_model":true,"tab_id":7}`)
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"pi","title":"pi","status":"exited","exit_message":"pi exited (code 1)","pick_model":true}]}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "tab:7", "tip")].text), "pi exited (code 1)")
	work_expect(t, work_event(t, &h, "tab_tools", "restart_model"), `"action":"pi_restart","args":{"pick_model":true,"tab_id":7}`)

	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"/p","terminal_here":true,"entries":[{"path":"/p/a.txt","rel":"a.txt","name":"a.txt"}],"show_ignored":false,"outline_symbols":[{"name":"Ship","line":12,"depth":1,"kind":"proc"}],"search_results":[{"path":"/p/a.txt","line":9,"text":"the search hit"}]}`))
	assert(host_set_view(&h, "docs", `{"items":[{"session":5,"tab":7,"kind":"editor","name":"a.txt","doc":8}]}`))
	host_update(&h)
	I :: "deckhand.ide"
	work_expect(t, work_event(t, &h, I, "changes"), `"action":"changes_open","args":{"path":"/p","session":5}`)
	testing.expect_value(t, len(h.effects), 1)
	work_expect(t, work_event(t, &h, W, "recover"), `"action":"holder_recover"`)
	work_event(t, &h, "doc_bar", "outline", "toggle")
	work_expect(t, uiir.str_get(tr, tr.nodes[work_node(tr, I, "symbol:1")].sem.label), "Ship")
	testing.expect(t, work_node(tr, "deckhand.inspector", "outline") == 0, "exactly one Outline")
	work_expect(t, work_event(t, &h, "outline", "goto"), `"action":"goto_symbol"`)
	testing.expect(t, strings.contains(uiir.str_get(tr, tr.nodes[work_node(tr, "outline", "goto")].sem.label), "⇧⌘O"))
	work_expect(t, work_event(t, &h, I, "symbol:1"), `"action":"goto","args":{"line":12,"tab_id":7}`)
	work_expect(t, work_event(t, &h, I, "show_ignored", "toggle"), `"action":"set_files_hide_ignored","args":{"hide":false}`)
	work_event(t, &h, I, "path:a.txt", "context")
	for k in ([]string{"open", "side", "new_file", "new_folder", "paste", "paths", "relative", "terminal", "rename", "duplicate", "reveal", "trash"}) do testing.expect(t, work_node(tr, "file_menu", k) != 0, k)
	testing.expect(t, work_node(tr, "file_menu", "markdown") == 0)
	work_expect(t, work_event(t, &h, "file_menu", "paths"), `"action":"explorer_copy_paths","args":{"paths":["/p/a.txt"],"relative":false}`)
	testing.expect(t, work_node(tr, I, "file_menu") == 0)
	work_event(t, &h, I, "path:a.txt", "context")
	work_expect(t, work_event(t, &h, "file_menu", "side"), `"action":"explorer_open_side","args":{"path":"/p/a.txt"}`)
	work_event(t, &h, I, "path:a.txt", "context")
	work_expect(t, work_event(t, &h, I, "duplicate"), `"action":"fs_copy","args":{"from":"/p/a.txt","to":"/p/a.txt","unique":true}`)
	work_event(t, &h, I, "path:a.txt", "context")
	work_expect(t, work_event(t, &h, I, "reveal"), `"action":"reveal_in_finder","args":{"path":"/p/a.txt"}`)
	work_event(t, &h, I, "path:a.txt", "context")
	work_event(t, &h, I, "copy")
	work_expect(t, work_event(t, &h, I, "paste"), `"action":"fs_copy","args":{"from":"/p/a.txt","to":"/p/a.txt","unique":true}`)
	work_event(t, &h, I, "path:a.txt", "context")
	testing.expect_value(t, work_event(t, &h, I, "trash"), "")
	testing.expect_value(t, work_event(t, &h, I, "cancel_trash"), "")
	testing.expect(t, work_node(tr, I, "confirm_trash") == 0)
	work_event(t, &h, I, "trash")
	work_expect(t, work_event(t, &h, I, "confirm_trash"), `"action":"delete_path","args":{"path":"/p/a.txt","undoable":true}`)
	assert(host_set_view(&h, "window", `{"explorer_undo":3,"last_result":{"seq":5,"ok":true,"command":"delete_path","data":{"restore":[{"path":"/p/a.txt","id":"r"}]}}}`))
	host_update(&h)
	work_expect(t, work_event(t, &h, I, "undo_batch"), `"action":"explorer_undo","args":{"serial":3}`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":6,"ok":true,"command":"fs_copy"}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "undo") == 0, "no second restore from a stale single-item reply")
	work_expect(t, work_event(t, &h, I, "project_search"), `"action":"search_project"`)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"focus_widget":"project_search"}`))
	host_update(&h)
	S :: "deckhand.project_search"
	testing.expect(t, work_node(tr, S, "close") == 0, "only the renderer provides Close")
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
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"files"}`))
	host_update(&h)
	work_event(t, &h, "deckhand.ide", "picker")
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
	// A legacy index carries descendants but no expansion flags.
	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"/p","entries":[{"path":"/p/src","rel":"src","name":"src","dir":true},{"path":"/p/src/a","rel":"src/a","name":"a"}]}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "path:src/a") == 0, "the index is not a list of open folders")
	work_expect(t, work_event(t, &h, I, "dir:src"), `"action":"files_expand","args":{"expanded":true,"path":"/p/src"}`)
	// The live tree, unlike the palette's index, includes collapsed empty folders
	// and paths outside the first breadth-first page.
	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"/p","entries":[],"visible":[{"path":"/p/empty","rel":"empty","name":"empty","dir":true,"expanded":false}],"page":0,"pages":2}`))
	host_update(&h)
	if !testing.expect(t, work_node(tr, I, "dir:empty") != 0, "Explorer lost a folder outside the palette index") do return
	work_expect(t, work_event(t, &h, I, "dir:empty"), `"action":"files_expand","args":{"expanded":true,"path":"/p/empty"}`)
	work_expect(t, work_event(t, &h, I, "next_page"), `"action":"explorer_page","args":{"page":1}`)
	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"/p","visible":[{"path":"/p/a","name":"a","preview_tab":42},{"path":"/p/src/a","rel":"src/a","name":"a"}]}`))
	host_update(&h)
	work_expect(t, work_event(t, &h, I, "path:a", "double_click", `{"tab_id":99}`), `"action":"keep_tab","args":{"tab_id":42}`)
	work_expect(t, work_event(t, &h, I, "path:src/a", "double_click"), `"action":"open_file","args":{"path":"/p/src/a"}`)
	work_event(t, &h, I, "path:a", "context")
	testing.expect(t, work_node(tr, "file_menu", "terminal") == 0, "no terminal outside the session checkout")
	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"/p","terminal_here":true,"entries":[{"path":"/p/src","rel":"src","name":"src","dir":true,"expanded":true},{"path":"/p/src/lib","rel":"src/lib","name":"lib","dir":true},{"path":"/p/src/a","rel":"src/a","name":"a"},{"path":"/p/docs","rel":"docs","name":"docs","dir":true,"expanded":true},{"path":"/p/docs/b","rel":"docs/b","name":"b"},{"path":"/p/a","rel":"a","name":"a"}]}`))
	host_update(&h)
	work_expect(t, work_event(t, &h, I, "dir:src"), `"action":"files_expand","args":{"expanded":false,"path":"/p/src"}`)
	work_event(t, &h, "file_ops", "new_file")
	work_event(t, &h, "file_form", "file_name", "change", `{"value":"x"}`)
	testing.expect(t, work_node(tr, "file_form", "file_label") != 0, "visible name label")
	work_expect(t, work_event(t, &h, "file_form", "file_go"), `"action":"create_file","args":{"path":"/p/src/x"}`)
	work_event(t, &h, I, "path:docs/b", "context")
	work_event(t, &h, "file_menu", "new_folder")
	work_event(t, &h, "file_form", "file_name", "change", `{"value":"sub"}`)
	work_expect(t, work_event(t, &h, "file_form", "file_go"), `"action":"create_dir","args":{"path":"/p/docs/sub"}`)
	work_event(t, &h, I, "dir:src", "context")
	work_expect(t, work_event(t, &h, "file_menu", "terminal"), `"action":"explorer_open_terminal","args":{"path":"/p/src"}`)
	// A range follows the displayed rows. Command toggles independently; neither
	// modifier opens a file, and context on a member preserves the whole set.
	work_event(t, &h, I, "path:a")
	testing.expect_value(t, work_event(t, &h, I, "path:src/a", "toggle", `{"path":"/outside/a"}`), "")
	if !testing.expect(t, work_node(tr, I, "multi") != 0, "Command-click adds to the selection") do return
	for key in ([]string{"path:a", "path:src/a"}) do testing.expect(t, .Selected in tr.nodes[work_node(tr, I, key)].flags)
	testing.expect(t, .Selected not_in tr.nodes[work_node(tr, I, "path:docs/b")].flags)
	work_event(t, &h, I, "path:src/a", "toggle")
	testing.expect(t, work_node(tr, I, "multi") == 0 && .Selected in tr.nodes[work_node(tr, I, "path:a")].flags)
	testing.expect_value(t, work_event(t, &h, I, "path:docs/b", "select"), "")
	work_event(t, &h, I, "path:a", "context")
	for key in ([]string{"trash", "cut", "copy", "duplicate", "paths", "relative"}) do testing.expect(t, work_node(tr, "multi_menu", key) != 0, key)
	work_event(t, &h, I, "multi_menu", "toggle")
	testing.expect(t, work_node(tr, I, "multi_menu") == 0)
	work_expect(t, work_event(t, &h, "multi", "trash", "press", `{"paths":["/outside"]}`), `"action":"delete_path","args":{"paths":["/p/docs/b","/p/a"],"undoable":true}`)
	testing.expect_value(t, len(h.effects), 1)
	assert(host_set_view(&h, "window", `{"explorer_undo":12}`))
	host_update(&h)
	work_expect(t, work_event(t, &h, "file_ops", "undo_batch", "press", `{"serial":99,"id":"outside"}`), `"action":"explorer_undo","args":{"serial":12}`)
	assert(host_set_view(&h, "window", `{}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "undo_batch") == 0)
	work_event(t, &h, I, "path:a")
	work_event(t, &h, I, "path:src/a", "select")
	work_event(t, &h, I, "path:docs/b", "context")
	work_expect(t, work_event(t, &h, "multi_menu", "copy"), `"action":"explorer_copy_paths"`)
	work_event(t, &h, I, "dir:src", "context")
	work_expect(t, work_event(t, &h, I, "paste"), `"action":"explorer_copy","args":{"dir":"/p/src","paths":["/p/src/a","/p/docs","/p/docs/b","/p/a"]}`)
	work_event(t, &h, I, "path:a")
	work_event(t, &h, I, "path:src/a", "toggle")
	work_event(t, &h, I, "path:a", "context")
	work_expect(t, work_event(t, &h, "multi_menu", "duplicate"), `"action":"explorer_copy","args":{"paths":["/p/src/a","/p/a"]}`)
	work_event(t, &h, I, "path:a", "context")
	testing.expect_value(t, work_event(t, &h, "multi_menu", "cut"), "")
	work_event(t, &h, I, "dir:docs", "context")
	work_expect(t, work_event(t, &h, I, "paste"), `"action":"explorer_move","args":{"dir":"/p/docs","paths":["/p/src/a","/p/a"]}`)
	work_event(t, &h, I, "path:a")
	work_event(t, &h, I, "path:docs/b", "toggle")
	work_event(t, &h, I, "path:src/a", "context")
	testing.expect(t, work_node(tr, I, "multi_menu") == 0 && work_node(tr, I, "file_menu") != 0 && work_node(tr, I, "file_name") == 0, "outside the selection: single file menu")
	work_event(t, &h, I, "path:a")
	work_event(t, &h, I, "path:docs/b", "toggle")
	work_event(t, &h, I, "filter", "change", `{"value":"docs/b"}`)
	testing.expect(t, work_node(tr, I, "multi") == 0, "hidden rows must not be trashed")
	work_event(t, &h, I, "filter", "change", `{"value":""}`)
	for alt in ([]bool{false, true}) {
		work_event(t, &h, I, "path:a")
		work_event(t, &h, I, "path:docs/b", "toggle")
		testing.expect_value(t, work_event(t, &h, I, "dir:src/lib", "drop", local_drop = fmt.tprintf(`{{"alt":%v,"row":{{"root":"/p","path":"/p/a"}}}}`, alt)), "")
		testing.expect(t, (work_node(tr, I, "confirm_move") == 0) == alt, "Option only offers copy")
		e := work_event(t, &h, I, alt ? "confirm_copy" : "confirm_move")
		work_expect(t, e, alt ? `"action":"explorer_copy"` : `"action":"explorer_move"`)
		work_expect(t, e, `"args":{"dir":"/p/src/lib","paths":["/p/docs/b","/p/a"]}`)
	}
	for key in ([]string{"path:docs/b", "project_root"}) {
		testing.expect_value(t, work_event(t, &h, I, key, "drop", local_drop = `{"files":["/outside/a","/outside/b"]}`), "")
		testing.expect(t, work_node(tr, I, "confirm_move") == 0)
		e := work_event(t, &h, I, "confirm_copy")
		work_expect(t, e, `"action":"explorer_import"`)
		work_expect(t, e, key == "project_root" ? `"dir":"/p"` : `"dir":"/p/docs"`)
		work_expect(t, e, `"paths":["/outside/a","/outside/b"]`)
	}
	work_expect(t, work_event(t, &h, I, "drop_open", "drop", local_drop = `{"file":"/p/a"}`), `"action":"drop_open","args":{"path":"/p/a"}`)
	// External paths never arrive in client args. A local drop is a proposal, not a copy or move.
	finder := `{"file":"/outside/a"}`
	row := `{"row":{"root":"/p","path":"/p/src/a"}}`
	host_effects_clear(&h)
	accepted, _ := host_event(&h, PROFILE_DESKTOP, tr.nodes[work_node(tr, I, "dir:docs")].id, "drop", finder, tr.generation)
	testing.expect(t, !accepted && len(h.effects) == 0, "a client cannot forge a Finder path")
	testing.expect(t, work_node(tr, I, "confirm_copy") == 0)
	testing.expect_value(t, work_event(t, &h, I, "dir:docs", "drop", local_drop = finder), "")
	testing.expect(t, work_node(tr, I, "confirm_move") == 0)
	testing.expect_value(t, work_event(t, &h, I, "cancel_drop"), "")
	testing.expect(t, work_node(tr, I, "confirm_copy") == 0)
	work_event(t, &h, I, "dir:docs", "drop", local_drop = finder)
	work_expect(t, work_event(t, &h, I, "confirm_copy"), `"action":"fs_copy","args":{"from":"/outside/a","to":"/p/docs/a","unique":true}`)
	work_expect(t, work_event(t, &h, I, "drop_open", "drop", local_drop = row), `"action":"drop_open","args":{"path":"/p/src/a"}`)
	testing.expect_value(t, work_event(t, &h, I, "dir:src", "drop", local_drop = row), "")
	testing.expect(t, work_node(tr, I, "confirm_move") == 0, "already in src")
	work_event(t, &h, I, "cancel_drop")
	accepted, _ = host_event(&h, PROFILE_DESKTOP, tr.nodes[work_node(tr, I, "drop_open")].id, "drop", row, tr.generation)
	testing.expect(t, !accepted && len(h.effects) == 0, "a client cannot forge a row")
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
	name := tr.nodes[work_node(tr, "selected", "name")]
	testing.expect(t, .Elide_Middle in name.flags && uiir.str_get(tr, name.text) == "src/a", "selection keeps both path ends and the full accessible name")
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

	// A full page still fits the host with all row gestures present.
	page := strings.builder_make(context.temp_allocator)
	strings.write_string(&page, `{"left_tab":"files","root":"/p","visible":[`)
	for i in 0 ..< 500 {
		if i > 0 do strings.write_byte(&page, ',')
		fmt.sbprintf(&page, `{{"path":"/p/huge/f%d.txt","rel":"huge/f%d.txt","name":"f%d.txt"}}`, i, i, i)
	}
	strings.write_string(&page, `]}`)
	assert(host_set_view(&h, "files", strings.to_string(page)))
	host_update(&h)
	work_event(t, &h, I, "path:huge/f0.txt")
	work_event(t, &h, I, "path:huge/f499.txt", "select")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "multi", "count")].text), "500 selected")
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
	assert(host_set_view(&h, "jobs", `{"items":[{"id":"a","name":"Review","owner_kind":"project","owner_project":1,"owner":"Harbor","schedule":"manual","running":true,"enabled":true},{"id":"b","name":"Docs","owner_kind":"atlas","schedule":"manual","enabled":true,"last_status":"timeout"},{"id":"c","name":"Sweep","owner_kind":"other","owner":"Other","folder":"/src","schedule":"manual","last_status":"failed","last_headline":"stopped by the user"}]}`))
	assert(host_set_view(&h, "workspaces", `{"selected":1,"items":[{"id":1,"label":"Harbor"}]}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	J :: "deckhand.jobs"
	testing.expect(t, work_node(tr, "deckhand.inspector", "delete_help") != 0, "running job explains disabled deletion")
	work_expect(t, work_event(t, &h, "deckhand.work", "recover"), `"action":"holder_recover"`)
	work_event(t, &h, "scope", "all")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "job:c", "schedule")].text), "Manual")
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
	testing.expect(t, .No_Dismiss in tr.nodes[work_node(tr, J, "form")].flags, "protect job drafts")
	testing.expect(t, work_node(tr, "form", "dialog_close") != 0, "explicit Cancel via × despite guarded outside click")
	work_expect(t, work_event(t, &h, "form", "name", "change", `{"value":"Check"}`), `"intent":"validate"`)
	testing.expect(t, work_node(tr, "form", "schedule") == 0, "cron starts collapsed")
	work_event(t, &h, "form", "custom")
	work_event(t, &h, "form", "schedule:Every N hours")
	work_event(t, &h, "form", "every_n", "change", `{"value":"3"}`)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "schedule")].text), "every 3h")
	work_event(t, &h, "form", "schedule:Weekdays")
	work_event(t, &h, "form", "at", "change", `{"value":"08:35"}`)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "schedule")].text), "35 8 * * 1-5")
	work_event(t, &h, "form", "schedule", "change", `{"value":"every 30m"}`)
	work_event(t, &h, "form", "prompt", "change", `{"value":"Review changes"}`)
	work_event(t, &h, "form", "add_step") // one Add step menu holds the step kinds
	for k in ([]string{"model", "add:script", "add:follow-up", "add:handoff", "access", "notify", "advanced", "preview_note"}) {
		testing.expectf(t, work_node(tr, "form", k) != 0, "Job form: %s", k)
	}
	assert(host_set_view(&h, "settings", `{"choices":{"models":[{"id":"foo/bar"},{"id":"local/dev"}]}}`))
	host_update(&h)
	work_event(t, &h, "picker:model", "pick")
	work_event(t, &h, "picker:model", "query", "change", `{"value":"fbr"}`)
	testing.expect(t, work_node(tr, "models", "model:1") != 0 && work_node(tr, "models", "model:2") == 0, "fuzzy model filter")
	work_event(t, &h, "picker:model", "query", "change", `{"value":"other/custom"}`)
	work_event(t, &h, "models", "custom")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "picker:model", "model")].text), "other/custom")
	work_event(t, &h, "form", "folder", "change", `{"value":"/src"}`)
	assert(host_set_view(&h, "workspaces", `{"selected":1,"items":[{"id":1,"label":"~/work/Harbor"},{"id":2,"label":"~/other/Harbor"}]}`))
	host_update(&h)
	work_event(t, &h, "select:owner", "pick")
	one, two := work_node(tr, "form", "for:1"), work_node(tr, "form", "for:2")
	testing.expect(t, one != 0 && two != 0 && uiir.str_get(tr, tr.nodes[one].sem.label) != uiir.str_get(tr, tr.nodes[two].sem.label), "owner choices distinguish same-named folders")
	work_event(t, &h, "form", "for:1")
	sent := work_event(t, &h, "form", "create")
	for part in ([]string{`"action":"job_form_save"`, `"folder":"/src"`, `"name":"Check"`, `"project_id":1`, `"text":"Review changes"`, `"schedule":"every 30m"`, `"save_serial":1`}) do work_expect(t, sent, part)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"ok":true,"command":"fs_copy"}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "name")].text), "Check")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"save_serial":1,"ok":false,"command":"job_form_save","error":"Invalid schedule"}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "form") != 0, "keep the draft on refusal")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "error")].text), "Invalid schedule")
	work_event(t, &h, "form", "create")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":3,"save_serial":3,"ok":true,"command":"job_form_save","data":{"path":"/notes/check.md"}}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "form") == 0, "close after creation")
	work_expect(t, work_event(t, &h, "job_details", "edit"), `"action":"job_form_load","args":{"job":"a","raw":true}`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":4,"ok":true,"command":"changes_commit"}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "form") == 0, "an unrelated reply cannot resurrect a submitted draft")
	assert(host_reload(&h, &pkg))
	testing.expect(t, work_node(tr, J, "form") == 0, "a reload cannot offer Create again after success")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":5,"command":"job_form_load","ok":false,"error":"Malformed"}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "form") == 0 && work_node(tr, J, "create") == 0, "a later load refusal cannot resubmit the saved job")
	// A Mac edit must start from the complete revision, not a shortened list prompt.
	work_expect(t, work_event(t, &h, "job_details", "edit_form"), `"action":"job_form_load","args":{"job":"a"}`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":6,"ok":true,"command":"job_form_load","data":{"job":"a","based_on":"abc","form":{"name":"Review","folder":"~/src/repo","schedule":"manual","model":"foo/bar:high","max_turns":"10","access":"read","notify":"always","n_steps":1,"steps":[{"kind":1,"name":"one","text":"Read it","from":1},{"kind":0}]}}}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "max_turns")].text), "10")
	for k in ([]string{"history", "edit_note", "hint"}) do testing.expectf(t, work_node(tr, "form", k) != 0, "restored job feature: %s", k)
	testing.expect(t, work_node(tr, "form", "open_editor") == 0, "editing stays inside the job sheet")
	work_event(t, &h, "select:owner", "pick")
	work_event(t, &h, "form", "for:atlas")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "folder")].text), "~/src/repo")
	work_event(t, &h, "form", "add_step")
	work_event(t, &h, "form", "add:follow-up")
	work_event(t, &h, "step:2", "text", "change", `{"value":"Summarize"}`)
	work_event(t, &h, "form", "notify:Never")
	edited := work_event(t, &h, "form", "create")
	for part in ([]string{`"action":"job_form_save"`, `"job":"a"`, `"based_on":"abc"`, `"folder":"~/src/repo"`, `"notify":"never"`, `"text":"Summarize"`, `"from":1`, `"kind":2`}) do work_expect(t, edited, part)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":7,"save_serial":7,"ok":false,"command":"job_form_save","error":"The job note changed on disk"}}`))
	host_update(&h)
	assert(host_reload(&h, &pkg))
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "step:2", "text")].text), "Summarize")
	work_event(t, &h, "form", "reload")
	work_event(t, &h, "form", "keep")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "folder")].text), "~/src/repo")
	work_event(t, &h, "form", "reload")
	work_expect(t, work_event(t, &h, "form", "discard"), `"action":"job_form_load","args":{"job":"a"}`)
	work_event(t, &h, "form", "cancel")
	testing.expect(t, work_node(tr, "form", "discard") != 0, "edited form asks before discard")
	if work_node(tr, "form", "discard") != 0 do work_event(t, &h, "form", "discard")
	for tab in ([]string{"sessions", "jobs"}) {
		assert(host_set_view(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":7,"left_tab":"%s"}}`, tab)))
		host_update(&h)
	}
	testing.expect(t, work_node(tr, J, "form") == 0, "cancelled edit stays closed on remount")
	assert(host_reload(&h, &pkg))
	testing.expect(t, work_node(tr, J, "form") == 0, "cancelled edit stays closed on reload")
	// The same result number after a cold start is a new edit, not a replay.
	assert(host_set_view(&h, "window", `{"boot":"second","last_result":{"seq":6,"command":"job_form_load","ok":true,"data":{"job":"a","form":{"name":"Fresh","schedule":"manual","steps":[{"kind":1,"text":"Review"}]}}}}`))
	assert(host_reload(&h, &pkg))
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "name")].text), "Fresh")
	work_event(t, &h, "form", "cancel")
	assert(host_set_view(&h, "window", `{"request":{"id":"job_new","serial":10}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "form") != 0, "palette opens a fresh form")
	work_event(t, &h, "form", "cancel")
	assert(host_reload(&h, &pkg))
	testing.expect(t, work_node(tr, J, "form") == 0, "palette request consumed across reload")
	for i in 0 ..< 2 {
		assert(host_set_view(&h, "status", `{"left_tab":"jobs","focus_widget":"jobs","focus_target":"new"}`))
		host_update(&h)
		if testing.expect(t, work_node(tr, J, "form") != 0, "shared New job starts a draft") {
			work_event(t, &h, "form", "name", "change", `{"value":"Keep me"}`)
			assert(host_set_view(&h, "status", `{"left_tab":"jobs","focus_widget":"jobs","focus_target":"new","current_session":5}`))
			host_update(&h)
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "name")].text), "Keep me")
			work_event(t, &h, "form", "cancel")
			work_expect(t, work_event(t, &h, "form", "discard"), `"widget":""`)
		}
		assert(host_set_view(&h, "status", `{"left_tab":"jobs"}`))
		host_update(&h)
		testing.expect(t, work_node(tr, J, "form") == 0, "old native request stays consumed")
	}
	// A different launch can reuse an already consumed serial.
	assert(host_set_view(&h, "window", `{"boot":"different","request":{"id":"job_new","serial":10}}`))
	assert(host_reload(&h, &pkg))
	testing.expect(t, work_node(tr, J, "form") != 0, "new launch consumes its first palette request")
	if work_node(tr, "form", "cancel") != 0 do work_event(t, &h, "form", "cancel")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":11,"command":"job_form_new","ok":true,"data":{"for_project":"atlas","folder":"~/Notes/atlas"}}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "folder")].text), "~/Notes/atlas")
	work_expect(t, work_event(t, &h, "form", "edit_note"), `"as_note":true`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":12,"command":"job_form_preview","ok":true,"data":{"note":"# A"}}}`))
	host_update(&h)
	work_event(t, &h, "form", "source", "change", `{"value":"# B"}`)
	work_expect(t, work_event(t, &h, "form", "edit_note"), `"note":"# B"`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":13,"command":"job_form_parse","ok":true,"data":{"form":{"name":"B","schedule":"manual","steps":[{"kind":1,"text":"go"}]}}}}`))
	host_update(&h)
	work_expect(t, work_event(t, &h, "form", "create"), `"base_note":"# B"`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":14,"command":"job_form_close","ok":true,"data":{}}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "form") == 0)
	// The three Bridge destinations used to reopen project modes. Follow the
	// global page with the inspector closed. Selection never changes desk layout.
	testing.expect_value(t, work_node(tr, "deckhand.navigation", "library"), 0)
	testing.expect_value(t, work_node(tr, "deckhand.navigation", "tools"), 0)
	work_expect(t, work_event(t, &h, "deckhand.navigation", "jobs"), `"tab":"all_jobs"`)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"all_jobs","right_open":false}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "job:a") != 0 && work_node(tr, J, "job:b") != 0 && work_node(tr, "deckhand.work", "modes") == 0)
	work_event(t, &h, "job:b", "name")
	testing.expect(t, len(h.effects) == 0, "selecting a job stays on the page")
	// Edit (the header), Edit note (Note tab), and the ⋯ menu's Edit as note all stay inline on the Jobs page.
	work_expect(t, work_event(t, &h, "details", "edit_form"), `"action":"job_form_load","args":{"job":"b"}`)
	work_event(t, &h, "details", "more")
	work_expect(t, work_event(t, &h, "job_menu", "edit"), `"action":"job_form_load","args":{"job":"b","raw":true}`)
	work_event(t, &h, "detail", "Note")
	work_expect(t, work_event(t, &h, "details", "edit"), `"action":"job_form_load","args":{"job":"b"}`)
	work_event(t, &h, J, "search", "change", `{"value":"harbor"}`)
	work_expect(t, work_event(t, &h, "details", "edit"), `"action":"job_form_load","args":{"job":"a"}`)
	work_event(t, &h, J, "search", "change", `{"value":"no matching owner"}`)
	testing.expect(t, work_node(tr, J, "edit_form") == 0 && work_node(tr, J, "run") == 0 && work_node(tr, J, "stop") == 0, "no actions for filtered-out jobs")
	work_event(t, &h, J, "clear")
	work_event(t, &h, "activity", "running")
	testing.expect(t, work_node(tr, J, "job:a") != 0 && work_node(tr, J, "job:b") == 0, "show only running jobs")
	work_event(t, &h, "activity", "attention")
	testing.expect(t, work_node(tr, J, "job:b") != 0 && work_node(tr, J, "job:c") == 0, "include a timeout but not a user stop")
	work_event(t, &h, "activity", "all")
	work_event(t, &h, "find", "owners")
	work_event(t, &h, "scope", "projects")
	work_expect(t, work_event(t, &h, "details", "stop"), `"action":"job_stop","args":{"job":"a"}`)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"tools","holder_lost":true}`))
	host_update(&h)
	work_expect(t, work_event(t, &h, "deckhand.work", "recover"), `"action":"holder_recover"`)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"session_project":1}`))
	assert(host_set_view(&h, "workspaces", `{"selected":2,"docks":[{"project":1,"id":"d","name":"Port","resources":[{"alias":"api","method":"clone"}]}]}`))
	assert(host_set_view(&h, "agents", `{"items":[{"session":5,"tab":7,"harness":"pi","state":"working","action_items":[{"id":"q","rev":3,"status":"open","title":"Ship?","context":"Review","mode":"single","free_text":true,"options":[{"label":"Yes"},{"label":"No"}]}],"panels":[{"id":"todos","rows":[{"id":"todo","text":"Test"}]},{"id":"extra","title":"Extra","rows":[{"id":"info","text":"Info"}]},{"id":"crew","rows":[{"id":"a","text":"Alpha"},{"id":"b","text":"Beta"},{"id":"c","text":"Gamma"},{"id":"d","text":"Delta"}]},{"id":"shells","rows":[{"id":"shell","text":"Build"}]}]},{"session":5,"tab":8,"harness":"claude","state":"idle","panels":[{"id":"subagents","rows":[` +
		`{"id":"task","title":"Plan","text":"● Plan · 42s · Read","subtitle":"Find the bug","badge":"Running","chips":["sonnet","Read","Todos 1/3"],"actions":[{"id":"open","label":"Open transcript"}]},` +
		`{"id":"","text":"▸ Read files","indent":1}]}]}]}`))
	host_update(&h)
	I :: "deckhand.inspector"
	for k in ([]string{"folder:api", "section:questions", "q:7:q", "answer", "section:todos", "section:crew", "section:shells", "section:panels"}) do testing.expectf(t, work_node(tr, I, k) != 0, "Dry Dock: %s", k)
	work_event(t, &h, "q:7:q", "answer")
	testing.expect(t, work_node(tr, "answer_dialog", "fallback") == 0)
	edge := tr.nodes[work_node(tr, I, "q:7:q")].style.border
	testing.expect(t, edge > 0 && uiir.str_get(tr, tr.theme.tokens[int(edge)-1].name) == "question", "questions are not waits")
	submit := tr.nodes[work_node(tr, "answer_dialog", "submit")]
	testing.expect(t, .Disabled in submit.flags, "No selection: Submit is disabled")
	testing.expect_value(t, work_event(t, &h, "answer_dialog", "choice:2"), "")
	work_expect(t, work_event(t, &h, "answer_dialog", "submit"), `"action":"action_item_answer","args":{"item_id":"q","rev":3,"selected":[1],"tab_id":7}`)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":15,"ok":true,"command":"fs_copy"}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "answer_dialog") != 0)
	assert(host_set_view(&h, "window", `{"last_result":{"seq":16,"ok":false,"command":"action_item_answer","error":"The agent changed this question"}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "answer_dialog", "error")].text), "The agent changed this question")
	work_event(t, &h, "answer_dialog", "submit")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":17,"ok":true,"command":"action_item_answer"}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "answer_dialog") == 0)
	assert(host_set_view(&h, "window", `{"request":{"id":"answer_action_item","serial":11,"tab":7,"target":5}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "answer_dialog") != 0, "palette opens the first question")
	work_event(t, &h, "answer_dialog", "response", "change", `{"value":"Keep me"}`)
	work_event(t, &h, "answer_dialog", "cancel")
	testing.expect(t, work_node(tr, I, "answer_dialog") == 0, "palette request consumed once")
	work_event(t, &h, "q:7:q", "answer")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "answer_dialog", "response")].text), "Keep me")
	work_event(t, &h, I, "answer_dialog", "toggle")
	work_event(t, &h, "q:7:q", "answer")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "answer_dialog", "response")].text), "Keep me")
	work_event(t, &h, "answer_dialog", "cancel")
	for on in ([]bool{false, true}) {
		assert(host_set_view(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":7,"right_open":%v}}`, on)))
		host_update(&h)
	}
	testing.expect(t, work_node(tr, I, "answer_dialog") == 0, "answer stays closed across remount")
	assert(host_reload(&h, &pkg))
	testing.expect(t, work_node(tr, I, "answer_dialog") == 0, "answer stays closed across reload")
	assert(host_set_view(&h, "window", `{"boot":"again","request":{"id":"answer_action_item","serial":11,"tab":7,"target":5}}`))
	assert(host_reload(&h, &pkg))
	testing.expect(t, work_node(tr, I, "answer_dialog") != 0, "new launch reuses answer serial")
	if work_node(tr, "answer_dialog", "cancel") != 0 do work_event(t, &h, "answer_dialog", "cancel")
	testing.expect(t, work_node(tr, "section:crew", "row:d") == 0)
	work_event(t, &h, "section:crew", "view_all")
	testing.expect(t, work_node(tr, "drill", "row:d") != 0)
	work_event(t, &h, "drill", "back")
	// A background shell opens its details; Esc (the dialog's toggle) puts them away.
	work_event(t, &h, "row:shell", "inspect")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "shell_dialog", "command")].text), "Build")
	work_event(t, &h, I, "shell_dialog", "toggle")
	testing.expect(t, work_node(tr, I, "shell_dialog") == 0, "Esc closes the shell's details")
	for id in ([]int{7, 8, 9, 7}) {
		assert(host_set_view(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":%d,"session_project":1,"allowed":{{"panel.action":true}}}}`, id)))
		host_update(&h)
		testing.expect(t, (work_node(tr, I, "panel:8:subagents") != 0) == (id != 7), "agent panels follow focus, other tabs aggregate")
		testing.expect(t, work_node(tr, I, "q:7:q") != 0, "questions stay visible across tabs")
		if id == 8 {
			// Claude Code's card: model and todos at a glance; its details read every chip and
			// its own todo lines, and offer the menu's Open transcript as the same panel.action.
			testing.expect(t, strings.contains(uiir.str_get(tr, tr.nodes[work_node(tr, "row:task", "meta")].text), "sonnet"), "the model on the card")
			work_event(t, &h, "row:task", "more")
			OPEN :: `"action":"panel.action","args":{"action":"open","panel":"subagents","row":"task","tab_id":8}`
			work_expect(t, work_event(t, &h, "row:task", "act:open"), OPEN)
			work_event(t, &h, "row:task", "inspect")
			for f in ([][2]string{{"model", "sonnet"}, {"tool", "Read"}, {"todo:1", "▸ Read files"}}) {
				n := work_node(tr, "crew_dialog", f[0])
				text := n == 0 ? "" : uiir.str_get(tr, tr.nodes[n].text)
				for m in tr.nodes do if n != 0 && m.parent == n && uiir.str_get(tr, m.key) == "value" do text = uiir.str_get(tr, m.text)
				testing.expectf(t, text == f[1], "details %s: %q", f[0], text)
			}
			work_expect(t, work_event(t, &h, "crew_dialog", "act:open"), OPEN)
			testing.expect(t, work_node(tr, I, "crew_dialog") == 0, "an action puts the details away")
		}
	}
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"home_open":true,"holder_lost":true}`))
	assert(host_set_view(&h, "atlas", `{"status":{"model":"Sonnet","pending_proposals":4}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "address", "title")].text), "Atlas status")
	work_expect(t, work_event(t, &h, "deckhand.work", "recover"), `"action":"holder_recover"`)
	testing.expect(t, work_node(tr, I, "atlas_health") == 0, "the starting model is not live session status")
	testing.expect(t, work_node(tr, "deckhand.work", "address") == 0, "Atlas owns the address and back action")
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"session_project":1}`))
	assert(host_set_view(&h, "workspaces", `{"selected":1,"docks":[{"project":1,"id":"d","name":"Port","resources":[{"alias":"api","method":"clone"}]}]}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "folder:api") != 0 && work_node(tr, "q:7:q", "answer") != 0)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"session_project":0,"left_tab":"sessions"}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "folder:api") == 0 && work_node(tr, I, "section:todos") != 0)
	renders := host_renders(&h, PROFILE_DESKTOP, I)
	assert(host_set_view(&h, "files", `{"entries":[]}`))
	assert(host_set_view(&h, "workspaces", `{"selected":2}`))
	host_update(&h)
	testing.expect_value(t, host_renders(&h, PROFILE_DESKTOP, I), renders)
	assert(host_set_view(&h, "window", `{"queued_answers":{"7:q:4":{"text":"Later","selected":[1]}}}`))
	assert(host_set_view(&h, "agents", `{"items":[{"session":5,"tab":7,"harness":"pi","state":"working","action_items":[{"id":"q","rev":4,"status":"answered_pending","title":"Ship?","mode":"multi","free_text":true,"options":[{"label":"Yes"},{"label":"No"}]}]}]}`))
	host_update(&h)
	work_event(t, &h, "q:7:q", "answer")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "answer_dialog", "response")].text), "Later")
	work_event(t, &h, "answer_dialog", "choice:1")
	work_expect(t, work_event(t, &h, "answer_dialog", "submit"), `"item_id":"q","rev":4,"selected":[0,1],"tab_id":7,"text":"Later"`)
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
	assert(host_set_view(&h, "panes", `{"sessions":[{"session":5,"active_kind":"changes","panes":[{"id":1,"active":7,"kind":"changes"}]}]}`))
	assert(host_set_view(&h, "files", `{"changes":{"selected":7,"files":[{"path":"a","status":"M","staged":true,"unstaged":true,"selected":true,"diff":"@@ -1 +1 @@\n+hello"}]}}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		tr := &h.profiles[p].tree
		path := work_node(tr, "files", "path")
		testing.expect(t, path != 0 && tr.nodes[path].events[.Press] != 0, "web Changes selection")
		testing.expect(t, work_node(tr, "navigation", "open") != 0, "web hunk navigation")
		diff := work_node(tr, "deckhand.root", "selected_diff")
		testing.expect(t, tr.nodes[diff].kind == .Diff && strings.contains(uiir.str_get(tr, tr.nodes[diff].text), "+hello"), "render the selected unified diff")
		testing.expect(t, work_node(tr, "files", "stage") != 0)
	}
	work_expect(t, work_event(t, &h, "changes", "staged"), `"action":"changes_select"`)
	work_expect(t, work_event(t, &h, "navigation", "open"), `"action":"changes_open_hunk"`)
	assert(host_set_view(&h, "files", `{"changes":{"selected":7,"open_at_mac":true,"files":[{"path":"a","status":"M","staged":true,"unstaged":true,"selected":true}]}}`))
	host_update(&h)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		tree := &h.profiles[p].tree
		i := work_node(tree, "navigation", "open")
		testing.expect(t, i != 0 && .Disabled not_in tree.nodes[i].flags && tree.nodes[i].events[.Press] != 0, "a listed sibling opens on this device")
		testing.expect(t, work_node(tree, "changes", "open_at_mac") == 0)
	}
	testing.expect(t, work_node(tr, "files", "unstage") != 0)
	testing.expect(t, work_node(tr, "deckhand.work", "recover") == 0)
	testing.expect_value(t, work_event(t, &h, "tab_row", "new"), "")
	work_expect(t, work_event(t, &h, "new_menu", "new:pi"), `"action":"new_chat","args":{"project_id":1}`)
	testing.expect_value(t, len(h.effects), 1)
	assert(host_set_view(&h, "files", `{"root":"@abc","changes":{"selected":7,"files":[{"path":"a","status":"M","staged":true,"unstaged":true}]}}`))
	host_update(&h)
	work_event(t, &h, "tab_row", "new")
	work_event(t, &h, "new_menu", "new:editor")
	work_event(t, &h, "open_file", "path", "change", `{"value":"src/main.ts"}`)
	work_expect(t, work_event(t, &h, "open_file", "open"), `"path":"@abc/src/main.ts"`)
	work_event(t, &h, "commit_bar", "message", "change", `{"value":"Web commit"}`)
	work_expect(t, work_event(t, &h, "commit_bar", "commit"), `"action":"changes_commit"`)
	message :: proc(tr: ^uiir.Tree) -> string {return uiir.str_get(tr, tr.nodes[work_node(tr, "commit_bar", "message")].text)}
	testing.expect_value(t, message(tr), "Web commit")
	assert(host_set_view(&h, "web_result", `{"last_result":{"seq":1,"command":"changes_commit","ok":false,"error":"Hook refused"}}`))
	host_update(&h)
	testing.expect_value(t, message(tr), "Web commit")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "changes", "commit_error")].text), "Hook refused")
	work_expect(t, work_event(t, &h, "commit_bar", "commit"), `"action":"changes_commit"`)
	assert(host_set_view(&h, "web_result", `{"last_result":{"seq":2,"command":"changes_commit","ok":true}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "commit_bar", "message")].text), "")
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"jobs","host_name":"Studio"}`))
	assert(host_set_view(&h, "jobs", `{"items":[{"id":"a","name":"Review","owner_kind":"project","owner_project":1,"schedule":"manual","model":"foo/bar","prompt":"Preview","history":["one · ok"]}]}`))
	host_update(&h)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"jobs","focus_widget":"jobs","focus_target":"new","host_name":"Studio"}`))
	host_update(&h)
	testing.expect(t, work_node(tr, "form", "model") != 0 && work_node(tr, "form", "advanced") != 0, "full fields on desktop web")
	testing.expect(t, work_node(&h.profiles[PROFILE_COMPACT].tree, "deckhand.jobs", "new") == 0, "phone does not author jobs")
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, "form", "model")].flags, "no pretending a model will be saved")
	testing.expect(t, .Disabled not_in tr.nodes[work_node(tr, "form", "name")].flags && tr.nodes[work_node(tr, "form", "name")].events[.Change] != 0)
	work_event(t, &h, "form", "name", "change", `{"value":"Check"}`)
	work_event(t, &h, "form", "prompt", "change", `{"value":"Review"}`)
	work_expect(t, work_event(t, &h, "form", "create"), `"action":"job_create"`)
	testing.expect(t, len(h.effects) == 2 && strings.contains(h.effects[0].json, `"action":"set_focus","args":{"widget":""}`), "submitting the job releases terminal focus")
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"jobs","host_name":"Studio"}`))
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, "form", "create")].flags, "no duplicate Create while waiting")
	assert(host_set_view(&h, "web_result", `{"last_result":{"seq":3,"save_serial":3,"command":"job_create","ok":false,"error":"Schedule invalid"}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "form", "error")].text), "Schedule invalid")
	work_event(t, &h, "form", "create")
	assert(host_set_view(&h, "web_result", `{"last_result":{"seq":4,"save_serial":3,"command":"job_create","ok":true}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, "deckhand.jobs", "form") != 0, "a different job_create cannot consume this draft")
	assert(host_set_view(&h, "web_result", `{"last_result":{"seq":5,"save_serial":4,"command":"job_create","ok":true}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, "deckhand.jobs", "form") == 0)
	work_event(t, &h, "deckhand.jobs", "new")
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, "form", "create")].flags)
	work_event(t, &h, "form", "cancel")
	testing.expect(t, work_node(tr, "deckhand.jobs", "form") == 0)
	work_event(t, &h, "job:a", "name")
	work_expect(t, work_event(t, &h, "job:a", "edit_form"), `"action":"job_runs"`)
	testing.expect(t, work_node(tr, "job:a", "edit") == 0, "web stays in the Jobs sheet instead of jumping to an editor tab")
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, "form", "create")].flags && .Disabled in tr.nodes[work_node(tr, "form", "name")].flags, "no editing a redacted note")
	work_event(t, &h, "form", "history")
	testing.expect(t, work_node(tr, "history_body", "run:1") != 0)
	work_expect(t, work_event(t, &h, "history_body", "refresh"), `"action":"job_runs"`)
	assert(host_set_view(&h, "web_result", `{"last_result":{"seq":6,"command":"job_runs","ok":true,"data":{"job":"a","runs":[{"run":"new","meta":{"headline":"Latest"}}]}}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "history_body", "headline")].text), "Latest")
	work_event(t, &h, "form", "cancel")
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"home_open":true}`))
	assert(host_set_view(&h, "atlas", `{"pending":3}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "deckhand.atlas", "pending")].text), "3")
	work_event(t, &h, "deckhand.atlas", "section:inbox")
	testing.expect(t, .Selected in tr.nodes[work_node(tr, "deckhand.atlas", "section:inbox")].flags)
	// Even a stale window snapshot must not expose the Mac's Files actions.
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7}`))
	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"/p","pages":2,"visible":[]}`))
	host_update(&h)
	for key in ([]string{"refresh", "project_search", "pages"}) do testing.expect_value(t, work_node(tr, "explorer", key), 0)
	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"@abc","show_ignored":false,"pages":2,"visible":[{"path":"@abc/a.txt","name":"a.txt","rel":"a.txt"},{"path":"@abc/b.txt","name":"b.txt","rel":"b.txt","ignored":true}]}`))
	assert(host_set_view(&h, "docs", `{"items":[{"session":5,"tab":7,"kind":"editor","name":"a.txt","doc":8}]}`))
	host_update(&h)
	I :: "deckhand.ide"
	testing.expect(t, work_node(tr, "doc_bar", "save") == 0 && work_node(tr, "doc_bar", "name") == 0, "the browser surface owns Save; only the tab names the file")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "doc_body", "editor")].sem.label), "a.txt")
	testing.expect(t, .File_Keys in tr.nodes[work_node(tr, I, "project")].flags && .File_Keys not_in tr.nodes[work_node(tr, I, "files")].flags, "only Project files reserves shortcuts")
	work_expect(t, work_event(t, &h, I, "path:a.txt"), `"action":"open_file"`)
	work_event(t, &h, I, "path:a.txt", "context")
	work_expect(t, work_event(t, &h, "file_menu", "paths"), `"action":"explorer_copy_paths","args":{"paths":["@abc/a.txt"],"relative":false}`)
	work_event(t, &h, I, "path:a.txt", "context")
	work_event(t, &h, "file_menu", "trash")
	work_event(t, &h, I, "confirm_trash")
	assert(host_set_view(&h, "web_result", `{"last_result":{"seq":10,"ok":true,"command":"delete_path","data":{"restore":[{"path":"@abc/a.txt","id":"r"}]}}}`))
	host_update(&h)
	assert(host_set_view(&h, "web_result", `{"last_result":{"seq":11,"ok":true,"command":"fs_copy"}}`))
	host_update(&h)
	work_expect(t, work_event(t, &h, I, "undo"), `"action":"restore_path","args":{"id":"r"}`)
	work_event(t, &h, I, "path:a.txt", "context")
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, I, "reveal")].flags)
	work_expect(t, work_event(t, &h, I, "duplicate"), `"action":"fs_copy"`)
	work_expect(t, work_event(t, &h, I, "show_ignored", "toggle"), `"action":"set_files_hide_ignored"`)
	work_expect(t, work_event(t, &h, I, "project_search"), `"action":"search_project"`)
	work_expect(t, work_event(t, &h, I, "filter", "change", `{"value":"b.txt"}`), `"action":"set_files_filter","args":{"text":"b.txt"}`)
	testing.expect(t, work_node(tr, I, "path:a.txt") == 0 && work_node(tr, I, "path:b.txt") != 0)
	work_expect(t, work_event(t, &h, I, "filter", "submit"), `"action":"explorer_filter_submit","args":{"text":"b.txt"}`)
	work_expect(t, work_event(t, &h, I, "filter", "change", `{"value":""}`), `"action":"set_files_filter","args":{"text":""}`)
	work_event(t, &h, I, "path:a.txt", "context")
	work_event(t, &h, I, "path:b.txt", "select")
	work_event(t, &h, "multi", "actions")
	for k in ([]string{"cut", "copy", "duplicate", "relative", "paths"}) {
		i := work_node(tr, "multi_menu", k)
		testing.expectf(t, i != 0 && .Disabled not_in tr.nodes[i].flags, "browser selection action: %s", k)
	}
	work_expect(t, work_event(t, &h, "multi_menu", "paths"), `"relative":false`)
	work_event(t, &h, "multi", "actions")
	work_expect(t, work_event(t, &h, "multi_menu", "relative"), `"relative":true`)
	work_event(t, &h, I, "new_file")
	work_event(t, &h, I, "file_name", "change", `{"value":"test"}`)
	work_expect(t, work_event(t, &h, I, "file_go"), `"action":"create_file"`)
	assert(host_set_view(&h, "web_result", `{"last_result":{"seq":12,"command":"create_file","ok":false,"error":"Already exists"}}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "file_ops_box", "file_error")].text), "Already exists")
	work_event(t, &h, "doc_bar", "outline", "toggle")
	testing.expect(t, .Disabled in tr.nodes[work_node(tr, "outline", "goto")].flags)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "outline", "no_symbols")].text), "No symbols")
	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"@abc","outline_symbols":[{"name":"entry","line":1}]}`))
	host_update(&h)
	work_expect(t, work_event(t, &h, "outline", "goto"), `"widget":"palette:goto_symbol"`)
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"editor"}]}`))
	P :: "deckhand.palette"
	assert(host_set_view(&h, "actions", `{"items":[{"id":"goto_symbol","title":"Go to symbol…","device":true,"enabled":true}]}`))
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"files","focus_widget":"palette"}`))
	host_update(&h)
	work_event(t, &h, P, "query", "change", `{"value":"symbol"}`)
	work_expect(t, work_event(t, &h, P, "query", "submit", `{"value":"symbol"}`), `"widget":"palette:goto_symbol"`)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"files","focus_widget":"palette","focus_target":"goto_symbol"}`))
	host_update(&h)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		tree := &h.profiles[p].tree
		field := work_node(tree, "deckhand.palette", "query")
		testing.expect(t, work_node(tree, "goto_symbol", "query") != 0, "fresh query focus group")
		testing.expect_value(t, uiir.str_get(tree, tree.nodes[field].text), "")
		if !testing.expect(t, field != 0 && tree.nodes[field].events[.Submit] != 0, "Enter jumps to the first symbol") do continue
		action := tree.actions[tree.nodes[field].events[.Submit]]
		testing.expect_value(t, uiir.str_get(tree, action.id), "palette_device")
		args := uiir.str_get(tree, action.args_json)
		testing.expectf(t, strings.contains(args, `"line":1`) && strings.contains(args, `"tab":7`) && strings.contains(args, `"id":"goto_symbol"`), "%s", args)
	}
	work_event(t, &h, P, "query", "change", `{"value":"ent"}`)
	for stale in ([]string{`{"value":"xyz"}`, `{"value":""}`}) do testing.expect_value(t, work_event(t, &h, P, "query", "submit", stale), "")
	work_expect(t, work_event(t, &h, P, "query", "submit", `{"value":"ent"}`), `"widget":""`)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, P, "query")].text), "")
	work_event(t, &h, P, "query", "change", `{"value":"ent"}`)
	work_expect(t, work_event(t, &h, P, "symbol:1"), `"widget":""`)
	work_event(t, &h, P, "query", "change", `{"value":"zzz"}`)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "empty", "message")].text), "No matching results")
	work_event(t, &h, P, "query", "change", `{"value":""}`)
	assert(host_set_view(&h, "files", `{"left_tab":"files","root":"@abc","outline_symbols":[]}`))
	host_update(&h)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[work_node(tr, "empty", "message")].text), "No symbols")
}

@(test)
job_form_focus_new :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	for platform in ([]string{"macos", "web"}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		delete(h.platform)
		h.platform = strings.clone(platform)
		for v in FIXTURE_SMALL do assert(host_set_view(&h, v[0], v[1]))
		assert(host_set_view(&h, "status", `{"current_session":5,"left_tab":"jobs","focus_widget":"jobs","focus_target":"new"}`))
		assert(host_reload(&h, &pkg))
		host_activate(&h, PROFILE_COMPACT)
		tr := &h.profiles[PROFILE_DESKTOP].tree
		if !testing.expectf(t, work_node(tr, "deckhand.jobs", "form") != 0, "jobs:new opens on %s", platform) do continue
		work_event(t, &h, "form", "cancel")
		assert(host_reload(&h, &pkg))
		testing.expect(t, work_node(tr, "deckhand.jobs", "form") == 0, "consumed focus stays closed")
		assert(host_set_view(&h, "status", `{"current_session":5,"left_tab":"jobs","focus_widget":"palette"}`))
		host_update(&h)
		assert(host_set_view(&h, "status", `{"current_session":5,"left_tab":"jobs","focus_widget":"jobs","focus_target":"new"}`))
		host_update(&h)
		testing.expect(t, work_node(tr, "deckhand.jobs", "form") != 0, "new focus reopens")
		work_event(t, &h, "form", "cancel")
		assert(host_reload(&h, &pkg))
		testing.expect(t, work_node(tr, "deckhand.jobs", "form") == 0, "second focus also stays consumed across reload")
	}
}

@(test)
project_tab_sets :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	h.view_rev = 1
	for v in FIXTURE_SMALL do assert(host_set_view(&h, v[0], v[1]))
	// a Markdown preview is a Session tab (the core's "set"): in the session strip, never the IDE's
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"shell","title":"shell"},{"session":5,"id":8,"kind":"editor","title":"code"},{"session":5,"id":9,"kind":"changes","title":"Changes"},{"session":5,"id":10,"kind":"markdown","title":"notes.md","set":"session"},{"session":5,"id":11,"kind":"markdown","title":"spec.md","set":"ide"}]}`))
	assert(host_set_view(&h, "docs", `{"items":[{"session":5,"tab":8,"kind":"editor","name":"code","doc":4},{"session":5,"tab":9,"kind":"changes","name":"","title":"Changes","doc":0},{"session":5,"tab":10,"kind":"markdown","name":"notes.md","doc":5},{"session":5,"tab":11,"kind":"markdown","name":"spec.md","doc":6}],"open":[{"id":14,"name":"elsewhere.txt"}]}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)
	for platform in ([]string{"macos", "web"}) {
		assert(host_set_view(&h, "client", fmt.tprintf(`{{"platform":%q}}`, platform)))
		for ide in ([]bool{false, true}) {
			assert(host_set_view(&h, "status", ide ? `{"current_session":5,"active_tab":8,"left_tab":"files"}` : `{"current_session":5,"active_tab":7,"left_tab":"sessions"}`))
			host_update(&h)
			for profile in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
				tr := &h.profiles[profile].tree
				if profile == PROFILE_COMPACT && !ide {
					// Active compact session renders full-bleed session_head; no-tab compact renders compact_home.
					testing.expect_value(t, uiir.uiir_check(tr), "")
					testing.expect(t, work_node(tr, "shell", "session_head") != 0 && work_node(tr, "shell", "deckhand.work") == 0 && work_node(tr, "shell", "deckhand.ide") == 0, "compact active session has session_head, no desktop strip or IDE")
					assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":0,"left_tab":"sessions"}`))
					host_update(&h)
					testing.expect_value(t, uiir.uiir_check(tr), "")
					testing.expect(t, work_node(tr, "shell", "deckhand.compact_home") != 0 && work_node(tr, "shell", "deckhand.work") == 0 && work_node(tr, "shell", "deckhand.ide") == 0, "compact no-tab renders compact_home")
					continue
				}
				testing.expect_value(t, work_node(tr, "deckhand.work", "tab:7") != 0, !ide)
				testing.expect_value(t, work_node(tr, "deckhand.work", "tab:10") != 0, !ide)
				testing.expect(t, work_node(tr, "deckhand.ide", "tab:10") == 0 && work_node(tr, "deckhand.ide", "file:10") == 0, "no Session preview in the IDE")
				// one the user opened in the IDE stays there
				testing.expect(t, work_node(tr, "deckhand.work", "tab:11") == 0, "no IDE preview in the session strip")
				testing.expect_value(t, work_node(tr, "deckhand.ide", profile == PROFILE_DESKTOP ? "tab:11" : "file:11") != 0, ide)
				for key in ([]string{"tab:8", "tab:9"}) {
					testing.expect_value(t, work_node(tr, "deckhand.work", key), 0)
					item := profile == PROFILE_DESKTOP ? key : fmt.tprintf("file:%s", key[4:])
					testing.expect_value(t, work_node(tr, "deckhand.ide", item) != 0, ide)
				}
				testing.expect_value(t, work_node(tr, "deckhand.ide", "tab:7"), 0)
				if ide && profile == PROFILE_DESKTOP {
					for key in ([]string{"open_scroll", "open_line", "file:8", "doc:14", "find"}) do testing.expectf(t, work_node(tr, "explorer", key) == 0, "duplicate sidebar entry: %s", key)
					testing.expect(t, work_node(tr, "explorer", "filter") != 0 && work_node(tr, "tabs", "tab:8") != 0)
				}
			}
		}
	}
	for mode in ([]string{"sessions", "files", "changes"}) {
		assert(host_set_view(&h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":9,"left_tab":"%s"}}`, mode)))
		host_update(&h)
		for profile in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
			tr := &h.profiles[profile].tree
			count := 0
			for n in tr.nodes do if uiir.str_get(tr, n.key) == "deckhand.changes" do count += 1
			testing.expectf(t, count == 1, "%s %d: exactly one Changes panel, got %d", mode, profile, count)
			if mode == "files" do testing.expect(t, work_node(tr, "deckhand.ide", "deckhand.changes") != 0)
		}
	}
}

// Atlas has no IDE: the tabs opened in its Home session follow its sections in the tab bar, the
// one in front takes the page, and a section takes it back (Chat's tab in front again). Its
// pinned tabs are the sections, not repeated.
@(test)
atlas_opened_tabs :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	h.view_rev = 1
	for v in FIXTURE_SMALL do assert(host_set_view(&h, v[0], v[1]))
	assert(host_set_view(&h, "sessions", `{"current":9,"home":9,"open":[{"id":5,"project":1,"title":"Ship it","home":false},{"id":9,"project":0,"title":"Atlas","home":true}]}`))
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"shell","title":"zsh"},{"session":9,"id":30,"kind":"pi","title":"Chat","pinned":true,"set":"session"},{"session":9,"id":31,"kind":"atlas_view","title":"Inbox","pinned":true,"set":"session"},{"session":9,"id":32,"kind":"shell","title":"zsh","set":"session"},{"session":9,"id":33,"kind":"markdown","title":"PLAN.md","set":"session","source":false}]}`))
	assert(host_set_view(&h, "status", `{"current_session":9,"active_tab":33,"home_open":true}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)
	A :: "deckhand.atlas"
	for profile in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		tr := &h.profiles[profile].tree
		for key in ([]string{"tab:32", "tab:33", "close:32", "close:33", "markdown"}) do testing.expectf(t, work_node(tr, A, key) != 0, "%d: %s", profile, key)
		// the tab in front keeps its own tools (work.lua's), above Atlas's page
		testing.expectf(t, work_node(tr, "tab_tools", "source") != 0, "%d: Source in the tab's tools", profile)
		for key in ([]string{"tab:7", "tab:30", "tab:31", "close:30", "terminal"}) do testing.expectf(t, work_node(tr, A, key) == 0, "%d: no %s", profile, key)
		testing.expect(t, .Selected in tr.nodes[work_node(tr, A, "tab:33")].flags && .Selected not_in tr.nodes[work_node(tr, A, "section:chat")].flags, "the tab in front, not Chat")
	}
	work_expect(t, work_event(t, &h, A, "tab:32"), `"action":"focus_tab","args":{"tab_id":32}`)
	work_expect(t, work_event(t, &h, A, "close:33"), `"action":"close_tab","args":{"tab_id":33}`)
	work_expect(t, work_event(t, &h, "tab_tools", "source", "toggle"), `"action":"markdown_view","args":{"source":true,"tab_id":33}`)
	work_expect(t, work_event(t, &h, A, "section:inbox"), `"action":"focus_tab","args":{"tab_id":30}`)
	// Chat's tab in front: the section's page again, and the opened tabs stay listed
	assert(host_set_view(&h, "status", `{"current_session":9,"active_tab":30,"home_open":true}`))
	host_update(&h)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, work_node(tr, A, "markdown") == 0 && work_node(tr, A, "tab:33") != 0 && .Selected not_in tr.nodes[work_node(tr, A, "tab:33")].flags)
	testing.expect_value(t, work_event(t, &h, A, "section:memory"), "")
	testing.expect(t, .Selected in tr.nodes[work_node(tr, A, "section:memory")].flags)
	testing.expect(t, work_node(tr, "tab_tools", "source") == 0, "no tab tools for Chat")
	// a page with unsent comments asks before it closes, as in a project session
	assert(host_set_view(&h, "tabs", `{"items":[{"session":9,"id":30,"kind":"pi","title":"Chat","pinned":true,"set":"session"},{"session":9,"id":34,"kind":"browser","title":"Docs","set":"session","comments":1,"comments_ask":true}]}`))
	assert(host_set_view(&h, "status", `{"current_session":9,"active_tab":34,"home_open":true}`))
	host_update(&h)
	testing.expect(t, work_node(tr, "deckhand.work", "comments_ask:34") != 0 && work_node(tr, "tab_tools", "comments") != 0, "the close asks; Send comments stays")
	work_expect(t, work_event(t, &h, "choices", "drop"), `"action":"close_tab","args":{"comments":"drop","tab_id":34}`)
	// a Changes tab in a browser: the selected file's diff, never the native diff surface
	delete(h.platform)
	h.platform = strings.clone("web")
	assert(host_set_view(&h, "tabs", `{"items":[{"session":9,"id":30,"kind":"pi","title":"Chat","pinned":true,"set":"session"},{"session":9,"id":35,"kind":"changes","title":"Changes","set":"session"}]}`))
	assert(host_set_view(&h, "files", `{"changes":{"selected":35,"files":[{"path":"a.txt","selected":true,"diff":"@@ -1 +1 @@\n-a\n+b\n"}]}}`))
	assert(host_set_view(&h, "status", `{"current_session":9,"active_tab":35,"home_open":true}`))
	host_update(&h)
	testing.expect(t, work_node(tr, A, "selected_diff") != 0 && work_node(tr, A, "diff_scroll") != 0, "the browser's diff")
}

// A Markdown preview in front of a session keeps the session's Inspector (its header, its
// sections) and adds the preview's outline; another tab in front: no outline.
@(test)
inspector_preview_outline :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	h.view_rev = 1
	for v in FIXTURE_SMALL do assert(host_set_view(&h, v[0], v[1]))
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"shell","title":"zsh","set":"session"},{"session":5,"id":10,"kind":"markdown","title":"notes.md","set":"session"}]}`))
	assert(host_set_view(&h, "files", `{"outline_symbols":[{"name":"Intro","line":1,"kind":"heading","depth":0},{"name":"Usage","line":9,"kind":"heading","depth":1}]}`))
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":10,"left_tab":"sessions"}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)
	I :: "deckhand.inspector"
	tr := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, work_node(tr, I, "section:outline") != 0 && work_node(tr, I, "symbol:2") != 0, "the preview's outline")
	testing.expect(t, work_node(tr, I, "subtitle") != 0, "still the session's Inspector")
	work_expect(t, work_event(t, &h, I, "symbol:2"), `"action":"goto","args":{"line":9,"tab_id":10}`)
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"sessions"}`))
	host_update(&h)
	testing.expect(t, work_node(tr, I, "section:outline") == 0, "no outline behind a shell")	// the IDE's Inspector counts the IDE's own documents, not the session's previews (as ide.lua)
	assert(host_set_view(&h, "docs", `{"items":[{"session":5,"tab":10,"kind":"markdown","name":"notes.md","doc":5},{"session":5,"tab":11,"kind":"markdown","name":"spec.md","doc":6},{"session":5,"tab":12,"kind":"editor","name":"a.txt","doc":7}]}`))
	assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"shell","title":"zsh","set":"session"},{"session":5,"id":10,"kind":"markdown","title":"notes.md","set":"session"},{"session":5,"id":11,"kind":"markdown","title":"spec.md","set":"ide"},{"session":5,"id":12,"kind":"editor","title":"a.txt","set":"ide"}]}`))
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":12,"left_tab":"files"}`))
	host_update(&h)
	counts := work_node(tr, I, "counts")
	testing.expect(t, counts != 0 && uiir.str_get(tr, tr.nodes[counts].text) == "2 open · 0 unsaved", "the IDE's two")
}

// GUIDE.md "To restart a session's agent process fresh": the circular arrow (Restart session) in
// the tab strip, beside each agent tab (pi, Claude Code, Codex, Antigravity), runs restart_session
// for that tab; a shell tab has none. restart_session is the user's (.User) in a browser too, so the
// desktop browser shows it as the Mac does; the phone's strip has no room (its tab menu restarts).
@(test)
tab_strip_restart_button :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	AGENTS :: [?]string{"pi", "claude", "codex", "agy"}
	for platform in ([]string{"macos", "web"}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		delete(h.platform)
		h.platform = strings.clone(platform)
		h.view_rev = 1
		for v in FIXTURE_SMALL do assert(host_set_view(&h, v[0], v[1]))
		assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"pi","title":"Plan"},{"session":5,"id":8,"kind":"claude","title":"Review"},{"session":5,"id":9,"kind":"codex","title":"Fix"},{"session":5,"id":10,"kind":"agy","title":"Try"},{"session":5,"id":11,"kind":"shell","title":"zsh"}]}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		host_activate(&h, PROFILE_COMPACT)
		tr := &h.profiles[PROFILE_DESKTOP].tree
		restarts := 0
		for n in tr.nodes do if strings.has_prefix(uiir.str_get(tr, n.key), "restart:") do restarts += 1
		testing.expectf(t, restarts == len(AGENTS), "%s: one Restart session per agent tab, got %d", platform, restarts)
		for kind, i in AGENTS {
			id := 7 + i
			key := fmt.tprintf("restart:%d", id)
			n := work_node(tr, "tabs", key)
			if !testing.expectf(t, n != 0, "%s %s: a Restart session control", platform, kind) do continue
			testing.expectf(t, strings.has_prefix(uiir.str_get(tr, tr.nodes[n].sem.label), "Restart session"), "%s %s: labelled Restart session", platform, kind)
			work_expect(t, work_event(t, &h, "tabs", key), fmt.tprintf(`"action":"restart_session","args":{{"session":5,"tab_id":%d}}`, id))
		}
		testing.expectf(t, work_node(tr, "tabs", "restart:11") == 0, "%s: no Restart session on a shell tab", platform)
		compact := &h.profiles[PROFILE_COMPACT].tree
		for n in compact.nodes do testing.expectf(t, !strings.has_prefix(uiir.str_get(compact, n.key), "restart:"), "%s phone: no %s", platform, uiir.str_get(compact, n.key))
	}
}

@(test)
waveb_jobs_needs_you_inline_output_and_raw_edit :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	h.view_rev = 1
	for v in FIXTURE_SMALL do assert(host_set_view(&h, v[0], v[1]))
	assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"all_jobs","right_open":false}`))
	assert(host_set_view(&h, "jobs", `{"items":[{"id":"cur","name":"Daily Vault Curator","owner_kind":"atlas","schedule":"0 7 * * *","enabled":true,"last_status":"needs_you","last_headline":"One playbook over cap","last_run":"20261221T120023Z-4","unread":1,"needs_you":["Trim visual-artifacts-and-lookdev.md"],"history":["- 2026-12-21 07:00 🙋 needs_you 24s $0.05 — One playbook over cap"]}]}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	host_activate(&h, PROFILE_COMPACT)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	J :: "deckhand.jobs"

	// Needs you card shows the flagged item + Ask Atlas, View output, Mark handled.
	testing.expect(t, work_node(tr, "needs_you_card", "item:1") != 0, "needs_you item rendered on local job")
	work_expect(t, work_event(t, &h, "needs_you_card", "ask_atlas"), `"action":"job_follow_up","args":{"job":"cur"}`)
	work_expect(t, work_event(t, &h, "needs_you_card", "dismiss"), `"action":"job_mark_read","args":{"dismiss":true,"job":"cur"}`)

	// View output stays inline in the Jobs page and marks the run read (never job_open).
	work_event(t, &h, "needs_you_card", "view_output")
	saw_report, saw_read, saw_open := false, false, false
	for e in h.effects {
		if strings.contains(e.json, `"action":"job_run_report"`) do saw_report = true
		if strings.contains(e.json, `"action":"job_mark_read"`) do saw_read = true
		if strings.contains(e.json, `"action":"job_open"`) do saw_open = true
	}
	testing.expect(t, saw_report && saw_read && !saw_open, "View output fetches inline report + marks read without job_open")
	testing.expect(t, work_node(tr, J, "report_view") != 0, "inline report panel opens on Jobs page")
	assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"ok":true,"command":"job_run_report","data":{"job":"cur","run":"20261221T120023Z-4","status":"needs_you","headline":"One playbook over cap","turns":3,"cost":0.05,"read":true,"truncated":false,"summary":"## Summary\n\nTrimmed playbook report."}}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, "report_view", "markdown") != 0, "inline markdown output rendered")
	work_event(t, &h, "report_view", "close")
	testing.expect(t, work_node(tr, J, "report_view") == 0, "back to runs list closes inline output")

	// Marking Needs you handled hides the banner, switches badge to Handled, and clears Attention filter.
	assert(host_set_view(&h, "jobs", `{"items":[{"id":"cur","name":"Daily Vault Curator","owner_kind":"atlas","schedule":"0 7 * * *","enabled":true,"last_status":"needs_you","needs_you_handled":true,"last_headline":"One playbook over cap","last_run":"20261221T120023Z-4","unread":0,"needs_you":[],"history":["- 2026-12-21 07:00 🙋 needs_you 24s $0.05 — One playbook over cap"]}]}`))
	host_update(&h)
	testing.expect(t, work_node(tr, J, "needs_you_card") == 0, "dismissed Needs you banner hides")
	work_event(t, &h, "activity", "attention")
	testing.expect(t, work_node(tr, J, "job:cur") == 0, "handled job drops out of Attention filter")
	work_event(t, &h, "activity", "all")

	// Raw-only job_form_load opens inline raw markdown editor right in the Jobs page.
	assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"ok":true,"command":"job_form_load","data":{"job":"cur","based_on":"abc","note":"---\nid: cur\n---\n# Broken\n","raw_only":true,"parse_error":"invalid schedule"}}}`))
	host_update(&h)
	testing.expect(t, work_node(tr, "form", "source") != 0, "raw note opens directly in inline editor")
	testing.expect(t, work_node(tr, "form", "error") != 0, "parse warning shown inline")
}
