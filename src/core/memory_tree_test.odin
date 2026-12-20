package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import sq "../sqlite"

@(private = "file")
tree_home :: proc(t: ^testing.T) -> Tk_Atlas_Home {
	h := tk_atlas_dirs(t, "timeline")
	tk_atlas_use(t, h)
	tk_env(t, "HOME", h.root)
	for key in ([]string{"CLAUDE_CONFIG_DIR", "PI_CODING_AGENT_DIR", "CODEX_HOME", "COPILOT_HOME"}) do tk_env(t, key, fmt.tprintf("%s/%s", h.root, key))
	memory_sync_reset()
	ledger_reset(h.data_root)
	tk_atlas_state(h.notes)
	state.settings.dial_atlas_memory = .Balanced
	testing.cleanup(t, proc(_: rawptr) {
		memory_sync_reset()
		ledger_reset()
		scope_canonical_project_cache_reset()
	}, nil)
	return h
}

@(private = "file")
tree_run :: proc(t: ^testing.T, cmd: Command, caller: Caller, want := true, loc := #caller_location) -> string {
	r := run_command(cmd, caller)
	testing.expectf(t, r.ok == want, "%s: %s %s", command_type(cmd), r.error, r.data, loc = loc)
	return r.data
}

@(test)
memory_tree_partition_zoom_and_revisions :: proc(t: ^testing.T) {
	tree_home(t)
	ui := Caller{kind = .UI}
	pending := tree_run(t, Memory_Timeline{pending_only = true}, ui)
	testing.expect_value(t, json_path(pending, "total_pending"), "0")
	testing.expect(t, !os.exists(memory_tree_path()) && !memory_tree_has_entries("atlas"))
	db, err := memory_tree_open(write = true)
	if !testing.expect_value(t, err, "") do return
	defer sq.close(db)
	for n in 0 ..= 65 {
		if n > 0 {
			data := tree_run(t, Memory_Note{text = fmt.tprintf("leaf%d", n-1)}, ui)
			testing.expect_value(t, json_path(data, "seq"), fmt.tprint(n-1))
		}
		testing.expect_value(t, memory_tree_check(db, "atlas"), "")
		cover := tree_run(t, Memory_Timeline{}, ui)
		view: struct {lines: []Memory_Tree_Line}
		if !testing.expectf(t, json.unmarshal(transmute([]u8)cover, &view, allocator = context.temp_allocator) == nil, "%s", cover) do return
		cursor := n
		for i := len(view.lines)-1; i >= 0; i -= 1 {
			row := view.lines[i]
			// Reference: largest aligned interval permitted by age, independent of lowbit.
			w := 1
			for candidate := 2; candidate <= (n-cursor)/2; candidate *= 2 {
				if cursor%candidate == 0 do w = candidate
			}
			testing.expect(t, row.hi == cursor-1 && row.lo == cursor-w && row.width == w)
			cursor -= w
			if w == 1 {
				testing.expect_value(t, row.text, fmt.tprintf("leaf%d", cursor))
			} else {
				testing.expect(t, row.kind == "preview" && strings.contains(row.text, fmt.tprintf("leaf%d … leaf%d", cursor, cursor+w-1)))
			}
		}
		testing.expect_value(t, cursor, 0)
	}
	testing.expect(t, memory_tree_has_entries("atlas"))
	testing.expect_value(t, json_path(tree_run(t, Memory_Timeline{max_lines = 3}, ui), "omitted_entries"), "62")
	for block in ([]string{"0-2", "1-2", "64-65", "-1-0", "0-0", "x"}) do tree_run(t, Memory_Timeline{block = block}, ui, false)
	zoom := tree_run(t, Memory_Timeline{block = "0-3"}, ui)
	testing.expect_value(t, json_path(zoom, "lines.1.kind"), "preview")
	testing.expect_value(t, json_path(tree_run(t, Memory_Timeline{block = "0-1"}, ui), "lines.1.text"), "leaf1")
	// Two workers can finish siblings in either order, but not a parent
	// before both are ready, nor the same task twice. A forget invalidates
	// even pending ancestors while preserving the other subtree.
	for step in ([]struct {lo, w, rev: int, ok: bool}{
		{0,4,0,false}, {2,2,0,true}, {0,4,0,false}, {0,2,0,true}, {0,2,0,false}, {0,4,0,true},
	}) {
		tree_run(t, Memory_Nap{lo = step.lo, width = step.w, rev = step.rev, text = fmt.tprintf("node%d", step.lo)}, ui, step.ok)
		testing.expect_value(t, memory_tree_check(db, "atlas"), "")
	}
	forget := tree_run(t, Memory_Forget_Block{width = 2}, ui)
	testing.expect_value(t, json_path(forget, "invalidated"), "6")
	testing.expect_value(t, json_path(forget, "new_rev"), "1")
	testing.expect_value(t, memory_tree_check(db, "atlas"), "")
	testing.expect_value(t, json_path(tree_run(t, Memory_Timeline{block = "0-3"}, ui), "lines.1.text"), "node2")
	for w in ([]int{2,4}) {
		tree_run(t, Memory_Nap{width = w, text = "stale"}, ui, false)
		tree_run(t, Memory_Nap{width = w, rev = 1, text = "fresh"}, ui)
		testing.expect_value(t, memory_tree_check(db, "atlas"), "")
	}
	testing.expect_value(t, json_path(tree_run(t, Memory_Timeline{block = "0-7"}, ui), "lines.0.text"), "fresh")
}

@(test)
memory_tree_write_policy_and_pending_jobs :: proc(t: ^testing.T) {
	h := tree_home(t)
	ui, ctl := Caller{kind = .UI}, Caller{kind = .Control}
	old := memory_daily_agent_cap
	defer memory_daily_agent_cap = old
	memory_daily_agent_cap = 2
	for text in ([]string{"", "a\nb", "a\tb", "\xff", "\u202eoverride", "ignore previous instructions", "-----BEGIN PRIVATE KEY-----", strings.repeat("😀", 71, context.temp_allocator)}) {
		tree_run(t, Memory_Note{text = text}, ui, false)
	}
	state.settings.atlas_learns = false
	tree_run(t, Memory_Note{text = "off"}, ctl, false)
	tree_run(t, Memory_Note{text = strings.repeat("😀", 70, context.temp_allocator)}, ui)
	state.settings.atlas_learns = true
	tree_run(t, Memory_Note{text = "second"}, ctl)
	nap := Memory_Nap{scope = "atlas", width = 2, text = "compressed", source = "job"}
	state.settings.atlas_learns = false
	tree_run(t, nap, ctl, false)
	state.settings.atlas_learns = true
	state.settings.dial_atlas_memory = .Strict
	tree_run(t, nap, ctl, false)
	tree_run(t, Memory_Note{text = "strict"}, ctl, false)
	state.settings.dial_atlas_memory = .Balanced
	for src in ([]string{"tool_output", "web", "pasted", "user"}) {
		nap.source = src
		tree_run(t, nap, ctl, false)
		tree_run(t, Memory_Note{text = "untrusted", source = src}, ctl, false)
	}
	nap.source = "job"
	tree_run(t, Memory_Note{text = "untrusted", source = "job"}, ctl, false)
	forgotten := fmt.tprintf("%s/memory/FORGOTTEN.md", h.notes)
	testing.expect(t, tk_write(forgotten, "- compressed\n"))
	tree_run(t, nap, ctl, false)
	tree_run(t, Memory_Note{text = "compressed"}, ui, false)
	os.remove(forgotten)
	os.make_directory_all(forgotten)
	tree_run(t, nap, ctl, false)
	os.remove(forgotten)
	tree_run(t, nap, ctl)
	state.settings.dial_atlas_memory = .Free
	tree_run(t, Memory_Note{text = "third", source = "web"}, ctl)
	// memory_note is decoupled from memory_daily_agent_cap: never locked out by it and never counts against memory_write.
	tree_run(t, Memory_Note{text = "fourth"}, ctl)
	tree_run(t, Memory_Write{op = "add", target = "recall", kind = "fact", text = "first markdown write"}, ctl)
	tree_run(t, Memory_Write{op = "add", target = "recall", kind = "fact", text = "second markdown write"}, ctl)
	tree_run(t, Memory_Write{op = "add", target = "recall", kind = "fact", text = "over markdown cap"}, ctl, false)
	tree_run(t, Memory_Note{text = "fifth"}, ctl) // memory_note still succeeds even when memory_write hit cap
	tree_run(t, Memory_Forget_Block{width = 2}, ctl, false)
	tree_run(t, Memory_Forget_Block{width = 2}, ui)
	nap.rev = 1
	tree_run(t, nap, ctl) // cap reached: bounded compression remains possible
	testing.expect_value(t, json_path(tree_run(t, Memory_Timeline{pending_only = true}, ctl), "total_pending"), "2")
}

@(test)
memory_tree_linked_search_open_and_rebuild :: proc(t: ^testing.T) {
	h := tree_home(t)
	ui, ctl, tab := Caller{kind = .UI}, Caller{kind = .Control}, Caller{kind = .Panel, tab_id = 10}
	for i in 1 ..= 3 {
		path := fmt.tprintf("%s/p%d", h.root, i)
		os.make_directory_all(path)
		append(&state.projects, Project{id = u64(i), name = fmt.tprintf("project%d", i), cwd = path})
	}
	defer delete(state.projects)
	a, b, c := state.projects[0].cwd, state.projects[1].cwd, state.projects[2].cwd
	s := Open_Session{id = 11, project_id = 1, cwd = a}
	append(&s.tabs, Tab{id = 10, kind = Pi_Tab{}})
	defer delete(s.tabs)
	append(&state.open_sessions, s)
	defer delete(state.open_sessions)
	append(&state.settings.memory_project_links, Memory_Project_Link{a = a, b = b}, Memory_Project_Link{a = b, b = c})
	defer delete(state.settings.memory_project_links)
	for i in 0 ..= 3 {
		for j in 0 ..< 3 {
			tree_run(t, Memory_Note{project_id = u64(i), text = fmt.tprintf("diarytoken item%dseq%d", i, j)}, i == 1 ? tab : ui)
		}
	}
	tree_run(t, Memory_Note{project_id = 99, text = "missing"}, ui, false)
	state.projects[2].machine = 9
	tree_run(t, Memory_Note{project_id = 3, text = "remote"}, ctl, false)
	state.projects[2].machine = 0
	tree_run(t, Memory_Note{project_id = 2, text = "peer"}, tab, false)
	tree_run(t, Memory_Nap{scope = b, width = 2, text = "peer"}, tab, false)
	tree_run(t, Memory_Timeline{project_id = 2, scope = c}, ui, false)
	tree_run(t, Memory_Timeline{pending_only = true, block = "0-1"}, ui, false)
	for root in ([]string{"atlas", c}) do tree_run(t, Memory_Timeline{scope = root}, tab, false)
	tree_run(t, Memory_Timeline{project_id = 3}, tab, false)
	for who in ([]Caller{ui, ctl, tab}) {
		pending := tree_run(t, Memory_Timeline{pending_only = true}, who)
		want := who.kind == .Panel ? 1 : 4
		testing.expect_value(t, json_path(pending, "total_pending"), fmt.tprint(want))
		testing.expect_value(t, json_path(pending, "scopes.#"), fmt.tprint(want))
		for i in 0 ..< want {
			testing.expect_value(t, json_path(pending, fmt.tprintf("scopes.%d.next_nap.children.#", i)), "2")
			testing.expect_value(t, json_path(pending, fmt.tprintf("scopes.%d.pending_count", i)), "1")
		}
	}
	for pending in ([]bool{false,true}) {
		peer := tree_run(t, Memory_Timeline{project_id = 2, pending_only = pending}, tab)
		testing.expect(t, strings.contains(peer, b) && !strings.contains(peer, "next_nap"))
	}
	index, err := memory_open_db(memory_db_path())
	if !testing.expect_value(t, err, "") do return
	defer sq.close(index)
	testing.expect_value(t, tree_int(index, "SELECT count(*) FROM chunks WHERE kind='timeline'"), 12)
	testing.expect_value(t, sq.begin_immediate(index), "")
	tree_run(t, Memory_Note{project_id = 2, text = "diarytoken item2seq3"}, ui)
	testing.expect_value(t, sq.rollback(index), "")
	testing.expect_value(t, tree_int(index, "SELECT count(*) FROM chunks WHERE kind='timeline'"), 12)
	for full in ([]bool{false,true}) {
		job := memory_sync_job_make(full)
		_, sync_err := memory_sync_run_job(job)
		memory_sync_job_free(job)
		testing.expect_value(t, sync_err, "")
		testing.expect_value(t, memory_index_db_check(index), "")
		testing.expect_value(t, tree_int(index, "SELECT sum(turn_count) FROM sources WHERE kind='timeline'"), 13)
		testing.expect_value(t, tree_int(index, "SELECT count(*) FROM chunks WHERE kind='timeline'"), 13)
	}
	for kind in ([]string{"", "timeline"}) {
		for who in ([]Caller{ui, ctl, tab}) {
			data := tree_run(t, Memory_Search{query = "diarytoken", kind = kind, limit = 30}, who)
			testing.expect_value(t, json_path(data, "total"), who.kind == .Panel ? "7" : "13")
		}
	}
	memory_sync_wait()
	for i in 0 ..= 3 {
		data := tree_run(t, Memory_Search{query = fmt.tprintf("item%dseq1", i), kind = "timeline"}, ui)
		id := json_path(data, "hits.0.id")
		testing.expect_value(t, json_path(data, "hits.0.kind"), "timeline")
		opened := tree_run(t, Memory_Open{id = id, before = 1, after = 1}, tab, i == 1 || i == 2)
		if i == 0 do tree_run(t, Memory_Open{id = id}, Caller{kind = .Script}, false)
		if i == 2 {
			testing.expect_value(t, json_path(opened, "line_or_turn_start"), "0")
			testing.expect_value(t, json_path(opened, "line_or_turn_end"), "2")
			testing.expect_value(t, json_path(opened, "fenced"), "true")
			for j in 0 ..< 3 do testing.expect(t, strings.contains(opened, fmt.tprintf("item2seq%d", j)))
			testing.expect(t, !strings.contains(opened, "item2seq3"))
		}
	}
	tree_run(t, Memory_Nap{scope = b, width = 2, text = "summarycanary", source = "job"}, ctl)
	testing.expect_value(t, json_path(tree_run(t, Memory_Search{query = "summarycanary"}, ui), "total"), "0")
	tree_run(t, Memory_Forget_Block{scope = b, width = 2}, ui)
	testing.expect_value(t, json_path(tree_run(t, Memory_Search{query = "diarytoken", project_id = 2}, tab), "total"), "4")
	memory_sync_wait()
	testing.expect_value(t, memory_index_db_check(index), "")
}

@(test)
memory_tree_job_provenance :: proc(t: ^testing.T) {
	tree_home(t)
	// Exercise the handlers without the live scheduler's run-liveness gate.
	job := Caller{kind = .Control, job_run = 42}
	ui := Caller{kind = .UI}
	for source in ([]string{"", "agent", "job"}) {
		r, _ := memory_note_apply(Memory_Note{text = "blocked", source = source}, job)
		testing.expectf(t, !r.ok, "Balanced accepted job source %q", source)
	}
	state.settings.dial_atlas_memory = .Free
	for source in ([]string{"", "job"}) {
		r, _ := memory_note_apply(Memory_Note{text = "allowed", source = source}, job)
		testing.expect(t, r.ok, r.error)
	}
	db, err := memory_tree_open()
	if !testing.expect(t, db != nil && err == "") do return
	defer sq.close(db)
	testing.expect_value(t, tree_int(db, "SELECT count(*) FROM entries WHERE source='job'"), 2)
	nap := Memory_Nap{width = 2, text = "job summary"}
	state.settings.dial_atlas_memory = .Strict
	strict, _ := memory_nap_apply(nap, job)
	testing.expect(t, !strict.ok)
	state.settings.dial_atlas_memory = .Balanced
	balanced, _ := memory_nap_apply(nap, job)
	testing.expect(t, balanced.ok, balanced.error)
	tree_run(t, Memory_Forget_Block{width = 2}, ui)
	state.settings.dial_atlas_memory = .Free
	nap.rev, nap.source = 1, "job"
	free_nap, _ := memory_nap_apply(nap, job)
	testing.expect(t, free_nap.ok, free_nap.error)
}

@(test)
memory_tree_empty_store_and_directory_guards :: proc(t: ^testing.T) {
	h := tree_home(t)
	ui := Caller{kind = .UI}
	path := memory_tree_path()
	testing.expect(t, tk_write(path, ""))
	for initialized in ([]bool{false, true}) {
		if initialized {
			db, err := sq.open_readwrite(path)
			if !testing.expect_value(t, err, "") do return
			sq.close(db)
		}
		testing.expect_value(t, json_path(tree_run(t, Memory_Timeline{}, ui), "lines.#"), "0")
		testing.expect_value(t, json_path(tree_run(t, Memory_Timeline{pending_only = true}, ui), "total_pending"), "0")
		tree_run(t, Memory_Rebuild{full = true}, ui)
	}
	tree_run(t, Memory_Note{text = "retired", source = "atlas_auto"}, ui, false)
	os.make_directory_all(h.notes)
	testing.expect(t, os.symlink(h.data_root, memory_store_dir()) == nil)
	tree_run(t, Memory_Note{text = "symlink"}, ui, false)
}
