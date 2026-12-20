package core

import "core:crypto/hash"
import "core:fmt"
import "core:math/rand"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"

// Auto-discovered Claude/Codex projects (dir == "" && claude) whose folder is missing are omitted
// from workspace.json so deleted temporary worktrees do not accumulate forever; existing ones,
// non-Claude missing rows, hand-added missing projects, renamed missing projects, selected missing
// projects, and missing projects with an open session are still kept.
@(test)
persist_omits_missing_auto_claude_projects :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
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

// Only the identity of the remote session on screen belongs here. Machine rows
// and their tabs come back from the registry and link, not workspace.json.
@(private = "file")
persist_remote :: proc() -> u64 {
	sid, _ := id_pack(3, 1)
	tid, _ := id_pack(3, 2)
	state.machines = make([]Machine_View, 1)
	state.machines[0] = {no = 3, name = "remote-only"}
	s := Open_Session{id = sid, machine = 3, pi_session_id = "m3:session", active_tab = tid}
	append(&s.tabs, Tab{id = tid, machine = 3, kind = Shell_Tab{}, title = "remote-only"})
	append(&state.open_sessions, s)
	return sid
}

// Save twice to distinct, initially absent files. A save to the loaded path
// could succeed vacuously: persist_save skips bytes equal to last_written.
// Leaves the freshly loaded State for checks against the independent inputs.
persist_disk_cycle :: proc(t: ^testing.T, root, label: string, remote := false) -> bool {
	save :: proc(t: ^testing.T, dir, label: string) -> string {
		if why := workspace_panes_check(); !testing.expectf(t, why == "", "%s: %s", label, why) do return ""
		persist = {}
		persist_init(dir)
		persist_save()
		data, err := os.read_entire_file(persist.path, context.temp_allocator)
		if !testing.expectf(t, err == nil && len(data) > 0, "%s: save: %v", label, err) do return ""
		return string(data)
	}
	dir := fmt.tprintf("%s/first", root)
	first := save(t, dir, label)
	if first == "" do return false
	tk_reset()
	persist_init(dir)
	persist_load()
	if !testing.expectf(t, persist.restored_clean, "%s: load failed", label) do return false
	if remote {
		testing.expect(t, len(state.machines) == 0 && !strings.contains(first, "remote-only"), label)
		testing.expect_value(t, persist.focus_machine, "m3:session")
		sid := persist_remote()
		persist_machine_merged(3)
		testing.expect_value(t, state.current_session, sid)
	} else if persist.focus_tab != 0 {
		// These synthetic sessions have no session files. Never start a process.
		s, _, _ := find_tab(persist.focus_tab)
		if !testing.expect(t, s != nil && s.missing, label) do return false
		persist_after_layout(skip = false)
	}
	second := save(t, fmt.tprintf("%s/second", root), label)
	a, b: [32]u8
	hash.hash_string_to_buffer(.SHA256, first, a[:])
	hash.hash_string_to_buffer(.SHA256, second, b[:])
	return testing.expectf(t, first == second && a == b, "%s: workspace changed: %x -> %x", label, a, b)
}

@(test)
persist_seeded_disk_round_trip :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	root := tk_dir(t, "workspaces")
	tk_env(t, "HOME", root)
	tk_home(t, root)
	seed :: 0x2_600D
	rng := rand.create(seed)
	gen := rand.default_random_generator(&rng)
	names := [?]string{"", "x", "雪⛵ \"quoted\" \\ path", "a\tb\nc"}
	empty, multi, settings, projects, sessions, machines, pins := 0, 0, 0, 0, 0, 0, 0
	kinds: [Tab_Kind_Id]int
	harnesses: [Harness]int
	for i in 0 ..< 12 {
		tk_reset()
		settings_defaults()
		dir := fmt.tprintf("%s/%d", root, i)
		label := fmt.tprintf("seed %d case %d", seed, i)
		n := i % 4
		remote := n == 3
		pt := 15 + rand.int_max(5, gen)
		name := names[(i / 4 + n) % len(names)]
		active := rand.int_max(9, gen)
		if n > 0 {
			for cmd in ([]Command{
				Set_Reduce_Motion{on = true}, Set_Terminal_Text_Size{pt = pt}, Set_Appearance{mode = .Dark},
				Set_Close_Confirm{tab_kind = .Shell, rule = .Always}, Set_Files_Hide_Ignored{hide = true},
				Set_Layout{drawer_pinned = true}, Set_Machines_Reachable{on = remote},
			}) {
				r := run_command(cmd, {kind = .Internal})
				if !testing.expect(t, r.ok, r.error) do return
			}
			for j in 0 ..< n {
				cwd := fmt.tprintf("%s/p%d", dir, j)
				file := fmt.tprintf("%s/文.md", cwd)
				if !testing.expect(t, tk_write(file), label) do return
				p := Project{id = new_id(), cwd = cwd, name = name, by_hand = true}
				append(&state.projects, p)
				state.selected_project = p.id
				id := fmt.tprintf("session-%d", j)
				tabs := []Restore_Tab{
					{kind = .Shell, cwd = cwd, title = `shell "\"`},
					{kind = .Editor, cwd = file}, {kind = .Markdown, cwd = file},
					{kind = .Browser, cwd = "https://example.invalid/a?q=1#f", title = "文"},
					{kind = .Claude, cwd = cwd, harness = .Claude, args = {"--model", "opus"}},
					{kind = .Claude, cwd = cwd, harness = .Codex},
					{kind = .Claude, cwd = cwd, harness = .Agy},
					{kind = .Claude, cwd = cwd, harness = .Copilot},
				}
				if active > 0 do tabs[active - 1].active = true
				r := run_command(Restore_Session{project_id = p.id, pi_session_id = id, tabs = tabs}, {kind = .Internal})
				if !testing.expect(t, r.ok, r.error) do return
				if j == 0 {
					append(&state.sidebar.pinned_projects, cwd)
					append(&state.sidebar.pinned_sessions, id)
				} else do append(&state.sidebar.hidden_sessions, id)
			}
			r := run_command(Restore_Session{home = true, pi_session_id = "home", tabs = {{kind = .Atlas_View, atlas_view = .Memory, active = true}}}, {kind = .Internal})
			if !testing.expect(t, r.ok, r.error) do return
			if remote do state.current_session = persist_remote()
		}
		if !persist_disk_cycle(t, dir, label, remote) do return
		if !testing.expectf(t, len(state.projects) == n && len(state.open_sessions) == n + int(n > 0) + int(remote), "%s: row counts", label) do return
		if n == 0 {
			empty += 1
			continue
		}
		if len(state.projects) > 1 do multi += 1
		st := state.settings
		testing.expect(t, st.term_text_pt == pt && st.confirm_close[.Shell] == .Always, label)
		testing.expect_value(t, st.machines_reachable, remote)
		if testing.expect(t, st.reduce_motion && st.appearance == .Dark, label) do settings += 1
		testing.expect(t, state.files.hide_ignored && state.layout.drawer_pinned, label)
		sb := state.sidebar
		testing.expect(t, len(sb.pinned_projects) == 1 && sb.pinned_projects[0] == state.projects[0].cwd, label)
		if testing.expect(t, len(sb.pinned_sessions) == 1 && sb.pinned_sessions[0] == "session-0", label) do pins += 1
		testing.expect_value(t, len(sb.hidden_sessions), n - 1)
		for p, j in state.projects {
			if testing.expect(t, p.cwd == fmt.tprintf("%s/p%d", dir, j) && p.name == name && p.by_hand, label) do projects += 1
			s := state.open_sessions[j]
			testing.expect(t, s.project_id == p.id && s.pi_session_id == fmt.tprintf("session-%d", j), label)
			if !testing.expect(t, len(s.tabs) == 9 && tree_active(tree_for_set(&s, active == 2)) == s.tabs[active].id, label) do return
			sessions += 1
			web, ok := s.tabs[4].kind.(Browser_Tab)
			testing.expect(t, ok && web.url == "https://example.invalid/a?q=1#f" && s.tabs[4].title == "文", label)
			testing.expect(t, s.tabs[1].cwd == p.cwd && s.tabs[1].title == `shell "\"`, label)
		}
		testing.expect_value(t, state.selected_project, state.projects[n - 1].id)
		h := home_session()
		m := home_view_tab(.Memory)
		testing.expect(t, h != nil && m != nil && m.pinned && h.active_tab == m.id, label)
		for s in state.open_sessions {
			if s.machine != 0 {
				if testing.expect(t, remote && s.id == state.current_session && s.pi_session_id == "m3:session", label) do machines += 1
				continue
			}
			for tab in s.tabs {
				kinds[tab_kind_id(tab.kind)] += 1
				if c, ok := tab.kind.(Agent_Tab); ok do harnesses[c.harness] += 1
			}
		}
	}
	testing.expect_value(t, [7]int{empty, multi, settings, projects, sessions, machines, pins}, [7]int{3, 6, 9, 18, 18, 3, 9})
	for count, k in kinds do if k != .App && k != .Changes do testing.expectf(t, count > 0, "no %v tab", k)
	for count, h in harnesses do if h != .Pi do testing.expectf(t, count > 0, "no %v tab", h)
}

// Sparse v1: no project key in the session, cwd-only forgotten rows, the old
// review model and single OS switch. Unknown fields and non-restorable tabs
// must not displace the saved active tab; wrong optional types use defaults.
@(test)
persist_legacy_disk :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	root := tk_dir(t, "legacy")
	tk_env(t, "HOME", root)
	legacy :: `{"v":1,"future":{},"projects":[{"cwd":"$ROOT","name":"古"}],
"open_sessions":[{"pi_session_id":"old","cwd":"$ROOT","tabs":[{"kind":"pi"},{"kind":"app"},{"kind":"changes"},{"kind":"future"},{"kind":"shell","title":"stay"}],"active_tab":4}],
"settings":{"home_dir":"$ROOT/main","notes_env_offered":true,"folders":{"sessions":"$ROOT/sessions","memory":"$ROOT/mem"},
"forgotten_projects":["$ROOT/gone"],"review_model":"provider/model","atlas_model":"provider/atlas","investigator_model":"provider/inv","atlas_learns":true,"learning_paused":true,"learning_resumed_ts":12345,"review_disabled":true,"review_daily_token_budget":789,"atlas_auto_investigate":true,"reduce_motion":"yes","bell":{"os":false}}}`
	text, _ := strings.replace_all(legacy, "$ROOT", root, context.temp_allocator)
	persist_init(root)
	if !testing.expect(t, tk_write(persist.path, text)) do return
	persist_load()
	if !testing.expect(t, persist.restored_clean) do return
	// Updating an unrelated preference must also preserve the old switch.
	testing.expect(t, run_command(Set_Bell{dock = false}, {kind = .Internal}).ok)
	if !persist_disk_cycle(t, root, "legacy") do return
	st := state.settings
	testing.expect(t, st.bell_dock_off && !st.reduce_motion && st.keep_sessions == keep_sessions_default())
	for g in Bell_Group do testing.expect_value(t, bell_os_when(st, g), Os_When.Never)
	saved := workspace_json()
	testing.expect_value(t, notes_root(), fmt.tprintf("%s/main", root))
	testing.expect_value(t, folder_of(.Memory), fmt.tprintf("%s/mem", root))
	for key in ([]string{"notes_env_offered", "atlas_model", "review_model", "investigator_model", "atlas_learns", "learning_paused", "learning_resumed_ts", "review_disabled", "review_daily_token_budget", "atlas_auto_investigate"}) {
		testing.expectf(t, !strings.contains(saved, fmt.tprintf(`"%s":`, key)), "saved legacy key %s", key)
	}
	testing.expect(t, !st.atlas_learns, "a legacy pause must not turn Agent memory on")
	testing.expect(t, len(st.forgotten_projects) == 1 && st.forgotten_projects[0].cwd == fmt.tprintf("%s/gone", root))
	if !testing.expect(t, len(state.projects) == 1 && len(state.open_sessions) == 1) do return
	s := state.open_sessions[0]
	testing.expect(t, state.projects[0].name == "古" && s.project_id == state.projects[0].id && s.pi_session_id == "old")
	testing.expect(t, len(s.tabs) == 2 && s.tabs[1].title == "stay" && s.active_tab == s.tabs[1].id)
}

// Crash before rename: the only committed bytes are workspace.json. Exercise
// open and rename failures without chmod (which would not fail for root).
@(test)
persist_atomic_faults :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	root := tk_dir(t, "atomic")
	tk_env(t, "HOME", root)
	dir := fmt.tprintf("%s/missing/parent", root)
	persist_init(dir)
	persist_save()
	path := persist.path
	old, err := os.read_entire_file(path, context.temp_allocator)
	if !testing.expect(t, err == nil && len(old) > 0) do return
	tmp := fmt.tprintf("%s.tmp-0123456789abcdef", path)
	if !testing.expect(t, tk_write(tmp, `{"v":1,"settings":`)) do return
	tk_reset()
	persist_init(dir)
	persist_load()
	testing.expect(t, persist.restored_clean && !state.settings.reduce_motion)
	os.remove(tmp)
	// Inject a write failure. A failed save must neither damage the previous
	// file nor suppress the next explicit save.
	fsio_write_fail_hook = proc(_: string) -> bool {return true}
	testing.expect(t, run_command(Set_Reduce_Motion{on = true}).ok)
	persist_save()
	fsio_write_fail_hook = nil
	data, rerr := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, rerr == nil && string(data) == string(old), "failed save changed the committed file")
	persist_save()
	data, rerr = os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, rerr == nil && strings.contains(string(data), `"reduce_motion":true`), "retry did not commit")
	// Rename over a directory fails after writing the temporary file and cleans it up.
	testing.expect(t, write_atomic(dir, "refuse") != "")
	parent_entries, _ := os.read_all_directory_by_path(filepath.dir(dir), context.temp_allocator)
	for fi in parent_entries {
		testing.expect(t, !strings.contains(fi.name, ".tmp-"), "leftover temp file after failed rename")
	}
	testing.expect(t, write_atomic(fmt.tprintf("%s/child", path), "refuse") != "", "parent is a file")
	after, aerr := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, aerr == nil && string(after) == string(data))
}

@(test)
persist_legacy_mixed_panes :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	root := tk_dir(t, "legacy-layout")
	tk_env(t, "HOME", root)
	assert(tk_write(fmt.tprintf("%s/a.txt", root)) && tk_write(fmt.tprintf("%s/b.md", root)))
	legacy :: `{"v":1,"projects":[{"cwd":"$ROOT"}],"open_sessions":[{"pi_session_id":"old","cwd":"$ROOT",
	"tabs":[{"kind":"pi"},{"kind":"editor","path":"$ROOT/a.txt"},{"kind":"shell"},{"kind":"markdown","path":"$ROOT/b.md"}],
	"panes":{"tree":{"split":"right","ratio":0.4,"a":{"pane":0},"b":{"pane":1}},"tab_pane":[0,0,1,1],"active":[1,2],"focused":1},"active_tab":2}]}`
	text, _ := strings.replace_all(legacy, "$ROOT", root, context.temp_allocator)
	persist_init(root)
	assert(tk_write(persist.path, text))
	persist_load()
	for i in 0 ..< 2 {
		if !testing.expect(t, len(state.open_sessions) == 1 && len(state.open_sessions[0].tabs) == 4) do return
		s := &state.open_sessions[0]
		testing.expect_value(t, session_check(s), "")
		// the editor alone in the IDE; the Markdown tab back beside the shell it was saved with
		for tab, j in s.tabs do testing.expect_value(t, pane_tab_count(s, tab.pane), j >= 2 ? 2 : 1)
		testing.expect(t, tree_pane(&s.session_tree, s.tabs[3].pane) != nil && s.tabs[3].pane == s.tabs[2].pane)
		testing.expect(t, strings.contains(workspace_json(), `"ide_panes"`))
		if i == 0 && !persist_disk_cycle(t, root, "mixed panes") do return
	}
}

// A one-tree layout from before the IDE split whose focused pane, and another, leave the IDE
// nothing (shells and a Markdown preview there): the IDE's empty leaves go, and the saved active
// tab (an editor) is still the session's active tab, shown in the IDE. Dropping an empty leaf
// while the focused one is still empty must not read as "no active tab" (restore_panes). (What a
// later save keeps is the Session set's shown tab, "active_tab": a restore after it is not asked.)
@(test)
persist_legacy_active_tab_survives_empty_ide_leaf :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	root := tk_dir(t, "legacy-active")
	tk_env(t, "HOME", root)
	assert(tk_write(fmt.tprintf("%s/a.txt", root)) && tk_write(fmt.tprintf("%s/b.md", root)))
	legacy :: `{"v":1,"projects":[{"cwd":"$ROOT"}],"open_sessions":[{"pi_session_id":"old","cwd":"$ROOT",
	"tabs":[{"kind":"pi"},{"kind":"editor","path":"$ROOT/a.txt"},{"kind":"shell"},{"kind":"markdown","path":"$ROOT/b.md"},{"kind":"shell"}],
	"panes":{"tree":{"split":"right","ratio":0.4,"a":{"pane":0},"b":{"split":"down","ratio":0.5,"a":{"pane":1},"b":{"pane":2}}},"tab_pane":[0,0,1,2,1],"active":[1,2,3],"focused":1},"active_tab":1}]}`
	text, _ := strings.replace_all(legacy, "$ROOT", root, context.temp_allocator)
	if !testing.expect_value(t, workspace_restore(text), "") do return
	if !testing.expect(t, len(state.open_sessions) == 1 && len(state.open_sessions[0].tabs) == 5) do return
	s := &state.open_sessions[0]
	testing.expect_value(t, workspace_panes_check(), "")
	testing.expectf(t, s.active_tab == s.tabs[1].id && tree_active(&s.ide) == s.tabs[1].id, "the saved editor is still the active tab: %d", s.active_tab)
	testing.expect(t, len(s.ide.panes) == 1 && len(s.session_tree.panes) == 3)
	testing.expect(t, persist_disk_cycle(t, root, "legacy active"))
}

// A preview the user opened in the IDE says so ("ide") and keeps its place there, beside the code,
// across a save and a restore; one opened from the session stays in the Session set. Atlas has no
// IDE: a flag there (never written) changes nothing.
@(test)
persist_ide_preview_keeps_its_set :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	root := tk_dir(t, "ide-preview")
	tk_env(t, "HOME", root)
	tk_home(t, fmt.tprintf("%s/data", root))
	for f in ([]string{"p/a.txt", "p/R.md", "p/S.md", "h/N.md"}) do assert(tk_write(fmt.tprintf("%s/%s", root, f)))
	saved :: `{"v":1,"projects":[{"cwd":"$ROOT/p"}],"open_sessions":[{"pi_session_id":"s1","cwd":"$ROOT/p","session_dir":"","project":"$ROOT/p",
	"tabs":[{"kind":"pi"},{"kind":"editor","path":"$ROOT/p/a.txt"},{"kind":"markdown","path":"$ROOT/p/R.md","ide":true},{"kind":"markdown","path":"$ROOT/p/S.md"}],"active_tab":3,
	"ide_panes":{"tree":{"split":"right","ratio":0.500,"a":{"pane":0},"b":{"pane":1}},"tab_pane":[0,0,1,0],"active":[1,2],"focused":1}}],
	"home":{"pi_session_id":"h1","tabs":[{"kind":"pi"},{"kind":"markdown","path":"$ROOT/h/N.md","ide":true}],"active_tab":0}}`
	text, _ := strings.replace_all(saved, "$ROOT", root, context.temp_allocator)
	if !testing.expect_value(t, workspace_restore(text), "") do return
	for round in 0 ..< 2 {
		label := round == 0 ? "restored" : "saved and restored again"
		if why := workspace_panes_check(); !testing.expectf(t, why == "", "%s: %s", label, why) do return
		s, hs := &state.open_sessions[0], home_session()
		if !testing.expect(t, hs != nil && len(s.tabs) == 4 && len(hs.tabs) > 1, label) do return
		r, md := s.tabs[2], s.tabs[3]
		testing.expectf(t, ide_tab(s, r.kind) && tree_pane(&s.ide, r.pane) != nil && r.pane != s.tabs[1].pane && tree_pane(&s.ide, r.pane).active == r.id, "%s: the IDE preview beside the code", label)
		testing.expectf(t, !ide_tab(s, md.kind) && tree_pane(&s.session_tree, md.pane) != nil, "%s: the session's preview", label)
		testing.expectf(t, len(hs.ide.panes) == 0 && tree_pane(&hs.session_tree, hs.tabs[len(hs.tabs) - 1].pane) != nil, "%s: Atlas's preview in its strip", label)
		saved_now := workspace_json()
		testing.expectf(t, strings.count(saved_now, `"ide":true`) == 1, "%s: only the IDE preview says so", label)
		if round == 0 && !persist_disk_cycle(t, fmt.tprintf("%s/cycle", root), label) do return
	}
}

// An older Deckhand kept every Markdown tab, and Atlas's file tabs, in the IDE tree
// ("ide_panes"): Atlas has no IDE view and a preview reads beside the agent, so they come back in
// the Session set, in their session's first pane, not shown over what it showed. Editors of a
// project session stay where they were in its IDE. Saving that and restoring it again changes
// nothing (persist_disk_cycle), and the placement is the same after it.
@(test)
persist_ide_strays_come_back_in_session :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	root := tk_dir(t, "ide-strays")
	tk_env(t, "HOME", root)
	tk_home(t, fmt.tprintf("%s/data", root)) // Atlas comes back only with a data dir
	for f in ([]string{"p/a.txt", "p/c.txt", "p/R.md", "h/n.txt", "h/N.md"}) do assert(tk_write(fmt.tprintf("%s/%s", root, f)))
	old :: `{"v":1,"projects":[{"cwd":"$ROOT/p"}],"open_sessions":[{"pi_session_id":"s1","no_file":true,"cwd":"$ROOT/p","session_dir":"","project":"$ROOT/p",
	"tabs":[{"kind":"pi"},{"kind":"shell","title":"sh","cwd":"$ROOT/p"},{"kind":"editor","path":"$ROOT/p/a.txt"},{"kind":"markdown","path":"$ROOT/p/R.md"},{"kind":"editor","path":"$ROOT/p/c.txt"}],"active_tab":1,
	"panes":{"tree":{"split":"right","ratio":0.420,"a":{"pane":0},"b":{"pane":1}},"tab_pane":[0,1,0,0,0],"active":[0,1],"focused":1},
	"ide_panes":{"tree":{"split":"right","ratio":0.420,"a":{"pane":0},"b":{"pane":1}},"tab_pane":[0,0,0,1,1],"active":[2,3],"focused":1}}],
	"home":{"pi_session_id":"h1","tabs":[{"kind":"pi"},{"kind":"editor","path":"$ROOT/h/n.txt"},{"kind":"markdown","path":"$ROOT/h/N.md"}],"active_tab":0,
	"ide_panes":{"tree":{"split":"down","ratio":0.500,"a":{"pane":0},"b":{"pane":1}},"tab_pane":[0,0,1],"active":[1,2],"focused":1}}}`
	text, _ := strings.replace_all(old, "$ROOT", root, context.temp_allocator)
	if !testing.expect_value(t, workspace_restore(text), "") do return
	for round in 0 ..< 2 {
		label := round == 0 ? "the old file" : "saved and restored again"
		if !testing.expectf(t, len(state.open_sessions) == 2, "%s: sessions", label) do return
		if why := workspace_panes_check(); !testing.expectf(t, why == "", "%s: %s", label, why) do return
		s, hs := &state.open_sessions[0], home_session()
		if !testing.expect(t, hs != nil && !s.home && len(s.tabs) == 5, label) do return
		in_tree :: proc(s: ^Open_Session, tree: ^Pane_Tree, kind: string) -> (n: int) {
			for t in s.tabs do if tab_kind_name(t.kind) == kind && tree_pane(tree, t.pane) != nil do n += 1
			return
		}
		// the project session: its editors in the IDE (c.txt still beside a.txt's pane), the preview
		// in its Session set's first pane, behind the shell that pane showed
		testing.expectf(t, in_tree(s, &s.ide, "editor") == 2 && in_tree(s, &s.session_tree, "markdown") == 1, "%s: project sets", label)
		testing.expectf(t, len(s.ide.panes) == 2 && s.tabs[2].pane != s.tabs[4].pane, "%s: the IDE layout", label)
		first := pane_leaf_order(&s.session_tree)[0]
		testing.expectf(t, s.tabs[3].pane == first && tree_pane(&s.session_tree, first).active == s.tabs[0].id, "%s: the preview's place", label)
		// Atlas: no IDE tree at all; both file tabs in its own strip
		testing.expectf(t, len(hs.ide.panes) == 0 && in_tree(hs, &hs.session_tree, "editor") == 1 && in_tree(hs, &hs.session_tree, "markdown") == 1, "%s: Atlas's tabs", label)
		saved := workspace_json()
		home_at := strings.index(saved, `"home":`)
		testing.expectf(t, home_at > 0 && !strings.contains(saved[home_at:], `"ide_panes"`), "%s: Atlas saves no IDE layout", label)
		if round == 0 && !persist_disk_cycle(t, fmt.tprintf("%s/cycle", root), label) do return
	}
}
