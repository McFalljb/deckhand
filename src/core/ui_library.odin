package core

// Independent history and repository scans per UI host. Its input owns every string: a Rescan,
// handoff or account change can replace the live stores while the worker runs.
import "base:runtime"
import "core:c"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"
import sq "../sqlite"

Ui_Library :: struct {
	using history: Library_Cache,
	repos: Library_Cache,
	view: string,
	view_stamp, view_hash: u64,
}

Library_Cache :: struct {
	worker: ^thread.Thread,
	pending, ready: ^Library_Scan,
	stamp: u64,
	at: time.Tick,
	palette: bool,
	checked: map[Disk_Stamp]bool, // lent to the sole history worker until join
}

Library_Row :: struct {id: string, end: int}

Library_Scan :: struct {
	arena: virtual.Arena,
	stamp: u64,
	web, discover: bool,
	main, home: string,
	projects: map[string]u64,
	scope: Memory_Scope,
	rows: [dynamic]Library_Row,
	claude_dirs: []string,
	transcripts: map[string]bool, // scoped Claude paths, worker only
	previous, checked: map[Disk_Stamp]bool,
	more: bool,
	json: string,
	hash: u64,
}

@(private = "file")
library_free :: proc(scan: ^Library_Scan) {
	if scan == nil do return
	delete(scan.previous)
	delete(scan.checked)
	virtual.arena_destroy(&scan.arena)
	free(scan, runtime.heap_allocator())
}

// Never wait for a running worker on the frame. A window replica advances
// its private view generation; only the owning core advances State.version.
ui_library_poll :: proc(cache: ^Ui_Library, wait := false) -> bool {
	history := library_poll(&cache.history, wait)
	repos := library_poll(&cache.repos, wait)
	return history || repos
}

@(private = "file")
library_poll :: proc(cache: ^Library_Cache, wait: bool) -> bool {
	if cache.worker == nil || (!wait && !thread.is_done(cache.worker)) do return false
	thread.join(cache.worker)
	thread.destroy(cache.worker)
	cache.worker = nil
	// A superseded snapshot still did valid file work. Only the worker may
	// reuse it, and only after checking the live file's identity and stamp.
	cache.checked, cache.pending.checked = cache.pending.checked, nil
	if cache.pending.stamp != cache.stamp {
		library_free(cache.pending)
		cache.pending = nil
		return true
	}
	library_free(cache.ready)
	cache.ready, cache.pending = cache.pending, nil
	cache.at = time.tick_now()
	if cache.ready.more do cache.at = {}
	return true
}

ui_library_free :: proc(cache: ^Ui_Library) {
	ui_library_poll(cache, wait = true)
	library_free(cache.ready)
	library_free(cache.repos.ready)
	delete(cache.history.checked)
	delete(cache.view, runtime.heap_allocator())
	cache^ = {}
}

// Who reads the snapshot: the finder and palette (not their file, new-session, flags and folder
// pages), and the Dry Dock yard, which resumes each dock's indexed sessions.
ui_library_wanted :: proc(s: ^State) -> bool {
	focus := ui_focus_widget(s.focus_widget)
	if focus == "picker" || focus == "palette" {
		switch s.focus_widget {
		case "palette:open_file", "palette:goto_symbol", "picker:new", "picker:new_chat", "picker:open_folder",
		     "picker:new_session", "picker:choose", "picker:new_session_flags":
			return false
		}
		if strings.has_prefix(s.focus_widget, "picker:new_") && strings.has_suffix(s.focus_widget, "_tab_flags") {
			return false
		}
		return true
	}
	return s.layout.left_tab == .Docks
}

ui_library_request :: proc(cache: ^Ui_Library, s: ^State, cp: ^Ui_Control_Plane, web: bool) {
	palette := s.focus_widget == "palette"
	if palette && !cache.history.palette do cache.history.at = {}
	cache.history.palette = palette
	if !ui_library_wanted(s) do return
	sc := Memory_Scope{allow_pi = true, all_accounts = !web}
	claude_dirs: []string
	for h in cp.harnesses {
		if h.id == "claude" do sc.claude_account, claude_dirs = h.chosen_dir, h.account_dirs
		if h.id == "codex" do sc.codex_account = h.chosen_dir
	}
	projects: u64
	for dir in claude_dirs do projects = (projects ~ ui_view_hash(dir)) * 1099511628211
	for &p in s.projects do if p.machine == 0 && !p.missing do projects = (projects ~ ui_view_hash(p.cwd) ~ p.id) * 1099511628211
	stamp := projects ~ ui_view_hash(fmt.tprintf("%v:%s\x00%s", web, sc.claude_account, sc.codex_account))
	stamp ~= s.selected_project
	for list in ([][]Claude_Disk{s.claude_disk[:], s.claude_disk_chats[:]}) do for &d in list {
		if d.listed && d.harness == .Claude do stamp = (stamp ~ ui_view_hash(d.path) ~ u64(d.modified._nsec)) * 1099511628211
	}
	library_request(&cache.history, s, stamp, web, sc, false, claude_dirs)
	if !web && s.focus_widget == "picker:add_project" {
		library_request(&cache.repos, s, projects ~ ui_view_hash(s.settings.home_dir), false, {}, true)
	}
}

@(private = "file")
library_request :: proc(cache: ^Library_Cache, s: ^State, stamp: u64, web: bool, sc: Memory_Scope, discover: bool, claude_dirs: []string = nil) {
	cache.stamp = stamp
	if cache.ready != nil && cache.ready.stamp != stamp {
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
	x.discover = discover
	if discover {
		x.main = strings.clone(s.settings.home_dir, a)
		x.home = os.get_env("HOME", a)
	} else {
		x.claude_dirs = make([]string, len(claude_dirs), a)
		for dir, i in claude_dirs do if !web || dir == sc.claude_account do x.claude_dirs[i] = strings.clone(dir, a)
		x.transcripts = make(map[string]bool, a)
		for list in ([][]Claude_Disk{s.claude_disk[:], s.claude_disk_chats[:]}) do for &d in list {
			if d.listed && d.harness == .Claude && d.path != "" do x.transcripts[strings.clone(d.path, a)] = true
		}
		x.previous, cache.checked = cache.checked, nil
		x.checked = make(map[Disk_Stamp]bool, runtime.heap_allocator())
	}
	x.projects = make(map[string]u64, a)
	for &p in s.projects do if p.machine == 0 && p.cwd != "" && !p.missing do x.projects[strings.clone(p.cwd, a)] = p.id
	// A nil init context lets Odin destroy the thread's default temp arena.
	cache.worker = thread.create_and_start_with_poly_data(x, library_worker)
	if cache.worker == nil {library_free(x); return}
	cache.pending = x
}

@(private = "file")
library_worker :: proc(x: ^Library_Scan) {
	defer if platform.wake != nil do platform.wake()
	b := strings.builder_make(virtual.arena_allocator(&x.arena))
	if x.discover {
		strings.write_string(&b, `,"repositories":[`)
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
		strings.write_byte(&b, ']')
	} else {
		library_sessions(&b, x)
	}
	x.json = strings.to_string(b)
	x.hash = ui_view_hash(x.json)
	when TEST_HOOKS && ODIN_TEST do library_watch_temp_free(x)
}

@(private = "file")
library_sessions :: proc(b: ^strings.Builder, x: ^Library_Scan) {
	strings.write_string(b, `{"branches":{`)
	n := 0
	for dir, id in x.projects {
		runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
		head, _, _, err := subagent_read_file_bounded_nofollow(fmt.tprintf("%s/.git/HEAD", dir), 512)
		if err != "" || !strings.has_prefix(head, "ref: refs/heads/") do continue
		branch := strings.trim_space(strings.trim_prefix(head, "ref: refs/heads/"))
		if branch == "" || strings.has_prefix(branch, "/") || strings.contains_any(branch, "\n\r\x00") do continue
		if n > 0 do strings.write_byte(b, ',')
		n += 1
		fmt.sbprintf(b, `"%d":`, id)
		json_quote(b, branch)
	}
	strings.write_string(b, `},"history":[`)
	if dir := data_dir(context.temp_allocator); dir != "" do library_history(b, x, fmt.tprintf("%s/%s", real_path(dir), MEMORY_DB_NAME))
	strings.write_byte(b, ']')
	// Only emit matching IDs, not paths or transcript content. Finish the SQLite
	// query first; this work never holds a reader open or runs on input frames.
	roots := make(map[string]string, context.temp_allocator)
	for dir in x.claude_dirs do if dir != "" {
		alias := fmt.tprintf("%s/projects", dir)
		if root := fs_real(alias); root != "" do roots[alias], roots[root] = root, root
	}
	// An ID may appear in more than one account. Any conflicting or unknown
	// copy wins over a mirror, since the palette deduplicates by ID.
	verdict := make(map[string]bool, virtual.arena_allocator(&x.arena))
	// Unchecked candidates stay visible. Bound cold work to a transcript's
	// worth of bytes per pass, finishing the last file before yielding.
	budget := i64(MEMORY_MAX_TRANSCRIPT_BYTES)
	for path in x.transcripts {
		runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
		alias := filepath.dir(filepath.dir(path))
		root := roots[alias]
		if !strings.has_suffix(path, ".jsonl") do continue
		id := strings.trim_suffix(filepath.base(path), ".jsonl")
		if !claude_id_ok(id) || strings.has_prefix(id, "c1a0deb0-1d6e-") do continue
		if prior, seen := verdict[id]; seen && !prior do continue
		if root == "" {verdict[id] = false; continue}
		file := path
		if alias != root do file = fmt.tprintf("%s/%s/%s.jsonl", root, filepath.base(filepath.dir(path)), id)
		verdict[id] = library_bridge_mirror(x, file, root, &budget)
	}
	mirrors := make([dynamic]string, context.temp_allocator)
	for id, mirror in verdict do if mirror do append(&mirrors, id)
	if len(mirrors) > 0 {
		slice.sort(mirrors[:])
		strings.write_string(b, `,"bridge_mirrors":{`)
		for id, i in mirrors {
			if i > 0 do strings.write_byte(b, ',')
			json_quote(b, id)
			strings.write_string(b, `:true`)
		}
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, '}')
	delete(x.previous)
	x.previous = nil
}

@(private = "file")
library_bridge_mirror :: proc(x: ^Library_Scan, path, root: string, budget: ^i64) -> bool {
	fd, stamp, ok := memory_open_regular_fd(path, false, expect_root_real = root)
	if !ok do return false
	defer posix.close(fd)
	if cached, hit := x.previous[stamp]; hit {
		x.checked[stamp] = cached
		return cached
	}
	if stamp.size > MEMORY_MAX_TRANSCRIPT_BYTES do return false
	if budget^ <= 0 {x.more = true; return false}
	mirror := library_bridge_read(fd, stamp.size, budget)
	sb: posix.stat_t
	if posix.fstat(fd, &sb) != .OK || stamp_of_stat(&sb) != stamp do return false
	x.checked[stamp] = mirror
	return mirror
}

@(private = "file")
library_bridge_read :: proc(fd: posix.FD, size: i64, budget: ^i64) -> bool {
	// cc-session-io writes its version before the first message. Don't read
	// a full transcript chunk for the common native and SDK-only cases.
	buf: [CLAUDE_DISK_CHUNK]u8
	n := posix.read(fd, &buf[0], 1024)
	if n <= 0 do return false
	budget^ -= i64(n)
	if !strings.contains(string(buf[:n]), `"2.1.83"`) do return false
	if size > i64(n) {
		more := posix.read(fd, &buf[n], uint(len(buf)) - uint(n))
		if more <= 0 do return false
		n += more
		budget^ -= i64(more)
	}
	head := string(buf[:n])
	if size <= i64(n) do return claude_bridge_mirror(head)
	// A real CLI turn may have been appended anywhere after the import. Only
	// confirmed candidates need the second pass. If we can't check it, keep it.
	end := strings.last_index_byte(head, '\n') + 1
	if !claude_bridge_mirror(head[:end]) do return false
	budget^ -= size - i64(n)
	rest := make([]u8, int(size) - end, context.temp_allocator)
	copy(rest, buf[end:n])
	for got := int(n) - end; got < len(rest); {
		more := posix.read(fd, &rest[got], uint(len(rest)) - uint(got))
		if more <= 0 do return false
		got += int(more)
	}
	lines := string(rest)
	for line in strings.split_lines_iterator(&lines) {
		if strings.contains(line, `"promptId"`) && !strings.contains(line, `"entrypoint":"sdk-ts"`) do return false
	}
	return true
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
	strings.write_string(&q, `SELECT s.path, s.project_path, s.harness, s.title, s.session_id, s.mtime_ns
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
		mtime := sq.column_int64(st, 5)
		if harness == "claude" {
			file := sq.column_text(st, 0)
			if file not_in x.transcripts do x.transcripts[strings.clone(file, virtual.arena_allocator(&x.arena))] = true
		}
		if n > 0 do strings.write_byte(b, ',')
		n += 1
		fmt.sbprintf(b, `{{"indexed":true,"project_id":%d`, project)
		uv_s(b, `,"id":`, id)
		uv_s(b, `,"harness":`, harness)
		uv_s(b, `,"title":`, uv_red(cut_utf8(sq.column_text(st, 3), 160), !x.web))
		uv_s(b, `,"memory_id":`, sq.column_text(st, 4))
		fmt.sbprintf(b, `,"updated_ts":%d`, max(0, mtime / 1_000_000_000))
		context.allocator = virtual.arena_allocator(&x.arena)
		append(&x.rows, Library_Row{strings.clone(id), len(strings.to_string(b^))})
		strings.write_byte(b, '}')
	}
}

// Overlay only the indexed rows' visibility and pin order. A sidebar edit
// changes this projection immediately, without restarting either worker.
@(private)
library_json :: proc(cache: ^Ui_Library, s: ^State) -> (string, u64) {
	x := cache.ready
	repos := !x.web && s.focus_widget == "picker:add_project" ? cache.repos.ready : nil
	hidden, pins := s.sidebar.hidden_sessions[:], s.sidebar.pinned_sessions[:]
	if repos == nil && len(hidden) + len(pins) == 0 do return x.json, x.hash
	stamp := x.hash
	if repos != nil do stamp ~= repos.hash
	for list in ([][]string{hidden, pins}) {
		stamp = (stamp ~ u64(len(list))) * 1099511628211
		for id in list do stamp = (stamp ~ ui_view_hash(id)) * 1099511628211
	}
	if cache.view != "" && cache.view_stamp == stamp do return cache.view, cache.view_hash
	marks := make(map[string]struct {hide: bool, pin: int}, context.temp_allocator)
	for id in hidden do marks[id] = {hide = true}
	for id, i in pins do marks[id] = {hide = marks[id].hide, pin = i + 1}
	b := strings.builder_make(context.temp_allocator)
	start := 0
	if len(marks) > 0 do for row in x.rows {
		mark, marked := marks[row.id]
		if !marked do continue
		strings.write_string(&b, x.json[start:row.end])
		start = row.end
		uv_b(&b, `,"hidden":`, mark.hide)
		if mark.pin > 0 do fmt.sbprintf(&b, `,"pinned":true,"pin_index":%d,"pin_count":%d`, mark.pin - 1, len(pins))
	}
	strings.write_string(&b, x.json[start:len(x.json)-1])
	if repos != nil do strings.write_string(&b, repos.json)
	strings.write_byte(&b, '}')
	delete(cache.view, runtime.heap_allocator())
	cache.view = strings.clone(strings.to_string(b), runtime.heap_allocator())
	cache.view_stamp, cache.view_hash = stamp, ui_view_hash(cache.view)
	return cache.view, cache.view_hash
}

// An edit replaces the previous timer. Only the host retaining the mounted
// Chats field may dispatch the resulting read, after a quiet quarter-second.
Search_Chats :: struct {
	query: string `cmd:"red=len"`,
	project_id, serial: u64,
}

Chat_Search_Timer :: struct {
	cmd: Search_Chats,
	at: time.Tick,
}

chat_search_delay :: proc(timer: ^Chat_Search_Timer, cmd := Search_Chats{}) {
	delete(timer.cmd.query, runtime.heap_allocator())
	timer^ = {cmd, time.tick_now()}
	timer.cmd.query = strings.clone(strings.trim_space(cmd.query), runtime.heap_allocator())
}

chat_search_due :: proc(timer: ^Chat_Search_Timer) -> bool {
	return timer.cmd.query != "" && time.tick_since(timer.at) >= 250 * time.Millisecond
}

chat_search_take :: proc(timer: ^Chat_Search_Timer) -> Search_Chats {
	cmd := timer.cmd
	cmd.query = strings.clone(cmd.query, context.temp_allocator)
	chat_search_delay(timer)
	return cmd
}

@(private)
chat_search_pool := Async_Job_Pool{label = "search_chats", max_workers = 2}

@(private = "file")
Chat_Search_Job :: struct {
	scope: Memory_Scope,
	path, folder, query: string,
	serial: u64,
}

@(private = "file")
chat_search_free :: proc(raw: rawptr) {
	job := (^Chat_Search_Job)(raw)
	heap := runtime.heap_allocator()
	delete(job.path, heap)
	delete(job.folder, heap)
	delete(job.query, heap)
	delete(job.scope.claude_account, heap)
	delete(job.scope.codex_account, heap)
	delete(job.scope.copilot_account, heap)
	free(job, heap)
}

// Scope on the owning core. The worker gets only a copy, never live State.
@(private)
search_chats_apply :: proc(c: Search_Chats, caller: Caller, request_id: u64) -> Result {
	p := find_project(c.project_id)
	if p == nil || p.group != .Chats || p.machine != 0 || p.missing || p.cwd == "" do return fail("Chats folder unavailable")
	if c.serial == 0 || len(c.query) > 4096 || strings.trim_space(c.query) == "" do return fail("Invalid chat search")
	sc, why := memory_resolve_search_scope(caller, {all_accounts = !caller_from_web(caller)})
	if why != "" do return fail(why)
	heap := runtime.heap_allocator()
	job := new(Chat_Search_Job, heap)
	job.path = strings.clone(memory_db_path(), heap)
	job.folder = strings.clone(p.cwd, heap)
	job.query = strings.clone(c.query, heap)
	job.serial = c.serial
	job.scope = sc
	job.scope.claude_account = strings.clone(sc.claude_account, heap)
	job.scope.codex_account = strings.clone(sc.codex_account, heap)
	job.scope.copilot_account = strings.clone(sc.copilot_account, heap)
	return async_job_pool_submit(&chat_search_pool, request_id, caller, time.tick_now(), job, chat_search_run, chat_search_free)
}

@(private = "file")
chat_search_cancelled :: proc "c" (userdata: rawptr) -> c.int {
	return userdata != nil && sync.atomic_load((^bool)(userdata)) ? 1 : 0
}

@(private = "file")
chat_search_run :: proc(raw: rawptr, cancelled: ^bool, allocator: runtime.Allocator) -> (data: string, err: string) {
	job := (^Chat_Search_Job)(raw)
	out := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&out, `{{"serial":%d,"hits":[`, job.serial)
	expr, _, count := memory_fts_parse(job.query, use_or = false)
	if db, why := sq.open_readonly_wal(job.path); why == "" && db != nil {
		defer sq.close(db)
		if count > 0 {
			sq.progress_handler(db, 10_000, chat_search_cancelled, rawptr(cancelled))
			defer sq.progress_handler(db, 0, nil, nil)
			// Match the actual Chats folder, not other worktrees in a canonical
			// project. Group before LIMIT; never fetch message text or tool output.
			q := strings.builder_make(context.temp_allocator)
			strings.write_string(&q, `SELECT s.session_id FROM transcript_fts
				JOIN chunks c ON c.rowid=transcript_fts.rowid JOIN sources s ON s.path=c.source_path
				WHERE transcript_fts MATCH ?1 AND s.project_path=?2 AND s.kind='transcript'
				AND s.is_subagent=0 AND s.session_id!='' AND c.role!='tool'`)
			binds := make([dynamic]string, context.temp_allocator)
			append(&binds, expr, job.folder)
			_ = memory_append_sources_scope_where(&q, &binds, job.scope)
			strings.write_string(&q, ` GROUP BY s.session_id ORDER BY max(s.mtime_ns) DESC, s.session_id LIMIT 50`)
			if st, err := sq.prepare(db, strings.to_string(q)); err == "" {
				defer sq.finalize(st)
				for v, i in binds do sq.bind_text(st, i+1, v)
				first := true
				for sq.step(st) == sq.ROW {
					id := sq.column_text(st, 0)
					if !memory_session_id_valid(id) do continue
					if !first do strings.write_byte(&out, ',')
					first = false
					uv_s(&out, `{"session_id":`, id)
					strings.write_byte(&out, '}')
				}
			}
		}
	}
	strings.write_string(&out, `]}`)
	return strings.clone(strings.to_string(out), allocator), ""
}
