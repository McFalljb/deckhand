package core

import "core:crypto"
import "core:crypto/hash"
import "core:crypto/hmac"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import cos "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:time"

@(private)
uv_view_files :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, paths: bool) {
	uv_s(b, `{"filter":`, scope.hub ? "" : s.files.filter)
	uv_b(b, `,"hide_ignored":`, s.files.hide_ignored)
	uv_b(b, `,"show_ignored":`, !s.files.hide_ignored)
	uv_u(b, `,"roots":`, u64(len(s.files.expanded)))
	uv_u(b, `,"checkouts":`, u64(len(s.files.checkouts)))
	// the IDE (W09 D05): the left column's tab and each checkout's folder by its name only
	uv_s(b, `,"left_tab":`, enum_wire_name(s.layout.left_tab))
	// Browser headers can use a known branch without exporting worktree paths
	// or starting a scan. Never guess from another project's checkout.
	if scope.web && !scope.hub && s == &state && !ui_workspace_at_mac(s) {
		base := uv_files_base(s)
		for c in s.files.checkouts do if c.base == base {base = c.path; break}
		branch := ""
		for repo in wt_repos do if repo.ok do for &x in repo.checkouts do if x.path == base do branch = x.branch
		if branch != "" do uv_s(b, `,"branch":`, branch)
	}
	// the IDE's New file / New folder (create_file, create_dir): the project's folder, the window's only
	if paths && (s.layout.left_tab == .Files || ui_focus_widget(s.focus_widget) == "palette") do uv_s(b, `,"root":`, uv_files_root(s))
	strings.write_string(b, `,"checkout_names":[`)
	for &c, i in s.files.checkouts {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, uv_base(strings.trim_right(c.path, "/\\")))
	}
	// The absolute-path index is local only. A browser gets checkout-relative
	// names in the paged explorer, never this index or another machine's tree.
	strings.write_string(b, `],"entries":[`)
	// The live Explorer reads visible, not the palette's duplicate index.
	if paths && (!cp.explorer || s.layout.left_tab != .Files || ui_focus_widget(s.focus_widget) == "palette") {
		uv_files_entries(b, s, preview = cp.explorer)
	}
	strings.write_byte(b, ']')
	if scope.web && !scope.hub && s == &state {
		if root := ui_web_files_root(); root != "" {
			uv_s(b, `,"root":`, ui_web_root_id(root))
			// No sibling names or handles in a subfolder, just the reason switching is disabled.
			if cp.worktrees == nil && wt_where(root).common != "" && !wt_switchable_base(root) do uv_b(b, `,"worktree_switchable":`, false)
			if viewer.undo.root == root && len(viewer.undo.ops) > 0 do uv_u(b, `,"explorer_undo":`, viewer.undo.ops[len(viewer.undo.ops)-1].serial)
			if cp.explorer && s.layout.left_tab == .Files do uv_explorer(b, root, cp.explorer_page, web = true)
			if ui_focus_widget(s.focus_widget) == "palette" do uv_web_preview(b, root)
		}
	} else if paths && cp.explorer && s.layout.left_tab == .Files {
		// The live window requests the Explorer in both modes. With an in-process
		// core, s is the window's replica rather than &state.
		root := uv_files_root(s)
		if uv_project_listable(root) do uv_explorer(b, root, cp.explorer_page)
	}
	uv_ide(b, s, scope, cp, paths, scope.web && !scope.hub && s == &state)
	strings.write_byte(b, '}')
}

@(private)
uv_view_docs :: proc(b: ^strings.Builder, s: ^State, paths: bool) {
	strings.write_string(b, `{"items":[`)
	n := 0
	for &os in s.open_sessions do for &t in os.tabs {
		if !paths && files_ad_hoc(&os) do continue
		kind := tab_kind_name(t.kind)
		if kind != "editor" && kind != "markdown" && kind != "changes" do continue
		if n > 0 do strings.write_byte(b, ',')
		n += 1
		uv_u(b, `{"tab":`, t.id)
		uv_u(b, `,"session":`, os.id)
		uv_s(b, `,"kind":`, kind)
		uv_s(b, `,"title":`, t.title)
		path, preview := "", false
		#partial switch k in t.kind {
		case Editor_Tab:   path, preview = k.path, k.preview
		case Markdown_Tab: path = k.path
		}
		doc, dirty := uv_doc(s, path)
		uv_u(b, `,"doc":`, doc)
		uv_b(b, `,"dirty":`, dirty)
		uv_b(b, `,"preview":`, preview)
		uv_b(b, `,"pinned":`, t.pinned)
		uv_s(b, `,"name":`, uv_base(path))
		strings.write_byte(b, '}')
	}
	// the core's open documents (doc_service.odin): by file name, never their folder
	strings.write_string(b, `],"open":[`)
	roots: []string
	if !paths do roots = workspace_local_roots(s)
	n = 0
	for &d in s.docs {
		if workspace_local_path(s, roots, d.path) do continue
		if n > 0 do strings.write_byte(b, ',')
		n += 1
		uv_u(b, `{"id":`, u64(d.id))
		uv_s(b, `,"name":`, uv_base(d.path))
		uv_b(b, `,"dirty":`, d.dirty)
		uv_b(b, `,"conflict":`, d.conflict)
		uv_b(b, `,"readonly":`, d.readonly)
		uv_b(b, `,"missing":`, d.missing)
		uv_u(b, `,"tabs":`, u64(len(d.tabs)))
		strings.write_byte(b, '}')
	}
	recoverable := len(s.docs_recoverable)
	for &d in s.docs_recoverable do if workspace_local_path(s, roots, d.path) do recoverable -= 1
	uv_u(b, `],"recoverable":`, u64(recoverable))
	strings.write_byte(b, '}')
}

UI_VIEW_FILES_MAX :: 500 // the Project Files entries projected at most
UI_VIEW_EXPLORER_PAGE_MAX :: 200 // visible rows and selections on one Explorer page
UI_VIEW_FILES_SKIP :: [?]string{".git", "node_modules", "build"}

// Quick Open keeps only its best page. No borrowed file-list strings survive a
// frame: File_List_Done can replace the cache between any two slices.
Quick_Open_Hit :: struct {rel: string, score: int}
Quick_Open :: struct {
	root, query: string,
	next, total: int,
	done: bool,
	revision: u64,
	hits: [dynamic]Quick_Open_Hit,
}

quick_open_clear :: proc(q: ^Quick_Open) {
	for h in q.hits do delete(h.rel, q.hits.allocator)
	if q.query != "" {
		delete(q.root, q.hits.allocator)
		delete(q.query, q.hits.allocator)
		delete(q.hits)
	}
	q^ = {}
}

// True when the view needs a new snapshot. While waiting on the initial worker,
// its File_List_Done wakes the window, not a redraw loop. Ties stay in list order.
quick_open_step :: proc(q: ^Quick_Open, root, query: string, budget := time.Millisecond, explorer := false) -> bool {
	limit := explorer ? FILES_FILTER_MAX : FIND_FILES_DEFAULT
	if query == "" || root == "" || (root != q.root && !uv_project_listable(root)) {
		changed := q.query != ""
		if changed do quick_open_clear(q)
		return changed
	}
	files, ready := fs_project_files_cached(root)
	rev := fs_model.files[root].revision
	changed := root != q.root || query != q.query || rev != q.revision
	if changed {
		quick_open_clear(q)
		q.root, q.query, q.revision = strings.clone(root), strings.clone(query), rev
		q.hits = make([dynamic]Quick_Open_Hit, 0, limit)
	}
	if !ready || q.done do return changed
	start := time.tick_now()
	words := strings.fields(query, context.temp_allocator)
	for q.next < len(files) {
		rel := files[q.next]
		q.next += 1
		score, ok := files_filter_score(rel, words)
		if ok && explorer && len(state.mod_styles) > 0 do ok = !file_mod_hidden(root, strings.concatenate({root, "/", rel}, context.temp_allocator), rel)
		if ok && (explorer || !uv_skip_file(rel)) {
			q.total += 1
			i := len(q.hits)
			for i > 0 && q.hits[i-1].score < score do i -= 1
			if i < limit {
				if len(q.hits) == limit do delete(pop(&q.hits).rel, q.hits.allocator)
				inject_at(&q.hits, i, Quick_Open_Hit{strings.clone(rel, q.hits.allocator), score})
				changed = true
			}
		}
		if time.tick_since(start) >= budget do break
	}
	q.done = q.next == len(files)
	return changed || q.done
}

@(private = "file")
uv_skip_file :: proc(rel: string) -> bool {
	for part in strings.split(rel, "/", context.temp_allocator) do for x in UI_VIEW_FILES_SKIP do if part == x do return true
	return false
}

// The folder the Project Files list shows: the current session's (this Mac's, not Home), else the
// selected project's; the checkout picked for it (as files_root_for) when it is there. "" none.
uv_files_root :: proc(s: ^State, resolve := true) -> string {
	if root := files_workspace(s); root != "" do return root
	base := uv_files_base(s)
	// Action availability needs only a candidate. Resolve the checkout at activation.
	if !resolve || base == "" do return base
	base = fs_real(base)
	for c in s.files.checkouts do if c.base == base && cos.is_dir(c.path) do return c.path
	return base
}

@(private = "file")
uv_files_base :: proc(s: ^State) -> string {
	base := ""
	for &os in s.open_sessions do if os.id == s.current_session && !os.home {
		if os.machine != 0 do return ""
		base = os.cwd
	}
	if base == "" do for &p in s.projects do if p.id == s.selected_project && p.machine == 0 do base = p.cwd
	return base
}

@(private = "file")
uv_project_listable :: proc(root: string) -> bool {
	if strings.trim_right(root, "/") == "" || !cos.is_dir(root) do return false
	home := strings.trim_right(cos.get_env("HOME", context.temp_allocator), "/")
	return home == "" || (root != home && root != fs_real(home))
}

@(private)
ui_workspace_at_mac :: proc(s: ^State) -> bool {
	return files_workspace(s) != "" || (s == &state && s.current_session == 0 && viewport_mac().files.standalone)
}

// Browser file actions use unforgeable checkout references. Handles aren't secrets
// and grant no access: the core rechecks the current root and permissions on submit.
@(private)
ui_web_files_root :: proc() -> string {
	// an ad-hoc IDE workspace is the Mac's own: no handle for a browser
	if ui_workspace_at_mac(&state) do return ""
	root := uv_files_root(&state)
	if !uv_project_listable(root) || fs_credential_place(root, fresh = true) || list_index(fs_roots_for({kind = .UI, web = true}), root) < 0 do return ""
	return root
}

// The list revision uniquely identifies a checkout and its ordered names.
// Watcher changes and credential changes can both alter a verdict without
// replacing that list. Cache only verdicts, never borrowed file-list strings.
@(private = "file")
uv_web_preview :: proc(b: ^strings.Builder, root: string) {
	files, _ := fs_project_files_cached(root)
	files = files[:min(len(files), UI_VIEW_FILES_MAX)]
	strings.write_string(b, `,"preview":[`)
	defer strings.write_byte(b, ']')
	if len(files) == 0 do return
	p := &viewer.preview
	rev := fs_model.files[root].revision
	creds := credential_snapshot(context.temp_allocator)
	encoded, err := json.marshal(creds, {}, context.temp_allocator)
	if err != nil do return
	key: [32]u8
	hash.hash_string_to_buffer(.SHA256, string(encoded), key[:])
	if p.revision != rev || p.watch != fs_model.gen || p.cache != files_cache_gen || p.credentials != key {
		marks := credential_mark_cache_init(context.temp_allocator)
		places := make(map[string]bool, context.temp_allocator)
		for rel, i in files {
			p.safe[i] = !uv_skip_file(rel) && files_web_safe(root, fmt.tprintf("%s/%s", root, rel), &creds, &marks, &places)
		}
		p.credentials = key
		p.revision, p.watch, p.cache = rev, fs_model.gen, files_cache_gen
	}
	first := true
	for rel, i in files do if p.safe[i] {
		if !first do strings.write_byte(b, ',')
		first = false
		uv_s(b, `{"rel":`, rel)
		strings.write_byte(b, '}')
	}
}

// Main thread only. The HMAC key stays in this process. A handle is valid only
// here: forged references and stale ones from a previous process fail closed.
@(private = "file")
ui_web_root_key: [32]u8

@(private)
ui_web_root_id :: proc(root: string) -> string {
	if ui_web_root_key == {} do crypto.rand_bytes(ui_web_root_key[:])
	sum: [32]u8
	hmac.sum(.SHA256, sum[:], transmute([]u8)root, ui_web_root_key[:])
	return fmt.tprintf("@%s", string(hex.encode(sum[:16], context.temp_allocator)))
}

// The Explorer can show a different checkout without changing the active session.
// A shell belongs only in the real local session whose folder is on screen.
files_terminal_here :: proc(root: string) -> bool {
	s := cur()
	return s != nil && !s.home && s.machine == 0 && s.agent != .Files && s.cwd != "" && root != "" && fs_real(s.cwd) == root
}

// Explorer follows the cached expanded tree. The palette's bounded index cannot
// represent empty directories, ignored files or a branch beyond its first page.
@(private)
uv_explorer :: proc(b: ^strings.Builder, root: string, requested: int, web := false) {
	rows := files_rows(root, web)
	if len(rows) == 0 && files_root_loading(root) do uv_b(b, `,"loading":`, true)
	q := web ? &viewer.files.filter : &files_ui.filter
	if q.query != "" && q.root == root && q.query == state.files.filter && !q.done do uv_b(b, `,"filter_pending":`, true)
	handle := ""
	if web {
		handle = ui_web_root_id(root)
	}
	uv_b(b, `,"terminal_here":`, files_terminal_here(root) && caller_may({kind = .UI, web = web}, New_Shell_Tab{}))
	previews := make(map[string]u64, context.temp_allocator)
	if s := cur(); s != nil && s.machine == 0 && (!web || !files_ad_hoc(s)) {
		for tab in s.tabs do if et, ok := tab.kind.(Editor_Tab); ok && et.view == .File && et.preview do previews[et.path] = tab.id
	}
	page := clamp(requested, 0, max(0, len(rows)-1) / UI_VIEW_EXPLORER_PAGE_MAX)
	start := page * UI_VIEW_EXPLORER_PAGE_MAX
	uv_u(b, `,"page":`, u64(page))
	uv_u(b, `,"pages":`, u64((len(rows) + UI_VIEW_EXPLORER_PAGE_MAX - 1) / UI_VIEW_EXPLORER_PAGE_MAX))
	prefix := strings.concatenate({root, "/"}, context.temp_allocator)
	strings.write_string(b, `,"visible":[`)
	n := 0
	for r in rows[start:min(start + UI_VIEW_EXPLORER_PAGE_MAX, len(rows))] {
		rel := r.path == root ? "" : strings.trim_prefix(r.path, prefix)
		path := r.path
		if web {
			if !r.web_safe do continue
			path = fmt.tprintf("%s/%s", handle, rel)
		}
		if n > 0 do strings.write_byte(b, ',')
		n += 1
		uv_s(b, `{"path":`, path)
		uv_s(b, `,"rel":`, rel)
		uv_s(b, `,"name":`, r.name)
		if r.kind == .Dir {
			uv_b(b, `,"dir":`, true)
			uv_b(b, `,"expanded":`, r.expanded)
		}
		if tab, ok := previews[r.path]; ok do uv_u(b, `,"preview_tab":`, tab)
		if r.ignored do uv_b(b, `,"ignored":`, true)
		if r.error != "" do uv_s(b, `,"error":`, web ? uv_red(r.error, false) : r.error)
		if r.more > 0 do uv_u(b, `,"more":`, u64(r.more))
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
}

// The project's files and folders (fs_project_files: git's view, else a walk; cached) as
// {path (absolute), rel, name, dir}, without .git, node_modules or build, at most
// UI_VIEW_FILES_MAX. The blank palette outside Files previews only the first 500 sorted paths.
// Within that preview, or the whole cache in Project Files: breadth first (root then children;
// folders first, then names), so Project Files retains root files in large projects;
// in what order: depth first, folders first (a tree's rows: every kept entry's folder is kept).
// Only while something shows them (the IDE's Project Files: left tab files; the palette), and
// never for "/" or the home folder (a walk there would reach ~/Library and the privacy prompts).
@(private = "file")
uv_files_entries :: proc(b: ^strings.Builder, s: ^State, preview := false) {
	if s.layout.left_tab != .Files && ui_focus_widget(s.focus_widget) != "palette" do return
	root := uv_files_root(s)
	if !uv_project_listable(root) do return
	Dir :: struct {
		dirs:  [dynamic]string, // child folder names
		files: [dynamic]string, // file names
		keep:  int, // how many of dirs then files are listed (the breadth-first fill)
		expanded: bool, // folder state for an IDE snapshot without the live Explorer
	}
	tree := make(map[string]^Dir, 64, context.temp_allocator)
	dir_of :: proc(tree: ^map[string]^Dir, rel: string) -> ^Dir {
		if d, ok := tree[rel]; ok do return d
		d := new(Dir, context.temp_allocator)
		d.dirs = make([dynamic]string, context.temp_allocator)
		d.files = make([dynamic]string, context.temp_allocator)
		tree[rel] = d
		return d
	}
	join :: proc(rel, name: string) -> string {return rel == "" ? name : strings.concatenate({rel, "/", name}, context.temp_allocator)}
	dir_of(&tree, "")
	files, _ := fs_project_files_cached(root) // never git on the frame: listed on a worker the first time
	// The live Explorer uses visible, not this preview; both typed queries scan in slices.
	if preview || s.layout.left_tab != .Files do files = files[:min(len(files), UI_VIEW_FILES_MAX)]
	for rel in files {
		if rel == "" || uv_skip_file(rel) do continue
		parent := ""
		rest := rel
		for {
			slash := strings.index_byte(rest, '/')
			if slash < 0 do break
			name := rest[:slash]
			here := join(parent, name)
			if here not_in tree do append(&dir_of(&tree, parent).dirs, name)
			dir_of(&tree, here)
			parent, rest = here, rest[slash + 1:]
		}
		append(&dir_of(&tree, parent).files, rest)
	}
	if !preview && s.layout.left_tab == .Files {
		for &fr in s.files.expanded do if fr.root == root {
			for rel in fr.dirs do if d, ok := tree[rel]; ok do d.expanded = true
		}
	}
	// breadth first: which entries are listed
	room := UI_VIEW_FILES_MAX
	queue := make([dynamic]string, 0, 64, context.temp_allocator)
	append(&queue, "")
	for i := 0; i < len(queue) && room > 0; i += 1 {
		d := tree[queue[i]]
		slice.sort_by(d.dirs[:], fs_name_less)
		slice.sort_by(d.files[:], fs_name_less)
		d.keep = min(room, len(d.dirs) + len(d.files))
		room -= d.keep
		for name in d.dirs[:min(d.keep, len(d.dirs))] do append(&queue, join(queue[i], name))
	}
	// depth first: the order they are listed in
	n := 0
	emit :: proc(b: ^strings.Builder, n: ^int, root, rel, name: string, dir: bool, expanded := false) {
		if n^ > 0 do strings.write_byte(b, ',')
		n^ += 1
		uv_s(b, `{"path":`, strings.concatenate({strings.trim_right(root, "/"), "/", rel}, context.temp_allocator))
		uv_s(b, `,"rel":`, rel)
		uv_s(b, `,"name":`, name)
		uv_b(b, `,"dir":`, dir)
		if expanded do uv_b(b, `,"expanded":`, true)
		strings.write_byte(b, '}')
	}
	walk :: proc(b: ^strings.Builder, n: ^int, tree: ^map[string]^Dir, root, rel: string) {
		d := tree[rel]
		for name, i in d.dirs do if i < d.keep {
			child := join(rel, name)
			emit(b, n, root, child, name, true, tree[child].expanded)
			walk(b, n, tree, root, child)
		}
		for name, i in d.files do if len(d.dirs) + i < d.keep do emit(b, n, root, join(rel, name), name, false)
	}
	walk(b, &n, &tree, root, "")
}

@(private = "file")
uv_ide :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, paths, browser: bool) {
	strings.write_string(b, `,"outline_symbols":[`)
	if paths || browser do for x, i in cp.outline {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"name":`, x.name)
		uv_s(b, `,"kind":`, x.kind)
		fmt.sbprintf(b, `,"line":%d,"end_line":%d,"depth":%d}}`, x.line, x.end_line, x.depth)
	}
	strings.write_string(b, `],"search_results":[`)
	search := cp.search
	if !paths {
		search = nil
		if browser && s.focus_widget == "project_search" && viewer.search.root != "" && viewer.search.root == ui_web_files_root() {
			search = viewer.search.hits[:]
		}
	}
	if scope.mod do search = nil // what the user searched for, never a mod's
	for x, i in search {
		if i > 0 do strings.write_byte(b, ',')
		path := x.path
		if browser do path = fmt.tprintf("%s%s", ui_web_root_id(viewer.search.root), path[len(viewer.search.root):])
		uv_s(b, `{"path":`, path)
		uv_s(b, `,"text":`, uv_red(x.text, paths))
		fmt.sbprintf(b, `,"line":%d}}`, x.line)
	}
	strings.write_string(b, `],"worktrees":[`)
	repo := cp.worktrees
	root := repo != nil && len(repo.checkouts) > 0 ? uv_files_root(s) : ""
	first := true
	if (paths || browser) && repo != nil do for &x in repo.checkouts {
		if browser && (x.missing || x.bare || fs_credential_place(x.path)) do continue
		if !first do strings.write_byte(b, ',')
		first = false
		uv_s(b, `{"branch":`, x.branch)
		uv_s(b, `,"path":`, paths ? x.path : ui_web_root_id(x.path))
		uv_b(b, `,"current":`, x.path == root)
		uv_b(b, `,"main":`, x.main)
		uv_b(b, `,"bare":`, x.bare)
		uv_b(b, `,"locked":`, x.locked)
		uv_b(b, `,"missing":`, x.missing)
		uv_b(b, `,"prunable":`, x.prunable)
		uv_b(b, `,"merged":`, x.merged)
		fmt.sbprintf(b, `,"ahead":%d,"behind":%d`, x.ahead, x.behind)
		uv_b(b, `,"cleanable":`, wt_cleanable(repo, x))
		for c in s.live.cleanups do if c.path == x.path {
			if c.phase != "" do uv_s(b, `,"cleanup":`, c.phase)
			if c.error != "" do uv_s(b, `,"cleanup_error":`, uv_red(c.error, paths))
			break
		}
		fmt.sbprintf(b, `,"dirty":%d}}`, x.dirty)
	}
	strings.write_byte(b, ']')
	if (paths || browser) && repo != nil {
		uv_b(b, `,"worktree_switchable":`, wt_switchable_base(uv_files_base(s)))
		uv_s(b, `,"worktree_default_branch":`, repo.default_branch)
		strings.write_string(b, `,"worktree_branches":[`)
		first = true
		for &br in repo.branches {
			if br.checkout do continue
			if !first do strings.write_byte(b, ',')
			first = false
			uv_s(b, `{"name":`, br.name)
			uv_s(b, `,"subject":`, uv_red(br.subject, paths))
			if br.date > 0 do uv_s(b, `,"age":`, ago(time.unix(br.date, 0)))
			uv_b(b, `,"merged":`, br.merged)
			fmt.sbprintf(b, `,"ahead":%d,"behind":%d}}`, br.ahead, br.behind)
		}
		strings.write_byte(b, ']')
	}
	strings.write_string(b, `,"changes":{"repos":[`)
	n, selected := 0, u64(0)
	if paths do for &o in s.open_sessions do if o.id == s.current_session && o.machine == 0 {
		for &t in o.tabs do if repo, ok := t.kind.(Changes_Tab); ok {
			if n > 0 do strings.write_byte(b, ',')
			n += 1
			uv_u(b, `{"tab_id":`, t.id)
			uv_s(b, `,"root":`, repo.root)
			strings.write_byte(b, '}')
			if t.id == o.active_tab do selected = t.id
		}
	}
	// Browser Changes needs the active tab and relative file statuses, not the Mac's
	// selected diff or a checkout path. The supervisor supplies only an allowed repo.
	if browser && cp.changes != nil do if t := active_tab(); t != nil && t.machine == 0 {
		if tab, ok := t.kind.(Changes_Tab); ok && tab.root == cp.changes.root do selected = t.id
	}
	uv_u(b, `],"selected":`, selected)
	if count, ok := cp.changes_count.?; paths && ok do uv_u(b, `,"count":`, u64(count))
	r, view := cp.changes, cp.changes_view
	if browser {
		view = nil
		if r != nil && viewer.changes.root == r.root && viewer.changes.tab_id == selected do view = &viewer.changes
	}
	if scope.mod do view = nil // nor the change they selected and its diff
	show := r != nil && (paths || browser && selected != 0)
	if show {
		if paths do uv_s(b, `,"root":`, r.root)
		uv_s(b, `,"branch":`, r.branch)
		uv_b(b, `,"loading":`, r.loading)
		uv_s(b, `,"error":`, uv_red(r.err, paths))
	}
	strings.write_string(b, `,"files":[`)
	n = 0
	if show do for &f in r.files {
		if browser && (f.credential || filepath.is_abs(f.path) || strings.contains(f.path, "../")) do continue
		if n > 0 do strings.write_byte(b, ',')
		n += 1
		uv_s(b, `{"path":`, f.path)
		uv_s(b, `,"status":`, change_status_wire(f.status))
		uv_s(b, `,"scope":`, enum_wire_name(f.scope))
		uv_b(b, `,"staged":`, f.staged != .None)
		uv_b(b, `,"unstaged":`, f.unstaged)
		uv_b(b, `,"binary":`, f.binary)
		uv_b(b, `,"untracked":`, f.status == '?')
		if f.credential do uv_b(b, `,"credential":`, true)
		if (paths || browser) && view != nil && view.tab_id == selected && changes_is_selected(view, f) {
			uv_b(b, `,"selected":`, true)
			uv_b(b, `,"diff_loading":`, view.diff_loading)
			uv_b(b, `,"showing_staged":`, changes_view_showing_staged(view, &f))
			// the viewer's own diff: a browser's, or the window's view stream's
			if view == &viewer.changes && !view.diff_loading && view.diff_gen != 0 && !f.binary {
				uv_u(b, `,"diff_gen":`, view.diff_gen)
				diff := cut_utf8(view.diff, scope.diff_max > 0 ? scope.diff_max : UI_LUA_DIFF_MAX)
				uv_s(b, `,"diff":`, diff)
				uv_s(b, `,"diff_notice":`, len(diff) < len(view.diff) ? DIFF_TRUNCATED : view.notice)
			}
		}
		fmt.sbprintf(b, `,"additions":%d,"deletions":%d}}`, f.added, f.removed)
	}
	strings.write_string(b, "]}")
}
