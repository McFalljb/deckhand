package core

// One read-only worker per UI host. Its input owns every string: a Rescan,
// handoff or account change can replace the live stores while the worker runs.
import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:thread"
import "core:time"
import sq "../sqlite"

Ui_Library :: struct {
	worker: ^thread.Thread,
	pending, ready: ^Library_Scan,
	stamp: u64,
	at: time.Tick,
}

Library_Scan :: struct {
	arena: virtual.Arena,
	stamp: u64,
	web: bool,
	main, home: string,
	projects: map[string]u64,
	scope: Memory_Scope,
	json: string,
	hash: u64,
}

@(private = "file")
library_free :: proc(scan: ^Library_Scan) {
	if scan == nil do return
	virtual.arena_destroy(&scan.arena)
	free(scan, runtime.heap_allocator())
}

// Never wait for a running worker on the frame. A window replica advances
// its private view generation; only the owning core advances State.version.
ui_library_poll :: proc(cache: ^Ui_Library, wait := false) -> bool {
	if cache.worker == nil || (!wait && !thread.is_done(cache.worker)) do return false
	thread.join(cache.worker)
	thread.destroy(cache.worker)
	cache.worker = nil
	if cache.pending.stamp != cache.stamp {
		library_free(cache.pending)
		cache.pending = nil
		return true
	}
	library_free(cache.ready)
	cache.ready, cache.pending = cache.pending, nil
	cache.at = time.tick_now()
	return true
}

ui_library_free :: proc(cache: ^Ui_Library) {
	ui_library_poll(cache, wait = true)
	library_free(cache.ready)
	cache^ = {}
}

// Who reads the snapshot: the finder and palette (not their file, new-session and folder
// pages), and the Dry Dock yard, which resumes each dock's indexed sessions.
ui_library_wanted :: proc(s: ^State) -> bool {
	focus := ui_focus_widget(s.focus_widget)
	if focus == "picker" || focus == "palette" {
		switch s.focus_widget {
		case "palette:open_file", "picker:new", "picker:new_chat", "picker:open_folder": return false
		}
		return true
	}
	return s.layout.left_tab == .Docks
}

ui_library_request :: proc(cache: ^Ui_Library, s: ^State, cp: ^Ui_Control_Plane, web: bool) {
	if !ui_library_wanted(s) do return
	main := !web && s.focus_widget == "picker:add_project" ? s.settings.home_dir : ""
	sc := Memory_Scope{allow_pi = true, all_accounts = !web}
	for h in cp.harnesses {
		if h.id == "claude" do sc.claude_account = h.chosen_dir
		if h.id == "codex" do sc.codex_account = h.chosen_dir
	}
	discover := !web && s.focus_widget == "picker:add_project"
	stamp := ui_view_hash(fmt.tprintf("%v:%v:%s\x00%s\x00%s", web, discover, main, sc.claude_account, sc.codex_account))
	for &p in s.projects do if p.machine == 0 && !p.missing do stamp = (stamp ~ ui_view_hash(p.cwd) ~ p.id) * 1099511628211
	cache.stamp = stamp
	if cache.ready != nil && stamp != cache.ready.stamp {
		library_free(cache.ready)
		cache.ready = nil
	}
	if cache.worker != nil || cache.ready != nil && time.tick_since(cache.at) < 30*time.Second do return
	context.allocator = runtime.heap_allocator()
	x := new(Library_Scan)
	if virtual.arena_init_growing(&x.arena) != nil {free(x); return}
	a := virtual.arena_allocator(&x.arena)
	x.web, x.stamp, x.scope = web, stamp, sc
	x.scope.claude_account = strings.clone(sc.claude_account, a)
	x.scope.codex_account = strings.clone(sc.codex_account, a)
	x.main = strings.clone(main, a)
	if discover do x.home = os.get_env("HOME", a)
	x.projects = make(map[string]u64, a)
	for &p in s.projects do if p.machine == 0 && p.cwd != "" && !p.missing do x.projects[strings.clone(p.cwd, a)] = p.id
	cache.pending = x
	cache.worker = thread.create_and_start_with_poly_data(x, library_worker, runtime.default_context())
}

@(private = "file")
library_worker :: proc(x: ^Library_Scan) {
	defer if platform.wake != nil do platform.wake()
	b := strings.builder_make(virtual.arena_allocator(&x.arena))
	strings.write_string(&b, `{"repositories":[`)
	if !x.web && (x.main != "" || x.home != "") {
		roots := make([dynamic]string, context.temp_allocator)
		if x.main != "" do append(&roots, x.main, fmt.tprintf("%s/projects", x.main))
		if x.home != "" do for name in ([]string{"Projects", "projects", "Developer", "Code", "code", "src", "workspace", "workspace/projects"}) do append(&roots, fmt.tprintf("%s/%s", x.home, name))
		seen := make(map[string]bool, context.temp_allocator)
		repos := make([dynamic]string, context.temp_allocator)
		for root in roots {
			if root == "" || !filepath.is_abs(root) do continue
			entries, err := os.read_all_directory_by_path(root, context.temp_allocator)
			if err != nil do continue
			for e in entries {
				if e.type != .Directory || strings.has_prefix(e.name, ".") || !is_repo_root(e.fullpath) do continue
				path := real_path(e.fullpath)
				if path in x.projects || seen[path] do continue
				seen[path] = true
				append(&repos, path)
			}
		}
		slice.sort(repos[:])
		for path, i in repos {
			if i > 0 do strings.write_byte(&b, ',')
			json_quote(&b, path)
		}
	}
	strings.write_string(&b, `],"branches":{`)
	n := 0
	for dir, id in x.projects {
		runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
		head, _, _, err := subagent_read_file_bounded_nofollow(fmt.tprintf("%s/.git/HEAD", dir), 512)
		if err != "" || !strings.has_prefix(head, "ref: refs/heads/") do continue
		branch := strings.trim_space(strings.trim_prefix(head, "ref: refs/heads/"))
		if branch == "" || strings.has_prefix(branch, "/") || strings.contains_any(branch, "\n\r\x00") do continue
		if n > 0 do strings.write_byte(&b, ',')
		n += 1
		fmt.sbprintf(&b, `"%d":`, id)
		json_quote(&b, branch)
	}
	strings.write_string(&b, `},"history":[`)
	if dir := data_dir(context.temp_allocator); dir != "" do library_history(&b, x, fmt.tprintf("%s/%s", real_path(dir), MEMORY_DB_NAME))
	strings.write_string(&b, `]}`)
	x.json = strings.to_string(b)
	x.hash = ui_view_hash(x.json)
}

// Supplement the selected project's listing from the existing index, scoped
// like memory_sessions. A handle is only for matching; open_session still
// resolves and validates a harness-native id against the registered project.
@(private = "file")
library_history :: proc(b: ^strings.Builder, x: ^Library_Scan, path: string) {
	db, err := sq.open_readonly_wal(path)
	if err != "" || db == nil do return
	defer sq.close(db)
	q := strings.builder_make(context.temp_allocator)
	strings.write_string(&q, `SELECT s.path, s.project_path, s.harness, s.title, s.session_id, s.mtime_ns/1000000000
		FROM sources s WHERE s.kind='transcript' AND s.is_subagent=0 AND s.session_id!=''`)
	binds := make([dynamic]string, context.temp_allocator)
	_ = memory_append_sources_scope_where(&q, &binds, x.scope)
	strings.write_string(&q, ` ORDER BY s.mtime_ns DESC`)
	st, why := sq.prepare(db, strings.to_string(q))
	if why != "" do return
	defer sq.finalize(st)
	for v, i in binds do sq.bind_text(st, i+1, v)
	n := 0
	for sq.step(st) == sq.ROW && len(strings.to_string(b^)) < 2<<20 {
		runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
		project := x.projects[sq.column_text(st, 1)]
		if project == 0 do continue
		name, harness := filepath.base(sq.column_text(st, 0)), sq.column_text(st, 2)
		id := ""
		switch harness {
		case "pi": id = session_id_from_name(name)
		case "claude": id = strings.trim_suffix(name, ".jsonl")
		case "codex":
			stem, _ := codex_rollout_stem(name)
			if len(stem) < 37 do continue
			id = stem[len(stem)-36:]
			if !codex_id_ok(id) do continue
		case: continue
		}
		if !claude_id_ok(id) || !memory_session_id_valid(sq.column_text(st, 4)) do continue
		if n > 0 do strings.write_byte(b, ',')
		n += 1
		fmt.sbprintf(b, `{{"indexed":true,"project_id":%d`, project)
		uv_s(b, `,"id":`, id)
		uv_s(b, `,"harness":`, harness)
		uv_s(b, `,"title":`, uv_red(cut_utf8(sq.column_text(st, 3), 160), !x.web))
		uv_s(b, `,"memory_id":`, sq.column_text(st, 4))
		fmt.sbprintf(b, `,"updated_ts":%d`, max(0, sq.column_int64(st, 5)))
		strings.write_byte(b, '}')
	}
}
