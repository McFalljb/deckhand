package core

// The file-system model behind the editor and the future Files tab: lazy
// directory listings that hide .git and what .gitignore ignores, git status
// per path, the project's file list for "Open file…" (⌘P), and the file
// commands (create, rename, delete to the Trash, reveal in Finder). Folders
// that are listed get watched (editor_watch.odin); a change under one bumps
// fs_model.gen and drops the cached status and file lists.
//
// Paths: absolute, or relative to the current session's folder (else the
// selected project's). Commands only act inside a known project folder
// (projects and open sessions), never on a project root itself, and never
// inside .git.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import "core:thread"
import "core:time"
import "core:unicode/utf8"

Fs_Kind :: enum u8 {
	File,
	Dir,
	Symlink,
}

Fs_Entry :: struct {
	name: string,
	kind: Fs_Kind,
	git:  string, // porcelain XY code ("M ", "??", "A "...); "" = clean or not in git
	ignored: bool, // gitignored (listed only when asked for)
}

// Per repository: `git status` (relative path -> XY), cached until a change.
Git_Status :: struct {
	root:  string, // repository top level (owned)
	codes: map[string]string, // owned keys and values
	ok:    bool, // codes are current
	loading: bool, // a worker runs git status now (Git_Status_Done)
	gen:     u64, // bumped by every change under root: a status started before one is not ok
	started: time.Tick, // the last run's start: runs are at least FS_STATUS_GAP apart
	want:    bool, // a run was asked for within the gap: fs_model_tick starts it
}

FS_STATUS_GAP :: 1500 * time.Millisecond // between git status runs of one repository
FS_LIST_GAP :: time.Second // between refreshes of one project file list
FS_IGNORED_MAX :: 4096 // ignored paths remembered (the set starts over past it)

// FSEvents flags that mean a folder's entries changed (created, removed,
// renamed, or events dropped / a rescan asked for); a content-only change
// (modified, metadata) does not change a listing or the file list.
FSE_STRUCTURE :: u32(0x1 | 0x2 | 0x4 | 0x20 | 0x100 | 0x200 | 0x800)

// A project's file list (⌘P, the Files filter). After a change it is kept
// (stale) and refreshed on a worker, at most once per FS_LIST_GAP.
File_List :: struct {
	list:    []string, // relative paths, sorted (owned)
	revision: u64, // restart an incremental Quick Open pass when the worker replaces this list
	stale:   bool,
	loading: bool,
	last:    time.Tick, // made or refresh started
}

FILE_LIST_MAX :: 50_000

Fs_Model :: struct {
	gen:      u64, // bumped by every change seen under a watched folder
	list_revision: u64, // never reused, even after a file command evicts a whole root
	status:   [dynamic]Git_Status,
	files:    map[string]File_List, // project root (owned) -> its file list
	ignored:  map[string]bool, // gitignored paths seen in listings (owned keys): changes there leave git status alone
	revealed: string, // test mode: what reveal_in_finder would have shown
}

fs_model: Fs_Model

// How often the model ran git or listed folders (tests count these).
Fs_Stats :: struct {
	status_runs:     int, // git status started
	list_runs_sync:  int, // project file lists made on the main thread
	list_runs_async: int, // project file lists refreshed on a worker
	relists:         int, // Files folder listings read
}
fs_stats: Fs_Stats

// Moves a path to the Trash. Tests and test mode swap in a fake that moves
// it into a folder of their own, so the user's Trash never fills up.
fs_trash_fn: proc(path: string) -> bool = fs_trash_or_fake

@(private = "file")
fs_trash_or_fake :: proc(path: string) -> bool {
	if !autotest_active do return platform.trash != nil && platform.trash(path)
	dir := "build/test-trash"
	os.make_directory_all(dir)
	to, _ := filepath.join({dir, fmt.tprintf("%d-%s", fs_model.gen, filepath.base(path))}, context.temp_allocator)
	if os.rename(path, to) != nil do return false
	fs_trash_where = fs_real(to) // restore_path can bring it back (fs_restore.odin)
	return true
}

// The real path (symlinks resolved): realpath of the longest part that
// exists, then the rest as written (cleaned). Relative paths are from the
// process's folder. Never "" for a non-empty path.
// Whether path is a regular file directly in dir: not a link itself (lstat), and the folder its
// resolved path is in is dir's resolved path exactly. real: that resolved path (temp allocator),
// what the caller uses from the check on.
fs_file_directly_in :: proc(path, dir: string) -> (real: string, ok: bool) {
	if path == "" || dir == "" do return "", false
	st: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &st) != .OK || !posix.S_ISREG(st.st_mode) do return "", false
	real = fs_real(path)
	rdir := fs_real(dir)
	if real == "" || rdir == "" do return "", false
	{
		context.allocator = context.temp_allocator
		if filepath.dir(real) != rdir do return "", false
	}
	return real, true
}

fs_real :: proc(path: string, allocator := context.temp_allocator) -> string {
	if fs_real_memo == nil || path == "" do return fs_real_resolve(path, allocator)
	if r, ok := fs_real_memo[path]; ok do return strings.clone(r, allocator)
	r := fs_real_resolve(path, context.temp_allocator)
	fs_real_memo[strings.clone(path, context.temp_allocator)] = r
	return strings.clone(r, allocator)
}

// While set (settings_file_rows), fs_real resolves each path once: one call's credential checks
// ask for the same few folders hundreds of times. This thread only; nil = always resolve.
@(thread_local)
fs_real_memo: ^map[string]string

// A best-effort canonical path can still be returned after an access error.
// Transcript discovery needs to distinguish that from a nonexistent suffix.
@(private = "package")
fs_real_resolve :: proc(path: string, allocator := context.temp_allocator, incomplete: ^bool = nil) -> string {
	if path == "" do return ""
	if fsnap_reading do return fsnap_real(path, allocator, incomplete) // the control plane's gather (fsnap.odin)
	p := path
	if !filepath.is_abs(p) {
		cwd, _ := os.get_working_directory(context.temp_allocator)
		p, _ = filepath.join({cwd, p}, context.temp_allocator)
	}
	p, _ = filepath.clean(p, context.temp_allocator)
	rest := ""
	for {
		if r := posix.realpath(fio_c(strings.clone_to_cstring(p, context.temp_allocator)), nil); r != nil {
			s := rest == "" ? strings.clone(string(r), allocator) : strings.concatenate({string(r) == "/" ? "" : string(r), "/", rest}, allocator)
			posix.free(r)
			return s
		}
		if incomplete != nil && posix.errno() != .ENOENT && posix.errno() != .ENOTDIR do incomplete^ = true
		if p == "/" || p == "" do break
		d, base := filepath.split(p)
		rest = rest == "" ? base : strings.concatenate({base, "/", rest}, context.temp_allocator)
		p = d == "" ? "/" : d
	}
	return strings.clone(p == "/" && rest != "" ? strings.concatenate({"/", rest}, context.temp_allocator) : p, allocator)
}

within :: proc(path, root: string) -> bool {
	return path == root || (strings.has_prefix(path, root) && len(path) > len(root) && path[len(root)] == '/')
}

// Every known project folder (projects and open sessions, and the
// checkouts their Files trees show instead: files_set_root), real paths.
fs_roots :: proc() -> []string {
	out := make([dynamic]string, context.temp_allocator)
	base := fs_base_roots()
	append(&out, ..base)
	for c in state.files.checkouts do if list_index(base, c.base) >= 0 && list_index(out[:], c.path) < 0 && wt_sibling_err(c.base, c.path, listed = false) == "" do append(&out, c.path) // a choice saved before that rule: never a root
	return out[:]
}

// The projects' and open sessions' folders, real paths.
fs_base_roots :: proc() -> []string {
	out := make([dynamic]string, context.temp_allocator)
	seen := make(map[string]struct{}, context.temp_allocator)
	add :: proc(out: ^[dynamic]string, seen: ^map[string]struct{}, p: string) {
		if p == "" do return
		r := fs_real(p)
		if r in seen do return
		seen[r] = {}
		append(out, r)
	}
	for p in state.projects {
		if p.machine != 0 do continue // another machine's folders are not this Mac's
		if p.missing && !os.exists(p.cwd) do continue
		add(&out, &seen, p.cwd)
	}
	for &s in state.open_sessions {
		if s.home || s.machine != 0 || files_ad_hoc(&s) do continue
		add(&out, &seen, s.cwd)
	}
	return out[:]
}

// Known roots for `caller` (temp allocator): fs_roots(), plus home_files_dir() ONLY for:
// - the local desktop user at this Mac (fs_user_here: full browse/write/shell in Atlas's folder), or
// - a paired web UI (allow_home_read: read-only browse in home_files_dir(); writes: only when
//   state.settings.home_dir is explicitly configured, and never under <data>/atlas or ATLAS.md).
// Mods, control callers, panel tabs, scripts and hubs NEVER get home_files_dir() implicitly.
fs_roots_for :: proc(caller: Caller, allow_home_read := false) -> []string {
	base := fs_roots()
	extra := ""
	if fs_user_here(caller) {
		if root := files_workspace(&state); root != "" && list_index(base, root) < 0 {
			local := make([dynamic]string, context.temp_allocator)
			append(&local, ..base)
			append(&local, root)
			base = local[:]
		}
		extra = home_files_dir()
	} else if caller.kind == .UI && caller_from_web(caller) {
		dir, is_main := home_files_dir_info()
		if allow_home_read || is_main do extra = dir
	}
	if extra == "" do return base
	re := fs_real(extra)
	if re == "" || list_index(base, re) >= 0 do return base
	out := make([dynamic]string, 0, len(base) + 1, context.temp_allocator)
	append(&out, ..base)
	append(&out, re)
	return out[:]
}

// Whether caller may write `path` under Atlas's folder: the local desktop user always may;
// any other caller (including paired web) is refused inside <home_root>/atlas and on
// ATLAS.md / HEARTBEAT.md inside home_files_dir().
atlas_home_write_allowed :: proc(caller: Caller, path: string) -> bool {
	if fs_user_here(caller) do return true
	if path == "" do return true
	cleaned, _ := filepath.clean(path, context.temp_allocator)
	parent := fs_real(filepath.dir(cleaned))
	rp := parent != "" ? strings.concatenate({strings.trim_right(parent, "/"), "/", filepath.base(cleaned)}, context.temp_allocator) : cleaned
	if ad := home_atlas_dir(); ad != "" {
		rad := fs_real(ad)
		if rad != "" && within(rp, rad) do return false
	}
	if hf := home_files_dir(); hf != "" {
		rhf := fs_real(hf)
		if rhf != "" && within(rp, rhf) {
			base := filepath.base(rp)
			if strings.equal_fold(base, "ATLAS.md") || strings.equal_fold(base, "HEARTBEAT.md") do return false
		}
	}
	return true
}

// The folder relative paths start from: the current session's, else the
// selected project's ("" = none).
fs_base_dir :: proc() -> string {
	if cs := cur(); cs != nil {
		if cs.home {
			if hf := home_files_dir(); hf != "" do return hf
			return cs.cwd
		}
		return cs.cwd
	}
	if p := find_project(state.selected_project); p != nil && p.machine == 0 do return p.cwd // another machine's folder is not this Mac's
	return ""
}

// The open session a caller acts from: a tab-bound caller's own (a pi
// tab's bridge, Home's control), else the one on screen (never Atlas for a
// non-user caller outside Atlas).
caller_session :: proc(caller: Caller) -> ^Open_Session {
	if caller.tab_id != 0 {
		s, _, _ := find_tab(caller.tab_id)
		return s
	}
	cs := cur()
	if cs != nil && cs.home && !home_target_allowed(caller) do return nil
	return cs
}

// Resolves a command's target session (`id`, or caller's session when `id == 0`), enforcing
// Atlas's caller boundary in one place. By default only user callers (home_caller_allowed) may
// target Atlas; with allow_own_home = true, callers bound to a tab inside Atlas
// (home_target_allowed) may also target it (content tabs: show_file, open_file, browser_open,
// new_app_tab, changes).
caller_target_session :: proc(caller: Caller, id: u64, allow_own_home := false, no_session_err := "no such session") -> (^Open_Session, string) {
	allowed := allow_own_home ? home_target_allowed(caller) : home_caller_allowed(caller)
	s: ^Open_Session
	if id != 0 {
		s = find_session(id)
		if s == nil do return nil, "no such session"
	} else {
		if caller.tab_id != 0 {
			s, _, _ = find_tab(caller.tab_id)
		} else {
			s = cur()
		}
		if s == nil do return nil, no_session_err
	}
	if s.home && !allowed do return nil, HOME_CALLER_REFUSED
	return s, ""
}

// Resolves a command's target tab, enforcing Atlas's caller boundary in one place.
caller_target_tab :: proc(caller: Caller, tab_id: u64, allow_own_home := false) -> (^Open_Session, ^Tab, int, string) {
	s, tab, idx := find_tab(tab_id)
	if tab == nil do return nil, nil, -1, "no such tab"
	allowed := allow_own_home ? home_target_allowed(caller) : home_caller_allowed(caller)
	if s != nil && s.home && !allowed do return nil, nil, -1, HOME_CALLER_REFUSED
	return s, tab, idx, ""
}

// Resolves a command's target pane (`pane_id`, or current session's focused pane when 0),
// enforcing Atlas's caller boundary in one place.
caller_target_pane :: proc(caller: Caller, pane_id: u64, allow_own_home := false) -> (^Open_Session, ^Pane, string) {
	s, p := pane_find(pane_id)
	if p == nil do return nil, nil, "no such pane"
	allowed := allow_own_home ? home_target_allowed(caller) : home_caller_allowed(caller)
	if s != nil && s.home && !allowed do return nil, nil, HOME_CALLER_REFUSED
	return s, p, ""
}

// Resolves a split divider node by id, enforcing Atlas's caller boundary in one place.
caller_target_split :: proc(caller: Caller, split_id: u64, allow_own_home := false) -> (^Open_Session, string) {
	allowed := allow_own_home ? home_target_allowed(caller) : home_caller_allowed(caller)
	for &s in state.open_sessions {
		for tree in ([]^Pane_Tree{&s.session_tree, &s.ide}) do for n in tree.nodes do if !n.leaf && n.id == split_id {
			if s.home && !allowed do return nil, HOME_CALLER_REFUSED
			return &s, ""
		}
	}
	return nil, "no such split"
}

// The folder a caller's relative paths start from: a tab-bound caller's
// session folder, else the session on screen (fs_base_dir).
fs_base_for :: proc(caller: Caller) -> string {
	if caller.tab_id != 0 {
		s := caller_session(caller)
		return s != nil ? s.cwd : ""
	}
	return fs_base_dir()
}

// A tab-bound caller's own project folder, real path ("" = none: unbound,
// or Home).
fs_own_root :: proc(caller: Caller) -> string {
	if caller.tab_id == 0 do return ""
	s := caller_session(caller)
	if s == nil || s.home do return ""
	if p := find_project(s.project_id); p != nil do return fs_real(p.cwd)
	return fs_real(s.cwd)
}

// Whether path is outside the caller's own folders (always, without them):
// its project's folder and its session's folder (a session may run in a
// worktree outside the project folder).
fs_outside_own :: proc(path: string, caller: Caller) -> bool {
	own := fs_own_root(caller)
	if own == "" do return true
	if within(path, own) do return false
	s := caller_session(caller)
	return s == nil || !within(path, fs_real(s.cwd))
}

// An absolute, cleaned path for a command argument (temp allocator):
// relative paths start from the caller's folder (fs_base_for).
fs_abs :: proc(path: string, caller := Caller{kind = .UI}) -> string {
	if path == "" do return ""
	p := path
	if strings.has_prefix(p, "~/") do p = strings.concatenate({os.get_env("HOME", context.temp_allocator), p[1:]}, context.temp_allocator)
	if !filepath.is_abs(p) {
		base := fs_base_for(caller)
		if base == "" do return ""
		p, _ = filepath.join({base, p}, context.temp_allocator)
	}
	c, _ := filepath.clean(p, context.temp_allocator)
	return c
}

// Checks that a command may touch path: inside a project folder, not the
// folder itself (unless allow_root), not inside .git. The parent's real path
// decides (a symlinked folder cannot lead outside). Returns the absolute
// path, its project root, or an error. A pi tab's bridge (panel caller)
// stays inside its own session's project.
fs_check :: proc(path: string, caller: Caller, allow_root := false, allow_home_read := false, reveal_dock := false) -> (abs, root: string, err: string) {
	abs = fs_abs(path, caller)
	if abs == "" do return "", "", "path is empty (or relative with no project selected)"
	parent := fs_real(filepath.dir(abs))
	full, _ := filepath.join({parent, filepath.base(abs)}, context.temp_allocator)
	if allow_root do full = fs_real(abs)
	roots := fs_roots_for(caller, allow_home_read)
	// any project's own folder, also one inside another project (whose root would match first);
	// but the user here may act on one inside another project like any folder (a folder a session
	// once ran in is a project too), that project then its root
	if !allow_root {
		// the name as typed stays (a rename that changes only its case is the user's to make)
		if r := fs_root_at(full, roots); r != "" && !(fs_user_here(caller) && fs_inside_other_root(r, roots)) do return "", "", "not on a project folder itself"
	}
	for r in roots {
		if !within(full, r) do continue
		if full == r && !allow_root do continue // only the user here's nested one gets here: its outer project decides
		rel := full[len(r):]
		if fs_in_git(rel) do return "", "", "not inside .git"
		if caller.kind == .Panel && fs_outside_own(full, caller) do return "", "", "only inside this session's project folder"
		return full, r, ""
	}
	// Reveal only: a known dock can outlive its project. Do not grant access to
	// its contents or follow a replacement symlink at the recorded path.
	if reveal_dock && allow_root && fs_user_here(caller) && path == full {
		for &d in state.dry_docks do if d.root_dir == full && os.is_dir(full) do return full, full, ""
	}
	return "", "", FS_NOT_IN_PROJECT
}

// The one of roots that full (its folder's real path and its name as typed) is ("" = none): by
// the path, else by the file, so another spelling of the name (a volume that ignores case takes
// INNER for inner) is that project folder too. A link is never the folder it leads to: renaming
// or trashing it acts on the link. Only roots in the same folder (by name, any case) are looked at.
fs_root_at :: proc(full: string, roots: []string) -> string {
	for r in roots do if full == r do return r
	dir_of :: proc(p: string) -> string {
		i := strings.last_index_byte(p, '/')
		return i <= 0 ? "/" : p[:i]
	}
	pd := dir_of(full)
	st: posix.stat_t
	looked, is_dir := false, false
	for r in roots {
		if !strings.equal_fold(dir_of(r), pd) do continue
		if !looked {
			looked = true
			is_dir = posix.lstat(strings.clone_to_cstring(full, context.temp_allocator), &st) == .OK && posix.S_ISDIR(st.st_mode)
		}
		if !is_dir do return ""
		rs: posix.stat_t
		if posix.stat(strings.clone_to_cstring(r, context.temp_allocator), &rs) == .OK && rs.st_dev == st.st_dev && rs.st_ino == st.st_ino do return r
	}
	return ""
}

// Whether another of roots holds path strictly inside it.
fs_inside_other_root :: proc(path: string, roots: []string) -> bool {
	for r in roots do if r != path && within(path, r) do return true
	return false
}

// fs_check for a command that creates, renames or deletes: the user's own
// commands (the Settings tab's row menu) may also act inside pi's prompts/,
// skills/ and extensions/ (settings_editable: never on those folders, never
// a credentials file, and the real folder above it must be there too).
fs_check_write :: proc(path: string, caller: Caller) -> (abs, root: string, err: string) {
	abs, root, err = fs_check(path, caller)
	if err != "" && caller.kind == .UI {
		if p, ok := settings_editable(fs_abs(path, caller)); ok {
			abs, root, err = p, "", ""
		}
	}
	if err == "" && !review_prompt_write_allowed(caller, abs) {
		return "", "", "only the local user can modify Atlas review prompts under prompts/"
	}
	if err == "" && !atlas_home_write_allowed(caller, abs) {
		return "", "", "only the local user can modify Atlas files under atlas/"
	}
	if err == "" && !job_caller_write_allowed(caller, abs) do return "", "", JOB_CALLER_WRITE_REFUSED // no job writes a job (jobs_control.odin)
	return
}

// ---- git status ----

// Fast in-process git toplevel check (walks up the parent chain without spawning
// a synchronous `git` subprocess on the frame thread). Falls back to git_toplevel
// when GIT_DIR, GIT_WORK_TREE or GIT_CEILING_DIRECTORIES is set. Stops at a
// filesystem boundary (st_dev change) and accepts only a real .git directory
// containing HEAD or a gitfile starting with "gitdir:". Temp-allocated.
git_toplevel_fast :: proc(dir: string) -> string {
	if os.get_env("GIT_DIR", context.temp_allocator) != "" ||
		os.get_env("GIT_WORK_TREE", context.temp_allocator) != "" ||
		os.get_env("GIT_CEILING_DIRECTORIES", context.temp_allocator) != "" {
		return git_toplevel(dir)
	}
	d := fs_real(dir)
	if d == "" do return ""
	start_st: posix.stat_t
	start_cs := strings.clone_to_cstring(d, context.temp_allocator)
	has_dev := posix.lstat(start_cs, &start_st) == .OK
	for {
		if has_dev {
			st: posix.stat_t
			cs := strings.clone_to_cstring(d, context.temp_allocator)
			if posix.lstat(cs, &st) != .OK || st.st_dev != start_st.st_dev do return ""
		}
		dotgit := d == "/" ? "/.git" : strings.concatenate({d, "/.git"}, context.temp_allocator)
		k := path_kind(dotgit)
		if k == .Dir {
			head := strings.concatenate({dotgit, "/HEAD"}, context.temp_allocator)
			if path_kind(head) == .File do return d
		} else if k == .File {
			if f, err := os.open(dotgit); err == nil {
				defer os.close(f)
				buf: [7]u8
				n, rerr := os.read(f, buf[:])
				if rerr == nil && n == len(buf) && string(buf[:]) == "gitdir:" do return d
			}
		}
		parent := filepath.dir(d)
		if parent == d || parent == "" || parent == "." do return ""
		d = parent
	}
}

@(private = "file")
status_for :: proc(dir: string) -> ^Git_Status {
	for &s in fs_model.status do if within(dir, s.root) do return &s
	top := git_toplevel_fast(dir)
	if top == "" do return nil
	for &s in fs_model.status do if s.root == top do return &s
	append(&fs_model.status, Git_Status{root = strings.clone(top)})
	return &fs_model.status[len(fs_model.status) - 1]
}

// Starts git status for the repository on a worker thread (the codes come
// back as Git_Status_Done). Until then the old codes (or none) show and
// list_dir says "git_pending".
@(private = "file")
status_load :: proc(s: ^Git_Status) {
	if s.ok || s.loading do return
	// a repository that keeps changing (a build): not back to back
	if s.started != {} && time.tick_since(s.started) < FS_STATUS_GAP {
		s.want = true
		return
	}
	s.want = false
	s.started = time.tick_now()
	s.loading = true
	fs_stats.status_runs += 1
	Job :: struct {
		root: string,
		gen:  u64,
	}
	job := new_clone(Job{strings.clone(s.root, runtime.heap_allocator()), s.gen}, runtime.heap_allocator())
	thread.run_with_poly_data(job, proc(job: ^Job) {
		out, ok := git_run(job.root, "status", "--porcelain=v1", "-z", "--untracked-files=normal")
		inbox_submit(Git_Status_Done{root = job.root, gen = job.gen, ok = ok, out = out}, {kind = .Internal})
		delete(job.root, runtime.heap_allocator())
		free(job, runtime.heap_allocator())
		free_all(context.temp_allocator)
	})
}

// A worker's git status arrived (main thread).
git_status_done :: proc(c: Git_Status_Done) {
	window_state_changed() // the Files tree shows the codes
	s: ^Git_Status
	for &x in fs_model.status do if x.root == c.root do s = &x
	if s == nil do return
	s.loading = false
	for k, v in s.codes {
		delete(k)
		delete(v)
	}
	clear(&s.codes)
	s.ok = c.gen == s.gen // a change since it started: shown, but run again on the next listing
	if !c.ok do return
	rest := c.out
	for len(rest) > 3 {
		i := strings.index_byte(rest, 0)
		rec := i < 0 ? rest : rest[:i]
		rest = i < 0 ? "" : rest[i + 1:]
		if len(rec) < 4 do continue
		code, p := rec[:2], strings.trim_suffix(rec[3:], "/")
		s.codes[strings.clone(p)] = strings.clone(code)
		if code[0] == 'R' || code[0] == 'C' { 	// the old name follows
			j := strings.index_byte(rest, 0)
			rest = j < 0 ? "" : rest[j + 1:]
		}
	}
}

// The git code of a path ("" = clean); folders: "M " when anything below
// changed, "??" when the folder is untracked as a whole.
fs_git_code :: proc(abs: string, is_dir: bool) -> (code: string, pending: bool) {
	s := status_for(is_dir ? abs : filepath.dir(abs))
	if s == nil do return "", false
	status_load(s)
	return git_code_in(s, abs, is_dir), !s.ok
}

// The git code of a path from what is cached (the Files tree, as it draws):
// never runs git here, though a stale status starts a worker. "" = clean,
// unknown yet, or not in a known repository (fs_git_repo registers one).
fs_git_code_cached :: proc(abs: string, is_dir: bool) -> string {
	for &s in fs_model.status {
		if !within(abs, s.root) do continue
		status_load(&s)
		return git_code_in(&s, abs, is_dir)
	}
	return ""
}

// Registers the repository holding dir (in-process .git walk, falling back to git when
// GIT_* env vars are set) and starts its status. False when dir is not in a repository.
fs_git_repo :: proc(dir: string) -> bool {
	s := status_for(dir)
	if s == nil do return false
	status_load(s)
	return true
}

@(private = "file")
git_code_in :: proc(s: ^Git_Status, abs: string, is_dir: bool) -> string {
	if abs == s.root do return ""
	rel := abs[len(s.root) + 1:]
	if code, ok := s.codes[rel]; ok do return code
	if is_dir {
		prefix := strings.concatenate({rel, "/"}, context.temp_allocator)
		for k, _ in s.codes do if strings.has_prefix(k, prefix) do return "M "
	}
	// inside an untracked folder
	for d := filepath.dir(rel); d != "." && d != "" && d != "/"; d = filepath.dir(d) {
		if code, ok := s.codes[d]; ok && code == "??" do return "??"
	}
	return ""
}

// ---- listing ----

// A folder's entries, folders first, then by name (natural order); .git and
// gitignored entries left out, or kept and marked with with_ignored. Git
// codes for each entry (the List_Dir command). Temp allocator.
fs_list_dir :: proc(dir: string, with_ignored := false) -> (entries: []Fs_Entry, err: string, git_pending: bool) {
	entries, err = fs_read_dir(dir, with_ignored)
	if err != "" do return nil, err, false
	for &e in entries {
		full, _ := filepath.join({dir, e.name}, context.temp_allocator)
		pending: bool
		e.git, pending = fs_git_code(full, e.kind == .Dir)
		git_pending ||= pending
	}
	return entries, "", git_pending
}

// A folder's entries without git codes (the Files tree looks those up as it
// draws): .git and .DS_Store left out; gitignored entries left out unless
// with_ignored (then marked). An error names the folder, or with for_user
// says what the user can do (fs_list_error_text). In an ignored folder (parent_ignored) every
// entry is ignored and git is not asked. Folders first, then natural order.
// Temp allocator.
fs_read_dir :: proc(dir: string, with_ignored := false, parent_ignored := false, for_user := false, worker := false) -> (entries: []Fs_Entry, err: string) {
	names_read, lerr := fs_read_names(dir)
	if lerr != nil {
		if for_user do return nil, fs_list_error_text(lerr) // the Files tab's row: what to do about it
		return nil, fmt.tprintf("cannot list %s: %s", dir, strings.to_lower(string(posix.strerror(lerr)), context.temp_allocator))
	}
	if !worker do window_watch_folder(fs_root_of(dir))
	out := make([dynamic]Fs_Entry, 0, len(names_read), context.temp_allocator)
	names := make([dynamic]string, 0, len(names_read), context.temp_allocator)
	for e in names_read {
		if e.name == ".git" || e.name == ".DS_Store" do continue
		append(&out, Fs_Entry{name = e.name, kind = e.kind, ignored = parent_ignored})
		append(&names, e.name)
	}
	kept := out
	if !parent_ignored {
		ignored := git_ignored(dir, names[:])
		kept = make([dynamic]Fs_Entry, 0, len(out), context.temp_allocator)
		for &e in out {
			if ignored[e.name] {
				if !worker do fs_remember_ignored(dir, e.name)
				if !with_ignored do continue
				e.ignored = true
			}
			append(&kept, e)
		}
	}
	slice.sort_by(kept[:], proc(a, b: Fs_Entry) -> bool {
		if (a.kind == .Dir) != (b.kind == .Dir) do return a.kind == .Dir
		return fs_name_less(a.name, b.name)
	})
	return kept[:], ""
}

// Natural order, as file managers sort: case-insensitive, runs of digits
// by value ("a2" before "a10"); ties by bytes, so the order is total.
fs_name_less :: proc(a, b: string) -> bool {
	is_digit :: proc(c: u8) -> bool {return c >= '0' && c <= '9'}
	lower_ascii :: proc(c: u8) -> u8 {return c >= 'A' && c <= 'Z' ? c + 32 : c}
	i, j := 0, 0
	for i < len(a) && j < len(b) {
		ca, cb := a[i], b[j]
		if is_digit(ca) && is_digit(cb) {
			// compare the digit runs as numbers: skip leading zeros, then length, then digits
			si, sj := i, j
			for i < len(a) && is_digit(a[i]) do i += 1
			for j < len(b) && is_digit(b[j]) do j += 1
			ra, rb := strings.trim_left(a[si:i], "0"), strings.trim_left(b[sj:j], "0")
			if len(ra) != len(rb) do return len(ra) < len(rb)
			if ra != rb do return ra < rb
			continue
		}
		la, lb := lower_ascii(ca), lower_ascii(cb)
		if la != lb do return la < lb
		i += 1
		j += 1
	}
	if (len(a) - i) != (len(b) - j) do return len(a) - i < len(b) - j
	return a < b
}

// Which of the names in dir git ignores (none outside a repository): one
// git run, the names on its stdin, however many there are.
@(private = "file")
git_ignored :: proc(dir: string, names: []string) -> map[string]bool {
	out := make(map[string]bool, context.temp_allocator)
	if len(names) == 0 do return out
	input := strings.builder_make(context.temp_allocator)
	for n in names {
		strings.write_string(&input, n)
		strings.write_byte(&input, 0)
	}
	res, _ := git_run_input(dir, strings.to_string(input), "check-ignore", "--stdin", "-z") // exit 1 = none ignored
	for p in strings.split(res, "\x00", context.temp_allocator) do if p != "" do out[filepath.base(strings.trim_suffix(p, "/"))] = true
	return out
}

// The innermost known folder (project or session) holding path, real
// path ("" = none): the root of its Files tree (a session in a worktree
// inside its project gets its own tree).
fs_root_longest :: proc(path: string) -> string {
	best := ""
	for r in fs_roots_for(Caller{kind = .UI}) do if within(path, r) && len(r) > len(best) do best = r
	return best
}

// The innermost known folder strictly above path ("" = none): where a
// folder's open state is kept (files_expand_key). Path as written.
fs_root_above :: proc(path: string) -> string {
	best := ""
	for r in fs_roots_for(Caller{kind = .UI}) do if path != r && within(path, r) && len(r) > len(best) do best = r
	return best
}

// The project folder holding path ("" = none).
fs_root_of :: proc(path: string) -> string {
	r := fs_real(path)
	for root in fs_roots_for(Caller{kind = .UI}) do if within(r, root) do return root
	return ""
}

// Main thread, every frame callback (editor_tick): restarts what a rate
// limit held back. Cheap when nothing waits.
// A separate core's window (WINDOW_COMMANDS): what its file watcher saw (editor_watch.odin), so
// the core's file models (the Files tree's, git status, worktrees, the Changes tabs) follow, as
// the window's own do. flags: the watcher's, per path.
Fs_Changed :: struct {
	paths: []string `cmd:"log=len"`,
	flags: []u32 `cmd:"-"`,
}

fs_model_tick :: proc() {
	for &s in fs_model.status do if s.want && !s.ok && !s.loading && time.tick_since(s.started) >= FS_STATUS_GAP do status_load(&s)
	for root, &fl in fs_model.files do if fl.stale do list_refresh(root, &fl)
	wt_tick()
	changes_tick()
}

// A project file list is being refreshed on a worker.
fs_list_loading :: proc(root: string) -> bool {
	fl, ok := fs_model.files[root]
	return ok && fl.loading
}

@(private)
fs_remember_ignored :: proc(dir, name: string) {
	if len(fs_model.ignored) >= FS_IGNORED_MAX {
		for k in fs_model.ignored do delete(k)
		clear(&fs_model.ignored)
	}
	p := strings.concatenate({dir, "/", name})
	if p in fs_model.ignored do delete(p)
	else do fs_model.ignored[p] = true
}

// Whether path is gitignored, or inside an ignored folder, as far as the
// listings so far have seen.
@(private = "file")
fs_path_ignored :: proc(path: string) -> bool {
	if len(fs_model.ignored) == 0 do return false
	for p := path; len(p) > 1; p = filepath.dir(p) {
		if p in fs_model.ignored do return true
	}
	return false
}

// ---- project file list (⌘P) ----

// The project's files, relative to root: git's view (tracked + untracked,
// not ignored) in a repository, else a walk that skips hidden folders.
// Cached until something under root changes.
fs_project_files :: proc(root: string) -> []string {
	if root == "" do return nil
	if fl, ok := &fs_model.files[root]; ok {
		if fl.stale do list_refresh(root, fl) // kept meanwhile
		if fl.list != nil || !fl.loading do return fl.list
		// a projection's first listing still runs on a worker: this caller wants the files now
		fs_stats.list_runs_sync += 1
		fl.list = project_list(root)
		fs_model.list_revision += 1
		fl.revision = fs_model.list_revision
		return fl.list
	}
	window_watch_folder(root)
	fs_stats.list_runs_sync += 1
	list := project_list(root)
	fs_model.list_revision += 1
	fs_model.files[strings.clone(root)] = File_List{list = list, last = time.tick_now(), revision = fs_model.list_revision}
	return list
}

// The project's files when a listing is done already; else none yet (ready false) and a worker
// lists them (File_List_Done then refreshes the views). For what a frame waits on (the palette's
// and Project Files' projection): git never runs on the main thread for it.
fs_project_files_cached :: proc(root: string) -> (list: []string, ready: bool) {
	if root == "" do return nil, true
	if fl, ok := &fs_model.files[root]; ok {
		if fl.stale do list_refresh(root, fl) // kept meanwhile
		return fl.list, fl.list != nil || !fl.loading
	}
	window_watch_folder(root)
	fs_model.files[strings.clone(root)] = File_List{stale = true}
	list_refresh(root, &fs_model.files[root])
	return nil, false
}

// Refreshes a stale list on a worker (File_List_Done), at most once per
// FS_LIST_GAP; until then the old list stays.
@(private = "file")
list_refresh :: proc(root: string, fl: ^File_List) {
	if fl.loading || !fl.stale || time.tick_since(fl.last) < FS_LIST_GAP do return
	fl.loading, fl.stale, fl.last = true, false, time.tick_now()
	fs_stats.list_runs_async += 1
	job := new_clone(strings.clone(root, runtime.heap_allocator()), runtime.heap_allocator())
	thread.run_with_poly_data(job, proc(job: ^string) {
		list := project_list(job^)
		b := strings.builder_make(runtime.heap_allocator())
		for p in list {
			strings.write_string(&b, p)
			strings.write_byte(&b, 0)
			delete(p)
		}
		delete(list)
		inbox_submit(File_List_Done{root = job^, out = strings.to_string(b)}, {kind = .Internal})
		strings.builder_destroy(&b)
		delete(job^, runtime.heap_allocator())
		free(job, runtime.heap_allocator())
		free_all(context.temp_allocator)
	})
}

// A worker's refreshed file list arrived (main thread).
file_list_done :: proc(c: File_List_Done) {
	fl, ok := &fs_model.files[c.root]
	if !ok do return
	fl.loading = false
	for x in fl.list do delete(x)
	delete(fl.list)
	out := make([dynamic]string)
	for p in strings.split(c.out, "\x00", context.temp_allocator) do if p != "" do append(&out, strings.clone(p))
	fl.list = out[:]
	fs_model.list_revision += 1
	fl.revision = fs_model.list_revision
	state.version += 1 // the views that list them (the palette, Project Files) project them again
	window_state_changed()
}

// The project's files, sorted (context allocator): git's view, else a walk.
@(private = "file")
project_list :: proc(root: string) -> []string {
	out := make([dynamic]string)
	if res, ok := git_run(root, "ls-files", "-z", "--cached", "--others", "--exclude-standard"); ok {
		// a tracked file deleted or renamed in the folder is in the index still: not listed
		gone := make(map[string]bool, 16, context.temp_allocator)
		if del, dok := git_run(root, "ls-files", "-z", "--deleted"); dok {
			for p in strings.split(del, "\x00", context.temp_allocator) do if p != "" do gone[p] = true
		}
		for p in strings.split(res, "\x00", context.temp_allocator) {
			if p == "" || gone[p] || len(out) >= FILE_LIST_MAX do continue
			append(&out, strings.clone(p))
		}
	} else {
		walk(root, "", &out)
	}
	slice.sort(out[:])
	// a path listed twice (both cached and modified) appears once
	uniq := slice.unique(out[:])
	for x in out[len(uniq):] do delete(x)
	resize(&out, len(uniq))
	return out[:]
}

@(private = "file")
walk :: proc(root, rel: string, out: ^[dynamic]string) {
	dir, _ := filepath.join({root, rel}, context.temp_allocator)
	infos, err := os.read_all_directory_by_path(fio(dir), context.temp_allocator)
	if err != nil do return
	for fi in infos {
		if len(out) >= FILE_LIST_MAX do return
		if strings.has_prefix(fi.name, ".") || fi.name == "node_modules" do continue
		r := rel == "" ? fi.name : strings.concatenate({rel, "/", fi.name}, context.temp_allocator)
		if fi.type == .Directory do walk(root, r, out)
		else do append(out, strings.clone(r))
	}
}

// Something under path changed: drop what is cached for it. watcher_flags:
// the FSEvents flags of a watcher event (nil = one of our own file
// commands, which changed the folder's entries).
fs_model_changed :: proc(path: string, watcher_flags: Maybe(u32) = nil) {
	// git's object store and logs: not a change of status or of any file
	if strings.contains(path, "/.git/objects") || strings.contains(path, "/.git/logs") do return
	fs_model.gen += 1
	ours := watcher_flags == nil
	flags := watcher_flags.? or_else 0
	structural := ours || flags == 0 || flags & FSE_STRUCTURE != 0
	if structural do files_path_changed(path) // a content change leaves listings alone
	// an ignored path changes neither git status nor the file list
	if !ours && fs_path_ignored(path) do return
	wt_path_changed(path) // worktrees and branches (worktrees.odin)
	changes_path_changed(path) // the Changes tabs and the top bar's count (changes.odin)
	for &s in fs_model.status do if within(path, s.root) {
		s.ok = false
		s.gen += 1
	}
	// .git changes are status changes only; the file list follows the work tree
	if strings.contains(path, "/.git/") || strings.has_suffix(path, "/.git") do return
	if !structural do return
	for root, &fl in fs_model.files {
		if !within(path, root) do continue
		if !ours {
			fl.stale = true // refreshed on a worker, at most once a second
			break
		}
		// our own file command: the list is made again when next asked for
		if fl.loading { 	// its worker's result is dropped (file_list_done finds no entry)
			fl.stale = true
			break
		}
		for x in fl.list do delete(x)
		delete(fl.list)
		key := root
		delete_key(&fs_model.files, key)
		delete(key)
		break
	}
}

// ---- commands ----

// One of our own file commands changed path: this model forgets it at once, and so does the
// window's when it is another process. Its watcher would tell it too, but behind whatever queued
// first: a burst of thousands of events (a checkout, npm install) held the user's new file back
// for seconds (the files scene under load).
fs_changed_ours :: proc(path: string) {
	fs_model_changed(path)
	window_path_changed(path)
}

// create_file's and create_dir's rules, nothing made: inside a project (fs_check_write), and for
// anyone but the user here not at or inside a credential place (fs_credential_place, as rename
// and delete: a file put there would sit with an agent's sign-in). p: the checked absolute path.
fs_create_check :: proc(path: string, caller: Caller) -> (p: string, err: string) {
	e: string
	p, _, e = fs_check_write(path, caller)
	if e != "" do return "", e
	if !fs_user_here(caller) && fs_credential_place(p) do return "", CREDENTIAL_PLACE_REFUSED
	return p, ""
}

fs_create_file :: proc(path: string, caller: Caller) -> (abs: string, err: string) {
	p, e := fs_create_check(path, caller)
	if e != "" do return "", e
	if os.exists(p) do return "", "already exists"
	if os.make_directory_all(filepath.dir(p)) != nil && path_kind(filepath.dir(p)) != .Dir do return "", "cannot create its folder"
	// the user's umask decides its mode, in pi's folders too: they are protected by name, not mode
	// (settings_credential)
	f, ferr := os.open(p, {.Write, .Create, .Excl}, os.Permissions_Default_File)
	if ferr != nil do return "", fmt.tprintf("cannot create: %v", ferr)
	os.close(f)
	fs_changed_ours(p)
	return p, ""
}

fs_create_dir :: proc(path: string, caller: Caller) -> (abs: string, err: string) {
	p, e := fs_create_check(path, caller)
	if e != "" do return "", e
	if os.exists(p) do return "", "already exists"
	if derr := os.make_directory_all(p); derr != nil do return "", fmt.tprintf("cannot create: %v", derr)
	fs_changed_ours(p)
	return p, ""
}

fs_rename :: proc(from, to: string, caller: Caller) -> (err: string) {
	a, ra, e1 := fs_check_write(from, caller)
	if e1 != "" do return e1
	b, rb, e2 := fs_check_write(to, caller)
	if e2 != "" do return e2
	_, _ = ra, rb
	if !os.exists(a) do return "no such file or folder"
	if os.exists(b) && !fs_case_only_rename(a, b) do return "the new name already exists"
	if !fs_user_here(caller) {
		if fs_credential_place(a) || fs_credential_place(b) do return CREDENTIAL_PLACE_REFUSED
		// the target by its name as typed: on a volume that ignores case, AUTH.JSON still leads to auth.json
		if fs_credential_named(a) && !settings_credential_name(b) && !show_secret(b) do return CREDENTIAL_RENAME_REFUSED
	}
	if who := fs_in_use_by(a, caller); who != "" do return who
	if os.make_directory_all(filepath.dir(b)) != nil && path_kind(filepath.dir(b)) != .Dir do return "cannot create the target folder"
	if rerr := os.rename(a, b); rerr != nil do return fmt.tprintf("cannot rename: %v", rerr)
	fs_changed_ours(a)
	fs_changed_ours(b)
	editors_renamed(a, b)
	files_renamed(a, b)
	return ""
}

// Moves to the Trash (the platform's; fails where there is none).
fs_delete :: proc(path: string, caller: Caller) -> (err: string) {
	p, e := fs_delete_check(path, caller)
	if e != "" do return e
	err, _ = fs_trash_checked(p)
	return
}

// fs_delete's rules, nothing moved: inside a project (fs_check_write: never its folder, never .git),
// there, not a credential place (but for the user here), no running terminal tab in it. p: the
// checked absolute path.
fs_delete_check :: proc(path: string, caller: Caller) -> (p: string, err: string) {
	e: string
	p, _, e = fs_check_write(path, caller)
	if e != "" do return "", e
	if path_kind(p) == .Missing && !os.exists(p) do return "", "no such file or folder" // os.exists: a dangling link
	if !fs_user_here(caller) && fs_credential_place(p) do return "", CREDENTIAL_PLACE_REFUSED // a caller may delete without asking (confirm: auto)
	if who := fs_in_use_by(p, caller); who != "" do return "", who
	return p, ""
}

// At most this many paths in one delete_path (paths).
FS_DELETE_MAX :: 500
// Names a batch's confirmation shows before "and N more".
FS_DELETE_NAMED :: 5
// Bytes of one name, and of the project folder, a batch's confirmation shows (longer: cut, "…"),
// so the whole summary stays within FS_DELETE_SUMMARY_MAX: the count, "and N more" and the
// project fit the confirmation bar's lines.
FS_DELETE_NAME_SHOWN :: 24
FS_DELETE_ROOT_SHOWN :: 80
FS_DELETE_SUMMARY_MAX :: 310

// A batch delete's paths, checked: every one by fs_delete_check before anything moves (the first
// refusal names its path, and nothing moves), then merged (fs_delete_merge). Temp allocator.
fs_delete_plan :: proc(paths: []string, caller: Caller) -> (plan: []string, err: string) {
	if len(paths) == 0 do return nil, "path or paths is needed"
	if len(paths) > FS_DELETE_MAX do return nil, fmt.tprintf("too many at once: %d (at most %d); nothing was moved", len(paths), FS_DELETE_MAX)
	checked := make([]string, len(paths), context.temp_allocator)
	for path, i in paths {
		p, e := fs_delete_check(path, caller)
		if e != "" do return nil, fmt.tprintf("%s: %s; nothing was moved", path == "" ? "(an empty path)" : path, e)
		checked[i] = p
	}
	return fs_delete_merge(checked), ""
}

// The outermost of paths, in their order: a path inside another one of them goes with it, and the
// same file again (another spelling of it on a volume that ignores case) is moved once. By the file
// itself (device and inode: lstat for the paths, stat for the folders above them), and by the
// path as written for what cannot be looked at. Two hard links to one file are two names: both
// go. Temp allocator.
fs_delete_merge :: proc(paths: []string) -> []string {
	context.allocator = context.temp_allocator // filepath.dir's copies
	File_Id :: struct {
		dev, ino: u64,
	}
	id_of :: proc(p: string, follow: bool) -> (id: File_Id, dir, ok: bool) {
		st: posix.stat_t
		c := strings.clone_to_cstring(p, context.temp_allocator)
		if (follow ? posix.stat(c, &st) : posix.lstat(c, &st)) != .OK do return {}, false, false
		return {u64(st.st_dev), u64(st.st_ino)}, posix.S_ISDIR(st.st_mode), true
	}
	Seen :: struct {
		index:  int,
		parent: File_Id,
		name:   string,
	}
	folders := make(map[File_Id]int, context.temp_allocator) // a folder of the batch: its index
	files := make(map[File_Id]Seen, context.temp_allocator) // the first of each file
	keep := make([]bool, len(paths), context.temp_allocator)
	for p, i in paths {
		keep[i] = true
		id, dir, ok := id_of(p, false)
		if !ok do continue
		parent, _, _ := id_of(filepath.dir(p), true)
		if s, dup := files[id]; dup && s.parent == parent && strings.equal_fold(s.name, filepath.base(p)) {
			keep[i] = false // the same name again, in any case
			continue
		}
		if id not_in files do files[id] = {i, parent, filepath.base(p)}
		if dir && id not_in folders do folders[id] = i
	}
	for p, i in paths {
		if !keep[i] do continue
		// inside a folder of the batch: by its path as written, else by the folders above it on disk
		for q, j in paths do if i != j && keep[j] && within(p, q) && (p != q || j < i) do keep[i] = false
		for a := filepath.dir(p); keep[i] && len(a) > 1; a = filepath.dir(a) {
			id, _, ok := id_of(a, true)
			if !ok do continue
			if j, in_batch := folders[id]; in_batch && j != i && keep[j] do keep[i] = false
		}
	}
	out := make([dynamic]string, context.temp_allocator)
	for p, i in paths do if keep[i] do append(&out, p)
	return out[:]
}

// A batch's confirmation: how many, folders and files apart, then folders' names first (relative
// to their project when all are in one; folders end in /), at most FS_DELETE_NAMED, then "and N
// more", then the project: "Move 8 items to the Trash (3 folders, 5 files)? src/, docs/, .github/,
// a.txt, b.txt, and 3 more (in /proj)". Every name on one line, nothing hidden or reordering
// (one_line), cut to FS_DELETE_NAME_SHOWN; a name with a space, comma or quote in quotes (a file
// named "and 3 more" cannot pass for the tail). One path: as delete_path's.
fs_delete_summary :: proc(plan: []string) -> string {
	if len(plan) == 1 do return fmt.tprintf("move %s to the Trash?", plan[0])
	root := ""
	for r in fs_roots_for(Caller{kind = .UI}) do if within(plan[0], r) && len(r) > len(root) do root = r
	for p in plan do if root != "" && !within(p, root) do root = ""
	shown :: proc(s: string, max: int, tail := false) -> string {
		s := one_line(s, context.temp_allocator)
		if len(s) <= max do return s
		if !tail do return strings.concatenate({cut_utf8(s, max - len("…")), "…"}, context.temp_allocator)
		i := len(s) - (max - len("…"))
		for i < len(s) && s[i] & 0xC0 == 0x80 do i += 1
		return strings.concatenate({"…", s[i:]}, context.temp_allocator)
	}
	dirs, files := make([dynamic]string, context.temp_allocator), make([dynamic]string, context.temp_allocator)
	for p in plan {
		if path_kind(p) == .Dir do append(&dirs, p)
		else do append(&files, p)
	}
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, "move %d items to the Trash (", len(plan))
	if len(dirs) > 0 do fmt.sbprintf(&b, "%d folder%s", len(dirs), len(dirs) == 1 ? "" : "s")
	if len(dirs) > 0 && len(files) > 0 do strings.write_string(&b, ", ")
	if len(files) > 0 do fmt.sbprintf(&b, "%d file%s", len(files), len(files) == 1 ? "" : "s")
	strings.write_string(&b, ")? ")
	n := 0
	for group, g in ([2][]string{dirs[:], files[:]}) do for p in group {
		if n == FS_DELETE_NAMED do break
		if n > 0 do strings.write_string(&b, ", ")
		n += 1
		name := shown(root != "" && p != root ? p[len(root) + 1:] : p, FS_DELETE_NAME_SHOWN)
		if g == 0 do name = strings.concatenate({name, "/"}, context.temp_allocator)
		if !strings.contains_any(name, " ,\"") {
			strings.write_string(&b, name)
			continue
		}
		strings.write_byte(&b, '"')
		for r in name {
			if r == '"' do strings.write_byte(&b, '\'')
			else do strings.write_rune(&b, r)
		}
		strings.write_byte(&b, '"')
	}
	if len(plan) > FS_DELETE_NAMED do fmt.sbprintf(&b, ", and %d more", len(plan) - FS_DELETE_NAMED)
	if root != "" do fmt.sbprintf(&b, " (in %s)", shown(root, FS_DELETE_ROOT_SHOWN, tail = true))
	return strings.to_string(b)
}

// Moves a checked path (fs_delete_check) to the Trash; what changed is told. restore_id: what
// restore_path takes to put it back ("" = the Trash did not say where it went; fs_restore.odin).
fs_trash_checked :: proc(p: string) -> (err: string, restore_id: string) {
	fs_trash_why, fs_trash_where = "", ""
	st: posix.stat_t
	known := posix.lstat(strings.clone_to_cstring(p, context.temp_allocator), &st) == .OK
	if !fs_trash_fn(p) {
		why := fs_trash_why
		fs_trash_why, fs_trash_where = "", ""
		return why != "" ? why : "could not move it to the Trash", ""
	}
	where_ := fs_trash_where
	fs_trash_where = ""
	if known do restore_id = fs_trashed_add(p, where_, u64(st.st_dev), u64(st.st_ino))
	fs_changed_ours(p)
	window_files_deleted(p) // open buffers of them say so
	return "", restore_id
}

// Why the last fs_trash_fn failed, when it could say ("" = the plain message): the Linux core's
// XDG Trash (trash_xdg.odin). A constant or temp string; fs_delete reads and clears it.
fs_trash_why: string

CREDENTIAL_RENAME_REFUSED :: "credentials file: only you, in Deckhand's window, may rename it to a name that is not a credential's"
CREDENTIAL_PLACE_REFUSED :: "a coding agent's sign-in or state is there (by where it is): only you, in Deckhand's window, may move or delete it"
FS_IN_USE :: "a running terminal tab is in it: close it first"

// A name `deckhand show` refuses by itself (settings_credential: agents' sign-ins;
// show_secret: keys, .netrc…). Renaming one to another name would make it readable.
fs_credential_named :: proc(path: string) -> bool {return settings_credential(path) || show_secret(path)}

// The user at this machine's own window: not a browser, not another machine's core.
fs_user_here :: proc(caller: Caller) -> bool {return caller.kind == .UI && !caller_from_web(caller) && !caller_from_hub(caller)}

// A rename that changes only the case of the name (readme.md to README.md) on a volume that
// ignores case: b "exists" because it is a, spelled otherwise. True only when both name the same file (lstat:
// device and inode) and no entry in the folder is spelled b exactly (two names of one file, a
// hard link on a volume that keeps case, is a real collision).
fs_case_only_rename :: proc(a, b: string) -> bool {
	if a == b || filepath.dir(a) != filepath.dir(b) || !strings.equal_fold(filepath.base(a), filepath.base(b)) do return false
	sa, sb: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(a, context.temp_allocator), &sa) != .OK do return false
	if posix.lstat(strings.clone_to_cstring(b, context.temp_allocator), &sb) != .OK do return false
	if sa.st_dev != sb.st_dev || sa.st_ino != sb.st_ino do return false
	entries, err := os.read_all_directory_by_path(filepath.dir(b), context.temp_allocator)
	if err != nil do return false
	for e in entries do if e.name == filepath.base(b) do return false
	return true
}

// The running terminal tab on this machine whose folder is at or inside path, said as the refusal
// ("" = none): the tab and its session to the user here, FS_IN_USE to anyone else. A shell tab's
// own folder, else its session's. Cheap: a realpath per running tab.
fs_in_use_by :: proc(path: string, caller: Caller) -> string {
	rp := fs_real(path) // another spelling of it (a volume that ignores case) is the same folder
	for &s in state.open_sessions do for t in s.tabs {
		if t.status != .Running || t.machine != 0 || !tab_is_terminal(t) do continue
		cwd := s.cwd
		if _, is := t.kind.(Shell_Tab); is && t.cwd != "" do cwd = t.cwd
		if cwd == "" do continue
		rc := fs_real(cwd)
		if !within(cwd, path) && !within(rc, path) && !within(rc, rp) do continue
		if !fs_user_here(caller) do return FS_IN_USE
		return fmt.tprintf("the tab \"%s\" (%s) is running in it: close that tab first", t.title != "" ? t.title : "terminal", open_session_title(&s, refresh = false))
	}
	return ""
}

// Whether a project path is inside .git, in any case (a volume that ignores case opens .GIT as .git).
fs_in_git :: proc(rel: string) -> bool {
	return strings.contains(strings.to_lower(strings.concatenate({"/", rel, "/"}, context.temp_allocator), context.temp_allocator), "/.git/")
}

// Whether path is at, above or inside a place whose files are credentials by where they are, not
// by their names: pi's agent folder, Claude's config folders (also any folder holding
// .credentials.json or .claude.json), Codex's homes and its sign-in's folder, a .codex folder
// holding auth.json. HOME and above are never one (~/.claude.json lives in HOME). Real paths too.
fs_credential_place :: proc(path: string, fresh := false) -> bool {
	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	homes := [2]string{home, fs_real(home)}
	home_or_above :: proc(d: string, homes: [2]string) -> bool {
		if d == "" || d == "/" || d == "." do return true
		for h in homes do if h != "" && within(h, d) do return true
		return false
	}
	places := fs_credential_place_paths()
	for p in ([2]string{path, fs_real(path)}) {
		for x in places do if within(x, p) || within(p, x) do return true // at, above or inside
		// inside (or at) a folder that is a place by what it holds
		for d := p; !home_or_above(d, homes); d = filepath.dir(d) do if fs_credential_holder(d, fresh) do return true
	}
	return false
}

// The places fs_credential_place knows by where they are, as written and real, HOME and above
// left out. A walk through many folders (a Files drag out, files_drag_out.odin) reads them once.
// Temp allocator.
fs_credential_place_paths :: proc() -> []string {
	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	homes := [2]string{home, fs_real(home)}
	places := make([dynamic]string, context.temp_allocator)
	append(&places, pi_agent_dir())
	for d in claude_config_dirs() do append(&places, d)
	for d in claude_account_dirs(harness = .Codex) do append(&places, d)
	for d in agy_profile_dirs() do append(&places, d) // every Antigravity profile (agy_accounts.odin)
	if a := codex_auth_file(); a != "" do append(&places, filepath.dir(a))
	out := make([dynamic]string, context.temp_allocator)
	for pl in places do for x in ([2]string{strings.trim_right(pl, "/"), fs_real(pl)}) {
		if x == "" || x == "/" || x == "." do continue
		above := false // HOME or above: never a place
		for h in homes do if h != "" && within(h, x) do above = true
		if !above do append(&out, x)
	}
	return out[:]
}

// Whether folder d is a place by what it holds: a .codex folder with auth.json, a Claude config
// folder (.credentials.json or .claude.json in it). Not by where it is (fs_credential_place).
fs_credential_holder :: proc(d: string, fresh := false) -> bool {
	if strings.equal_fold(filepath.base(d), ".codex") && os.exists(strings.concatenate({d, "/auth.json"}, context.temp_allocator)) do return true
	if fresh do return !user_home_dir(d) && (claude_dir_marked(d) || agy_profile_guarded(d))
	return claude_marked_folder(d) || (!user_home_dir(d) && agy_marked_cached(d)) // an agy profile (agy_accounts.odin)
}

fs_reveal_path :: proc(path: string, caller: Caller) -> string {
	p, _, e := fs_check(path, caller, allow_root = true, reveal_dock = true)
	if e != "" && caller.kind == .UI && settings_revealable(fs_abs(path, caller)) do p, e = fs_abs(path, caller), "" // the Settings tab's rows
	if e != "" && caller.kind != .Panel && wt_known_checkout(fs_abs(path, caller)) do p, e = fs_real(fs_abs(path, caller)), "" // a worktree of a project
	if e != "" do return e
	if !os.exists(p) do return "no such file or folder"
	// never opens Finder from tests: remembered instead; a separate core's window shows it (in
	// test mode its own reveal only records it: autotest.odin)
	if ODIN_TEST || (autotest_active || platform.quit == nil) && !window_link_is_sock() {
		delete(fs_model.revealed)
		fs_model.revealed = strings.clone(p)
		return ""
	}
	window_reveal(p)
	return ""
}

// list_dir's data: {"path", "entries": [{name, kind, git?, ignored?}]}.
fs_list_json :: proc(path: string, caller: Caller, with_ignored := false) -> (data: string, err: string) {
	p, _, e := fs_check_read(path, caller, allow_root = true)
	if e != "" do return "", e
	if path_kind(p) != .Dir do return "", "not a folder"
	entries, lerr, pending := fs_list_dir(p, with_ignored)
	if lerr != "" do return "", lerr
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"path":`)
	json_quote(&b, p)
	if pending do strings.write_string(&b, `,"git_pending":true`) // git status still running: ask again for the codes
	strings.write_string(&b, `,"entries":[`)
	for en, i in entries {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"name":`)
		json_quote(&b, en.name)
		strings.write_string(&b, `,"kind":`)
		json_quote(&b, enum_wire_name(en.kind))
		if en.git != "" {
			strings.write_string(&b, `,"git":`)
			json_quote(&b, en.git)
		}
		if en.ignored do strings.write_string(&b, `,"ignored":true`)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}")
	return strings.to_string(b), ""
}

// A folder's names and kinds, unsorted (temp allocator). Unlike
// os.read_all_directory, an entry that cannot be stat'ed does not fail the
// listing: one that vanished meanwhile is left out, any other keeps the kind
// readdir gives (a folder that is readable but not searchable lists its
// names). A symlink to a folder is a folder; a dangling one stays a symlink.
// err: opendir's (or a failed first readdir's) errno.
fs_read_names :: proc(dir: string, limit := max(int)) -> (entries: []Fs_Entry, err: posix.Errno) {
	d := posix.opendir(strings.clone_to_cstring(dir, context.temp_allocator))
	if d == nil do return nil, posix.errno()
	defer posix.closedir(d)
	fd := posix.dirfd(d)
	out := make([dynamic]Fs_Entry, context.temp_allocator)
	for len(out) < limit {
		posix.set_errno(nil)
		ent := posix.readdir(d)
		if ent == nil {
			if e := posix.errno(); e != nil && len(out) == 0 do return nil, e
			break
		}
		cname := cstring(raw_data(ent.d_name[:]))
		if cname == "." || cname == ".." do continue
		kind := Fs_Kind.File
		st: posix.stat_t
		if posix.fstatat(fd, cname, &st, {.SYMLINK_NOFOLLOW}) == .OK {
			switch {
			case posix.S_ISDIR(st.st_mode): kind = .Dir
			case posix.S_ISLNK(st.st_mode):
				kind = .Symlink
				if posix.fstatat(fd, cname, &st, {}) == .OK && posix.S_ISDIR(st.st_mode) do kind = .Dir
			}
		} else {
			if posix.errno() == .ENOENT do continue // gone since readdir
			#partial switch ent.d_type {
			case .DIR: kind = .Dir
			case .LNK: kind = .Symlink
			}
		}
		append(&out, Fs_Entry{name = strings.clone(string(cname), context.temp_allocator), kind = kind})
	}
	return out[:], nil
}

// What the Files tree says about a folder it cannot list, by errno. EPERM
// on a folder the user owns is macOS privacy (TCC: Desktop, Documents,
// Downloads, iCloud Drive, removable and network volumes): only System
// Settings changes that.
fs_list_error_text :: proc(e: posix.Errno) -> string {
	#partial switch e {
	case .EPERM:
		return "Can't open: macOS needs permission. Allow Deckhand in System Settings › Privacy & Security › Files and Folders (or Full Disk Access)"
	case .EACCES:
		return "Can't open: permission denied"
	case .ENOENT:
		return "Can't open: it is not there any more"
	}
	return fmt.tprintf("Can't open: %s", strings.to_lower(string(posix.strerror(e)), context.temp_allocator))
}

Disk_Stamp :: struct {
	size:  i64,
	mtime: i64, // ns
	inode: u64,
	dev:   u64,
	mode:  u32, // permission bits
}

Path_Kind :: enum {
	Missing,
	File, // regular
	Dir,
	Other, // FIFO, device, socket
}

@(thread_local)
path_stat_calls: int // unit tests: filesystem probes on this thread

// stat(2) (symlinks followed) without opening anything: core:os's stat
// opens the path, which blocks on a FIFO.
path_stat :: proc(path: string) -> (kind: Path_Kind, st: Disk_Stamp) {
	if fsnap_reading do return fsnap_stat(path) // the control plane's gather (fsnap.odin)
	when ODIN_TEST do path_stat_calls += 1
	sb: posix.stat_t
	if posix.stat(fio_c(strings.clone_to_cstring(path, context.temp_allocator)), &sb) != .OK do return .Missing, {}
	switch {
	case posix.S_ISREG(sb.st_mode): kind = .File
	case posix.S_ISDIR(sb.st_mode): kind = .Dir
	case: kind = .Other
	}
	return kind, stamp_of_stat(&sb)
}

path_kind :: proc(path: string) -> Path_Kind {k, _ := path_stat(path); return k}

// A stat result as a Disk_Stamp (editor_file.odin too).
stamp_of_stat :: proc(sb: ^posix.stat_t) -> Disk_Stamp {
	return {size = i64(sb.st_size), mtime = i64(sb.st_mtim.tv_sec) * 1e9 + i64(sb.st_mtim.tv_nsec), inode = u64(sb.st_ino), dev = u64(sb.st_dev), mode = u32(transmute(posix._mode_t)sb.st_mode) & 0o7777}
}

// Binary: a NUL byte in the first 8 KB, or mostly bytes that are neither
// UTF-8 nor text controls.
looks_binary :: proc(data: []u8) -> bool {
	head := data[:min(len(data), 8192)]
	bad := 0
	i := 0
	for i < len(head) {
		c := head[i]
		if c == 0 do return true
		if c < 0x20 && c != '\n' && c != '\r' && c != '\t' && c != 0x1b && c != 0x0c && c != 0x08 do bad += 1
		if c < 0x80 {
			i += 1
			continue
		}
		r, n := utf8.decode_rune(head[i:])
		if r == utf8.RUNE_ERROR && n <= 1 {
			// a sequence cut by the 8 KB window is fine
			if len(head) - i < 4 && len(head) < len(data) do break
			bad += 1
			n = 1
		}
		i += n
	}
	return bad * 10 > len(head) // more than 10%
}

// One read for disk_read (tests swap in a failing one).
disk_read_chunk: proc(f: ^os.File, p: []u8) -> (int, os.Error) = proc(f: ^os.File, p: []u8) -> (int, os.Error) {return os.read(f, p)}

// Whether path is a regular file, or not there at all (restored tabs).
regular_or_missing :: proc(path: string) -> bool {
	k := path_kind(path)
	return k == .Missing || k == .File
}

// A path as the user reads it: ~ for the home folder.
fs_display :: proc(p: string) -> string {
	home := os.get_env("HOME", context.temp_allocator)
	if home != "" && strings.has_prefix(p, home) do return strings.concatenate({"~", p[len(home):]}, context.temp_allocator)
	return p
}

// The tab title for a file view.
title_for :: proc(path: string, view: Editor_View) -> string {
	base := filepath.base(path)
	switch view {
	case .File:      return strings.clone(base)
	case .Diff_Head: return fmt.aprintf("%s ↔ HEAD", base)
	case .Diff_Disk: return fmt.aprintf("%s ↔ disk", base)
	case .Changes:   return strings.clone("Changes")
	}
	return strings.clone(base)
}

// A file or folder moved: open tabs follow it (path and title).
editors_renamed :: proc(from, to: string) {
	for &s in state.open_sessions do for &tab in s.tabs {
		path: ^string
		view := Editor_View.File
		#partial switch &k in tab.kind {
		case Editor_Tab:
			path, view = &k.path, k.view
		case Markdown_Tab:
			path = &k.path
		case:
			continue
		}
		rp := fs_real(path^)
		if rp != from && !strings.has_prefix(rp, strings.concatenate({from, "/"}, context.temp_allocator)) do continue
		np := strings.concatenate({to, rp[len(from):]})
		delete(path^)
		path^ = np
		delete(tab.title)
		tab.title = title_for(np, view)
		window_view_moved(tab.id, np) // its buffer follows (tab_views.odin)
	}
	window_watch_sync()
}

// ---- find_files ----

FIND_FILES_DEFAULT :: 100 // results when limit is not given
FIND_FILES_MAX :: 500

// find_files's data: the project's files (as the Files tree's filter lists them: git's list,
// ignored ones left out; else a walk that skips hidden folders) that match every word of query,
// best first (files_filter_match), relative to root: {root, paths, more?}. root: a known project
// folder ("" = the caller's, as relative paths start: fs_base_for). Never inside .git; a file
// settings_credential flags is left out for everyone; for anyone but the user here also anything
// at or inside a credential place (fs_credential_place). Temp allocator.
fs_find_files :: proc(root, query: string, limit: int, caller: Caller) -> (data: string, err: string) {
	if strings.trim_space(query) == "" do return "", "query is empty"
	base := root != "" ? root : fs_base_for(caller)
	if base == "" do return "", "no project here: give root"
	p, top, e := fs_check_read(base, caller, allow_root = true) // a listed checkout of a known project too (fs_read.odin)
	if e != "" do return "", e
	if list_index(fs_roots_for(caller, allow_home_read = true), p) < 0 && p != top do return "", "root must be a project folder"
	n := limit <= 0 ? FIND_FILES_DEFAULT : min(limit, FIND_FILES_MAX)
	user := fs_user_here(caller)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"root":`)
	json_quote(&b, p)
	strings.write_string(&b, `,"paths":[`)
	shown, more := 0, false
	// a project that is itself in a credential place: nothing for anyone else
	if user || !fs_credential_place(p) {
		files: []string
		if caller.kind == .UI {
			ready: bool
			files, ready = fs_project_files_cached(p)
			if !ready {
				strings.write_string(&b, `],"loading":true}`)
				return strings.to_string(b), ""
			}
		} else do files = fs_project_files(p)
		ids := credential_ids() // once for every result
		none: [1]Cred_Id
		if len(ids) == 0 do ids = none[:0]
		// fs_credential_place by folder, once each (the results are files: a place is a folder)
		places := make(map[string]bool, context.temp_allocator)
		for i in files_filter_match(files, query) {
			rel := files[i]
			if fs_in_git(rel) do continue
			full := strings.concatenate({p, "/", rel}, context.temp_allocator)
			if !user {
				dir := tdir(full)
				in_place, seen := places[dir]
				if !seen {
					in_place = fs_credential_place(dir)
					places[dir] = in_place
				}
				if in_place do continue
			}
			if settings_credential(full, ids) do continue
			if shown == n {
				more = true
				break
			}
			if shown > 0 do strings.write_byte(&b, ',')
			json_quote(&b, rel)
			shown += 1
		}
	}
	strings.write_byte(&b, ']')
	if more do strings.write_string(&b, `,"more":true`)
	strings.write_byte(&b, '}')
	return strings.to_string(b), ""
}

// ---- protected prompt paths (<notes_root>/prompts/ and <notes_root>/instructions/) ----

review_prompts_dir :: proc(allocator := context.temp_allocator) -> string {
	root := memory_notes_root_dir(context.temp_allocator)
	if root == "" do return ""
	return fmt.aprintf("%s/prompts", root, allocator = allocator)
}

@(private = "file")
review_path_under_dir :: proc(cand, dir: string) -> bool {
	if dir == "" do return false
	real_dir := fs_real(dir)
	if real_dir == "" do real_dir = strings.trim_right(dir, "/")
	real_dir = strings.trim_right(real_dir, "/")
	return cand == real_dir || strings.has_prefix(cand, fmt.tprintf("%s/", real_dir))
}

// Returns true if `path` is inside <notes_root>/prompts/ or <notes_root>/instructions/
// (protected from non-local/agent/web/hub direct writes).
review_is_protected_prompt_path :: proc(path: string) -> bool {
	if path == "" do return false
	cleaned, _ := filepath.clean(path, context.temp_allocator)
	cand := fs_real(cleaned)
	if cand == "" {
		parent := fs_real(filepath.dir(cleaned))
		if parent != "" {
			cand = fmt.tprintf("%s/%s", strings.trim_right(parent, "/"), filepath.base(cleaned))
		} else {
			cand = cleaned
		}
	}
	cand = strings.trim_right(cand, "/")
	return review_path_under_dir(cand, review_prompts_dir(context.temp_allocator)) ||
		review_path_under_dir(cand, rule_instructions_dir(context.temp_allocator))
}

// Enforces that only the local user can edit files under <notes_root>/prompts/ or instructions/.
review_prompt_write_allowed :: proc(caller: Caller, path: string) -> bool {
	if !review_is_protected_prompt_path(path) do return true
	return memory_is_local_user(caller)
}


@(private = "package")
review_read_text_bounded :: proc(path: string, max_bytes: i64, nofollow: bool, allocator := context.temp_allocator, tail := false) -> (text: string, ok: bool) {
	if path == "" do return "", false
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	flags := posix.O_Flags{.NONBLOCK, .CLOEXEC}
	if nofollow do flags += {.NOFOLLOW}
	fd := posix.open(fio_c(cpath), flags)
	if fd < 0 do return "", false
	defer posix.close(fd)

	sb: posix.stat_t
	if posix.fstat(fd, &sb) != .OK || !posix.S_ISREG(sb.st_mode) || sb.st_size <= 0 {
		return "", false
	}
	for cid in credential_ids() {
		if cid.dev == u64(sb.st_dev) && cid.inode == u64(sb.st_ino) {
			return "", false
		}
	}

	sliced_tail := false
	if tail && i64(sb.st_size) > max_bytes {
		if posix.lseek(fd, posix.off_t(i64(sb.st_size) - max_bytes), .SET) >= 0 {
			sliced_tail = true
		}
	}

	want_cap := min(i64(sb.st_size), max_bytes)
	if want_cap <= 0 do return "", false
	buf := make([dynamic]u8, 0, int(want_cap), allocator)
	chunk: [8192]u8
	for i64(len(buf)) < want_cap {
		want := int(min(i64(len(chunk)), want_cap - i64(len(buf))))
		n := posix.read(fd, raw_data(chunk[:]), uint(want))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", false
		}
		if n == 0 do break
		append(&buf, ..chunk[:n])
	}
	res := string(buf[:])
	if sliced_tail {
		if nl := strings.index_byte(res, '\n'); nl >= 0 && nl + 1 < len(res) {
			res = res[nl + 1:]
		}
	}
	return res, true
}
