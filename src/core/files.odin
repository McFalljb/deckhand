package core

// The Files tab's model: commands that change which folders are expanded
// (State.files, saved per tree root), and the tree itself, built lazily
// from directory listings (fs_read_dir) that are cached per folder until
// the watcher reports a change there. The tree's rows are one flat list
// (expanded folders' entries inline), rebuilt only when the expansion, a
// listing or the filter changed; ui_files.odin draws only the visible rows.
//
// The tree's root is the folder of the session on screen, else the
// selected project's (Chats: the chats folder). Git codes are looked up as
// rows are drawn (fs_git_code_cached), so a git status that arrives later
// recolours the rows without a rebuild.

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:thread"
import "core:time"

Set_Left_Tab :: struct {
	tab:         Left_Tab `cmd:"names=left_tab"`,
	keep_layout: bool `cmd:"omit"`, // a hidden left column stays hidden (the work column's mode tabs: the mode is the work column's)
}
// Expands or collapses a folder in its tree (collapsing keeps the folders
// below expanded for the next time, as file managers do).
Files_Expand :: struct {
	path:     string,
	expanded: bool,
}
// Collapses every folder of a tree.
Files_Collapse_All :: struct {
	root: string,
}
// Expands the folders above path and selects its row.
Files_Reveal :: struct {
	path: string `cmd:"omit"`,
	tab:  u64 `cmd:"omit"`,
}
Set_Files_Filter :: struct {
	text: string `cmd:"opt"`,
}
// Only bundled typing is debounced. Scripts and explicit commands remain synchronous.
Files_Filter_Timer :: struct {
	text: string,
	at: time.Tick,
	submit_root, session: u64, // Enter is scoped to this checkout and session
}

files_filter_delay :: proc(timer: ^Files_Filter_Timer, text := "", submit_root := "") {
	// A browser blur may repeat the last Change after Enter.
	if text != "" && timer.submit_root != 0 && timer.text == text && submit_root == "" do return
	delete(timer.text, runtime.heap_allocator())
	timer^ = {text = strings.clone(text, runtime.heap_allocator()), at = time.tick_now()}
	if submit_root != "" do timer.submit_root, timer.session = ui_view_hash(submit_root), state.current_session
}

files_filter_take :: proc(timer: ^Files_Filter_Timer) -> (Set_Files_Filter, bool) {
	if timer.submit_root != 0 || timer.text == "" || time.tick_since(timer.at) < 100 * time.Millisecond do return {}, false
	text := strings.clone(timer.text, context.temp_allocator)
	files_filter_delay(timer)
	return {text}, state.layout.left_tab == .Files
}

// Consume Enter once, only against a completed, current ranking. An edit,
// a checkout switch, leaving IDE or detaching the host cancels the request.
files_filter_first :: proc(timer: ^Files_Filter_Timer, root: string, web := false) -> string {
	if timer.submit_root == 0 do return ""
	if state.layout.left_tab != .Files || state.current_session != timer.session || ui_view_hash(root) != timer.submit_root {
		files_filter_delay(timer)
		return ""
	}
	q := web ? &viewer.files.filter : &files_ui.filter
	if !q.done || q.root != root || q.query != timer.text || q.query != state.files.filter || q.revision != fs_model.files[root].revision do return ""
	files_filter_delay(timer)
	for row in files_rows(root, web) {
		if row.kind != .File || row.more != 0 || row.error != "" || web && !row.web_safe do continue
		return row.path
	}
	return ""
}

// Gitignored rows leave the tree (hide) or show again, dimmed (the default). Saved.
Set_Files_Hide_Ignored :: struct {
	hide: bool,
}

FILES_DIR_MAX :: 20_000 // entries shown per folder; the rest is one "N more…" row
FILES_ROWS_MAX :: 200_000 // rows in the whole tree
FILES_FILTER_MAX :: 500 // filter matches shown

when TEST_HOOKS {
	test_files_dir_max: int // > 0: override FILES_DIR_MAX for tests (compiled out of release builds)
	test_files_filter_one_path: bool // a zero budget stops quick_open_step after the first path
}

// Bumped by every change to State.files: the rows are rebuilt.
files_state_gen: u64

// ---- commands ----

left_tab_is_global :: proc(tab: Left_Tab) -> bool {
	return tab == .Docks || tab == .Inventory || tab == .All_Jobs || tab == .Mods || tab == .Services
}

files_apply :: proc(cmd: Command, caller: Caller) -> (r: Result, changed: bool) {
	#partial switch c in cmd {
	case Set_Left_Tab:
		// the Settings tab is gone (Settings is a page in the centre now: ui_settings_page.odin): an
		// older caller's or a saved workspace's "settings" shows Sessions; the page opens for the user only
		tab := c.tab == .Settings ? Left_Tab.Sessions : c.tab
		left_atlas := false
		if caller.kind == .UI {
			if left_tab_is_global(tab) {
				left_atlas = home_leave(caller)
				assert(!state.home_open && ui_focus_widget(state.focus_widget) != "atlas")
			} else if ui_focus_widget(state.focus_widget) == "atlas" {
				state.focus_widget = ""
				left_atlas = true
			}
		}
		if mac := viewport_mac_files(); tab == .Sessions && mac.standalone {
			mac.standalone = false
		} else if !left_atlas && state.layout.left_tab == tab && (state.layout.left_open || c.keep_layout) do return {ok = true}, false
		state.layout.left_tab = tab
		mirror_sync(cur())
		if !c.keep_layout do state.layout.left_open = true // the tab must show
		return {ok = true}, true
	case Set_Files_Filter:
		text := one_line(c.text, context.temp_allocator)
		if len(text) > FILTER_MAX do return fail("filter text too long (max 200 bytes)"), false
		if text == state.files.filter do return {ok = true}, false
		delete(state.files.filter)
		state.files.filter = strings.clone(text)
		files_state_gen += 1
		return {ok = true}, true
	case Set_Files_Hide_Ignored:
		if c.hide == state.files.hide_ignored do return {ok = true}, false
		state.files.hide_ignored = c.hide
		files_state_gen += 1 // the rows are built again (and hidden ones leave the selection: files_rows)
		return {ok = true}, true
	case Files_Expand:
		// keyed by the path as the tree shows it: a symlinked folder opens in
		// place (fs_check would follow the link, out of the project or onto
		// the folder it points at), and a known folder inside the tree (a
		// nested project, a session's worktree) opens in its parent's tree
		p := fs_abs(c.path, caller)
		if p == "" do return fail("path is empty (or relative with no project selected)"), false
		if caller.kind != .UI {
			// the control socket and scripts keep the real-path boundary: only
			// the user's own clicks follow a symlinked folder out of the project
			if _, _, err := files_tree_check(c.path, caller); err != "" do return fail(err), false
		}
		root, rel := files_expand_key(p)
		if root == "" {
			_, _, err := files_tree_check(c.path, caller)
			if err != "" do return fail(err), false
			if !c.expanded do return fail("a tree's root is always open"), false
			return {ok = true}, false // already open: a tree's root always is
		}
		if fs_in_git(rel) do return fail("not inside .git"), false
		if c.expanded && path_kind(p) != .Dir do return fail("not a folder"), false
		if !files_set_expanded(root, rel, c.expanded) do return {ok = true}, false
		return {ok = true}, true
	case Files_Collapse_All:
		_, root, err := files_tree_check(c.root, caller)
		if err != "" do return fail(err), false
		for &fr in state.files.expanded do if fr.root == root {
			if len(fr.dirs) == 0 do return {ok = true}, false
			for d in fr.dirs do delete(d)
			clear(&fr.dirs)
			files_state_gen += 1
			return {ok = true}, true
		}
		return {ok = true}, false
	case Files_Reveal:
		path := c.path
		if c.tab != 0 {
			if caller.kind != .UI || caller_from_hub(caller) || path != "" do return fail("only the user reveals by tab"), false
			s, t, _ := find_tab(c.tab)
			if t == nil || s.machine != 0 do return fail("no such file tab"), false
			e, ok := t.kind.(Editor_Tab)
			if !ok || e.view != .File do return fail("no such file tab"), false
			path = e.path
		}
		p, _, err := fs_check(path, caller, allow_root = true, allow_home_read = true)
		if err != "" do return fail(err), false
		// every folder above it opens, up to the outermost known folder
		// (a nested project's folder opens in its parent's tree too)
		above := make([dynamic]string, context.temp_allocator)
		for d := filepath.dir(p); len(d) > 1; d = filepath.dir(d) {
			if root, _ := files_expand_key(d); root == "" do break
			append(&above, d)
		}
		ch := false
		#reverse for d in above { 	// outermost first: the saved order is the order they opened
			root, rel := files_expand_key(d)
			if files_set_expanded(root, rel, true) do ch = true
		}
		files_select(p) // the row the keyboard moves from (UI state)
		return {ok = true}, ch
	}
	return fail("unknown command"), false
}

// A folder of a tree (Files_Expand, Files_Collapse_All): its absolute path
// and the root its open state is kept under. A project's (fs_check, the
// innermost known folder), else for any caller but a pi tab's bridge one
// of the Settings tab's folders in pi's agent folder (settings_tree_root,
// as written: prompts/, skills/, extensions/ and below).
files_tree_check :: proc(path: string, caller: Caller) -> (abs, root, err: string) {
	p, _, e := fs_check(path, caller, allow_root = true, allow_home_read = true)
	if e == "" do return p, fs_root_longest(p), ""
	if caller.kind != .Panel {
		a := fs_abs(path, caller)
		if r := settings_tree_root(a); r != "" do return a, r, ""
	}
	return "", "", e
}

// Where Files_Expand keeps an absolute path's open state: (root, rel),
// root "" = nowhere (outside every tree, or a tree's root itself). The root
// is the innermost known folder strictly above the path as written, so a
// row's own path (the tree's root, then names: below a symlinked folder
// too) finds its state without resolving links. A path written another way
// (/tmp for /private/tmp) is tried with its parent's real path.
files_expand_key :: proc(path: string) -> (root, rel: string) {
	p, _ := filepath.clean(path, context.temp_allocator)
	if r := fs_root_above(p); r != "" do return r, p[len(r) + 1:]
	full := strings.concatenate({fs_real(filepath.dir(p)), "/", filepath.base(p)}, context.temp_allocator)
	if r := fs_root_above(full); r != "" do return r, full[len(r) + 1:]
	if r := settings_tree_root(p); r != "" && r != p do return r, p[len(r) + 1:]
	return "", ""
}

// Whether a folder shows open (any tree).
files_is_open :: proc(path: string) -> bool {
	root, rel := files_expand_key(path)
	return root != "" && list_index(files_expanded_dirs(root), rel) >= 0
}

// Adds or removes rel in root's expanded list; true if it changed. The
// root moves to the front (most recently used); past FILES_ROOTS_MAX the
// last one goes, past FILES_EXPANDED_MAX a root's oldest folder.
files_set_expanded :: proc(root, rel: string, on: bool) -> bool {
	at := -1
	for fr, i in state.files.expanded do if fr.root == root do at = i
	if at < 0 {
		if !on do return false
		inject_at(&state.files.expanded, 0, Files_Root{root = strings.clone(root)})
		at = 0
		if len(state.files.expanded) > FILES_ROOTS_MAX {
			last := pop(&state.files.expanded)
			for d in last.dirs do delete(d)
			delete(last.dirs)
			delete(last.root)
		}
	} else if at > 0 {
		fr := state.files.expanded[at]
		ordered_remove(&state.files.expanded, at)
		inject_at(&state.files.expanded, 0, fr)
		at = 0
	}
	fr := &state.files.expanded[at]
	i := list_index(fr.dirs[:], rel)
	if on == (i >= 0) do return false
	if on {
		if len(fr.dirs) >= FILES_EXPANDED_MAX {
			delete(fr.dirs[0])
			ordered_remove(&fr.dirs, 0)
		}
		append(&fr.dirs, strings.clone(rel))
	} else {
		delete(fr.dirs[i])
		ordered_remove(&fr.dirs, i)
	}
	files_state_gen += 1
	return true
}

// A file or folder moved (rename_path): expanded folders at or below it
// follow, within the same tree; so does the selection.
files_renamed :: proc(from, to: string) {
	root := fs_root_longest(from)
	nested := root != "" && root == from // a project folder inside another (the user's own move): its outer tree's
	if nested do root = fs_root_above(from)
	if root != "" && root == fs_root_longest(to) && from != root && to != root {
		files_renamed_in(root, from, to)
		// the folders open inside it were kept under its own folder (files_expand_key): now under the outer one
		if nested {
			rt := to[len(root) + 1:]
			dirs := make([dynamic]string, context.temp_allocator)
			for fr in state.files.expanded do if fr.root == from do for d in fr.dirs do append(&dirs, strings.concatenate({rt, "/", d}, context.temp_allocator))
			for d in dirs do files_set_expanded(root, d, true)
		}
	} else if r := settings_tree_root(from); r != "" && r == settings_tree_root(to) do files_renamed_in(r, from, to)
	for v in ([]^Files_View{tree_view()}) {
		if v.cursor == from || strings.has_prefix(v.cursor, strings.concatenate({from, "/"}, context.temp_allocator)) {
			files_select_in(v, strings.concatenate({to, v.cursor[len(from):]}, context.temp_allocator))
			v.reveal = false
		}
	}
}

@(private = "file")
files_renamed_in :: proc(root, from, to: string) {
	rf, rt := from[len(root) + 1:], to[len(root) + 1:]
	for &fr in state.files.expanded do if fr.root == root {
		for &d in fr.dirs {
			if d != rf && !(strings.has_prefix(d, rf) && d[len(rf)] == '/') do continue
			nd := strings.concatenate({rt, d[len(rf):]})
			delete(d)
			d = nd
			files_state_gen += 1
		}
	}
}

// The expanded folders of a tree root (relative paths; nil = none).
files_expanded_dirs :: proc(root: string) -> []string {
	for fr in state.files.expanded do if fr.root == root do return fr.dirs[:]
	return nil
}

// ---- the tree's root ----

// The folder the Files tab is for: the session on screen's, else the
// selected project's ("" = none). Real path. A project selected after the session was shown
// wins (files_tree_follows_session, files_session.odin).
files_base :: proc() -> string {
	if root := files_workspace(&state); root != "" do return root
	if cs := cur(); cs != nil && files_tree_follows_session(cs) {
		if cs.home {
			if hf := home_files_dir(); hf != "" do return fs_real(hf)
		} else if cs.cwd != "" {
			return fs_real(cs.cwd)
		}
	}
	if p := find_project(state.selected_project); p != nil && p.machine == 0 do return fs_real(p.cwd) // another machine's folder is not this Mac's
	return ""
}

// The folder the Files tab shows: the checkout picked for its project
// (files_set_root) while that folder is there, else the project's own.
files_root :: proc() -> string {return files_root_for(files_base())}

files_root_for :: proc(base: string) -> string {
	for c in state.files.checkouts do if c.base == base && os.is_dir(c.path) do return c.path
	return base
}

// The Files tree of base shows path (a checkout of its repository; the
// caller checked). True if it changed.
files_checkout_set :: proc(base, path: string) -> bool {
	for c, i in state.files.checkouts do if c.base == base {
		if c.path == path && i == 0 do return false
		files_checkout_drop(i)
		break
	}
	inject_at(&state.files.checkouts, 0, Files_Checkout{strings.clone(base), strings.clone(path)})
	if len(state.files.checkouts) > FILES_ROOTS_MAX do files_checkout_drop(len(state.files.checkouts) - 1)
	files_state_gen += 1
	return true
}

files_checkout_drop :: proc(i: int) {
	c := state.files.checkouts[i]
	delete(c.base)
	delete(c.path)
	ordered_remove(&state.files.checkouts, i)
	files_state_gen += 1
}

// ---- listings (cached per folder) ----

Files_Dir :: struct {
	stamp:   Disk_Stamp, // before listing, so a concurrent change is picked up on the next poll
	entries: [dynamic]Fs_Entry, // names owned
	err:     string, // owned; "" = listed
	loading: bool, // only this entry can accept the outstanding worker result
	stale:   bool, // something changed in it: listed again when next needed
	ignored: bool, // listed as ignored (inside an ignored folder)
	real:    string, // owned; the folder's real path where it differs (below a symlinked folder): changes come by it
}

@(private = "file")
files_cache: map[string]^Files_Dir // folder (abs, owned key) -> its listing
@(private = "file")
walked: map[string]bool // folders the last rebuild listed (keys borrowed from files_cache)

@(private = "file")
walk_roots: []string // the known folders, while files_rows walks (temp allocator)
@(private = "file")
walk_hide: bool // ignored entries are left out while files_rows walks (hidden then lists them)
@(private = "file")
walk_hidden: map[string]bool // temp allocator

// Bumped whenever a listing is (re)loaded or marked stale.
files_cache_gen: u64

// A single directory worker, with no references to a live view or listing. A refresh
// or watcher invalidation while it runs invalidates the answer, not the worker's input.
Files_Listing :: struct {
	dir: string,
	listing: Files_Dir,
}
files_listing: ^Files_Listing

files_listing_done :: proc() {
	j := files_listing
	if j == nil do return
	context.allocator = runtime.heap_allocator()
	if d := files_cache[j.dir]; d != nil && d.loading {
		files_dir_clear(d)
		delete(d.entries)
		d^ = j.listing
		for e in d.entries do if e.ignored do fs_remember_ignored(j.dir, e.name)
	} else {
		files_dir_clear(&j.listing)
		delete(j.listing.entries)
	}
	delete(j.dir)
	free(j)
	files_listing = nil
	files_cache_gen += 1
	window_state_changed()
	ui_sup.sent_version = ~state.version
}

// True while root is being listed on a worker thread with no prior entries to show yet.
files_root_loading :: proc(root: string) -> bool {
	if root == "" do return false
	d := files_cache[root]
	return d != nil && d.loading && len(d.entries) == 0
}

files_dir :: proc(dir: string, ignored: bool, web := false) -> ^Files_Dir {
	d := files_cache[dir]
	if d != nil && !d.stale && d.ignored == ignored do return d
	if d == nil {
		d = new(Files_Dir)
		files_cache[strings.clone(dir)] = d
	}
	// On web or on the live native frame thread (app_frames_called != 0), never run
	// synchronous fs_read_dir on the frame thread: keep any last-shown entries while a
	// worker lists the folder and wakes the window via File_List_Done.
	if web || app_frames_called != 0 {
		d.stale = true
		if files_listing == nil {
			window_watch_folder(fs_root_of(dir))
			fs_stats.relists += 1
			d.loading = true
			files_listing = new_clone(Files_Listing{dir = strings.clone(dir), listing = {ignored = ignored}})
			thread.run_with_poly_data(files_listing, proc(j: ^Files_Listing) {
				context.allocator = runtime.heap_allocator()
				files_dir_load(&j.listing, j.dir, j.listing.ignored, true)
				// The single outstanding listing belongs to the main thread once queued.
				inbox_submit(File_List_Done{}, {kind = .Internal})
				free_all(context.temp_allocator)
			})
		}
		return d
	}
	files_dir_clear(d)
	fs_stats.relists += 1
	files_dir_load(d, dir, ignored, false)
	files_cache_gen += 1
	return d
}

@(private = "file")
files_dir_load :: proc(d: ^Files_Dir, dir: string, ignored, worker: bool) {
	d.stale, d.loading, d.ignored = false, false, ignored
	t0 := time.tick_now()
	_, d.stamp = path_stat(dir)
	entries, err := fs_read_dir(dir, with_ignored = true, parent_ignored = ignored, for_user = true, worker = worker)
	if !worker && autotest_active && time.tick_since(t0) > 20 * time.Millisecond do log_f("FILES listed %s: %d entries in %.1f ms\n", dir, len(entries), time.duration_milliseconds(time.tick_since(t0)))
	if err != "" do d.err = strings.clone(err)
	if r := fs_real(dir); r != dir do d.real = strings.clone(r)
	reserve(&d.entries, len(entries))
	for e in entries do append(&d.entries, Fs_Entry{name = strings.clone(e.name), kind = e.kind, ignored = e.ignored})
}

@(private = "file")
files_dir_clear :: proc(d: ^Files_Dir) {
	for e in d.entries do delete(e.name)
	clear(&d.entries)
	delete(d.err)
	d.err = ""
	delete(d.real)
	d.real = ""
}

// Something changed at path (the watcher, or a file command): its folder's
// listing (and its own, for a folder) is read again when next needed. A
// changed .gitignore can change what is ignored anywhere below it.
files_path_changed :: proc(path: string) {
	if len(files_cache) == 0 do return
	dir := filepath.dir(path)
	gitignore := filepath.base(path) == ".gitignore"
	below := strings.concatenate({dir, "/"}, context.temp_allocator)
	hit :: proc(k, path, dir, below: string, gitignore: bool) -> bool {
		return k == path || k == dir || (gitignore && strings.has_prefix(k, below))
	}
	for k, d in files_cache {
		if d.stale && !d.loading do continue
		// by the path the tree shows, or by its real path (a folder open below a symlink)
		if hit(k, path, dir, below, gitignore) || (d.real != "" && hit(d.real, path, dir, below, gitignore)) {
			d.stale, d.loading = true, false
			files_cache_gen += 1
		}
	}
}

// A watcher may miss a change while the tree is offscreen. Check only the
// directories of the last expanded tree, never individual files or a new root.
files_poll_dirs :: proc(root: string) -> bool {
	if !files_ui.built || root == "" || root != files_ui.root || state.files.filter != "" do return false
	changed := false
	for path, d in files_cache {
		if d.stale do continue
		if _, stamp := path_stat(path); stamp != d.stamp {
			d.stale, d.loading = true, false
			files_cache_gen += 1
			changed = true
		}
	}
	return changed
}

// Drops every cached listing (Refresh).
files_refresh :: proc() {
	for k, d in files_cache {
		files_dir_clear(d)
		delete(d.entries)
		free(d)
		delete(k)
	}
	clear(&files_cache)
	files_cache_gen += 1
	delete(files_ui.repo_checked)
	files_ui.repo_checked = ""
	wt_refresh() // worktrees and branches are read again too
}

files_view_free :: proc(v: ^Files_View) {
	quick_open_clear(&v.filter)
	files_sel_set(v, nil)
	files_sel_cursor(v, "")
	files_sel_anchor(v, "")
	delete(v.selected)
	delete(v.active_file)
	delete(v.repo_checked)
	virtual.arena_destroy(&v.arena)
	v^ = {}
}

@(private = "package")
files_test_cleanup :: proc() {
	files_view_free(&viewer.files)
	quick_open_clear(&files_ui.filter)
	viewer.preview = {}
	files_sel_set(&files_ui, nil)
	files_sel_cursor(&files_ui, "")
	files_sel_anchor(&files_ui, "")
	delete(files_ui.selected)
	files_ui.selected = nil
	files_refresh()
	delete(files_cache)
	files_cache = nil
	delete(walked)
	walked = nil
	virtual.arena_destroy(&files_ui.arena)
	files_ui.built = false
}

// ---- rows ----

Files_Row :: struct {
	path:     string, // absolute (view arena)
	name:     string,
	depth:    int, // 0 = in the root
	kind:     Fs_Kind,
	ignored:  bool,
	expanded: bool, // a folder shown open
	more:     int, // > 0: an "N more…" row standing for that many entries
	rel:      string, // filter results: the path relative to the root
	web_safe: bool, // verdict at rebuild; paths are checked again on dispatch
	error:    string, // a folder that could not be listed (path): why, with a Retry button
}

Files_View :: struct {
	filter:       Quick_Open, // incremental Explorer ranking, never owns borrowed list entries
	arena:        virtual.Arena,
	root:         string, // what the rows are for (arena)
	rows:         [dynamic]Files_Row,
	state_gen:    u64,
	cache_gen:    u64,
	files_list:   rawptr, // filter mode: the project file list the results are from
	built:        bool,
	walked:       map[string]bool, // keys and map in the view arena
	builds:       int, // how many rebuilds (tests)
	repo_checked: string, // the root whose repository was registered (owned)
	// UI state (ui_files.odin)
	cursor:       string, // selected row's path (owned); the keyboard's row
	selected:     map[string]bool, // the selection (owned keys; empty: the cursor alone): files_sel_*
	anchor:       string, // where a shift-click or shift-arrow range starts (owned)
	scroll:       f32, // logical px from the top of the rows
	reveal:       bool, // scroll the cursor into view at the next layout
	active_file:  string, // the editor file last revealed (owned)
}
files_ui: Files_View

// The Files tab's tree.
tree_view :: proc() -> ^Files_View {return viewport_live == 0 ? &files_ui : &viewer.files}

// The rows of the Files tab's tree.
tree_rows :: proc() -> []Files_Row {return files_rows(files_root(), web = viewport_live != 0)}

// Moves the Files tab's selection to path (and scrolls it into view at the next layout).
files_select :: proc(path: string) {files_select_in(tree_view(), path)}

files_select_in :: proc(v: ^Files_View, path: string) {
	files_sel_cursor(v, path)
	files_sel_set(v, {path})
	files_sel_anchor(v, path)
	v.reveal = true
	window_state_changed()
}

// ---- the selection (several rows: ⌘-click, shift-click, shift-arrows, ⌘A; the window's only) ----

@(private = "file")
files_sel_cursor :: proc(v: ^Files_View, path: string) {
	if v.cursor == path do return
	delete(v.cursor)
	v.cursor = strings.clone(path)
}

@(private = "file")
files_sel_anchor :: proc(v: ^Files_View, path: string) {
	if v.anchor == path do return
	delete(v.anchor)
	v.anchor = strings.clone(path)
}

// The selection becomes paths (cloned).
files_sel_set :: proc(v: ^Files_View, paths: []string) {
	// cloned before the old ones go: paths may be (or point into) them
	next := make(map[string]bool, max(len(paths), 1))
	for p in paths do if p != "" && p not_in next do next[strings.clone(p)] = true
	for k in v.selected do delete(k)
	delete(v.selected)
	v.selected = next
}

// Whether path is selected (the cursor alone, while nothing else is).
files_sel_has :: proc(v: ^Files_View, path: string) -> bool {
	if path == "" do return false
	if len(v.selected) == 0 do return path == v.cursor
	return path in v.selected
}

// A row a selection may hold: a file or folder (not "N more…" or a folder's error).
files_sel_row_ok :: proc(r: Files_Row) -> bool {return r.more == 0 && r.error == "" && r.path != ""}

// The selected paths that show, in row order (temp allocator); the cursor's when nothing else is.
files_sel_paths :: proc(v: ^Files_View, rows: []Files_Row) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for r in rows do if files_sel_row_ok(r) && files_sel_has(v, r.path) do append(&out, r.path)
	return out[:]
}

// A click on row i (press): alone, it selects only that row; ⌘ adds it or takes it out; shift
// selects from the anchor to it (⌘⇧ adds that range). The cursor goes to the row; the anchor too,
// but for shift.
files_sel_click :: proc(v: ^Files_View, rows: []Files_Row, i: int, shift, cmd: bool) {
	if i < 0 || i >= len(rows) || !files_sel_row_ok(rows[i]) do return
	p := rows[i].path
	switch {
	case shift:
		files_sel_range(v, rows, i, keep = cmd)
	case cmd:
		if len(v.selected) == 0 && v.cursor != "" do files_sel_set(v, {v.cursor}) // the cursor alone was the selection
		if p in v.selected {
			k, _ := delete_key(&v.selected, p)
			delete(k)
		} else {
			v.selected[strings.clone(p)] = true
		}
		files_sel_anchor(v, p)
		files_sel_cursor(v, p)
		if len(v.selected) == 0 do v.selected[strings.clone(p)] = true // never nothing: the cursor's row stays
	case:
		files_sel_set(v, {p})
		files_sel_anchor(v, p)
		files_sel_cursor(v, p)
	}
	window_state_changed()
}

// The anchor's row to row i, selected (keep: added to what was); the cursor goes to i. An anchor
// that does not show: the cursor's row, else i.
files_sel_range :: proc(v: ^Files_View, rows: []Files_Row, i: int, keep := false) {
	if i < 0 || i >= len(rows) do return
	a := files_row_of(rows, v.anchor)
	if a < 0 {
		a = files_row_of(rows, v.cursor)
		if a < 0 do a = i
		files_sel_anchor(v, rows[a].path)
	}
	lo, hi := min(a, i), max(a, i)
	out := make([dynamic]string, context.temp_allocator)
	if keep {
		if len(v.selected) == 0 && v.cursor != "" do append(&out, v.cursor)
		for s in v.selected do append(&out, s)
	}
	for k in lo ..= hi do if files_sel_row_ok(rows[k]) do append(&out, rows[k].path)
	files_sel_set(v, out[:])
	files_sel_cursor(v, rows[i].path)
	window_state_changed()
}

// ⌘A: every row that shows.
files_sel_all :: proc(v: ^Files_View, rows: []Files_Row) {
	out := make([dynamic]string, context.temp_allocator)
	for r in rows do if files_sel_row_ok(r) do append(&out, r.path)
	if len(out) == 0 do return
	files_sel_set(v, out[:])
	if files_row_of(rows, v.cursor) < 0 do files_sel_cursor(v, out[0])
	window_state_changed()
}

// The ignored rows left out of the tree (hidden: their paths; anything below one is hidden too)
// leave the selection; a hidden cursor (and anchor) goes to its nearest shown folder, "" at the
// root. True: something changed.
files_sel_drop_hidden :: proc(v: ^Files_View, root: string, hidden: map[string]bool) -> bool {
	if len(hidden) == 0 do return false
	is_hidden :: proc(p, root: string, hidden: map[string]bool) -> bool {
		if p == "" || !within(p, root) do return false
		for q := p; len(q) > len(root); q = filepath.dir(q) do if q in hidden do return true
		return false
	}
	changed := false
	if is_hidden(v.cursor, root, hidden) {
		c := filepath.dir(v.cursor)
		for is_hidden(c, root, hidden) do c = filepath.dir(c)
		files_sel_cursor(v, c == root ? "" : c)
		changed = true
	}
	if is_hidden(v.anchor, root, hidden) {
		files_sel_anchor(v, v.cursor)
		changed = true
	}
	keep := make([dynamic]string, context.temp_allocator)
	dropped := false
	for p in v.selected {
		if is_hidden(p, root, hidden) do dropped = true
		else do append(&keep, p)
	}
	if dropped {
		if len(keep) == 0 && v.cursor != "" do append(&keep, v.cursor) // never nothing: the cursor's row
		files_sel_set(v, keep[:])
		changed = true
	}
	if changed do window_state_changed()
	return changed
}

// Whether path is in the tree at root but hidden: ignored rows are hidden and it, or a folder above
// it, is listed as ignored (by the listings cached now). The root never is.
files_path_hidden :: proc(root, path: string) -> bool {
	if !state.files.hide_ignored || path == "" || path == root || !within(path, root) do return false
	for q := path; len(q) > len(root); q = filepath.dir(q) {
		d := files_cache[filepath.dir(q)]
		if d == nil do continue
		if d.ignored do return true // listed inside an ignored folder
		name := filepath.base(q)
		for e in d.entries do if e.name == name {
			if e.ignored do return true
			break
		}
	}
	return false
}

// Esc: the cursor's row alone. False: it was already (Esc then gives the keyboard back).
files_sel_collapse :: proc(v: ^Files_View) -> bool {
	if len(v.selected) <= 1 do return false
	files_sel_set(v, {v.cursor})
	files_sel_anchor(v, v.cursor)
	window_state_changed()
	return true
}

// Type-to-select: the row whose name starts with prefix (any case), from row `from` on, round to
// the top; -1 = none. Typing the same letter again moves on to the next row with that letter.
files_type_match :: proc(rows: []Files_Row, from: int, prefix: string) -> int {
	if prefix == "" || len(rows) == 0 do return -1
	starts :: proc(name, prefix: string) -> bool {
		return len(name) >= len(prefix) && strings.equal_fold(name[:len(prefix)], prefix)
	}
	look :: proc(rows: []Files_Row, from: int, prefix: string) -> int {
		n := len(rows)
		start := clamp(from, 0, n - 1)
		for k in 0 ..< n {
			j := (start + k) % n
			if files_sel_row_ok(rows[j]) && starts(rows[j].name, prefix) do return j
		}
		return -1
	}
	if j := look(rows, from, prefix); j >= 0 do return j
	// "aaa" with no name starting so: the next row starting with "a" after the one at from
	same := true
	for k in 1 ..< len(prefix) do if prefix[k] != prefix[0] do same = false
	if same && len(prefix) > 1 do return look(rows, from + 1, prefix[:1])
	return -1
}

// Keep the last projected rows for local filtering until the ranking is final.
files_filter_step :: proc(v: ^Files_View, root, query: string) -> bool {
	context.allocator = runtime.heap_allocator()
	q := &v.filter
	if query == "" && q.query == "" do return false
	restarted := q.query != query || q.root != root || q.revision != fs_model.files[root].revision
	budget := time.Millisecond
	when TEST_HOOKS do if test_files_filter_one_path do budget = 0
	if !quick_open_step(q, root, query, budget, explorer = true) do return false
	if q.done || q.query == "" do v.built = false
	return restarted || q.done || q.query == ""
}

// The rows of the tree at root, rebuilt if anything they show changed.
files_rows :: proc(root: string, web := false) -> []Files_Row {
	if root == "" do return nil
	v := web ? &viewer.files : &files_ui
	files: []string
	q := &v.filter
	ranked := q.query != "" && q.query == state.files.filter && q.root == root
	if ranked && !q.done do return v.root == root ? v.rows[:] : nil
	if state.files.filter != "" && !ranked {
		if web do files, _ = fs_project_files_cached(root)
		else do files = fs_project_files(root)
	}
	files_list := rawptr(raw_data(files))
	if v.built && v.root == root && v.state_gen == files_state_gen && v.cache_gen == files_cache_gen && v.files_list == files_list do return v.rows[:]
	if !web && v.repo_checked != root {
		// the repository's status, once per root (git runs once here; codes come from a worker)
		fs_git_repo(root)
		delete(v.repo_checked)
		v.repo_checked = strings.clone(root)
	}
	virtual.arena_destroy(&v.arena)
	_ = virtual.arena_init_growing(&v.arena)
	a := virtual.arena_allocator(&v.arena)
	v.rows = make([dynamic]Files_Row, a)
	v.root = strings.clone(root, a)
	v.walked = make(map[string]bool, a)
	if ranked {
		for h in q.hits {
			full := strings.concatenate({root, "/", h.rel}, a)
			if file_mod_hidden(root, full, h.rel) do continue
			append(&v.rows, Files_Row{path = full, name = filepath.base(full), rel = full[len(root)+1:], kind = .File})
		}
		if q.total > len(q.hits) do append(&v.rows, Files_Row{path = v.root, more = q.total - len(q.hits)})
	} else if state.files.filter != "" {
		files_filter_rows(v, files, root, a)
	} else {
		open := make(map[string]bool, context.temp_allocator)
		for d in files_expanded_dirs(root) do open[d] = true
		walk_roots = fs_roots_for(Caller{kind = .UI}) // once per rebuild (realpath per project)
		walk_hide = state.files.hide_ignored
		walk_hidden = make(map[string]bool, context.temp_allocator)
		files_walk(v, root, "", 0, false, open, a, web)
		walk_roots = nil
		// rows the user cannot see are never selected (nothing hidden is trashed or moved)
		if !web && (walk_hide || len(walk_hidden) > 0) do files_sel_drop_hidden(v, root, walk_hidden)
		walk_hide, walk_hidden = false, nil
		// listings of folders no longer shown are dropped: memory follows what is open
		drop := make([dynamic]string, context.temp_allocator)
		for k, _ in files_cache {
			if k in walked || k in files_ui.walked || k in viewer.files.walked do continue
			keep := false
			for _, slot in viewports do if k in slot.rt.files.walked {keep = true; break}
			if !keep do append(&drop, k)
		}
		for k in drop {
			key, d := delete_key(&files_cache, k)
			files_dir_clear(d)
			delete(d.entries)
			free(d)
			delete(key)
		}
		clear(&walked)
	}
	if web {
		creds := credential_snapshot(context.temp_allocator)
		marks := credential_mark_cache_init(context.temp_allocator)
		places := make(map[string]bool, context.temp_allocator)
		for &r in v.rows do r.web_safe = files_web_safe(root, r.path, &creds, &marks, &places)
	}
	// listing may have bumped the cache gen: these rows are current for it
	v.state_gen, v.cache_gen, v.files_list, v.built = files_state_gen, files_cache_gen, files_list, true
	v.builds += 1
	return v.rows[:]
}

@(private)
file_mod_hidden :: proc(root, full, rel_local: string) -> bool {
	if len(state.mod_styles) == 0 || !state.settings.mod_allow_hide_rows do return false
	if mod_style_effective_hidden("file", full) do return true
	if rel_local != "" && mod_style_effective_hidden("file", rel_local) do return true
	tree_rel := rel_local
	if root != "" && len(full) > len(root) + 1 && strings.has_prefix(full, root) && full[len(root)] == '/' {
		tree_rel = full[len(root) + 1:]
		if tree_rel != rel_local && mod_style_effective_hidden("file", tree_rel) do return true
	}
	// Check ancestor folders so hiding folder "secrets" also hides "secrets/key.pem" in filter results.
	cur := tree_rel
	for {
		slash := strings.last_index_byte(cur, '/')
		if slash <= 0 do break
		cur = cur[:slash]
		if mod_style_effective_hidden("file", cur) do return true
		if root != "" {
			anc_full := strings.concatenate({root, "/", cur}, context.temp_allocator)
			if mod_style_effective_hidden("file", anc_full) do return true
		}
	}
	return false
}

// Appends dir's entries (and open folders' below them) to v's rows.
files_walk :: proc(v: ^Files_View, dir, rel: string, depth: int, ignored: bool, open: map[string]bool, a: runtime.Allocator, web := false) {
	// The local window can follow a folder link out of the checkout. A browser cannot.
	if web && (fs_real(dir) != dir || !within(dir, v.root) || fs_credential_place(dir)) do return
	d := files_dir(dir, ignored, web)
	walked[dir] = true
	if v.walked != nil do v.walked[strings.clone(dir, a)] = true
	if d.err != "" {
		// never an empty-looking folder: why, and a Retry (ui_files.odin)
		append(&v.rows, Files_Row{path = strings.clone(dir, a), depth = depth, error = strings.clone(d.err, a)})
		return
	}
	dir_max := FILES_DIR_MAX
	when TEST_HOOKS do if test_files_dir_max > 0 do dir_max = test_files_dir_max
	shown := 0
	for e, i in d.entries {
		r := rel == "" ? e.name : strings.concatenate({rel, "/", e.name}, context.temp_allocator)
		full_tmp := strings.concatenate({dir, "/", e.name}, context.temp_allocator)
		if (e.ignored && walk_hide) || file_mod_hidden(v.root, full_tmp, r) {
			walk_hidden[full_tmp] = true
			continue
		}
		if len(v.rows) >= FILES_ROWS_MAX || shown >= dir_max {
			// "N more…": the entries left that would show (hidden ignored / mod-hidden ones are not counted)
			more := 0
			for x in d.entries[i:] {
				xr := rel == "" ? x.name : strings.concatenate({rel, "/", x.name}, context.temp_allocator)
				xfull := strings.concatenate({dir, "/", x.name}, context.temp_allocator)
				if (x.ignored && walk_hide) || file_mod_hidden(v.root, xfull, xr) do walk_hidden[xfull] = true
				else do more += 1
			}
			if more > 0 do append(&v.rows, Files_Row{path = strings.clone(dir, a), depth = depth, more = more})
			return
		}
		full := strings.clone(full_tmp, a)
		shown += 1
		is_open := e.kind == .Dir && r in open
		append(&v.rows, Files_Row{path = full, name = full[len(dir) + 1:], depth = depth, kind = e.kind, ignored = e.ignored, expanded = is_open})
		if !is_open do continue
		if list_index(walk_roots, full) >= 0 {
			// a known folder (nested project, session worktree): the state of
			// the folders below it is kept under it (files_expand_key)
			sub := make(map[string]bool, context.temp_allocator)
			for x in files_expanded_dirs(full) do sub[x] = true
			files_walk(v, full, "", depth + 1, e.ignored, sub, a, web)
		} else {
			files_walk(v, full, r, depth + 1, e.ignored, open, a, web)
		}
	}
}

// The settings tree was built: the walked set starts over (the Files tab's
// rebuild drops listings it did not walk, these included).
files_walk_done :: proc() {clear(&walked)}

// The folders whose listings are cached at or below dir.
files_cached_dirs :: proc(dir: string) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	prefix := strings.concatenate({dir, "/"}, context.temp_allocator)
	for k, _ in files_cache do if k == dir || strings.has_prefix(k, prefix) do append(&out, k)
	return out[:]
}

// Filter mode: the project's files (git's list, ignored ones left out)
// whose path matches every word, best first, flat.
@(private = "file")
files_filter_rows :: proc(v: ^Files_View, files: []string, root: string, a: runtime.Allocator) {
	hits := files_filter_match(files, state.files.filter)
	shown := 0
	hidden := make(map[string]bool, context.temp_allocator)
	for i, idx in hits {
		rel := files[i]
		full_tmp := strings.concatenate({root, "/", rel}, context.temp_allocator)
		if file_mod_hidden(root, full_tmp, rel) {
			hidden[full_tmp] = true
			continue
		}
		if shown >= FILES_FILTER_MAX {
			more := 0
			for rem in hits[idx:] {
				rrel := files[rem]
				rfull := strings.concatenate({root, "/", rrel}, context.temp_allocator)
				if file_mod_hidden(root, rfull, rrel) do hidden[rfull] = true
				else do more += 1
			}
			if more > 0 do append(&v.rows, Files_Row{path = strings.clone(root, a), more = more})
			break
		}
		shown += 1
		full := strings.clone(full_tmp, a)
		append(&v.rows, Files_Row{path = full, name = full[len(full) - len(filepath.base(rel)):], rel = full[len(root) + 1:], kind = .File})
	}
	if len(hidden) > 0 do files_sel_drop_hidden(v, root, hidden)
}

// The indexes of the files (relative paths) that match every word of query, best first (a word
// in the name counts double; ties in list order). The Files tree's filter and find_files. Temp.
files_filter_match :: proc(files: []string, query: string) -> []int {
	words := strings.fields(query, context.temp_allocator)
	Hit :: struct {
		i, score: int,
	}
	hits := make([dynamic]Hit, context.temp_allocator)
	for f, i in files {
		total, ok := files_filter_score(f, words)
		if ok do append(&hits, Hit{i, total})
	}
	slice.sort_by(hits[:], proc(x, y: Hit) -> bool {
		if x.score != y.score do return x.score > y.score
		return x.i < y.i
	})
	out := make([]int, len(hits), context.temp_allocator)
	for h, n in hits do out[n] = h.i
	return out
}

files_filter_score :: proc(rel: string, words: []string) -> (int, bool) {
	total := 0
	name := filepath.base(rel)
	for w in words {
		if s, _, hit := fuzzy_score(w, name); hit {
			total += 2 * s
			continue
		}
		s, _, hit := fuzzy_score(w, rel)
		if !hit do return 0, false
		total += s
	}
	return total, true
}

// The row index of path (-1 = not shown).
files_row_of :: proc(rows: []Files_Row, path: string) -> int {
	for r, i in rows do if r.more == 0 && r.error == "" && r.path == path do return i
	return -1
}

// Where New file / New folder's name field goes (ui_files.odin draws it as a row of its own): the
// first child of dir, one level below its row; at the root, the first row. index: the row it
// goes before; -1 = dir's row is not shown (a folder whose parent is closed, filter results).
files_new_row_at :: proc(rows: []Files_Row, root, dir: string) -> (index, depth: int) {
	if dir == root do return 0, 0
	i := files_row_of(rows, dir)
	if i < 0 || rows[i].kind != .Dir || rows[i].rel != "" do return -1, 0
	return i + 1, rows[i].depth + 1
}

// The row of path's nearest shown folder above it, for a path not shown.
files_parent_row :: proc(rows: []Files_Row, path: string) -> int {
	for p := filepath.dir(path); len(p) > 1; p = filepath.dir(p) {
		if i := files_row_of(rows, p); i >= 0 do return i
	}
	return -1
}

// ---- moving by drag (ui_files.odin: each move is a rename_path; the core keeps its rules) ----

Files_Drop_Input :: struct {
	sources:  []string, // what is dragged: paths captured at the press (never row indices)
	root:     string, // the tree's root
	over:     string, // the row under the pointer; "" = the empty space below the rows (the root)
	over_dir: bool, // that row is a folder
	exists:   proc(path: string) -> bool, // a name taken (os.exists; tests: a fake)
}

// Where a drop lands: dir, the folder the sources go into ("" = nowhere: no indicator). noop:
// nothing moves (each is in dir already, or a lone item onto its own row); refused: why not (no
// indicator; said on release).
Files_Drop :: struct {
	dir:     string,
	noop:    bool,
	refused: string,
}

Files_Move :: struct {
	from, to: string,
}

// Where a drop at the row `over` lands, for the dragged sources: into a folder row, into a file
// row's folder, below the rows into the root. Refused: into one of them or below it, or a name
// taken in the folder (or two of them with one name). Temp allocator.
files_drop_at :: proc(input: Files_Drop_Input) -> Files_Drop {
	context.allocator = context.temp_allocator // filepath.dir's copies
	if input.root == "" || len(input.sources) == 0 do return {}
	dir := input.root
	if input.over != "" do dir = input.over_dir ? input.over : filepath.dir(input.over)
	if !within(dir, input.root) do return {}
	srcs := files_drop_sources(input.sources)
	// only this tree's items (the tree may show another root since the press), never the root
	for s in srcs do if s == input.root || !within(s, input.root) {
		return {dir = dir, refused = fmt.tprintf("%s is not in this tree", filepath.base(s))}
	}
	if len(srcs) == 1 && srcs[0] == input.over do return {dir = dir, noop = true}
	for s in srcs do if within(dir, s) {
		return {dir = dir, refused = fmt.tprintf("cannot move %s into itself", filepath.base(s))}
	}
	moves := files_drop_moves(srcs, dir)
	if len(moves) == 0 do return {dir = dir, noop = true}
	label := files_drop_dir_label(input.root, dir)
	names := make(map[string]bool, len(moves), context.temp_allocator)
	for m in moves {
		name := filepath.base(m.to)
		if name in names do return {dir = dir, refused = fmt.tprintf("two of them are named %s", name)}
		names[name] = true
		if input.exists != nil && input.exists(m.to) do return {dir = dir, refused = fmt.tprintf("%s already has %s", label, name)}
	}
	return {dir = dir}
}

// The sources without those inside another of them (a folder moves what is in it), in order.
// Temp allocator.
files_drop_sources :: proc(sources: []string) -> []string {
	context.allocator = context.temp_allocator // filepath.dir's copies
	set := make(map[string]bool, len(sources))
	for s in sources do if s != "" do set[s] = true
	taken := make(map[string]bool, len(sources))
	out := make([dynamic]string)
	outer: for s in sources {
		if s == "" || s in taken do continue // a repeat: the first was taken
		for d := filepath.dir(s); len(d) > 1 && d != "."; d = filepath.dir(d) do if d in set do continue outer
		append(&out, s)
		taken[s] = true
	}
	return out[:]
}

// The renames a drop into dir makes: each source (nested ones left out) not in dir already, to
// dir/its name. Temp allocator.
files_drop_moves :: proc(sources: []string, dir: string) -> []Files_Move {
	context.allocator = context.temp_allocator // filepath.dir's copies
	out := make([dynamic]Files_Move, context.temp_allocator)
	for s in files_drop_sources(sources) {
		if filepath.dir(s) == dir do continue
		append(&out, Files_Move{from = s, to = strings.concatenate({dir, "/", filepath.base(s)}, context.temp_allocator)})
	}
	return out[:]
}

// What a drag dropped on a terminal pastes: every item it carries (nested ones once) when the
// pressed row is among them, else that row alone. Temp allocator.
files_drag_paste_paths :: proc(pressed: string, sources: []string) -> []string {
	for s in sources do if s == pressed do return files_drop_sources(sources)
	out := make([]string, 1, context.temp_allocator)
	out[0] = pressed
	return out
}

// A folder as a drop's toast and refusal name it: relative to the root, with "/" ("src/x/");
// the root by its name ("proj/"). Temp allocator.
files_drop_dir_label :: proc(root, dir: string) -> string {
	if dir == root || !within(dir, root) do return strings.concatenate({filepath.base(dir), "/"}, context.temp_allocator)
	return strings.concatenate({dir[len(root) + 1:], "/"}, context.temp_allocator)
}

// Whether the row at path is in the band a drop highlights: the target folder's row and what is
// below it (the root: every row). Nothing while the drop moves nothing or is refused.
files_drop_band :: proc(d: Files_Drop, path: string) -> bool {
	return d.dir != "" && !d.noop && d.refused == "" && within(path, d.dir)
}

// "M", "A", "U", "D", "R", "!" for a porcelain code (and the folder mark "•").
files_git_letter :: proc(code: string, is_dir: bool) -> string {
	if code == "" do return ""
	if is_dir do return code == "??" ? "U" : "•"
	if code == "??" do return "U"
	x, y := code[0], len(code) > 1 ? code[1] : ' '
	if x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D') do return "!"
	if x == 'D' || y == 'D' do return "D"
	if x == 'R' do return "R"
	if x == 'A' do return "A"
	return "M"
}

// A short description of a tree for logs and tests: one line per row,
// indented two spaces per level, with "/" after open folders.
files_rows_text :: proc(rows: []Files_Row) -> string {
	b := strings.builder_make(context.temp_allocator)
	for r in rows {
		for _ in 0 ..< r.depth do strings.write_string(&b, "  ")
		if r.error != "" do fmt.sbprintf(&b, "! %s", r.error)
		else if r.more > 0 do fmt.sbprintf(&b, "%d more…", r.more)
		else if r.rel != "" do strings.write_string(&b, r.rel)
		else do strings.write_string(&b, r.name)
		if r.expanded do strings.write_byte(&b, '/')
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

// Virtualisation: the rows [first, last) that a viewport of view_h shows at
// scroll (all logical px), with scroll clamped to the list. Only these rows
// are laid out, whatever the tree's size.
files_visible :: proc(n: int, scroll, view_h, row_h: f32) -> (first, last: int, clamped: f32) {
	if n <= 0 || row_h <= 0 do return 0, 0, 0
	clamped = clamp(scroll, 0, max(f32(n) * row_h - view_h, 0))
	first = clamp(int(clamped / row_h), 0, n)
	last = clamp(int((clamped + view_h) / row_h) + 1, first, n)
	return
}

// The preview tabs with unsaved edits: the window keeps them (editor_keep_edited_previews:
// editing makes a preview an ordinary tab, as a double-click does). Main thread, every frame: cheap.
files_edited_previews :: proc() -> []u64 {
	out := make([dynamic]u64, context.temp_allocator)
	for s in state.open_sessions do for tab in s.tabs {
		et, is := tab.kind.(Editor_Tab)
		if dirty, _ := window_tab_dirty(tab.id); is && et.preview && dirty do append(&out, tab.id)
	}
	return out[:]
}

// Lists a folder again when next needed (an error row's Retry).
files_retry :: proc(dir: string) {
	if d := files_cache[dir]; d != nil {
		d.stale, d.loading = true, false
		files_cache_gen += 1
	}
	window_state_changed()
}

// Same name, realpath and hard-link exclusions as an open. Snapshot credentials once
// per rebuild rather than rediscovering every identity on every frame.
files_web_safe :: proc(root, path: string, creds: ^Credential_Snapshot, marks: ^Credential_Mark_Cache, places: ^map[string]bool) -> bool {
	if !within(path, root) || fs_in_git(path) || fs_real(path) != path || wt_secret_name(filepath.base(path)) ||
	   fsio_secret_path(path, creds.home, creds.real_home) || fsio_cred_match_path(path, creds, marks) {return false}
	k, st := path_stat(path)
	if k == .File && len(creds.ids) > 0 && fsio_cred_inode_match(st.dev, st.inode, creds.ids[:]) do return false
	// Flat index hits do not pass through files_walk's directory checks. As in
	// find_files, even ordinary names inside a credential place are private.
	dir := k == .Dir ? path : tdir(path)
	if dir == root do return true // the checkout has already been checked
	if dir not_in places^ do places^[dir] = fs_credential_place(dir, fresh = true)
	return !places^[dir]
}
