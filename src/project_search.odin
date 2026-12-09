package main

// Project-wide content search (⇧⌘F, Edit › Search in project…, palette):
// full-centre search view over the current project's files (core.fs_project_files,
// gitignore-aware), running file reads and matching on a dedicated background
// worker thread cancellable via an atomic generation counter.
//
// Like the Settings page (ui_settings_page.odin), Usage page (ui_usage_page.odin),
// and Deck view (ui_deck.odin), this renders in the centre with no session shown
// (Show_No_Session) so no terminal/editor pane takes focus underneath.
// Opening a match dispatches core.Show_File{path = abs_path, line = match.line,
// session = sid}, which works identically in both in-process and separate-core modes.

import "base:runtime"
import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:text/regex"
import "core:thread"
import "core:unicode"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

Hit_Project_Search :: distinct int

PS_HIT_QUERY  :: -1
PS_HIT_FILTER :: -2
PS_HIT_CASE   :: -3
PS_HIT_REGEX  :: -4
PS_HIT_CLEAR  :: -5
PS_HIT_CLOSE  :: -6

PS_MAX_MATCHES    :: 2000
PS_MAX_FILES      :: 500
PS_MAX_FILE_BYTES :: 1 << 20 // 1 MiB
PS_EXCERPT_MAX    :: 240
PS_MAX_W          :: 880
PS_HEADER_H       :: 28
PS_ROW_H          :: 26
PS_LINE_NUM_W     :: 46

PS_Field_Kind :: enum u8 {
	Query,
	Path_Filter,
}

Search_Match :: struct {
	line:     int, // 1-based line number
	col:      int, // 1-based byte column in original line
	excerpt:  string, // single-line trimmed display excerpt (owned)
	match_lo: int, // byte offset of matched span start within excerpt
	match_hi: int, // byte offset of matched span end within excerpt
}

Search_File_Group :: struct {
	rel_path: string, // relative to root (owned)
	abs_path: string, // absolute path (owned)
	matches:  [dynamic]Search_Match,
}

Search_Results :: struct {
	gen:             u64,
	root:            string, // owned
	query:           string, // owned
	path_filter:     string, // owned
	case_sensitive:  bool,
	use_regex:       bool,
	groups:          [dynamic]Search_File_Group,
	total_matches:   int,
	files_with_hits: int,
	files_scanned:   int,
	capped_matches:  bool,
	capped_files:    bool,
	regex_err:       string, // owned
}

PS_Row_Kind :: enum u8 {
	File_Header,
	Match,
}

PS_Row :: struct {
	kind:      PS_Row_Kind,
	group_idx: int,
	match_idx: int, // -1 for File_Header
}

@(private = "file")
Search_Job :: struct {
	gen:            u64,
	root:           string, // owned (heap)
	query:          string, // owned (heap)
	path_filter:    string, // owned (heap)
	case_sensitive: bool,
	use_regex:      bool,
	files_buf:      []u8, // contiguous storage for files_rel (owned, heap)
	files_rel:      []string, // slices into files_buf (owned, heap)
	creds:          core.Credential_Snapshot, // read-only snapshot built once on main thread (heap)
	max_matches:    int,
	max_files:      int,
}

Project_Search :: struct {
	on:             bool,
	active_field:   PS_Field_Kind,
	query_field:    Text_Field,
	filter_field:   Text_Field,
	case_sensitive: bool,
	use_regex:      bool,
	last_root:      string, // owned (heap)
	needs_rerun:    bool, // true when an in-flight scan was cancelled on close/off
	// Current results shown on screen (main thread only)
	results:        Search_Results,
	collapsed:      map[string]bool, // rel_path (owned) -> collapsed
	rows:           [dynamic]PS_Row, // flattened visible rows (heap)
	sel:            int, // selected row index in `rows` (-1 = none)
	scroll_to_sel:  bool,
	top:            bool,
	vis_lo:         int, // last laid-out visible row range (for O(visible) hit testing)
	vis_hi:         int,
	// Background worker coordination
	gen:            u64, // atomic generation counter
	job_mu:         sync.Mutex,
	job_cond:       sync.Cond,
	has_job:        bool,
	next_job:       Search_Job,
	stop:           bool,
	worker:         ^thread.Thread,
	res_mu:         sync.Mutex,
	searching:      bool,
	pending_ready:  bool,
	pending:        Search_Results,
}

psearch: Project_Search

// ---- lifecycle & root resolution ----

// The project root to search: the session under the search view (or on screen),
// else the selected local project (real path; "" = none).
project_search_root :: proc() -> string {
	if sid := deck_under(); sid != 0 {
		if s := core.find_session(sid); s != nil && !s.home && s.machine == 0 && s.cwd != "" {
			return core.fs_real(s.cwd)
		}
	}
	if base := core.fs_base_dir(); base != "" do return core.fs_real(base)
	return ""
}

project_search_shown :: proc() -> bool {return psearch.on && core.cur_view() == nil}

// Toggles the project search view (⇧⌘F).
project_search_toggle :: proc() {
	if project_search_shown() {
		project_search_close()
		return
	}
	project_search_open()
}

project_search_open :: proc() {
	root := project_search_root()
	if root == "" {
		toast_show("Select a project first to search in it")
		return
	}
	peek_close()
	if !project_search_shown() {
		ui_hover = nil
		deck.on = false
		settings_page_off()
		usage_page_off()
		if core.cur_view() != nil do ui_run(core.Show_No_Session{})
		psearch.on = true
	}
	psearch.active_field = .Query
	tf_select_all(&psearch.query_field)

	// Remember query & results for the same root; re-search if project changed,
	// or if a prior in-flight search was cancelled on Esc/close or diverged.
	if root != psearch.last_root {
		h := runtime.heap_allocator()
		delete(psearch.last_root, h)
		psearch.last_root = strings.clone(root, h)
		ps_clear_collapsed()
		psearch.top = true
		psearch.needs_rerun = false
		if tf_text(&psearch.query_field) != "" {
			project_search_start()
		} else {
			ps_cancel_and_clear_results()
		}
	} else {
		q := tf_text(&psearch.query_field)
		pf := strings.trim_space(tf_text(&psearch.filter_field))
		stale := psearch.needs_rerun ||
			psearch.results.root != root ||
			psearch.results.query != q ||
			psearch.results.path_filter != pf ||
			psearch.results.case_sensitive != psearch.case_sensitive ||
			psearch.results.use_regex != psearch.use_regex
		if stale {
			psearch.needs_rerun = false
			if q != "" {
				project_search_start()
			} else {
				ps_cancel_and_clear_results()
			}
		}
	}
	if state.focus_widget != "project_search" do ui_do(core.Set_Focus{"project_search"})
	app.redraw = true
}

// Off without navigating anywhere (another full-centre page opening in its place).
project_search_off :: proc() {
	if !psearch.on do return
	psearch.on = false
	sync.atomic_add(&psearch.gen, 1) // cancel any in-flight scan
	sync.lock(&psearch.res_mu)
	was_searching := psearch.searching
	psearch.searching = false
	if psearch.pending_ready {
		search_results_free(&psearch.pending)
		psearch.pending_ready = false
		was_searching = true
	}
	sync.unlock(&psearch.res_mu)
	if was_searching do psearch.needs_rerun = true
}

// Esc or ⇧⌘F again: return to the session it was opened from (or empty centre).
project_search_close :: proc() {
	back := deck_under()
	project_search_off()
	if state.focus_widget == "project_search" do ui_do(core.Set_Focus{""})
	if back != 0 do ui_do(core.Focus_Session{session = back})
	app.redraw = true
}

// Each layout: if a session is shown by any other path, turn off search view.
project_search_sync :: proc() {
	if psearch.on && core.cur_view() != nil do project_search_off()
	if !project_search_shown() && state.focus_widget == "project_search" && client.focus_wait == "" {
		ui_do(core.Set_Focus{""})
	}
}

// Focused text field for ui.odin's focused_field().
project_search_field :: proc() -> (f: ^Text_Field, text_id, box_id: clay.ElementId) {
	if psearch.active_field == .Path_Filter {
		return &psearch.filter_field, clay.ID("ps_filter_text"), clay.ID("ps_filter_box")
	}
	return &psearch.query_field, clay.ID("ps_query_text"), clay.ID("ps_query_box")
}

// Called from main.odin cleanup() and tests: stops worker thread cleanly and frees all heap memory.
project_search_shutdown :: proc() {
	sync.atomic_add(&psearch.gen, 1)
	if psearch.worker != nil {
		sync.lock(&psearch.job_mu)
		psearch.stop = true
		sync.cond_signal(&psearch.job_cond)
		sync.unlock(&psearch.job_mu)
		thread.join(psearch.worker)
		thread.destroy(psearch.worker)
		psearch.worker = nil
	}
	sync.lock(&psearch.job_mu)
	if psearch.has_job {
		search_job_free(&psearch.next_job)
		psearch.has_job = false
	}
	psearch.stop = false
	sync.unlock(&psearch.job_mu)

	sync.lock(&psearch.res_mu)
	search_results_free(&psearch.pending)
	psearch.pending_ready = false
	psearch.searching = false
	sync.unlock(&psearch.res_mu)

	h := runtime.heap_allocator()
	search_results_free(&psearch.results)
	ps_clear_collapsed()
	delete(psearch.collapsed)
	psearch.collapsed = nil
	delete(psearch.rows)
	psearch.rows = nil
	delete(psearch.last_root, h)
	psearch.last_root = ""
	delete(psearch.query_field.buf)
	psearch.query_field = {}
	delete(psearch.filter_field.buf)
	psearch.filter_field = {}
	psearch.on = false
	psearch.needs_rerun = false
	psearch.sel = -1
	psearch.vis_lo, psearch.vis_hi = 0, 0
}

// ---- memory management ----

search_results_free :: proc(r: ^Search_Results) {
	h := runtime.heap_allocator()
	for &g in r.groups {
		for m in g.matches do delete(m.excerpt, h)
		delete(g.matches)
		delete(g.rel_path, h)
		delete(g.abs_path, h)
	}
	delete(r.groups)
	delete(r.root, h)
	delete(r.query, h)
	delete(r.path_filter, h)
	delete(r.regex_err, h)
	r^ = {}
}

@(private = "file")
search_job_free :: proc(j: ^Search_Job) {
	h := runtime.heap_allocator()
	delete(j.root, h)
	delete(j.query, h)
	delete(j.path_filter, h)
	delete(j.files_buf, h)
	delete(j.files_rel, h)
	core.credential_snapshot_free(&j.creds, h)
	j^ = {}
}

@(private = "file")
ps_clear_collapsed :: proc() {
	h := runtime.heap_allocator()
	for k in psearch.collapsed do delete(k, h)
	clear(&psearch.collapsed)
}

@(private = "file")
ps_cancel_and_clear_results :: proc() {
	sync.atomic_add(&psearch.gen, 1)
	sync.lock(&psearch.res_mu)
	psearch.searching = false
	if psearch.pending_ready {
		search_results_free(&psearch.pending)
		psearch.pending_ready = false
	}
	sync.unlock(&psearch.res_mu)
	search_results_free(&psearch.results)
	clear(&psearch.rows)
	psearch.sel = -1
}

// ---- background search dispatch & polling ----

// Starts a new background search for the current query/filter/options.
project_search_start :: proc(max_matches := PS_MAX_MATCHES, max_files := PS_MAX_FILES) {
	psearch.needs_rerun = false
	q := tf_text(&psearch.query_field)
	if q == "" {
		ps_cancel_and_clear_results()
		app.redraw = true
		return
	}
	root := psearch.last_root
	if root == "" do root = project_search_root()
	if root == "" {
		ps_cancel_and_clear_results()
		return
	}

	gen := sync.atomic_add(&psearch.gen, 1) + 1

	// Gather project file list & read-only credential snapshot ONCE on main thread
	// (zero per-file syscalls on the UI thread; credential filtering runs on the worker).
	files := core.fs_project_files(root)
	h := runtime.heap_allocator()

	// Pack relative file paths into one contiguous buffer (2 heap allocations total).
	kept := make([dynamic]string, 0, len(files), context.temp_allocator)
	total_bytes := 0
	for rel in files {
		if rel == "" || core.fs_in_git(rel) do continue
		append(&kept, rel)
		total_bytes += len(rel)
	}
	files_buf := make([]u8, total_bytes, h)
	files_rel := make([]string, len(kept), h)
	off := 0
	for rel, i in kept {
		copy(files_buf[off:], rel)
		files_rel[i] = string(files_buf[off : off + len(rel)])
		off += len(rel)
	}

	creds := core.credential_snapshot(h)
	job := Search_Job {
		gen            = gen,
		root           = strings.clone(root, h),
		query          = strings.clone(q, h),
		path_filter    = strings.clone(strings.trim_space(tf_text(&psearch.filter_field)), h),
		case_sensitive = psearch.case_sensitive,
		use_regex      = psearch.use_regex,
		files_buf      = files_buf,
		files_rel      = files_rel,
		creds          = creds,
		max_matches    = max_matches > 0 ? max_matches : PS_MAX_MATCHES,
		max_files      = max_files > 0 ? max_files : PS_MAX_FILES,
	}

	// Ensure worker thread is running.
	if psearch.worker == nil {
		psearch.stop = false
		psearch.worker = thread.create(ps_worker_proc)
		if psearch.worker != nil do thread.start(psearch.worker)
	}

	sync.lock(&psearch.res_mu)
	psearch.searching = true
	sync.unlock(&psearch.res_mu)

	sync.lock(&psearch.job_mu)
	if psearch.has_job do search_job_free(&psearch.next_job)
	psearch.next_job = job
	psearch.has_job = true
	sync.cond_signal(&psearch.job_cond)
	sync.unlock(&psearch.job_mu)

	app.redraw = true
}

// Polled each frame (main.odin frame()): adopts arrived background results and wakes redraw.
project_search_tick :: proc() -> bool {
	sync.lock(&psearch.res_mu)
	if !psearch.pending_ready {
		sync.unlock(&psearch.res_mu)
		return false
	}
	arrived := psearch.pending
	psearch.pending = {}
	psearch.pending_ready = false
	sync.unlock(&psearch.res_mu)

	// Drop stale results if generation moved on while waiting.
	if arrived.gen != sync.atomic_load(&psearch.gen) {
		search_results_free(&arrived)
		return false
	}

	search_results_free(&psearch.results)
	psearch.results = arrived
	ps_clear_collapsed()
	ps_rebuild_rows()
	psearch.top = true
	psearch.sel = ps_first_match_row()
	return true
}

// Whether a background search is currently in flight.
project_search_is_searching :: proc() -> bool {
	sync.lock(&psearch.res_mu)
	defer sync.unlock(&psearch.res_mu)
	return psearch.searching
}

@(private = "file")
ps_worker_proc :: proc(t: ^thread.Thread) {
	_ = t
	scratch: [dynamic]u8
	scratch.allocator = runtime.heap_allocator()
	defer delete(scratch)
	lower_scratch: [dynamic]u8
	lower_scratch.allocator = runtime.heap_allocator()
	defer delete(lower_scratch)
	orig_map: [dynamic][2]int
	orig_map.allocator = runtime.heap_allocator()
	defer delete(orig_map)

	for {
		sync.lock(&psearch.job_mu)
		for !psearch.has_job && !psearch.stop {
			sync.cond_wait(&psearch.job_cond, &psearch.job_mu)
		}
		if psearch.stop {
			sync.unlock(&psearch.job_mu)
			break
		}
		job := psearch.next_job
		psearch.next_job = {}
		psearch.has_job = false
		sync.unlock(&psearch.job_mu)

		res, cancelled := ps_execute_job(&job, &scratch, &lower_scratch, &orig_map)
		search_job_free(&job)
		free_all(context.temp_allocator)

		if cancelled || res.gen != sync.atomic_load(&psearch.gen) {
			search_results_free(&res)
			continue
		}

		sync.lock(&psearch.res_mu)
		if res.gen == sync.atomic_load(&psearch.gen) {
			if psearch.pending_ready do search_results_free(&psearch.pending)
			psearch.pending = res
			psearch.pending_ready = true
			psearch.searching = false
			sync.unlock(&psearch.res_mu)
			if core.platform.wake != nil do core.platform.wake()
		} else {
			sync.unlock(&psearch.res_mu)
			search_results_free(&res)
		}
	}
	free_all(context.temp_allocator)
}

// ---- core matching engine (also callable synchronously in unit tests) ----

@(private = "file")
ps_fold_rune :: proc(r: rune) -> rune {
	if r == '\u212A' do return 'k' // Kelvin sign K (3 UTF-8 bytes -> 1 byte 'k')
	return unicode.to_lower(r)
}

@(private = "file")
ps_fold_string :: proc(s: string, allocator: runtime.Allocator) -> string {
	b := strings.builder_make(0, len(s), allocator)
	for r in s {
		enc, n := utf8.encode_rune(ps_fold_rune(r))
		strings.write_bytes(&b, enc[:n])
	}
	return strings.to_string(b)
}

@(private = "file")
ps_execute_job :: proc(job: ^Search_Job, file_buf, lower_buf: ^[dynamic]u8, orig_map: ^[dynamic][2]int) -> (res: Search_Results, cancelled: bool) {
	runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
	h := runtime.heap_allocator()
	res.gen = job.gen
	res.root = strings.clone(job.root, h)
	res.query = strings.clone(job.query, h)
	res.path_filter = strings.clone(job.path_filter, h)
	res.case_sensitive = job.case_sensitive
	res.use_regex = job.use_regex
	res.groups.allocator = h

	if job.query == "" do return res, false

	// Compile regex once if in regex mode.
	re: regex.Regular_Expression
	re_cap: regex.Capture
	has_re := false
	if job.use_regex {
		flags := regex.Flags{.Unicode}
		if !job.case_sensitive do flags += {.Case_Insensitive}
		compiled, err := regex.create(job.query, flags, h, context.temp_allocator)
		if err != nil {
			res.regex_err = fmt.aprintf("Invalid regex: %v", err, allocator = h)
			return res, false
		}
		re = compiled
		re_cap = regex.preallocate_capture(h)
		has_re = true
	}
	defer if has_re {
		regex.destroy(re)
		regex.destroy(re_cap)
	}

	// Precompute folded query for case-insensitive plain search.
	query_lower := ""
	query_ascii := true
	if !job.use_regex && !job.case_sensitive {
		for i in 0 ..< len(job.query) do if job.query[i] >= 0x80 { query_ascii = false; break }
		query_lower = ps_fold_string(job.query, h)
	}
	defer delete(query_lower, h)

	// Pre-split comma-separated path filter patterns (heap-owned so periodic temp resets are safe).
	patterns := ps_split_path_patterns(job.path_filter, h)
	defer {
		for p in patterns do delete(p, h)
		delete(patterns, h)
	}

	// Job-owned per-directory folder-marker cache (claude/agy); never touches global caches.
	mark_cache := core.credential_mark_cache_init(h)
	defer core.credential_mark_cache_free(&mark_cache)

	for rel in job.files_rel {
		runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
		if sync.atomic_load(&psearch.gen) != job.gen do return res, true
		if len(patterns) > 0 && !ps_path_matches_any(rel, patterns) do continue

		abs := strings.concatenate({job.root, "/", rel}, context.temp_allocator)
		if core.credential_path_snap(abs, &job.creds, &mark_cache) || core.show_secret(abs, job.creds.real_home) do continue

		// O_NOFOLLOW + O_NONBLOCK + fstat + fd_real_path: skips symlinks, pipes/devices/dirs,
		// > 1 MiB files, credential inodes, and symlinked parent dirs pointing to credentials/secrets.
		data, read_ok := ps_read_text_file(abs, &job.creds, &mark_cache, file_buf)
		if !read_ok do continue
		res.files_scanned += 1

		grp: Search_File_Group
		grp.matches.allocator = h

		// Scan lines in `data`.
		line_no := 0
		pos := 0
		for pos < len(data) {
			if (line_no & 255) == 0 && sync.atomic_load(&psearch.gen) != job.gen {
				for m in grp.matches do delete(m.excerpt, h)
				delete(grp.matches)
				return res, true
			}
			end := pos
			for end < len(data) && data[end] != '\n' do end += 1
			line_end := end
			if line_end > pos && data[line_end - 1] == '\r' do line_end -= 1
			line := string(data[pos:line_end])
			pos = end < len(data) ? end + 1 : len(data)
			line_no += 1

			lo, hi, matched := ps_match_line(line, job.query, query_lower, query_ascii, job.case_sensitive, job.use_regex, re, &re_cap, lower_buf, orig_map)
			if !matched do continue

			if res.total_matches >= job.max_matches {
				res.capped_matches = true
				break
			}
			if len(grp.matches) == 0 && res.files_with_hits >= job.max_files {
				res.capped_files = true
				break
			}

			excerpt, ex_lo, ex_hi := ps_make_excerpt(line, lo, hi, h)
			append(&grp.matches, Search_Match{
				line     = line_no,
				col      = lo + 1,
				excerpt  = excerpt,
				match_lo = ex_lo,
				match_hi = ex_hi,
			})
			res.total_matches += 1
		}

		if len(grp.matches) > 0 {
			grp.rel_path = strings.clone(rel, h)
			grp.abs_path = strings.clone(abs, h)
			append(&res.groups, grp)
			res.files_with_hits += 1
		} else {
			delete(grp.matches)
		}

		if res.capped_matches || res.capped_files do break
	}

	return res, false
}

// Synchronous helper for unit tests and direct inspection (allocates with runtime.heap_allocator).
project_search_run_sync :: proc(root, query: string, case_sensitive := false, use_regex := false, path_filter := "", max_matches := PS_MAX_MATCHES, max_files := PS_MAX_FILES) -> Search_Results {
	runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
	real_root := core.fs_real(root)
	files := core.fs_project_files(real_root)
	h := runtime.heap_allocator()
	kept := make([dynamic]string, 0, len(files), context.temp_allocator)
	total_bytes := 0
	for rel in files {
		if rel == "" || core.fs_in_git(rel) do continue
		append(&kept, rel)
		total_bytes += len(rel)
	}
	files_buf := make([]u8, total_bytes, h)
	files_rel := make([]string, len(kept), h)
	off := 0
	for rel, i in kept {
		copy(files_buf[off:], rel)
		files_rel[i] = string(files_buf[off : off + len(rel)])
		off += len(rel)
	}

	creds := core.credential_snapshot(h)
	gen := sync.atomic_load(&psearch.gen)
	job := Search_Job {
		gen            = gen,
		root           = strings.clone(real_root, h),
		query          = strings.clone(query, h),
		path_filter    = strings.clone(strings.trim_space(path_filter), h),
		case_sensitive = case_sensitive,
		use_regex      = use_regex,
		files_buf      = files_buf,
		files_rel      = files_rel,
		creds          = creds,
		max_matches    = max_matches,
		max_files      = max_files,
	}
	defer search_job_free(&job)

	file_buf: [dynamic]u8
	file_buf.allocator = h
	defer delete(file_buf)
	lower_buf: [dynamic]u8
	lower_buf.allocator = h
	defer delete(lower_buf)
	orig_map: [dynamic][2]int
	orig_map.allocator = h
	defer delete(orig_map)

	res, _ := ps_execute_job(&job, &file_buf, &lower_buf, &orig_map)
	return res
}

@(private = "file")
ps_read_text_file :: proc(abs_path: string, creds: ^core.Credential_Snapshot, marks: ^core.Credential_Mark_Cache, buf: ^[dynamic]u8) -> ([]u8, bool) {
	cpath := strings.clone_to_cstring(abs_path, context.temp_allocator)
	// Refuse direct file symlinks (O_NOFOLLOW) and never block on FIFOs (O_NONBLOCK).
	fd := posix.open(cpath, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if fd < 0 do return nil, false
	defer posix.close(fd)

	sb: posix.stat_t
	if posix.fstat(fd, &sb) != .OK || !posix.S_ISREG(sb.st_mode) do return nil, false
	if sb.st_size <= 0 || i64(sb.st_size) > PS_MAX_FILE_BYTES do return nil, false
	if core.credential_inode(u64(sb.st_dev), u64(sb.st_ino), creds.ids) do return nil, false

	// Resolve real path of the open fd to catch symlinked parent directories pointing into
	// credential or secret folders (fail closed if kernel cannot resolve path).
	real := core.fd_real_path(fd)
	if real == "" do return nil, false
	if core.show_secret(real, creds.real_home) || core.credential_path_snap(real, creds, marks) do return nil, false

	want := int(sb.st_size)
	resize(buf, want)
	got := 0
	for got < want {
		n := posix.read(fd, raw_data(buf[got:want]), uint(want - got))
		if n > 0 {
			got += int(n)
			continue
		}
		if n == 0 do break
		if posix.errno() == .EINTR do continue
		return nil, false
	}
	if got <= 0 do return nil, false
	data := buf[:got]
	if core.looks_binary(data) do return nil, false
	return data, true
}

@(private = "file")
ps_is_ascii :: proc(s: string) -> bool {
	for i in 0 ..< len(s) do if s[i] >= 0x80 do return false
	return true
}

@(private = "file")
ps_match_line :: proc(
	line, query, query_lower: string,
	query_ascii, case_sensitive, use_regex: bool,
	re: regex.Regular_Expression,
	cap: ^regex.Capture,
	lower_buf: ^[dynamic]u8,
	orig_map: ^[dynamic][2]int,
) -> (lo, hi: int, ok: bool) {
	if use_regex {
		n, hit := regex.match_with_preallocated_capture(re, line, cap)
		if !hit || n <= 0 || len(cap.pos) == 0 do return 0, 0, false
		s, e := cap.pos[0][0], cap.pos[0][1]
		if s < 0 || e < s || e > len(line) do return 0, 0, false
		return s, e, true
	}
	if case_sensitive {
		idx := strings.index(line, query)
		if idx < 0 do return 0, 0, false
		return idx, idx + len(query), true
	}
	if query_ascii && ps_is_ascii(line) {
		return ps_ascii_index_fold(line, query_lower)
	}
	// Unicode case-insensitive match: fold rune-by-rune into reusable buffers
	// (zero temp allocator growth) and map lowered byte indices back to exact
	// original UTF-8 byte offsets in `line`.
	return ps_unicode_index_fold(line, query_lower, lower_buf, orig_map)
}

@(private = "file")
ps_unicode_index_fold :: proc(line, query_lower: string, lower_buf: ^[dynamic]u8, orig_map: ^[dynamic][2]int) -> (lo, hi: int, ok: bool) {
	if len(query_lower) == 0 || len(line) == 0 do return 0, 0, false
	clear(lower_buf)
	clear(orig_map)
	for i := 0; i < len(line); {
		r, rn := utf8.decode_rune_in_string(line[i:])
		if rn <= 0 do rn = 1
		end := min(i + rn, len(line))
		enc, en := utf8.encode_rune(ps_fold_rune(r))
		for k in 0 ..< en {
			append(lower_buf, enc[k])
			append(orig_map, [2]int{i, end})
		}
		i = end
	}
	idx := strings.index(string(lower_buf[:]), query_lower)
	if idx < 0 do return 0, 0, false
	end_idx := idx + len(query_lower) - 1
	if idx >= len(orig_map) || end_idx >= len(orig_map) do return 0, 0, false
	return orig_map[idx][0], orig_map[end_idx][1], true
}

// Fast zero-allocation ASCII case-insensitive substring search (needle must already be lowercase ASCII).
@(private = "file")
ps_ascii_index_fold :: proc(haystack, needle_lower: string) -> (lo, hi: int, ok: bool) {
	n := len(needle_lower)
	if n == 0 || len(haystack) < n do return 0, 0, false
	first := needle_lower[0]
	limit := len(haystack) - n
	for i := 0; i <= limit; i += 1 {
		c := haystack[i]
		if c >= 'A' && c <= 'Z' do c += 32
		if c != first do continue
		match := true
		for j := 1; j < n; j += 1 {
			hc := haystack[i + j]
			if hc >= 'A' && hc <= 'Z' do hc += 32
			if hc != needle_lower[j] {
				match = false
				break
			}
		}
		if match do return i, i + n, true
	}
	return 0, 0, false
}

// Trims leading whitespace, replaces tabs with spaces, and windows long lines
// around [match_lo, match_hi) on UTF-8 boundaries.
@(private = "file")
ps_make_excerpt :: proc(line: string, match_lo, match_hi: int, allocator: runtime.Allocator) -> (excerpt: string, out_lo, out_hi: int) {
	// Skip leading indentation (spaces & tabs) up to match_lo.
	lead := 0
	for lead < len(line) && lead < match_lo && (line[lead] == ' ' || line[lead] == '\t') do lead += 1
	trimmed := line[lead:]
	mlo := clamp(match_lo - lead, 0, len(trimmed))
	mhi := clamp(match_hi - lead, mlo, len(trimmed))

	// Window around the match if line is very long.
	win_lo, win_hi := 0, len(trimmed)
	pre_ell, post_ell := false, false
	if len(trimmed) > PS_EXCERPT_MAX {
		context_before :: 48
		if mlo > context_before {
			win_lo = mlo - context_before
			// Advance to valid UTF-8 rune start.
			for win_lo < len(trimmed) && (trimmed[win_lo] & 0xC0) == 0x80 do win_lo += 1
			pre_ell = win_lo > 0
		}
		win_hi = min(win_lo + PS_EXCERPT_MAX, len(trimmed))
		if win_hi < len(trimmed) {
			for win_hi > win_lo && (trimmed[win_hi] & 0xC0) == 0x80 do win_hi -= 1
			post_ell = win_hi < len(trimmed)
		}
	}

	b := strings.builder_make(0, (win_hi - win_lo) + 8, allocator)
	if pre_ell do strings.write_string(&b, "…")
	base_off := strings.builder_len(b)
	out_lo, out_hi = base_off, base_off

	slice_str := trimmed[win_lo:win_hi]
	rel_lo := clamp(mlo - win_lo, 0, len(slice_str))
	rel_hi := clamp(mhi - win_lo, rel_lo, len(slice_str))

	for i := 0; i < len(slice_str); {
		if i == rel_lo do out_lo = strings.builder_len(b)
		if i == rel_hi do out_hi = strings.builder_len(b)
		ch := slice_str[i]
		if ch == '\t' {
			strings.write_string(&b, "  ")
			i += 1
		} else if ch < 0x20 {
			strings.write_byte(&b, ' ')
			i += 1
		} else {
			_, n := utf8.decode_rune_in_string(slice_str[i:])
			if n <= 0 do n = 1
			strings.write_string(&b, slice_str[i : min(i + n, len(slice_str))])
			i += n
		}
	}
	if rel_lo >= len(slice_str) do out_lo = strings.builder_len(b)
	if rel_hi >= len(slice_str) do out_hi = strings.builder_len(b)
	if post_ell do strings.write_string(&b, "…")

	return strings.to_string(b), out_lo, out_hi
}

// ---- path filter (glob & substring) ----

@(private = "file")
ps_split_path_patterns :: proc(raw: string, allocator: runtime.Allocator) -> []string {
	if raw == "" do return nil
	out := make([dynamic]string, allocator)
	for part in strings.split(raw, ",", context.temp_allocator) {
		p := strings.trim_space(part)
		if p != "" do append(&out, strings.to_lower(p, allocator))
	}
	return out[:]
}

ps_path_matches_any :: proc(rel: string, patterns: []string) -> bool {
	if len(patterns) == 0 do return true
	rel_low := strings.to_lower(rel, context.temp_allocator)
	base_low := filepath.base(rel_low)
	for pat in patterns {
		if strings.contains_any(pat, "*?") {
			// Match against full relative path if pattern has '/', else against basename OR full path.
			if strings.index_byte(pat, '/') >= 0 {
				if ps_glob_match(pat, rel_low) do return true
			} else {
				if ps_glob_match(pat, base_low) || ps_glob_match(pat, rel_low) do return true
			}
		} else {
			if strings.contains(rel_low, pat) do return true
		}
	}
	return false
}

// Simple glob matcher supporting '*', '**', and '?'.
ps_glob_match :: proc(pat, s: string) -> bool {
	pi, si := 0, 0
	star_pi, star_si := -1, 0
	for si < len(s) {
		if pi < len(pat) && (pat[pi] == '?' || pat[pi] == s[si]) {
			pi += 1
			si += 1
		} else if pi < len(pat) && pat[pi] == '*' {
			for pi < len(pat) && pat[pi] == '*' do pi += 1
			star_pi = pi
			star_si = si
		} else if star_pi >= 0 {
			pi = star_pi
			star_si += 1
			si = star_si
		} else {
			return false
		}
	}
	for pi < len(pat) && pat[pi] == '*' do pi += 1
	return pi == len(pat)
}

// ---- flat rows & navigation ----

@(private = "file")
ps_rebuild_rows :: proc() {
	if psearch.rows.allocator.procedure == nil do psearch.rows.allocator = runtime.heap_allocator()
	clear(&psearch.rows)
	for &g, gi in psearch.results.groups {
		append(&psearch.rows, PS_Row{kind = .File_Header, group_idx = gi, match_idx = -1})
		if g.rel_path in psearch.collapsed do continue
		for _, mi in g.matches {
			append(&psearch.rows, PS_Row{kind = .Match, group_idx = gi, match_idx = mi})
		}
	}
}

@(private = "file")
ps_first_match_row :: proc() -> int {
	for r, i in psearch.rows do if r.kind == .Match do return i
	return -1
}

// Steps selection to the next (+1) or previous (-1) visible match row.
project_search_step :: proc(delta: int) {
	if len(psearch.rows) == 0 {
		psearch.sel = -1
		return
	}
	if psearch.sel < 0 || psearch.sel >= len(psearch.rows) {
		if delta >= 0 do psearch.sel = ps_first_match_row()
		else {
			for i := len(psearch.rows) - 1; i >= 0; i -= 1 {
				if psearch.rows[i].kind == .Match { psearch.sel = i; break }
			}
		}
		psearch.scroll_to_sel = true
		return
	}
	dir := delta >= 0 ? 1 : -1
	steps := abs(delta)
	cur := psearch.sel
	for _ in 0 ..< steps {
		next := -1
		for i := cur + dir; i >= 0 && i < len(psearch.rows); i += dir {
			if psearch.rows[i].kind == .Match {
				next = i
				break
			}
		}
		if next < 0 do break
		cur = next
	}
	psearch.sel = cur
	psearch.scroll_to_sel = true
}

// Opens match at flat row index `row_idx` in the editor at its exact 1-based line
// and dismisses the search view.
project_search_open_match :: proc(row_idx: int) -> bool {
	if row_idx < 0 || row_idx >= len(psearch.rows) do return false
	r := psearch.rows[row_idx]
	if r.kind != .Match do return false
	if r.group_idx < 0 || r.group_idx >= len(psearch.results.groups) do return false
	g := &psearch.results.groups[r.group_idx]
	if r.match_idx < 0 || r.match_idx >= len(g.matches) do return false
	m := g.matches[r.match_idx]

	abs_path := strings.clone(g.abs_path, context.temp_allocator)
	line := m.line
	sid := settings_page_session()

	project_search_off()
	if state.focus_widget == "project_search" do ui_do(core.Set_Focus{""})
	ui_do(core.Show_File{path = abs_path, line = line, session = sid})
	app.redraw = true
	return true
}

// Toggles collapse state of a file group header.
@(private = "file")
ps_toggle_group :: proc(group_idx: int) {
	if group_idx < 0 || group_idx >= len(psearch.results.groups) do return
	rel := psearch.results.groups[group_idx].rel_path
	h := runtime.heap_allocator()
	if rel in psearch.collapsed {
		k, _ := delete_key(&psearch.collapsed, rel)
		delete(k, h)
	} else {
		if psearch.collapsed == nil do psearch.collapsed = make(map[string]bool, 16, h)
		psearch.collapsed[strings.clone(rel, h)] = true
	}
	ps_rebuild_rows()
	if psearch.sel >= len(psearch.rows) || (psearch.sel >= 0 && psearch.rows[psearch.sel].kind != .Match) {
		psearch.sel = ps_first_match_row()
	}
	app.redraw = true
}

// ---- input & events ----

// Called from widget_event() and ime_commit() whenever a search field changes.
project_search_on_edit :: proc() {
	if !project_search_shown() do return
	project_search_start()
}

// Keys handled while focused in project_search (from widget_event). True = taken.
project_search_key :: proc(e: ^sapp.Event) -> bool {
	if !project_search_shown() do return false
	#partial switch e.key_code {
	case .ESCAPE:
		project_search_close()
	case .DOWN:
		project_search_step(1)
	case .UP:
		project_search_step(-1)
	case .PAGE_DOWN:
		project_search_step(10)
	case .PAGE_UP:
		project_search_step(-10)
	case .TAB:
		psearch.active_field = psearch.active_field == .Query ? .Path_Filter : .Query
		f, _, _ := project_search_field()
		tf_select_all(f)
	case .ENTER, .KP_ENTER:
		if psearch.sel >= 0 {
			project_search_open_match(psearch.sel)
		} else if first := ps_first_match_row(); first >= 0 {
			project_search_open_match(first)
		}
	case:
		return false
	}
	app.key_taken = true
	app.redraw = true
	return true
}

// Wheel scrolling and fallback keys while project_search is shown (main.odin).
project_search_event :: proc(e: ^sapp.Event) -> bool {
	if !project_search_shown() do return false
	#partial switch e.type {
	case .KEY_DOWN:
		if state.focus_widget != "" do return false
		if e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL | sapp.MODIFIER_ALT) != 0 do return false
		return project_search_key(e)
	case .MOUSE_SCROLL:
		if !inside(clay.ID("psearch"), e.mouse_x, e.mouse_y) do return false
		chrome_scroll_event(e)
		app.redraw = true
		return true
	}
	return false
}

project_search_hit :: proc() -> Hit {
	if !project_search_shown() do return nil
	if clay.PointerOver(clay.ID("ps_query_box")) do return Hit_Project_Search(PS_HIT_QUERY)
	if clay.PointerOver(clay.ID("ps_filter_box")) do return Hit_Project_Search(PS_HIT_FILTER)
	if clay.PointerOver(clay.ID("ps_case")) do return Hit_Project_Search(PS_HIT_CASE)
	if clay.PointerOver(clay.ID("ps_regex")) do return Hit_Project_Search(PS_HIT_REGEX)
	if clay.PointerOver(clay.ID("ps_clear")) do return Hit_Project_Search(PS_HIT_CLEAR)
	if clay.PointerOver(clay.ID("ps_close")) do return Hit_Project_Search(PS_HIT_CLOSE)
	lo := clamp(psearch.vis_lo, 0, len(psearch.rows))
	hi := clamp(psearch.vis_hi, lo, len(psearch.rows))
	for i in lo ..< hi {
		if clay.PointerOver(clay.ID("ps_row", u32(i))) do return Hit_Project_Search(i)
	}
	return nil
}

project_search_click :: proc(k: int) {
	switch k {
	case PS_HIT_QUERY:
		psearch.active_field = .Query
		if state.focus_widget != "project_search" do ui_do(core.Set_Focus{"project_search"})
	case PS_HIT_FILTER:
		psearch.active_field = .Path_Filter
		if state.focus_widget != "project_search" do ui_do(core.Set_Focus{"project_search"})
	case PS_HIT_CASE:
		psearch.case_sensitive = !psearch.case_sensitive
		project_search_start()
		if state.focus_widget != "project_search" do ui_do(core.Set_Focus{"project_search"})
	case PS_HIT_REGEX:
		psearch.use_regex = !psearch.use_regex
		project_search_start()
		if state.focus_widget != "project_search" do ui_do(core.Set_Focus{"project_search"})
	case PS_HIT_CLEAR:
		tf_set(&psearch.query_field, "")
		tf_set(&psearch.filter_field, "")
		psearch.active_field = .Query
		ps_cancel_and_clear_results()
		if state.focus_widget != "project_search" do ui_do(core.Set_Focus{"project_search"})
	case PS_HIT_CLOSE:
		project_search_close()
	case:
		if k >= 0 && k < len(psearch.rows) {
			r := psearch.rows[k]
			if r.kind == .File_Header {
				ps_toggle_group(r.group_idx)
			} else {
				psearch.sel = k
				project_search_open_match(k)
			}
		}
	}
	app.redraw = true
}

// ---- layout ----

@(private = "file")
ps_row_height :: proc(r: PS_Row) -> f32 {
	return r.kind == .File_Header ? px(PS_HEADER_H) : px(PS_ROW_H)
}

@(private = "file")
ps_scroll_selected_into_view :: proc() {
	if !psearch.scroll_to_sel do return
	psearch.scroll_to_sel = false
	if psearch.sel < 0 || psearch.sel >= len(psearch.rows) do return
	sc := clay.GetScrollContainerData(clay.ID("ps_scroll"))
	box := clay.GetElementData(clay.ID("ps_scroll"))
	if !sc.found || !box.found || box.boundingBox.height <= 0 do return

	y: f32 = 0
	for i in 0 ..< psearch.sel do y += ps_row_height(psearch.rows[i])
	rh := ps_row_height(psearch.rows[psearch.sel])
	view_h := box.boundingBox.height
	scroll_y := -sc.scrollPosition.y
	if y < scroll_y {
		sc.scrollPosition.y = -y
	} else if y + rh > scroll_y + view_h {
		sc.scrollPosition.y = -(y + rh - view_h)
	}
}

@(private = "file")
ps_summary_text :: proc() -> (text: string, is_err: bool) {
	if psearch.results.regex_err != "" {
		return psearch.results.regex_err, true
	}
	q := tf_text(&psearch.query_field)
	if q == "" {
		return "Type to search across project files", false
	}
	searching := project_search_is_searching()
	r := &psearch.results
	if searching && r.query != q {
		return "Searching…", false
	}
	m_plus := r.capped_matches ? "+" : ""
	f_plus := r.capped_files ? "+" : ""
	m_word := r.total_matches == 1 && !r.capped_matches ? "match" : "matches"
	f_word := r.files_with_hits == 1 && !r.capped_files ? "file" : "files"
	if searching {
		return fmt.tprintf("Searching… · %d%s %s in %d%s %s", r.total_matches, m_plus, m_word, r.files_with_hits, f_plus, f_word), false
	}
	return fmt.tprintf("%d%s %s in %d%s %s", r.total_matches, m_plus, m_word, r.files_with_hits, f_plus, f_word), false
}

@(private = "file")
ps_toggle_pill :: proc(id: clay.ElementId, hit_k: int, label: string, active: bool) {
	th := theme()
	hov := ui_hover == Hit(Hit_Project_Search(hit_k))
	bg := active ? mix(th.bg_field, th.accent, 0.24) : (hov ? mix(th.bg_field, th.text, 0.08) : th.bg_field)
	fg := active ? th.text : (hov ? th.text : th.text_muted)
	border_col := active ? with_alpha(th.accent, 0.7) : th.border
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(FIELD_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {x = .Center, y = .Center}},
		backgroundColor = cc(bg),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = {color = cc(border_col), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		clay.TextDynamic(label, txt_single(fg, FONT_MONO | (active ? WEIGHT_BOLD : WEIGHT_REGULAR)))
	}
}

project_search_layout :: proc() {
	th := theme()
	if psearch.top {
		psearch.top = false
		if sc := clay.GetScrollContainerData(clay.ID("ps_scroll")); sc.found do sc.scrollPosition^ = {}
	}
	ps_scroll_selected_into_view()

	left_w, right_w := column_widths()
	avail_w := max(ui_win_w - (left_w + right_w) * app.dpi - px(2 * SP_4), px(280))
	col_w := min(avail_w, px(PS_MAX_W))
	root_name := psearch.last_root != "" ? filepath.base(psearch.last_root) : ""
	focused := state.focus_widget == "project_search"

	if clay.UI(clay.ID("psearch"))({
		layout = {
			sizing = {clay.SizingGrow(), clay.SizingGrow()},
			layoutDirection = .TopToBottom,
			childAlignment = {x = .Center},
			padding = {pu(SP_4), pu(SP_4), pu(SP_4), pu(SP_3)},
		},
		backgroundColor = cc(th.bg_app),
	}) {
		if clay.UI(clay.ID("ps_col"))({
			layout = {sizing = {clay.SizingFixed(col_w), clay.SizingGrow()}, layoutDirection = .TopToBottom, childGap = pu(SP_2)},
		}) {
			// Header: title + project name on left, Close button on right.
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.Text("Search in project", txt(th.text, WEIGHT_BOLD))
				if root_name != "" {
					clay.TextDynamic(clip(root_name, max(col_w - px(220), px(60)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
				}
				spacer()
				close_hov := ui_hover == Hit(Hit_Project_Search(PS_HIT_CLOSE))
				cbg := close_hov ? mix(th.bg_elevated, th.text, 0.08) : th.bg_elevated
				if clay.UI(clay.ID("ps_close"))({
					layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(BUTTON_H - 4))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
					backgroundColor = cc(cbg),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
				}) {
					clay.Text("Close", txt(th.text_secondary, FONT_UI_SMALL))
				}
			}

			// Row 1: Query input + Aa + .* + optional Clear button.
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(FIELD_H))}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				q_focused := focused && psearch.active_field == .Query
				if clay.UI(clay.ID("ps_query_box"))({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(FIELD_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
					backgroundColor = cc(th.bg_field),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					border = {color = cc(q_focused ? th.accent : th.border), width = clay.BorderOutside(pu(q_focused ? FOCUS_RING_W : core.BORDER_W))},
					clip = {horizontal = true},
				}) {
					icon(.Search, th.text_muted, ICON_SIZE_SM)
					field_text(clay.ID("ps_query_text"), &psearch.query_field, "Search in project files…")
				}
				ps_toggle_pill(clay.ID("ps_case"), PS_HIT_CASE, "Aa", psearch.case_sensitive)
				ps_toggle_pill(clay.ID("ps_regex"), PS_HIT_REGEX, ".*", psearch.use_regex)
				if tf_text(&psearch.query_field) != "" || tf_text(&psearch.filter_field) != "" {
					clr_hov := ui_hover == Hit(Hit_Project_Search(PS_HIT_CLEAR))
					if clay.UI(clay.ID("ps_clear"))({
						layout = {sizing = {clay.SizingFixed(px(FIELD_H)), clay.SizingFixed(px(FIELD_H))}, childAlignment = {x = .Center, y = .Center}},
						backgroundColor = cc(clr_hov ? mix(th.bg_field, th.text, 0.08) : th.bg_field),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
						border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
					}) {
						icon(.Close, clr_hov ? th.text : th.text_muted, ICON_SIZE_SM)
					}
				}
			}

			// Row 2: Optional file-path filter + match summary / searching indicator / regex error.
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(FIELD_H - 2))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				f_focused := focused && psearch.active_field == .Path_Filter
				filter_w := min(col_w * 0.48, px(340))
				if clay.UI(clay.ID("ps_filter_box"))({
					layout = {sizing = {clay.SizingFixed(filter_w), clay.SizingFixed(px(FIELD_H - 2))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
					backgroundColor = cc(th.bg_field),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					border = {color = cc(f_focused ? th.accent : th.border), width = clay.BorderOutside(pu(f_focused ? FOCUS_RING_W : core.BORDER_W))},
					clip = {horizontal = true},
				}) {
					field_text(clay.ID("ps_filter_text"), &psearch.filter_field, "Filter files (e.g. *.odin, src/)")
				}
				spacer()
				summary, is_err := ps_summary_text()
				sum_room := max(col_w - filter_w - px(SP_3), px(60))
				sum_col := is_err ? th.error : (project_search_is_searching() ? th.accent : th.text_muted)
				clay.TextDynamic(clip(summary, sum_room, FONT_UI_SMALL), txt(sum_col, FONT_UI_SMALL))
			}

			// Hairline separator above results.
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(core.BORDER_W))}}, backgroundColor = cc(th.border)}) {}

			// Virtualized scrollable results list.
			if clay.UI(clay.ID("ps_scroll"))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom},
				clip = {vertical = true, childOffset = clay.GetScrollOffset()},
			}) {
				if len(psearch.rows) == 0 {
					psearch.vis_lo, psearch.vis_hi = 0, 0
					q := tf_text(&psearch.query_field)
					if psearch.results.regex_err != "" {
						// Error already shown inline above.
					} else if q != "" && !project_search_is_searching() {
						gap(SP_4)
						empty_state("No matches", "Try a different query, path filter, or toggle Aa / .*", col_w)
					}
					return
				}

				// Compute visible slice [vis_lo, vis_hi) using scroll container geometry.
				sc := clay.GetScrollContainerData(clay.ID("ps_scroll"))
				box := clay.GetElementData(clay.ID("ps_scroll"))
				scroll_y := sc.found ? max(-sc.scrollPosition.y, f32(0)) : f32(0)
				view_h := box.found && box.boundingBox.height > 0 ? box.boundingBox.height : f32(1200)
				pad_px := px(160)
				win_lo := max(scroll_y - pad_px, f32(0))
				win_hi := scroll_y + view_h + pad_px

				vis_lo, vis_hi := len(psearch.rows), len(psearch.rows)
				top_h, bot_h, cur_y: f32
				for r, i in psearch.rows {
					rh := ps_row_height(r)
					if cur_y + rh < win_lo {
						top_h += rh
					} else if cur_y <= win_hi {
						if vis_lo == len(psearch.rows) do vis_lo = i
						vis_hi = i + 1
					} else {
						bot_h += rh
					}
					cur_y += rh
				}
				if vis_lo > vis_hi do vis_lo = vis_hi
				psearch.vis_lo, psearch.vis_hi = vis_lo, vis_hi

				if top_h > 0 {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(top_h)}}}) {}
				}
				for i in vis_lo ..< vis_hi {
					ps_render_row(i, col_w)
				}
				if bot_h > 0 {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(bot_h)}}}) {}
				}
			}
		}
	}
}

@(private = "file")
ps_render_row :: proc(i: int, col_w: f32) {
	th := theme()
	r := psearch.rows[i]
	g := &psearch.results.groups[r.group_idx]
	id := clay.ID("ps_row", u32(i))
	hov := ui_hover == Hit(Hit_Project_Search(i))

	if r.kind == .File_Header {
		collapsed := g.rel_path in psearch.collapsed
		bg, _ := overlay(id, false, hov)
		if clay.UI(id)({
			layout = {
				sizing = {clay.SizingGrow(), clay.SizingFixed(px(PS_HEADER_H))},
				padding = {pu(SP_1), pu(SP_2), 0, 0},
				childGap = pu(SP_1 + 2),
				childAlignment = {y = .Center},
			},
			backgroundColor = bg,
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		}) {
			icon(collapsed ? .Chevron_Right : .Chevron_Down, th.text_muted, ICON_SIZE_SM - 2)
			icon(core.file_kind_icon(core.file_kind(filepath.base(g.rel_path), false), false), th.text_secondary, ICON_SIZE_SM)
			cnt_str := fmt.tprintf("%d", len(g.matches))
			cnt_w := text_w(cnt_str, FONT_UI_SMALL) + px(2 * SP_1 + SP_2)
			room := max(col_w - px(2 * ICON_SIZE_SM + SP_4) - cnt_w, px(60))
			name := filepath.base(g.rel_path)
			dir := filepath.dir(g.rel_path)
			if dir == "." do dir = ""
			nw := min(text_w(name, WEIGHT_HEADER), room)
			clay.TextDynamic(clip(name, nw, WEIGHT_HEADER), txt(th.text, WEIGHT_HEADER))
			if dir != "" && room - nw > px(40) {
				clay.TextDynamic(clip(dir, room - nw - px(SP_2), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			}
			spacer()
			if clay.UI()({
				layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(18))}, padding = {pu(SP_1 + 2), pu(SP_1 + 2), 0, 0}, childAlignment = {y = .Center}},
				backgroundColor = cc(th.bg_elevated),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				clay.TextDynamic(cnt_str, txt_single(th.text_muted, FONT_UI_SMALL))
			}
		}
		return
	}

	// Match row: line number + excerpt with matched span highlighted.
	m := g.matches[r.match_idx]
	sel := i == psearch.sel
	bg, _ := overlay(id, sel, hov)
	if clay.UI(id)({
		layout = {
			sizing = {clay.SizingGrow(), clay.SizingFixed(px(PS_ROW_H))},
			padding = {pu(SP_4 + SP_2), pu(SP_2), 0, 0},
			childGap = pu(SP_2),
			childAlignment = {y = .Center},
		},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = sel ? clay.BorderElementConfig{color = cc(with_alpha(th.accent, 0.55)), width = clay.BorderOutside(pu(core.BORDER_W))} : {},
	}) {
		// Line number column
		if clay.UI()({layout = {sizing = {clay.SizingFixed(px(PS_LINE_NUM_W)), clay.SizingFit()}, childAlignment = {x = .Right}}}) {
			clay.TextDynamic(fmt.tprintf("%d", m.line), txt_single(sel ? th.text_secondary : th.text_muted, FONT_MONO))
		}
		// Excerpt pixel-windowed around the highlighted match so the hit stays visible even in narrow panes.
		ex_room := max(col_w - px(PS_LINE_NUM_W + SP_6 + SP_4), px(60))
		lo := clamp(m.match_lo, 0, len(m.excerpt))
		hi := clamp(m.match_hi, lo, len(m.excerpt))
		pre := m.excerpt[:lo]
		hit := m.excerpt[lo:hi]
		post := m.excerpt[hi:]

		hit_font: u16 = FONT_MONO | WEIGHT_BOLD
		hit_w := hit != "" ? text_w(hit, hit_font) + px(2) : f32(0)
		pre_shown := pre
		if pre != "" && text_w(pre, FONT_MONO) + hit_w > ex_room {
			lead_budget := max(min(ex_room * 0.40, ex_room - hit_w - px(8)), px(12))
			ell_w := text_w("…", FONT_MONO)
			if lead_budget <= ell_w {
				pre_shown = "…"
			} else {
				// Trim runes from the left of `pre` until "…" + suffix fits in lead_budget.
				trim := 0
				for trim < len(pre) {
					if ell_w + text_w(pre[trim:], FONT_MONO) <= lead_budget do break
					_, sz := utf8.decode_rune_in_string(pre[trim:])
					trim += max(1, sz)
				}
				pre_shown = strings.concatenate({"…", pre[trim:]}, context.temp_allocator)
			}
		}
		pre_w := pre_shown != "" ? text_w(pre_shown, FONT_MONO) : f32(0)
		hit_shown := hit
		if hit != "" && pre_w + hit_w > ex_room {
			hit_shown = clip(hit, max(ex_room - pre_w - px(2), px(12)), hit_font)
		}
		hit_shown_w := hit_shown != "" ? text_w(hit_shown, hit_font) + px(2) : f32(0)
		post_room := max(ex_room - pre_w - hit_shown_w, f32(0))
		post_shown := post != "" && post_room > text_w("…", FONT_MONO) ? clip(post, post_room, FONT_MONO) : ""

		if clay.UI()({layout = {sizing = {clay.SizingFixed(ex_room), clay.SizingFit()}, childAlignment = {y = .Center}}, clip = {horizontal = true}}) {
			if pre_shown != "" {
				clay.TextDynamic(pre_shown, txt_single(th.text_secondary, FONT_MONO))
			}
			if hit_shown != "" {
				match_bg := mix(th.bg_app, th.accent, core.theme_is_light() ? 0.22 : 0.32)
				if clay.UI()({
					layout = {sizing = {clay.SizingFit(), clay.SizingFit()}, padding = {pu(1), pu(1), 0, 0}},
					backgroundColor = cc(match_bg),
					cornerRadius = clay.CornerRadiusAll(px(2)),
				}) {
					clay.TextDynamic(hit_shown, txt_single(th.text, hit_font))
				}
			}
			if post_shown != "" {
				clay.TextDynamic(post_shown, txt_single(th.text_secondary, FONT_MONO))
			}
		}
	}
}
