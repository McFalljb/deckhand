package core

// pi stores sessions as ~/.pi/agent/sessions/--<cwd with / -> ->--/<timestamp>_<id>.jsonl.
// The first line is a header with the real cwd (the dir name is lossy:
// dashes in paths are ambiguous). Titles: titles.odin (pi's rule, cached).

import "base:runtime"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"

// Left column groups. Projects come from pi's session dirs plus the ones
// added by hand. Chats is one project-like entry (group .Chats) for
// project-less sessions: full pi run (what it may do: the chats folder's AGENTS.md)
// in a visible folder, <main folder>/chats or ~/Chats by default (folder_of(.Chats), folders.odin), with pi's
// normal store, so `cd ~/Chats && pi --resume` finds them. That folder is
// never also a project; its sessions are listed in state.chats.
Sidebar_Group :: enum {
	Projects,
	Chats,
}

Project :: struct {
	id:      u64, // runtime id, kept across rescans (matched by cwd)
	machine: u64, // another machine's, mirrored (machine_mirror.odin: its number; 0 = this Mac's)
	group:   Sidebar_Group,
	name:    string, // display name; "" = use label
	dir:     string, // full path of the session directory
	cwd:     string,
	label:   string, // last path components, for the list
	newest:  time.Time, // newest session file's modification time
	created: time.Time, // oldest session file's modification time (zero: none)
	added:   time.Time, // added by hand in this run (zero: found by the scan)
	missing: bool, // cwd does not exist (any more)
	repo:    bool, // cwd has a .git (a repository's root, or a worktree): always a top-level row
	by_hand: bool, // added by hand (add_project; saved): a top-level row
	claude:  bool, // only found on disk: a Claude Code account's projects/ or a Codex home's sessions/ (claude_disk.odin; saved): a Rescan that does not find it again drops it
	// project_tidy.odin: a temp folder; the listed project this one's row is
	// nested under (0 = none), or the folder of the group row it is in ("" = none)
	temp:      bool,
	parent:    u64,
	group_dir: string,
	group_in:  u64, // in a group row: the listed project that row is nested under (0 = top level)
	group_up:  string, // in a group row: the folder of the group row that row is inside ("" = none)
}

Session :: struct {
	id:       string, // pi's session id, from the file name
	path:     string,
	when_:    string, // "2026-08-21 01:20" from the file name (UTC): created
	title:    string, // name, first prompt or goal (titles.odin); "" = none
	untitled: string, // "Untitled session · <when_>" for a file without a title
	modified: time.Time, // the file's modification time: last activity
	claude:   bool, // a Claude Code session (Deckhand's history, or found on disk: claude_disk.odin), not a pi file
	account:  string, // Claude: its account's config folder ("" = the default)
	found:    bool, // Claude: a transcript found on disk, not in Deckhand's history
	gone:     bool, // Claude: Deckhand's history entry whose transcript is gone (greyed)
	codex:    bool, // with claude: a Codex conversation (codex.odin), its row's icon and words
	harness:  Harness, // the row's harness (.Pi = use claude/codex booleans for older wire data)
}

@(private = "file")
sessions_arena: virtual.Arena
@(private = "file")
chats_arena: virtual.Arena

SCAN_CHUNK :: 64 * 1024
HEADER_CHUNK :: 4 * 1024 // header_cwd's first read
MAX_SESSIONS :: 300

// pi's session store: <agent dir>/sessions (pi_agent_dir: PI_CODING_AGENT_DIR, else ~/.pi/agent).
sessions_root :: proc(allocator := context.allocator) -> string {
	p, _ := filepath.join({pi_agent_dir(), "sessions"}, allocator)
	return p
}

// One scan of pi's store: the project list and the arena it lives in.
Scan_Result :: struct {
	arena:    virtual.Arena,
	projects: [dynamic]Project,
}

// The scan state.projects currently points into.
@(private = "file")
current_scan: ^Scan_Result

// Those before it that a command may still read a project of: while one waits for the window (a new chat, for
// its terminal's size) the window's own commands run, and one of them can scan again. Freed once no command runs.
@(private = "file")
former_scans: [dynamic]^Scan_Result

// No command is on the stack (inbox_drain).
former_scans_free :: proc() {
	for scan in former_scans {
		virtual.arena_destroy(&scan.arena)
		free(scan, former_scans.allocator)
	}
	clear(&former_scans)
}

// Lists project dirs that contain at least one .jsonl, newest first, into
// `scan`. Touches no State: safe on a worker thread (Rescan).
scan_projects :: proc(scan: ^Scan_Result) {
	_ = virtual.arena_init_growing(&scan.arena)
	context.allocator = virtual.arena_allocator(&scan.arena)
	scan.projects = make([dynamic]Project)

	// the listings are temp (the arena keeps only the projects), each project's freed after it
	root := sessions_root(context.temp_allocator)
	dirs, _ := os.read_all_directory_by_path(root, context.temp_allocator) // none: no pi sessions (Claude's may still be there)
	for d in dirs {
		if d.type != .Directory do continue
		runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
		files, ferr := os.read_all_directory_by_path(d.fullpath, context.temp_allocator)
		if ferr != nil do continue
		newest, oldest: ^os.File_Info
		for &f in files {
			if !is_session_file(f) do continue
			if newest == nil || time.diff(newest.modification_time, f.modification_time) > 0 do newest = &f
			if oldest == nil || time.diff(f.modification_time, oldest.modification_time) > 0 do oldest = &f
		}
		if newest == nil do continue
		cwd := header_cwd(newest.fullpath)
		if cwd == "" do cwd = decode_dir_name(d.name)
		append(&scan.projects, Project{dir = strings.clone(d.fullpath), cwd = cwd, label = short_label(cwd), newest = newest.modification_time, created = oldest.modification_time, missing = !os.is_dir(cwd), repo = is_repo_root(cwd)})
	}
	claude_scan_projects(&scan.projects) // folders where only Claude Code or Codex ran (claude_disk.odin)
	slice.sort_by(scan.projects[:], proc(a, b: Project) -> bool {return time.diff(b.newest, a.newest) < 0})
}

// Main thread: makes `scan` the project list. Projects keep their id and
// name across scans (matched by cwd); projects added by hand that have no
// sessions yet stay at the top. The Chats entry (when Deckhand has a data
// dir) is last. Takes ownership of `scan`.
apply_scan :: proc(scan: ^Scan_Result, claude := true) {
	heap := context.allocator
	context.allocator = virtual.arena_allocator(&scan.arena)
	kept := make([dynamic]Project)
	// Compare availability across the whole scan, including forgotten projects
	// restored without transcripts. Skip the comparison on a cold start.
	has_workspace := len(viewport_mac_files().recent_folders) > 0
	for &s in state.open_sessions do if files_ad_hoc(&s) {
		has_workspace = true
		break
	}
	available: map[u64]bool
	if has_workspace {
		available = make(map[u64]bool, context.temp_allocator)
		for &p in state.projects do if p.group == .Projects && p.machine == 0 && !p.missing do available[p.id] = true
	}
	// the Chats folder's store entry is Chats, not a project
	chats: Project
	if home_root != "" {
		chats = Project{group = .Chats, label = "Chats", cwd = strings.clone(chats_cwd())}
		for p, i in scan.projects do if p.cwd == chats.cwd {
			chats.dir, chats.newest, chats.created = p.dir, p.newest, p.created
			ordered_remove(&scan.projects, i)
			break
		}
		if chats.dir == "" do chats.dir = strings.clone(pi_store_dir(chats.cwd))
	}
	// History outlives a checkout. Keep only explicit or live references to a
	// missing folder, before assigning ids or publishing the scan to the desk.
	n := 0
	for &p in scan.projects {
		p.id = 0
		for o in state.projects {
			if o.group != .Projects || o.machine != 0 || o.cwd != p.cwd do continue
			p.id = o.id
			p.added = o.added
			p.by_hand = o.by_hand
			if o.name != "" do p.name = strings.clone(o.name)
		}
		if p.missing && !p.by_hand && p.name == "" && project_pinned(p) < 0 && (p.id == 0 || !project_open(&state, p.id)) do continue
		if p.id == 0 do p.id = new_id()
		scan.projects[n] = p
		n += 1
	}
	resize(&scan.projects, n)
	chats_id: u64
	for o in state.projects {
		if o.machine != 0 do continue // another machine's: added again below (machines_projects_again)
		if o.group == .Chats {
			chats_id = o.id
			continue
		}
		found := home_root != "" && o.cwd == chats.cwd // a project added at the Chats folder goes
		for p in scan.projects do if p.cwd == o.cwd do found = true
		if !found && o.dir == "" {
			// a folder only Claude or Codex ran in that this scan did not find (its account removed, its
			// transcripts gone): dropped unless the user added or named it or a session is open in it
			if o.claude && !o.by_hand && o.name == "" {
				open := false
				for s in state.open_sessions do if s.project_id == o.id do open = true
				if !open do continue
			}
			missing := !os.is_dir(o.cwd)
			append(&kept, Project{id = o.id, cwd = strings.clone(o.cwd), label = strings.clone(o.label), name = strings.clone(o.name), added = o.added, by_hand = o.by_hand, claude = o.claude, missing = missing, repo = is_repo_root(o.cwd)})
		}
	}
	inject_at(&scan.projects, 0, ..kept[:])
	projects_drop_forgotten(&scan.projects) // Remove missing projects: out while their folder is missing (project_tidy.odin)
	if home_root != "" {
		if chats_id == 0 do chats_id = new_id()
		chats.id = chats_id
		append(&scan.projects, chats)
	}
	state.projects = scan.projects
	projects_tidy() // temp and missing folders, nested and grouped rows
	machines_projects_again() // other machines' projects (machine_mirror.odin)
	if current_scan != nil {
		if former_scans.allocator.procedure == nil do former_scans.allocator = heap
		append(&former_scans, current_scan)
	}
	current_scan = scan
	context.allocator = heap
	if has_workspace do for &p in state.projects {
		if p.group == .Projects && p.machine == 0 && !p.missing && !available[p.id] do workspace_reconcile(&p)
	}
	if p := find_project(state.selected_project); p == nil || p.group != .Projects {
		state.selected_project = 0
		for q in state.projects do if q.group == .Projects {
			state.selected_project = q.id
			break
		}
	}
	// one main-thread budget for reading titles (titles.odin) in the whole rescan
	budget := i64(TITLE_INLINE_BUDGET)
	if p := find_project(state.selected_project); p != nil && p.machine != 0 {
		// another machine's: its core lists its sessions (machine_mirror.odin)
	} else if p != nil && p.dir != "" do scan_sessions(p^, &budget)
	else do clear(&state.sessions)
	scan_chats(&budget)
	if claude do claude_disk_rescan() // Claude Code's transcripts of the selected project and Chats (claude_disk.odin)
}

// A copy of s that lives as long as the project list (Project fields).
project_string :: proc(s: string) -> string {
	if current_scan == nil do return strings.clone(s)
	return strings.clone(s, virtual.arena_allocator(&current_scan.arena))
}

// The folder chats run in (temp): folder_of(.Chats) (its override, else
// <main folder>/chats, else ~/Chats); its real path once it exists (pi's cwd,
// and so its store dir, has no symlinks).
chats_cwd :: proc() -> string {
	return real_path(folder_of(.Chats))
}

// p with symlinks resolved if it exists, else p (temp).
real_path :: proc(p: string) -> string {
	buf: [posix.PATH_MAX]u8
	if r := posix.realpath(strings.clone_to_cstring(p, context.temp_allocator), raw_data(buf[:])); r != nil do return strings.clone(string(r), context.temp_allocator)
	return p
}

// The Chats entry in state.projects, or nil (no data dir).
chats_project :: proc() -> ^Project {
	for &p in state.projects do if p.group == .Chats do return &p
	return nil
}

// Lists the chats (state.chats), newest first.
scan_chats :: proc(budget: ^i64 = nil) {
	p := chats_project()
	read_sessions(p != nil ? p.dir : "", &chats_arena, &state.chats, true, budget)
}

// Synchronous scan (startup).
rescan_now :: proc(claude := true) {
	// a Rescan's worker reads the account folders now: leave them, and scan once more after it
	if scan_thread != nil {
		claude_rescan_again = true
		scan := new(Scan_Result)
		scan_projects(scan)
		apply_scan(scan, claude = claude)
		return
	}
	claude_scan_prepare() // each account's folder, for the scan (claude_disk.odin)
	// the launch's: no transcript read on the main thread, and the saved accounts are not back
	// yet; a Rescan after them finds Claude's projects (claude_startup_rescan_due)
	if !claude do claude_scan_clear()
	scan := new(Scan_Result)
	scan_projects(scan)
	apply_scan(scan, claude = claude)
}

// Where pi keeps the sessions of `cwd` in its default store (temp):
// "/Users/me/proj" -> <root>/--Users-me-proj--. For projects the scan has
// not seen yet (a new chat in a project added by hand).
pi_store_dir :: proc(cwd: string) -> string {
	name, _ := strings.replace_all(strings.trim_prefix(cwd, "/"), "/", "-", context.temp_allocator)
	p, _ := filepath.join({sessions_root(context.temp_allocator), strings.concatenate({"--", name, "--"}, context.temp_allocator)}, context.temp_allocator)
	return p
}

// A session file in a listing: a regular file (or a link to one) named
// "*.jsonl". pi-subagents keeps a folder named "<timestamp>_<id>" beside
// each session that ran subagents: never a session.
is_session_file :: proc(f: os.File_Info) -> bool {
	if !strings.has_suffix(f.name, ".jsonl") do return false
	return f.type == .Regular || (f.type == .Symlink && path_kind(f.fullpath) == .File)
}

// The session file for pi session id `id` among `files` ("" = none).
session_file_among :: proc(files: []os.File_Info, id: string) -> string {
	for f in files do if is_session_file(f) && session_id_from_name(f.name) == id do return f.fullpath
	return ""
}

// "<timestamp>_<id>.jsonl" -> "<id>"
session_id_from_name :: proc(name: string) -> string {
	base := strings.trim_suffix(name, ".jsonl")
	if i := strings.index_byte(base, '_'); i >= 0 do return base[i + 1:]
	return base
}

// Lists the sessions of one project, newest first (file names sort by time):
// only those run in its own folder (a subfolder is a project of its own).
scan_sessions :: proc(p: Project, budget: ^i64 = nil) {
	read_sessions(p.dir, &sessions_arena, &state.sessions, budget = budget)
}

// The sessions in `dir` into `out`, newest first (at most MAX_SESSIONS), in
// a fresh `arena` (the old list goes with the old arena).
@(private = "file")
read_sessions :: proc(dir: string, arena: ^virtual.Arena, out: ^[dynamic]Session, chat := false, budget: ^i64 = nil) {
	virtual.arena_destroy(arena)
	_ = virtual.arena_init_growing(arena)
	context.allocator = virtual.arena_allocator(arena)
	out^ = make([dynamic]Session)

	if dir == "" do return

	files, err := os.read_all_directory_by_path(dir, context.allocator)
	if err != nil do return
	names := make([dynamic]os.File_Info)
	for f in files do if is_session_file(f) do append(&names, f)
	slice.sort_by(names[:], proc(a, b: os.File_Info) -> bool {return a.name > b.name})
	own := i64(TITLE_INLINE_BUDGET)
	budget := budget != nil ? budget : &own
	for f in names[:min(len(names), MAX_SESSIONS)] {
		when_ := name_time(f.name)
		append(out, Session{id = session_id_from_name(f.name), path = f.fullpath, when_ = when_, title = title_of(f.fullpath, f.size, f.modification_time, budget), untitled = untitled_label(chat, when_), modified = f.modification_time})
	}
}

// "Untitled chat · 2026-08-21 01:20" (a chat) or "Untitled session · …".
untitled_label :: proc(chat: bool, when_: string, allocator := context.allocator) -> string {
	return strings.concatenate({chat ? "Untitled chat" : "Untitled session", " · ", when_}, allocator)
}

// The listed sessions take the titles the worker read (titles_tick); only
// changed ones are copied into the lists' arenas.
refresh_listed_titles :: proc() {
	// another machine's project selected: its list and titles are its own (machine_mirror.odin)
	if id_machine(state.selected_project) == 0 do for &s in state.sessions do if t := title_cached(s.path, context.temp_allocator); t != s.title do s.title = strings.clone(t, virtual.arena_allocator(&sessions_arena))
	for &s in state.chats do if t := title_cached(s.path, context.temp_allocator); t != s.title do s.title = strings.clone(t, virtual.arena_allocator(&chats_arena))
}

// Whether `list` has the pi session `id`.
session_listed :: proc(list: []Session, id: string) -> bool {
	for s in list do if s.id == id do return true
	return false
}

// "2026-08-21T01-20-21-137Z_<id>.jsonl" -> "2026-08-21 01:20"
name_time :: proc(name: string) -> string {
	if len(name) < 16 || name[10] != 'T' do return name
	return strings.concatenate({name[:10], " ", name[11:13], ":", name[14:16]})
}

// "--Users-me-proj--" -> "/Users/me/proj" (lossy fallback only)
decode_dir_name :: proc(name: string) -> string {
	s := strings.trim(name, "-")
	out, _ := strings.replace_all(s, "-", "/")
	return strings.concatenate({"/", out})
}

short_label :: proc(cwd: string) -> string {
	home := os.get_env("HOME", context.temp_allocator)
	if home != "" && strings.has_prefix(cwd, home) do return strings.concatenate({"~", cwd[len(home):]})
	return cwd
}

@(private = "file")
read_chunk :: proc(path: string, size: i64) -> []u8 {
	f, err := os.open(path)
	if err != nil do return nil
	defer os.close(f)
	n := min(size, i64(SCAN_CHUNK))
	buf := make([]u8, n, context.temp_allocator)
	got, _ := os.read_at(f, buf, 0)
	return buf[:got]
}

when TEST_HOOKS {
	header_read_bytes: i64 // what header_cwd read (tests: scan_test.odin)
}

header_cwd :: proc(path: string) -> string {
	// the first line is short (pi's session header): 4 KB, more only when it goes on past them
	buf := read_chunk(path, HEADER_CHUNK)
	nl := strings.index_byte(string(buf), '\n')
	if nl < 0 && len(buf) == HEADER_CHUNK {
		when TEST_HOOKS do header_read_bytes += i64(len(buf))
		buf = read_chunk(path, SCAN_CHUNK)
		nl = strings.index_byte(string(buf), '\n')
	}
	when TEST_HOOKS do header_read_bytes += i64(len(buf))
	if nl < 0 do return ""
	hdr, _, ok := pi_transcript_decode_header_line(string(buf[:nl]), context.temp_allocator)
	if !ok do return ""
	return strings.clone(hdr.cwd)
}

// Lists another project's sessions as scan_sessions does, into its own arena and list (a
// browser's open rows in the tree: web_view.odin).
read_project_sessions :: proc(dir: string, arena: ^virtual.Arena, out: ^[dynamic]Session, budget: ^i64 = nil) {
	read_sessions(dir, arena, out, budget = budget)
}

// ---- async Select_Project scan ----
// Clicking a project in the New session / Projects picker must never stall the frame thread on
// directory listings or transcript reads. In production (and when enabled in tests), select_project
// keeps the last-shown lists and runs the directory walks on a worker thread, applying the result on
// the next core tick (select_project_scan_tick).

select_project_async_in_tests: bool

@(private = "package")
select_project_async :: proc() -> bool {
	when ODIN_TEST {
		return select_project_async_in_tests
	}
	return true
}

@(private = "file")
Select_Scan_Session :: struct {
	id, path, when_, untitled: string,
	size:                      i64,
	modified:                  time.Time,
}

@(private = "file")
Select_Scan_Job :: struct {
	arena:        virtual.Arena,
	gen:          u64,
	project_id:   u64,
	dir:          string,
	cwd:          string,
	claude_dirs:  []string,
	sessions:     [dynamic]Select_Scan_Session,
	claude_cands: [dynamic]Claude_Disk_Cand,
	scanned:      [dynamic]string,
}

@(private = "file")
select_scan: struct {
	mu:      sync.Mutex,
	gen:     u64,
	running: int,
	done:    ^Select_Scan_Job,
}

@(private = "file")
select_scan_job_free :: proc(job: ^Select_Scan_Job) {
	if job == nil do return
	virtual.arena_destroy(&job.arena)
	free(job, runtime.heap_allocator())
}

@(private = "package")
select_project_scan_start :: proc(p: Project) {
	heap := runtime.heap_allocator()
	job := new(Select_Scan_Job, heap)
	if virtual.arena_init_growing(&job.arena) != nil {
		free(job, heap)
		return
	}
	a := virtual.arena_allocator(&job.arena)
	accts := claude_accounts(.Claude)
	dirs := make([]string, len(accts), a)
	for x, i in accts do dirs[i] = strings.clone(x.dir, a)
	job.project_id = p.id
	job.dir = strings.clone(p.dir, a)
	job.cwd = strings.clone(p.cwd, a)
	job.claude_dirs = dirs

	sync.lock(&select_scan.mu)
	select_scan.gen += 1
	job.gen = select_scan.gen
	select_scan.running += 1
	sync.unlock(&select_scan.mu)

	t := thread.create_and_start_with_poly_data(job, proc(j: ^Select_Scan_Job) {
		defer free_all(context.temp_allocator)
		a := virtual.arena_allocator(&j.arena)
		j.sessions = make([dynamic]Select_Scan_Session, a)
		if j.dir != "" {
			if files, err := os.read_all_directory_by_path(j.dir, context.temp_allocator); err == nil {
				names := make([dynamic]os.File_Info, context.temp_allocator)
				for f in files do if is_session_file(f) do append(&names, f)
				slice.sort_by(names[:], proc(x, y: os.File_Info) -> bool {return x.name > y.name})
				for f in names[:min(len(names), MAX_SESSIONS)] {
					when_ := name_time(f.name)
					append(&j.sessions, Select_Scan_Session{
						id = strings.clone(session_id_from_name(f.name), a),
						path = strings.clone(f.fullpath, a),
						when_ = strings.clone(when_, a),
						untitled = untitled_label(false, when_, a),
						size = f.size,
						modified = f.modification_time,
					})
				}
			}
		}
		j.claude_cands, j.scanned = claude_disk_scan_cands_worker(j.cwd, j.claude_dirs, a)

		sync.lock(&select_scan.mu)
		select_scan.running -= 1
		if j.gen == select_scan.gen {
			old := select_scan.done
			select_scan.done = j
			sync.unlock(&select_scan.mu)
			select_scan_job_free(old)
		} else {
			sync.unlock(&select_scan.mu)
			select_scan_job_free(j)
		}
		if platform.wake != nil do platform.wake()
	}, self_cleanup = true)
	if t == nil {
		sync.lock(&select_scan.mu)
		select_scan.running -= 1
		sync.unlock(&select_scan.mu)
		select_scan_job_free(job)
	}
}

// Main thread (core_tick_body): applies the completed Select_Project directory scan without
// synchronous disk I/O (uncached titles/transcripts queue onto the background title workers).
select_project_scan_tick :: proc() -> bool {
	sync.lock(&select_scan.mu)
	job := select_scan.done
	select_scan.done = nil
	cur_gen := select_scan.gen
	sync.unlock(&select_scan.mu)
	if job == nil do return false
	defer select_scan_job_free(job)
	if job.gen != cur_gen || job.project_id != state.selected_project do return false

	virtual.arena_destroy(&sessions_arena)
	_ = virtual.arena_init_growing(&sessions_arena)
	sa := virtual.arena_allocator(&sessions_arena)
	state.sessions = make([dynamic]Session, sa)
	zero := i64(0)
	for s in job.sessions {
		append(&state.sessions, Session{
			id = strings.clone(s.id, sa),
			path = strings.clone(s.path, sa),
			when_ = strings.clone(s.when_, sa),
			title = strings.clone(title_of(s.path, s.size, s.modified, &zero), sa),
			untitled = strings.clone(s.untitled, sa),
			modified = s.modified,
		})
	}
	claude_disk_apply_cands(find_project(state.selected_project), false, job.claude_cands[:], job.scanned[:], 0)
	state.version += 1
	window_state_changed()
	return true
}

select_project_scan_busy :: proc() -> bool {
	sync.lock(&select_scan.mu)
	defer sync.unlock(&select_scan.mu)
	return select_scan.running > 0 || select_scan.done != nil
}

select_project_scan_wait :: proc() {
	for _ in 0 ..< 500 {
		sync.lock(&select_scan.mu)
		busy := select_scan.running > 0
		sync.unlock(&select_scan.mu)
		if !busy do break
		time.sleep(5 * time.Millisecond)
	}
	select_project_scan_tick()
}
