package core

// The view stream (docs/PROTOCOL.md, "View stream"; docs/plans/gpui-frontend-rewrite.md W0-A): the
// deck.view selectors (ui_view.odin) sent straight to a client: the
// attached window over core.sock, a paired browser over web access, or another machine's core.
//
//   client -> core   {"v":1,"type":"view.subscribe","profile":"desktop"|"compact",
//                     "platform":"macos"|"linux"|"windows"|"web","trust":"mod"?}
//                    {"v":1,"type":"view.unsubscribe"}
//   core -> client   {"v":1,"type":"view.full","rev":R,"profile":P,"platform":X,"bundled_only":[…],"views":{sel:{…},…}}
//                        once per subscribe: every selector this client may read
//                    {"v":1,"type":"view.delta","rev":R,"views":{sel:{…}}}
//                        then only the selectors whose JSON moved (none moved: no message)
//                    {"v":1,"type":"mods.ui_bundle","mods":[…]}   the native window only: the running
//                        mods' approved UI bytes (mods_ui_bundle_json), after the subscribe's
//                        view.full and again whenever the bundle could have moved
//
// The rules, each enforced here rather than trusted to a client:
// - Order: window_link_flush flushes the stream (after the state delta) and runs before every
//   result and finished the link sends (link_deliver, link_reply_now, window_link_finished), so a
//   command's view.delta always reaches the client before its result.
// - Redaction by the link, never by what the client says: a browser's link projects with the web
//   scope (platform "web" whatever it claimed), a hub's with the hub scope; a window's has paths.
// - bundled_only selectors (UI_VIEW_SELECTOR_DECLS: the library's session history across accounts;
//   and queued_answers, the user's drafted replies) never go to a mod's stream ("trust":"mod", a
//   downgrade only: view_stream_bundled_only); view.full names them so a window that feeds a mod's
//   context from its own stream strips them too.
// - Nor does a mod's stream hold what the user looks at in files: the selected change and its diff,
//   the project search's hits (Ui_View_Scope.mod). They outlive a subscribe (Viewer_Runtime), so the
//   projection leaves them out, whatever was selected or searched before the downgrade.
// - What moved without a command (window_state_changed, a tick's work) marks the stream dirty
//   (window_link_dirty -> view_stream_mark_dirty): the next flush, a tick's, sends its delta.
// - One stream per link (a link is one client): a link that went, or another one now, drops it.
//
// The control plane every stream projects is gathered once (ui_cp_live, ui_control_plane.odin).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:strings"
import "core:time"

// What the stream's client holds: per selector (and queued_answers, the last slot) the hash of the
// JSON it was sent, 0 none.
VIEW_STREAM_SLOTS :: len(Ui_View_Selector) + 1

View_Stream :: struct {
	serial:       u64, // the link it belongs to (window_link_serial); 0: no stream
	profile:      string, // a literal: "desktop" | "compact"
	platform:     string, // a literal: "macos" | "linux" | "windows" | "web"
	web, hub:     bool, // the link's scope (never the client's word)
	caller:       Caller, // whose stream: .UI, or .Mod (bundled_only left out)
	cache:        Ui_View_Cache, // its own: the selectors' cached text for this scope
	library:      Ui_Library, // its own snapshot (the library selector)
	sent:         [VIEW_STREAM_SLOTS]u64,
	full_sent:    bool, // view.full went (else the next flush sends one)
	lib_moved:    bool, // the library snapshot moved since the last projection
	dirty:        bool, // something it shows moved without a version bump (view_stream_mark_dirty)
	sent_version: u64,
	sent_centre:  Pane_Centre,
	sent_cp_rev:  u64,
	sent_ledger:  u64,
	filter_key:   u64, // ui_view_hash of the explorer filter last projected (a changed one: page 0)
	mods_stamp:   u64, // mods_ui_bundle_stamp when the bundle was last looked at
	mods_hash:    u64, // ui_view_hash of the bundle last sent (0: none)
	fulls, deltas, bundles: int, // messages sent (tests)
}

view_stream: View_Stream

VIEW_PROFILES := [?]string{"desktop", "compact"}
VIEW_PLATFORMS := [?]string{"macos", "linux", "windows", "web"}

// A view.subscribe from the attached link (window_link.odin's link_message): its stream starts
// again (the next flush sends view.full). "" or why it was refused (an unknown profile or
// platform: nothing changes then).
view_stream_subscribe :: proc(obj: json.Object, web, hub: bool) -> string {
	profile := string(obj["profile"].(json.String) or_else "desktop")
	platform := string(obj["platform"].(json.String) or_else (web ? "web" : ODIN_OS == .Darwin ? "macos" : "linux"))
	trust := string(obj["trust"].(json.String) or_else "")
	p, pl := -1, -1
	for x, i in VIEW_PROFILES do if x == profile do p = i
	for x, i in VIEW_PLATFORMS do if x == platform do pl = i
	if p < 0 do return fmt.tprintf("view.subscribe: unknown profile %q (desktop or compact)", profile)
	if pl < 0 do return fmt.tprintf("view.subscribe: unknown platform %q (macos, linux, windows or web)", platform)
	if trust != "" && trust != "mod" do return fmt.tprintf("view.subscribe: unknown trust %q (only mod)", trust)
	view_stream_drop()
	vs := &view_stream
	vs.serial = window_link_serial()
	vs.profile = VIEW_PROFILES[p]
	// a browser projects as the web, whatever platform it named (its scope is its link's)
	vs.platform = web ? "web" : VIEW_PLATFORMS[pl]
	vs.web, vs.hub = web, hub
	vs.caller = {kind = trust == "mod" ? .Mod : .UI, web = web, hub = hub}
	return ""
}

// The selectors' slot of queued_answers (the last): the bundled answer component's own drafts.
VIEW_QUEUED_ANSWERS_SLOT :: len(Ui_View_Selector)

// The selectors no mod stream ever gets (named in view.full): the bundled_only declarations and
// queued_answers (the user's drafted replies: ui_queued_answers).
view_stream_bundled_only :: proc(slot: int) -> bool {
	if slot == VIEW_QUEUED_ANSWERS_SLOT do return true
	return UI_VIEW_SELECTOR_DECLS[Ui_View_Selector(slot)].bundled_only
}

// A stream belongs to the attached link now.
view_stream_active :: proc() -> bool {return view_stream.serial != 0 && view_stream.serial == window_link_serial()}

// Something a selector shows moved without a version bump (window_state_changed through
// window_link_dirty, a document's highlights arriving): the next flush projects again.
view_stream_mark_dirty :: proc() {
	if view_stream.serial != 0 do view_stream.dirty = true
}

// The stream goes (view.unsubscribe, its link gone, a new subscribe): what it holds is freed.
view_stream_drop :: proc() {
	vs := &view_stream
	if vs.serial == 0 do return
	ui_view_cache_free(&vs.cache)
	ui_library_free(&vs.library)
	vs^ = {}
}

// A compact client's stream is open (its home renders the Unified Inbox: ui_cp_stale).
view_stream_compact :: proc() -> bool {return view_stream.serial != 0 && view_stream.profile == "compact"}

// The scope the stream projects with: its link's redaction, its profile and platform.
view_stream_scope :: proc(vs: ^View_Stream, cached := true) -> Ui_View_Scope {
	scope := Ui_View_Scope{web = vs.web, hub = vs.hub, profile = vs.profile, platform = vs.platform, library = &vs.library, mod = vs.caller.kind == .Mod}
	if cached do scope.cache = &vs.cache
	if !vs.web && !vs.hub && len(state.usage) > 0 do scope.usage_as_of = time.to_unix_seconds(time.now())
	return scope
}

// The browser's control plane for one projection (a browser's stream), after the gathered stores were copied into view: its editor outline, the library, the
// checkout a browser may list (ui_web_files_root), its worktrees, a Changes tab's model (only a
// checkout a browser may see) and the jobs.
view_compose_web :: proc(view: ^Ui_Control_Plane, library: ^Ui_Library) {
	if t := active_tab(); t != nil && t.machine == 0 && tab_kind_name(t.kind) == "editor" && files_workspace(&state) == "" {
		view.outline = doc_syntax_outline(t.id)
	}
	ui_library_request(library, &state, view, true)
	root := ui_web_files_root()
	viewer_explorer_compose(view, root)
	if root != "" && wt_switchable_base(root) do view.worktrees = wt_repo_for(root)
	if t := active_tab(); t != nil && t.machine == 0 do if c, ok := t.kind.(Changes_Tab); ok {
		if web_changes_root_allowed(c.root) do viewer_changes_compose(view, t.id, c.root, web = true)
	}
	view.jobs = jobs_view() // in memory: every send (a run going now moves every second)
}

// The window's control plane for one projection: the gathered stores, with what the window used to
// add itself (ui_window_view): its editor outline, the library, the explorer's page, the project
// search, the checkout's worktrees, a Changes tab's model and this viewer's selection, the jobs.
view_compose_window :: proc(view: ^Ui_Control_Plane, library: ^Ui_Library) {
	if t := active_tab(); t != nil && t.machine == 0 && tab_kind_name(t.kind) == "editor" do view.outline = doc_syntax_outline(t.id)
	ui_library_request(library, &state, view, false)
	root := uv_files_root(&state)
	viewer_explorer_compose(view, root)
	view.explorer &&= state.layout.left_tab == .Files
	if root != "" && viewer.search.root == root do view.search = viewer.search.hits[:]
	if root != "" do view.worktrees = wt_repo_for(root)
	if t := active_tab(); t != nil && t.machine == 0 do if c, ok := t.kind.(Changes_Tab); ok {
		viewer_changes_compose(view, t.id, c.root, web = false)
		view.changes_view = &viewer.changes
	}
	// how many the session's checkout has, for the + menu: only what a scan has read (it asks: changes_list)
	if s := cur_view(); s != nil && s.machine == 0 && len(changes_repos) > 0 {
		top := wt_where(s.cwd).top
		for r in changes_repos do if r.root == top && r.loaded && !r.loading && !r.stale && r.err == "" do view.changes_count = r.count
	}
	view.jobs = jobs_view()
}

// ---- the viewer's own state (Viewer_Runtime, viewport.odin): what this window or browser looks
// at, never saved and never another viewer's. The commands that move it (changes_select,
// explorer_page, search_project) and its share of each projection. ----

// Selects a listed change of the active Changes tab: files.changes.files[] marks it selected and
// streams its diff once read. (path, scope, status) names the row, as the projection lists it.
Changes_Select :: struct {
	tab_id: u64,
	path:   string,
	scope:  string, // "uncommitted" | "committed"
	status: string, // "M" "A" "D" "R" "U" "untracked"
	staged: bool `cmd:"omit"`, // a partly staged file: its staged hunks (else the unstaged ones)
}
// The page of files.visible to show (0-based; past the last: the last).
Explorer_Page :: struct {
	page: int,
}
// Literal text search in the explorer's checkout: files.search_results fills as it goes. "": none.
Search_Project :: struct {
	text: string `cmd:"red=len"`,
}

EXPLORER_PAGE_LAST :: (FILES_ROWS_MAX - 1) / UI_VIEW_EXPLORER_PAGE_MAX
SEARCH_PROJECT_MAX :: 4096
// The most of one diff the viewer keeps and a direct client gets (about CHANGES_LINES_STEP lines):
// the whole files selector goes again whenever it moves.
VIEW_DIFF_MAX :: 256 * 1024
DIFF_TRUNCATED :: "Diff truncated. Open the file to see more."

// The attached window's or browser's own user only (caller_may): nobody else has a view here.
viewer_apply :: proc(cmd: Command, caller: Caller) -> Result {
	if caller.web_device != viewport_live do return fail("the view changed")
	why := ""
	#partial switch c in cmd {
	case Changes_Select:
		why = viewer_changes_select(c, caller.web)
	case Explorer_Page:
		if c.page < 0 || c.page > EXPLORER_PAGE_LAST do return fail("invalid page")
		viewer.explorer_page = c.page
	case Search_Project:
		if len(c.text) > SEARCH_PROJECT_MAX do return fail("search text too long (max 4096 bytes)")
		// a browser's results show while its search has the focus (uv_ide)
		if caller.web && state.focus_widget != "project_search" do return fail("open project search first (set_focus project_search)")
		why = ui_search_start(&viewer.search, caller.web ? ui_web_files_root() : uv_files_root(&state), c.text, runtime.heap_allocator())
	}
	if why != "" do return fail(why)
	view_stream_mark_dirty()
	return {ok = true}
}

// changes_select for this viewer: "" or why not. A browser's checkout and paths are authorized
// afresh; a credential or binary file is only a browser's refusal (the window lists it, no diff).
viewer_changes_select :: proc(c: Changes_Select, web: bool) -> string {
	tab := active_tab()
	if tab == nil || tab.id != c.tab_id || tab.machine != 0 do return "Not the active local tab"
	ct, ok := tab.kind.(Changes_Tab)
	if !ok || web && !web_changes_root_allowed(ct.root) do return "Checkout changed"
	status := change_status_of_wire(c.status)
	if status == 0 || (c.scope != "committed" && c.scope != "uncommitted") do return "Invalid change"
	f := changes_find(changes_repo(ct.root), c.path, c.scope == "committed" ? .Committed : .Uncommitted, status)
	if f == nil || web && !web_change_allowed(ct.root, f) do return "Change unavailable"
	v := &viewer.changes
	if v.tab_id != tab.id || v.root != ct.root {
		web_changes_clear(v)
		v.tab_id, v.root = tab.id, strings.clone(ct.root, runtime.heap_allocator())
	}
	changes_select(v, f.path, f.scope, f.status, c.staged && f.staged == .Partly)
	return ""
}

web_changes_clear :: proc(v: ^Changes_View) {
	delete(v.root)
	delete(v.sel_path)
	delete(v.diff)
	delete(v.notice)
	v^ = {}
}

web_change_allowed :: proc(root: string, f: ^Change_File) -> bool {
	if f == nil || f.credential || f.binary do return false
	h := ui_web_root_id(root)
	for path in ([2]string{f.path, f.old_path}) do if path != "" {
		if ui_web_file_path(root, fmt.tprintf("%s/%s", h, path)) == "" do return false
	}
	return f.path != ""
}

// Reviewing or editing a listed sibling never changes the Files write root.
web_changes_root_allowed :: proc(root: string) -> bool {
	if root == "" || fs_credential_place(root, fresh = true) do return false
	if list_index(fs_roots_for({kind = .UI, web = true}), root) >= 0 do return true
	base := ui_web_files_root()
	return base != "" && wt_sibling_err(base, root, true) == ""
}

web_diff_done :: proc(c: Changes_Diff_Done) {
	if c.gen == 0 do return
	rt := viewer
	if rt.changes.diff_gen != c.gen {
		for _, slot in viewports do if slot.rt.changes.diff_gen == c.gen {
			rt = slot.rt
			break
		}
	}
	v := &rt.changes
	if v.tab_id != c.tab_id || v.diff_gen != c.gen || !v.diff_loading do return
	v.diff_loading = false
	delete(v.diff)
	delete(v.notice)
	v.diff, v.notice = "", ""
	if rt == viewer do view_stream_mark_dirty()
	_, f := changes_selected(v)
	window := rt == &mac_runtime // the native window's stream: its own paths
	allowed := window ? f != nil && !f.credential && !f.binary : web_change_allowed(v.root, f)
	if !allowed || looks_binary(transmute([]u8)c.text) do return
	if c.err != "" {
		v.notice = strings.clone(uv_red(cut_utf8(c.err, 1024), window))
		return
	}
	v.diff = strings.clone(cut_utf8(uv_red(cut_utf8(c.text, VIEW_DIFF_MAX), window), VIEW_DIFF_MAX))
	if len(c.text) > VIEW_DIFF_MAX do v.notice = strings.clone(DIFF_TRUNCATED)
}

// The Changes tab's model and this viewer's selection in it, read again after a scan (diff_gen 0:
// changes_scan_done). A path that is listed under another status now (staged, unstaged) stays
// selected; one that went, or that a browser may no longer read, is let go.
@(private = "file")
viewer_changes_compose :: proc(view: ^Ui_Control_Plane, tab_id: u64, root: string, web: bool) {
	view.changes = changes_repo(root)
	if view.changes == nil do return
	changes_ask(view.changes)
	v := &viewer.changes
	if v.tab_id != tab_id || v.root != root || v.sel_path == "" || v.diff_gen != 0 do return
	_, f := changes_selected(v)
	if f == nil do f = changes_find(view.changes, v.sel_path, v.sel_scope)
	if f == nil || web && !web_change_allowed(root, f) do web_changes_clear(v)
	else do changes_select(v, f.path, f.scope, f.status)
}

// The explorer's page: the first again when its checkout is another one.
@(private = "file")
viewer_explorer_compose :: proc(view: ^Ui_Control_Plane, root: string) {
	if key := ui_view_hash(root); key != viewer.explorer_hash do viewer.explorer_hash, viewer.explorer_page = key, 0
	view.explorer, view.explorer_page = root != "", viewer.explorer_page
}

// The explorer filter's ranking goes on a slice (≤ 1 ms, cached names only), and a changed filter
// shows its first page. True: the rows moved.
@(private = "file")
view_stream_filter_step :: proc(vs: ^View_Stream) -> bool {
	if vs.hub do return false
	if key := ui_view_hash(state.files.filter); key != vs.filter_key {
		if vs.filter_key != 0 do viewer.explorer_page = 0
		vs.filter_key = key
	}
	files := vs.web ? &viewer.files : &files_ui
	if state.layout.left_tab != .Files || (state.files.filter == "" && files.filter.query == "") do return false
	return files_filter_step(files, vs.web ? ui_web_files_root() : uv_files_root(&state), state.files.filter)
}

// The project search goes on a slice (3 ms), a browser's while its search has the focus.
@(private = "file")
view_stream_search_step :: proc(vs: ^View_Stream) {
	s := &viewer.search
	if vs.hub || s.root == "" || s.next < 0 || vs.web && state.focus_widget != "project_search" do return
	// web: the cached list and no links, the window's too (the core's tick never waits for git)
	if ui_search_step(s, vs.web ? ui_web_files_root() : uv_files_root(&state), web = true) do vs.dirty = true
}

// The stream's control plane now (temp: its pointers live in the gather's arenas).
view_stream_cp :: proc(vs: ^View_Stream) -> Ui_Control_Plane {
	view := ui_cp_now()^
	frame_io_part("library, worktrees, changes")
	// a hub reads the gathered stores only: no browser checkout, Changes or library of this Mac's
	if vs.hub do return view
	if vs.web do view_compose_web(&view, &vs.library)
	else do view_compose_window(&view, &vs.library)
	return view
}

// One message for the stream: view.full (every selector its caller may read) or view.delta (only
// those whose hash moved since sent: n = 0 when none did). Records what was sent in vs.sent. Temp.
view_stream_message :: proc(vs: ^View_Stream, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, full: bool) -> (text: string, n: int) {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"%s","rev":%d`, PROTOCOL_VERSION, full ? "view.full" : "view.delta", state.version)
	if full {
		uv_s(&b, `,"profile":`, vs.profile)
		uv_s(&b, `,"platform":`, vs.platform)
		strings.write_string(&b, `,"bundled_only":[`)
		k := 0
		for slot in 0 ..< VIEW_STREAM_SLOTS do if view_stream_bundled_only(slot) {
			if k > 0 do strings.write_byte(&b, ',')
			json_quote(&b, slot == VIEW_QUEUED_ANSWERS_SLOT ? "queued_answers" : UI_VIEW_SELECTORS[slot])
			k += 1
		}
		strings.write_byte(&b, ']')
	}
	strings.write_string(&b, `,"views":{`)
	for i in 0 ..< VIEW_STREAM_SLOTS {
		sel, text, hash := "queued_answers", "", u64(0)
		if vs.caller.kind == .Mod && view_stream_bundled_only(i) do continue // never projected for a mod
		if i == VIEW_QUEUED_ANSWERS_SLOT {
			answers := strings.builder_make(context.temp_allocator)
			ui_queued_answers(&answers, &state, !vs.web && !vs.hub)
			text = strings.to_string(answers)
			hash = ui_view_hash(text)
		} else {
			sel = UI_VIEW_SELECTORS[i]
			text, hash = ui_view_json(&state, sel, scope, cp)
		}
		assert(hash != 0, "a selector's hash is never 0 (ui_view_hash)")
		if !full && vs.sent[i] == hash do continue
		if n > 0 do strings.write_byte(&b, ',')
		n += 1
		json_quote(&b, sel)
		strings.write_byte(&b, ':')
		strings.write_string(&b, text)
		vs.sent[i] = hash
	}
	strings.write_string(&b, "}}")
	return strings.to_string(b), n
}

// What moved since the stream's client was last sent its views, sent now: view.full first, then
// view.delta with the selectors that moved (none: nothing), then the mods' UI bundle when it could
// have moved. sweep: project every selector whatever the triggers say (before a result: a command
// may change State without a version bump). Main thread; window_link_flush and the core's tick.
view_stream_flush :: proc(sweep := false) {
	vs := &view_stream
	if vs.serial == 0 do return
	if !window_attached() || vs.serial != window_link_serial() {
		view_stream_drop() // its link went: a new one subscribes again
		return
	}
	if ui_library_poll(&vs.library) do vs.lib_moved = true
	if view_stream_filter_step(vs) do vs.dirty = true
	due := sweep || !vs.full_sent || vs.lib_moved || vs.dirty || vs.sent_version != state.version || vs.sent_centre != pane_centre ||
		vs.sent_cp_rev != ui_control_plane_rev || vs.sent_ledger != ledger_generation() || ui_cp_snapshot_due()
	if due {
		frame_io_scope("the core's tick") // never the disk (#635; frame_io.odin)
		scope := view_stream_scope(vs)
		cp := view_stream_cp(vs)
		full := !vs.full_sent
		text, n := view_stream_message(vs, scope, &cp, full)
		vs.lib_moved, vs.dirty = false, false
		vs.sent_version, vs.sent_centre, vs.sent_cp_rev, vs.sent_ledger = state.version, pane_centre, ui_control_plane_rev, ledger_generation()
		if full || n > 0 {
			if !window_link_send(text) {
				// refused (over the frame limit, the link failing): the client starts again from a full
				vs.full_sent = false
				vs.sent = {}
				return
			}
			if full do vs.fulls += 1
			else do vs.deltas += 1
			vs.full_sent = true
		}
	}
	when TEST_HOOKS && ODIN_TEST do view_stream_check(vs)
	view_stream_mods(vs)
}

// The native window's stream: the running mods' approved UI bytes, after its view.full and again
// when what the bundle is built from moved (mods_ui_bundle_stamp). Never a browser's, a hub's or a
// mod's stream.
@(private = "file")
view_stream_mods :: proc(vs: ^View_Stream) {
	if vs.web || vs.hub || vs.caller.kind != .UI || !vs.full_sent do return
	stamp := mods_ui_bundle_stamp()
	if vs.mods_hash != 0 && stamp == vs.mods_stamp do return
	// what could give another bundle moved: built again, sent only when its bytes differ
	text := mods_ui_bundle_json()
	hash := ui_view_hash(text)
	if hash != vs.mods_hash {
		if !window_link_send(text) do return // tried again at the next flush
		vs.mods_hash = hash
		vs.bundles += 1
	}
	vs.mods_stamp = stamp
}

// The core's tick: what moved without a command (a run's progress, a snapshot
// that became ready, the library's worker) goes out now.
view_stream_tick :: proc() {
	if view_stream.serial == 0 do return
	if view_stream_active() do view_stream_search_step(&view_stream)
	view_stream_flush()
}

// The stream's invariants (tests run it at every flush): a stream belongs to the attached link,
// its literals are known ones, a browser's projects as the web, a mod's never holds a bundled_only
// selector, and nothing is held before its view.full went.
view_stream_check :: proc(vs: ^View_Stream) {
	if vs.serial == 0 do return
	known :: proc(list: []string, x: string) -> bool {
		for y in list do if y == x do return true
		return false
	}
	assert(vs.serial == window_link_serial(), "a view stream outlived its link")
	assert(known(VIEW_PROFILES[:], vs.profile) && known(VIEW_PLATFORMS[:], vs.platform), "a view stream's profile or platform is unknown")
	assert(!vs.web || vs.platform == "web", "a browser's view stream projects as the web")
	assert(vs.caller.web == vs.web && vs.caller.hub == vs.hub, "a view stream's caller is its link's")
	if vs.caller.kind == .Mod do for slot in 0 ..< VIEW_STREAM_SLOTS do if view_stream_bundled_only(slot) do assert(vs.sent[slot] == 0, "a mod's view stream holds a bundled_only selector")
	assert(vs.mods_hash == 0 || (!vs.web && !vs.hub && vs.caller.kind == .UI), "only the native window's stream gets mods.ui_bundle")
	if !vs.full_sent do for h in vs.sent do assert(h == 0, "a view stream holds selectors before its view.full")
}
