package core

import "base:runtime"
import "core:strings"
import "core:testing"

// Auto-discovered Claude/Codex projects (dir == "" && claude) whose folder is missing are omitted
// from workspace.json so deleted temporary worktrees do not accumulate forever; existing ones,
// non-Claude missing rows, hand-added missing projects, renamed missing projects, selected missing
// projects, and missing projects with an open session are still kept.
@(test)
persist_omits_missing_auto_claude_projects :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	inbox_drain()
	state = State{}
	persist = {}
	defer {
		state = State{}
		persist = {}
	}

	p_missing_auto := Project{id = new_id(), group = .Projects, cwd = "/tmp/gone-auto-wt", claude = true, missing = true}
	p_missing_non_claude := Project{id = new_id(), group = .Projects, cwd = "/tmp/gone-non-claude", claude = false, missing = true}
	p_existing_auto := Project{id = new_id(), group = .Projects, cwd = "/tmp/existing-auto-wt", claude = true, missing = false}
	p_missing_hand := Project{id = new_id(), group = .Projects, cwd = "/tmp/gone-hand-wt", claude = true, missing = true, by_hand = true}
	p_missing_named := Project{id = new_id(), group = .Projects, cwd = "/tmp/gone-named-wt", claude = true, missing = true, name = "Kept Name"}
	p_missing_open := Project{id = new_id(), group = .Projects, cwd = "/tmp/gone-open-wt", claude = true, missing = true}
	p_missing_selected := Project{id = new_id(), group = .Projects, cwd = "/tmp/gone-selected-wt", claude = true, missing = true}

	append(&state.projects, p_missing_auto, p_missing_non_claude, p_existing_auto, p_missing_hand, p_missing_named, p_missing_open, p_missing_selected)
	state.selected_project = p_missing_selected.id
	append(&state.open_sessions, Open_Session{
		id            = new_id(),
		project_id    = p_missing_open.id,
		agent         = .Claude,
		pi_session_id = "claude-sess-1",
		cwd           = p_missing_open.cwd,
	})

	saved := workspace_json()
	testing.expectf(t, !strings.contains(saved, p_missing_auto.cwd), "missing auto-discovered Claude project should be omitted: %s", saved)
	testing.expectf(t, strings.contains(saved, p_missing_non_claude.cwd), "non-Claude missing project should be kept: %s", saved)
	testing.expectf(t, strings.contains(saved, p_existing_auto.cwd), "existing Claude-only project should be kept: %s", saved)
	testing.expectf(t, strings.contains(saved, p_missing_hand.cwd), "hand-added missing project should be kept: %s", saved)
	testing.expectf(t, strings.contains(saved, p_missing_named.cwd), "renamed missing project should be kept: %s", saved)
	testing.expectf(t, strings.contains(saved, p_missing_open.cwd), "missing project with open session should be kept: %s", saved)
	testing.expectf(t, strings.contains(saved, p_missing_selected.cwd), "selected missing project should be kept: %s", saved)
}
