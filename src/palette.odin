package main

// Command palette (⌘K): one text field over everything, fuzzy search over
// actions (actions.odin), open tabs, sessions and projects. Open while
// State.focus_widget is "palette" (Set_Focus opens and closes it, like any
// widget); the query, selection and recents are UI state, kept here.
//
// Running an item submits the same command a click would, through the inbox
// as the user (ui_do): confirmations and permissions apply unchanged.
//
// Sessions: the selected project's listed sessions plus every open session
// (other projects' stored sessions are not scanned; that would read
// thousands of files).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core"
import jg "jsonguard"

Palette_Kind :: enum {
	Action,
	Tab,
	Session,
	Project,
	File, // ⌘P: a file of the current project (editor_finder.odin)
	App, // "New app tab…": a command line or an apps.json entry (app_tab.odin)
	Page, // "Open a machine's web page…": PORT[/path] on an online machine (machine_page.odin)
	Machine, // "Remove a machine…", "Connect to a machine": one of the machines (machines.odin)
	Folder, // "Add folder on <machine>…": a path on that machine (machine_route.odin)
	Flags, // "… with flags…": the flags of one start (ui_flags.odin)
	Mod_Action, // registered Lua mod action (mod_host.odin; dispatches mod.action only)
	Problem, // "Investigate a problem…": an open Atlas problem (palette.odin)
	Symbol, // ⌘P `@` / ⇧⌘O: a document symbol in the active editor (editor_symbols.odin)
}

PALETTE_KIND_NAMES := [Palette_Kind]string {
	.Action     = "Action",
	.Tab        = "Tab",
	.Session    = "Session",
	.Project    = "Project",
	.File       = "File",
	.App        = "App",
	.Page       = "Page",
	.Machine    = "Machine",
	.Folder     = "Folder",
	.Flags      = "Flags",
	.Mod_Action = "Mod",
	.Problem    = "Problem",
	.Symbol     = "Symbol",
}

Palette_Item :: struct {
	kind:      Palette_Kind,
	key:       string, // stable identity (recents): "action:new_chat", "tab:12", ...
	title:     string,
	detail:    string, // project, session, current value (muted)
	hint:      string, // shortcut
	action:    int, // ACTIONS index
	id:        u64, // tab, open session or project id
	project:   u64, // sessions: the project
	session:   string, // listed sessions: pi session id
	score:     int,
	order:     int, // position before ranking (stable ties)
	matched:   u64, // title runes that matched (bit i = rune i, first 64)
	path:      string, // files: absolute path
	line:      int, // symbols: 1-based line number to jump to
	chat:      bool, // a session in Chats (a bubble), not in a project (a folder)
	why:       string, // flags: why it cannot start ("" = it can)
	mod_id:    string, // Mod_Action: owning mod id
	action_id: string, // Mod_Action: action id
}

Palette :: struct {
	field:    Text_Field,
	selected:   int,
	first:      int, // first visible row
	scroll_acc: f32, // trackpad scroll remainder (fractional deltas accumulate to whole rows)
	recent:     [dynamic]string, // item keys, most recent first (owned)
	was_open: bool,
	pick_for: int, // ACTIONS index + 1 whose folder picker runs next (palette_run_deferred; 0 = none)
	pick_menu: string, // the context menu row that asked for it (owned; "" = not a menu): its outcome is shown
	files:    bool, // file mode (⌘P): only the current project's files
	problems: bool, // problem mode ("Investigate a problem…"): open Atlas problems
	apps:     bool, // app mode ("New app tab…"): the query is a command line to run in an app tab
	pages:    bool, // page mode ("Open a machine's web page…"): the query is PORT[/path]
	page_for: u64, // ...on this machine (0 = each online one)
	folder_for: u64, // folder mode ("Add folder on <machine>…"): the query is a path on this machine (0 = not this mode)
	machine_pick: Machine_Pick, // machine mode: the query picks a machine to remove or connect to
	flags_for: core.Command, // flags mode ("… with flags…"): the start the query's flags go to (heap; nil = not this mode)
}

Machine_Pick :: enum u8 {
	None,
	Remove,
	Connect,
}

palette: Palette

palette_is_open :: proc() -> bool {return state.focus_widget == "palette"}

// A fresh palette: empty query, best match selected. ⌘K calls it before
// opening (keys may follow before the next frame); the layout calls
// palette_sync for any other opener (set_focus from a script).
palette_reset :: proc() {
	tf_set(&palette.field, "")
	palette.selected, palette.first = 0, 0
	palette.scroll_acc = 0
	palette.files = false
	palette.problems = false
	palette.apps = false
	palette.pages, palette.page_for = false, 0
	palette.folder_for = 0
	palette.machine_pick = .None
	flags_forget()
	palette.was_open = true
}

palette_sync :: proc() {
	open := palette_is_open()
	if open && !palette.was_open do palette_reset()
	if !open && palette.was_open do palette.scroll_acc = 0
	palette.was_open = open
}

// All items, before matching (temp allocator).
palette_items :: proc() -> [dynamic]Palette_Item {
	items := make([dynamic]Palette_Item, context.temp_allocator)
	for &a, i in ACTIONS {
		if a.no_palette do continue
		if _, ok := a.make(); !ok do continue
		it := Palette_Item{kind = .Action, key = fmt.tprintf("action:%s", a.id), title = a.title != nil ? a.title() : a.label, hint = a.keys, action = i}
		if a.detail != nil do it.detail = a.detail()
		else if a.checked != nil do it.detail = a.checked() ? "on" : "off"
		append(&items, it)
	}
	for act in state.mod_actions {
		detail := act.subtitle != "" ? fmt.tprintf("[mod:%s] %s", act.mod_id, act.subtitle) : fmt.tprintf("[mod:%s]", act.mod_id)
		append(&items, Palette_Item{
			kind      = .Mod_Action,
			key       = fmt.tprintf("mod:%s:%s", act.mod_id, act.action_id),
			title     = act.title,
			detail    = detail,
			mod_id    = act.mod_id,
			action_id = act.action_id,
		})
	}
	cs := core.cur()
	for &s in state.open_sessions {
		stitle := core.open_session_title(&s)
		for tab in s.tabs {
			if s.home && tab.pinned do continue // Atlas pinned views have their own actions
			detail := stitle
			if cs != nil && s.id == cs.id do detail = fmt.tprintf("%s · current session", stitle)
			append(&items, Palette_Item{kind = .Tab, key = fmt.tprintf("tab:%d", tab.id), title = tab.title, detail = on_machine(detail, s.machine), id = tab.id})
		}
	}
	sel := core.find_project(state.selected_project)
	listed := make(map[string]bool, context.temp_allocator)
	if sel != nil {
		pname := core.project_display(sel^)
		for s in state.sessions {
			listed[s.id] = true
			append(&items, Palette_Item{kind = .Session, key = fmt.tprintf("session:%s", s.id), title = core.session_label(s), detail = on_machine(pname, sel.machine), project = sel.id, session = s.id})
		}
	}
	if c := core.chats_project(); c != nil {
		for s in state.chats {
			listed[s.id] = true
			append(&items, Palette_Item{kind = .Session, key = fmt.tprintf("session:%s", s.id), title = core.session_label(s, true), project = c.id, session = s.id, chat = true})
		}
	}
	for &s in state.open_sessions {
		if s.home || listed[s.pi_session_id] do continue
		ic, place := core.session_place(&s)
		chat := ic == .Chat
		append(&items, Palette_Item{kind = .Session, key = fmt.tprintf("session:%s", s.pi_session_id), title = core.open_session_title(&s), detail = on_machine(chat ? "" : place, s.machine), id = s.id, chat = chat})
	}
	for p in state.projects {
		if p.group != .Projects do continue // Chats is no project to select
		append(&items, Palette_Item{kind = .Project, key = fmt.tprintf("project:%s", p.cwd), title = core.project_name(p), detail = on_machine(p.name != "" ? p.label : "", p.machine), id = p.id})
	}
	for &it, i in items do it.order = i
	return items
}

// An item's detail, with the machine it is on when that is another one ("deckhand · on nuc"; the
// name is this Mac's own, from machines.json).
on_machine :: proc(detail: string, machine: u64) -> string {
	if machine == 0 do return detail
	if detail == "" do return fmt.tprintf("on %s", core.machine_name(machine))
	return fmt.tprintf("%s · on %s", detail, core.machine_name(machine))
}

// Items matching query, best first; ties: recent first, then kind and order.
// Every word of the query must match the title or the detail. Empty query:
// recent items first, then everything in order.
palette_search :: proc(query: string) -> []Palette_Item {
	items := palette_items()
	out := make([dynamic]Palette_Item, 0, len(items), context.temp_allocator)
	words := strings.fields(query, context.temp_allocator)
	for &it in items {
		total := 0
		ok := true
		for w in words {
			s, m, hit := core.fuzzy_score(w, it.title)
			if hit {
				total += s
				it.matched |= m
				continue
			}
			s, _, hit = core.fuzzy_score(w, it.detail)
			if !hit {
				ok = false
				break
			}
			total += s / 2
		}
		if !ok do continue
		it.score = total
		append(&out, it)
	}
	recent_rank :: proc(key: string) -> int {
		for k, i in palette.recent do if k == key do return i
		return PALETTE_RECENT_MAX
	}
	less :: proc(a, b: Palette_Item) -> bool {
		if a.score != b.score do return a.score > b.score
		ra, rb := recent_rank(a.key), recent_rank(b.key)
		if ra != rb do return ra < rb
		if a.kind != b.kind do return a.kind < b.kind
		return a.order < b.order
	}
	// insertion sort: stable, small lists
	for i in 1 ..< len(out) {
		x := out[i]
		j := i
		for j > 0 && less(x, out[j - 1]) {
			out[j] = out[j - 1]
			j -= 1
		}
		out[j] = x
	}
	if len(out) > PALETTE_RESULTS_MAX do resize(&out, PALETTE_RESULTS_MAX)
	return out[:]
}

palette_results :: proc() -> []Palette_Item {
	if palette.files do return file_finder_results(tf_text(&palette.field))
	if palette.problems do return problem_palette_results(tf_text(&palette.field))
	if palette.apps do return app_palette_results(tf_text(&palette.field))
	if palette.pages do return page_palette_results(tf_text(&palette.field))
	if palette.folder_for != 0 do return folder_palette_results(tf_text(&palette.field))
	if palette.machine_pick != .None do return machine_palette_results(tf_text(&palette.field))
	if palette.flags_for != nil do return flags_palette_results(tf_text(&palette.field))
	return palette_search(tf_text(&palette.field))
}

// Moves the selection by d rows (clamped) and keeps it visible.
palette_move :: proc(d: int) {
	n := len(palette_results())
	palette.scroll_acc = 0
	palette.selected = clamp(palette.selected + d, 0, max(n - 1, 0))
	palette_keep_visible()
}

// Number of result rows that fit in the current window height (at least 3, at most PALETTE_ROWS).
palette_vis_rows :: proc(h: f32 = 0) -> int {
	win_h := h > 0 ? h : ui_win_h
	if win_h <= 0 do return PALETTE_ROWS
	return clamp(int((win_h - px(PALETTE_TOP + 96)) / px(ROW_H)), 3, PALETTE_ROWS)
}

palette_keep_visible :: proc() {
	vis := palette_vis_rows()
	if palette.selected < palette.first do palette.first = palette.selected
	if palette.selected >= palette.first + vis do palette.first = palette.selected - vis + 1
}

// The query changed: back to the best match.
palette_edited :: proc() {
	palette.selected, palette.first = 0, 0
	palette.scroll_acc = 0
}

// Runs result i: closes the palette, then submits the item's command as the
// user (same path as a click).
palette_run_index :: proc(i: int) {
	rs := palette_results()
	if i < 0 || i >= len(rs) do return
	palette_run(rs[i])
}

palette_run :: proc(it: Palette_Item) {
	if it.kind == .Flags && it.why != "" {
		toast_show(it.why, err = true) // refused flags: the field stays open to fix them
		return
	}
	palette_remember(it.key)
	ui_do(core.Set_Focus{""})
	switch it.kind {
	case .Action:
		a := &ACTIONS[it.action]
		if a.pick_folder {
			// the picker is a modal loop: not inside this key/click handler
			palette.pick_for = it.action + 1
			delete(palette.pick_menu)
			palette.pick_menu = "" // the palette's own: no menu toast
			if core.platform.run_later != nil do core.platform.run_later(palette_run_deferred)
			return
		}
		run_action(a)
	case .Tab:
		ui_do(core.Focus_Tab{it.id})
	case .Session:
		if it.session != "" do ui_do(core.Open_Session_Cmd{it.project, it.session})
		else do ui_do(core.Focus_Session{session = it.id, reopen = true})
	case .Project:
		ui_do(core.Select_Project{it.id})
	case .File:
		ui_do(core.Open_File{path = it.path})
	case .App:
		cs := core.cur()
		if cs == nil do return
		// path: a command line; argv (detail's entry): an apps.json app
		for e in core.app_entries(cs.cwd) do if e.name == it.title && it.path == "" {
			ui_do(core.New_App_Tab{session = cs.id, argv = e.argv, cwd = e.cwd, title = e.name})
			return
		}
		if it.path != "" do ui_do(core.New_App_Tab{session = cs.id, command = it.path})
	case .Page:
		if port, path, ok := core.machine_page_spec(it.path); ok do ui_do_menu(core.Machine_Open_Page{no = it.id, port = port, path = path}, "Open web page") // a failure shows (a later one: machine_page.odin)
	case .Flags:
		flags_run(it) // ui_flags.odin
	case .Folder:
		ui_do_checked(core.Add_Project{cwd = it.path, machine = it.id}, "Add folder") // a refusal, now or from there, is a toast (machine_route.odin)
	case .Machine:
		// the same commands as the sidebar's: Remove asks first, Connect is the row's button
		if palette.machine_pick == .Remove do ui_do_menu(core.Machine_Remove{no = it.id}, "Remove")
		else do machine_run_action(it.id)
	case .Mod_Action:
		// Security invariant: NEVER execute an arbitrary core command under .UI authority;
		// ALWAYS dispatch mod.action{mod_id, action_id} so the mod acts under its own .Mod token.
		ui_do_checked(core.Mod_Action{mod_id = it.mod_id, action_id = it.action_id}, it.title)
	case .Problem:
		investigate_start(it.session)
	case .Symbol:
		e := active_editor()
		if e != nil && it.line > 0 && (it.id == 0 || e.tab_id == it.id) && (it.path == "" || e.path == it.path) {
			ed_goto(e, it.line, 1)
		}
	}
}

palette_remember :: proc(key: string) {
	for k, i in palette.recent do if k == key {
		delete(k)
		ordered_remove(&palette.recent, i)
		break
	}
	inject_at(&palette.recent, 0, strings.clone(key))
	if len(palette.recent) > PALETTE_RECENT_MAX {
		delete(palette.recent[len(palette.recent) - 1])
		pop(&palette.recent)
	}
}

// The folder picker of an action like "Add project…", run outside every
// input handler and frame: it is a modal loop, and sokol keeps calling
// frame() inside it (the display link runs in the modal run loop mode).
// platform.run_later schedules it on the main queue; tests call it directly.
palette_run_deferred :: proc() {
	if palette.pick_for == 0 do return
	a := &ACTIONS[palette.pick_for - 1]
	palette.pick_for = 0
	menu := palette.pick_menu
	palette.pick_menu = ""
	defer delete(menu)
	if win_os.pick_folder == nil do return
	action_folder = strings.clone(win_os.pick_folder()) // heap: frames ran during the modal loop
	defer {
		delete(action_folder)
		action_folder = ""
	}
	if action_folder != "" do run_action(a, menu)
}

// menu: the context menu row's label that ran it (its outcome is shown, menu_result).
run_action :: proc(a: ^Action, menu := "") {
	cmd, ok := a.make()
	if !ok {
		// a menu row that cannot run now: say so (the palette and menu bar grey these instead)
		if menu != "" do toast_show(fmt.tprintf("%s: not available now", strings.trim_suffix(menu, "…")), err = true)
		return
	}
	if of, is := cmd.(core.Open_File); is && settings_page_shown() {
		settings_open_file(of.path, of.line) // behind the page, as its own Open file (the palette's Edit … settings)
		return
	}
	// Read the result toast before the command changes what it reads.
	done := ""
	if a.done != nil do done = strings.clone(a.done(), context.temp_allocator)
	else if a.checked != nil && a.toggle_name != "" do done = turns(a.toggle_name, a.checked())
	if a.prepare != nil do a.prepare()
	if a.ui != nil {
		a.ui()
		return
	}
	label := menu != "" ? menu : action_label(a)
	if label == "" do label = a.id
	if done != "" {
		ui_do_checked(cmd, label, done)
	} else if menu != "" {
		ui_do_menu(cmd, menu)
	} else {
		// Focus changes and Save_File handle their own feedback (Save_File renders errors inline
		// in e.notice and clears them on save; a 4s global toast would linger after re-saving).
		#partial switch _ in cmd {
		case core.Set_Focus, core.Save_File:
			ui_do(cmd)
		case:
			ui_do_checked(cmd, label)
		}
	}
}

// Page mode: "PORT[/path]" opens on the machine asked for (the sidebar's Open web page…), else on
// each online machine; nothing until the query is a port.
page_palette_results :: proc(query: string) -> []Palette_Item {
	out := make([dynamic]Palette_Item, context.temp_allocator)
	port, path, ok := core.machine_page_spec(query)
	if !ok do return out[:]
	for m in state.machines {
		if m.status != .Online || (palette.page_for != 0 && m.no != palette.page_for) do continue
		shown := path == "" ? "/" : path
		append(&out, Palette_Item{kind = .Page, key = fmt.tprintf("page:%d", m.no), title = fmt.tprintf("Open %s's 127.0.0.1:%d%s in a browser tab", m.name, port, shown), path = strings.clone(strings.trim_space(query), context.temp_allocator), id = m.no, order = len(out)})
	}
	return out[:]
}

// Page mode for machine no (0 = any online one): the palette asks for its port.
palette_open_pages :: proc(no: u64) {
	palette_reset()
	palette.pages, palette.page_for = true, no
	palette.was_open = true
}

// Folder mode for machine no (the sidebar's Add folder on <machine>…): the palette asks for a path
// there (typed: no file browser of another machine); its core checks that it is a folder.
palette_open_folders :: proc(no: u64) {
	palette_reset()
	palette.folder_for = no
	palette.was_open = true
}

// Folder mode: one row, "Add <path> on <machine>", once the query is a full path (/… or ~/…).
folder_palette_results :: proc(query: string) -> []Palette_Item {
	out := make([dynamic]Palette_Item, context.temp_allocator)
	q := strings.trim_space(query)
	if !core.hub_folder_form(q) do return out[:]
	for m in state.machines do if m.no == palette.folder_for && m.hub_add_project {
		append(&out, Palette_Item{kind = .Folder, key = fmt.tprintf("folder:%d", m.no), title = fmt.tprintf("Add %s on %s", q, m.name), path = strings.clone(q, context.temp_allocator), id = m.no})
	}
	return out[:]
}

// Machine mode ("Remove a machine…", "Connect to a machine"): the machines it applies to, matching
// the query (their name or target).
machine_palette_results :: proc(query: string) -> []Palette_Item {
	out := make([dynamic]Palette_Item, context.temp_allocator)
	for m in state.machines {
		if palette.machine_pick == .Connect && !machine_connectable(m) do continue
		label, why, _ := core.machine_status_text(m)
		detail := why != "" ? why : label
		if query != "" {
			_, _, a := core.fuzzy_score(query, m.name)
			_, _, b := core.fuzzy_score(query, m.target)
			if !a && !b do continue
		}
		title := palette.machine_pick == .Remove ? fmt.tprintf("Remove %s…", m.name) : fmt.tprintf("%s %s", core.machine_action_label(m), m.name)
		append(&out, Palette_Item{kind = .Machine, key = fmt.tprintf("machine:%d", m.no), title = title, detail = detail, id = m.no, order = len(out)})
	}
	return out[:]
}

// What "Connect to a machine" lists: a machine whose button connects (Connect, Take back, Log in…,
// Try again).
machine_connectable :: proc(m: core.Machine_View) -> bool {
	switch core.machine_action_label(m) {
	case "Connect", "Take back", "Log in…", "Try again": return true
	}
	return false
}

// Machine mode: the palette asks which machine.
palette_open_machines :: proc(pick: Machine_Pick) {
	palette_reset()
	palette.machine_pick = pick
	palette.was_open = true
}

// ---- Atlas problem picker & on-demand investigation ----
Palette_Problem_Row :: struct { id, title, detail: string }
Investigate_UI :: struct {
	mu: sync.Mutex,
	list_req, run_req: u64,
	list_loading, calling, done_ready, done_ok: bool,
	list_err, done_data, done_err: string,
	list_rows: [dynamic]Palette_Problem_Row,
	early: [dynamic]core.Finished_Event,
}
investigate_ui: Investigate_UI

palette_clean_problem_title :: proc(raw: string, allocator := context.temp_allocator) -> string {
	s, _ := strings.replace_all(raw, core.MEMORY_FENCE_START, "", context.temp_allocator)
	s, _ = strings.replace_all(s, core.MEMORY_FENCE_END, "", context.temp_allocator)
	return core.mod_sanitize_single_line(core.tc_strip_ansi(s), 120, allocator)
}

@(private = "file")
investigate_apply_locked :: proc(is_list: bool, res: core.Result) {
	h := runtime.heap_allocator()
	if !is_list {
		delete(investigate_ui.done_data, h); delete(investigate_ui.done_err, h)
		investigate_ui.done_ok, investigate_ui.done_data, investigate_ui.done_err, investigate_ui.done_ready = res.ok, strings.clone(res.data, h), strings.clone(res.error, h), true
		return
	}
	investigate_ui.list_loading = false
	for row in investigate_ui.list_rows { delete(row.id, h); delete(row.title, h); delete(row.detail, h) }
	clear(&investigate_ui.list_rows); delete(investigate_ui.list_err, h); investigate_ui.list_err = ""
	if !res.ok { investigate_ui.list_err = strings.clone(res.error != "" ? res.error : "could not load problems", h); return }
	Resp :: struct { problems: []struct { id, detector, title, trend: string, count, sessions: int } }
	parsed: Resp
	if jg.unmarshal_string(res.data, &parsed, .JSON, context.temp_allocator) != nil { investigate_ui.list_err = strings.clone("could not read problem list", h); return }
	if investigate_ui.list_rows.allocator.procedure == nil do investigate_ui.list_rows.allocator = h
	for p in parsed.problems {
		if p.id == "" do continue
		t := palette_clean_problem_title(p.title, h); if t == "" do t = strings.clone(p.id, h)
		det := fmt.aprintf("%s · %d× / %d sess · %s", core.mod_sanitize_single_line(p.detector, 40), p.count, p.sessions, core.mod_sanitize_single_line(p.trend, 16), allocator = h)
		append(&investigate_ui.list_rows, Palette_Problem_Row{strings.clone(p.id, h), t, det})
	}
}

@(private = "package")
investigate_drain_early_locked :: proc() {
	for e in investigate_ui.early {
		if investigate_ui.list_req != 0 && e.request_id == investigate_ui.list_req {
			investigate_ui.list_req = 0; investigate_apply_locked(true, e.result); app.redraw = true
		} else if investigate_ui.run_req != 0 && e.request_id == investigate_ui.run_req {
			investigate_ui.run_req = 0; investigate_apply_locked(false, e.result); app.redraw = true
		}
		core.result_free(e.result)
	}
	clear(&investigate_ui.early)
}

@(private = "file")
investigate_send :: proc(cmd: core.Command, is_list: bool) -> core.Result {
	sync.lock(&investigate_ui.mu)
	if is_list { investigate_apply_locked(true, core.Result{ok = true, data = `{"problems":[]}`}); investigate_ui.list_loading = true; investigate_ui.list_req = 0 }
	investigate_drain_early_locked()
	investigate_ui.calling = true
	sync.unlock(&investigate_ui.mu)
	r, req_id := ui_send_user_cmd(cmd, PANEL_ACTION_WAIT)
	sync.lock(&investigate_ui.mu)
	investigate_ui.calling = false
	if !r.ok || !r.pending {
		if is_list || r.ok do investigate_apply_locked(is_list, r)
	} else {
		slot := is_list ? &investigate_ui.list_req : &investigate_ui.run_req
		slot^ = req_id
	}
	investigate_drain_early_locked()
	sync.unlock(&investigate_ui.mu)
	return r
}

palette_open_problems :: proc() {
	palette_reset(); palette.problems = true; palette.was_open = true
	if r := investigate_send(core.Atlas_Problems{limit = 25}, true); !r.ok do toast_show(r.error != "" ? r.error : "could not load problems", err = true)
}

investigate_start :: proc(problem_id: string) {
	if r := investigate_send(core.Atlas_Investigate{problem_id = problem_id}, false); !r.ok do toast_show(r.error != "" ? r.error : "could not start investigation", err = true)
	else if r.pending do toast_show("Investigating problem…")
}

problem_palette_empty_state :: proc() -> (string, string) {
	sync.lock(&investigate_ui.mu); defer sync.unlock(&investigate_ui.mu)
	if investigate_ui.list_loading do return "Loading problems…", "Scanning the last 14 days"
	if investigate_ui.list_err != "" do return "Could not load problems", strings.clone(investigate_ui.list_err, context.temp_allocator)
	if len(investigate_ui.list_rows) > 0 do return "No matches", "Try fewer letters"
	return "No open problems", "Nothing to investigate in the last 14 days"
}

problem_palette_results :: proc(query: string) -> []Palette_Item {
	out := make([dynamic]Palette_Item, context.temp_allocator)
	sync.lock(&investigate_ui.mu); defer sync.unlock(&investigate_ui.mu)
	for row in investigate_ui.list_rows {
		score, mask := 0, u64(0)
		if query != "" {
			s1, m1, a := core.fuzzy_score(query, row.title); s2, _, b := core.fuzzy_score(query, row.detail)
			if !a && !b do continue
			score, mask = a ? s1 : s2, a ? m1 : 0
		}
		append(&out, Palette_Item{kind = .Problem, key = fmt.tprintf("problem:%s", row.id), title = strings.clone(row.title, context.temp_allocator), detail = strings.clone(row.detail, context.temp_allocator), session = strings.clone(row.id, context.temp_allocator), score = score, matched = mask, order = len(out)})
	}
	if query != "" {
		for i in 1 ..< len(out) {
			x := out[i]
			j := i
			for j > 0 && (x.score > out[j - 1].score || (x.score == out[j - 1].score && x.order < out[j - 1].order)) {
				out[j] = out[j - 1]
				j -= 1
			}
			out[j] = x
		}
	}
	return out[:]
}

investigate_on_event :: proc(ev: core.Event) {
	f, ok := ev.(core.Finished_Event); if !ok do return
	sync.lock(&investigate_ui.mu); defer sync.unlock(&investigate_ui.mu)
	if investigate_ui.list_req != 0 && f.request_id == investigate_ui.list_req {
		investigate_ui.list_req = 0; investigate_apply_locked(true, f.result); app.redraw = true; return
	}
	if investigate_ui.run_req != 0 && f.request_id == investigate_ui.run_req {
		investigate_ui.run_req = 0; investigate_apply_locked(false, f.result); app.redraw = true; return
	}
	if investigate_ui.calling && len(investigate_ui.early) < 8 {
		if investigate_ui.early.allocator.procedure == nil do investigate_ui.early.allocator = runtime.heap_allocator()
		append(&investigate_ui.early, core.Finished_Event{request_id = f.request_id, result = core.result_clone(f.result, runtime.heap_allocator()), private = f.private})
	}
}

investigate_tick :: proc() -> bool {
	h := runtime.heap_allocator()
	sync.lock(&investigate_ui.mu)
	if !investigate_ui.done_ready { sync.unlock(&investigate_ui.mu); return false }
	ok, data, err := investigate_ui.done_ok, investigate_ui.done_data, investigate_ui.done_err
	investigate_ui.done_ready, investigate_ui.done_data, investigate_ui.done_err = false, "", ""
	sync.unlock(&investigate_ui.mu)
	defer { delete(data, h); delete(err, h) }
	if !ok { toast_show(err != "" ? err : "Investigation failed", err = true); return true }
	verdict, tokens := core.json_path(data, "finding.verdict"), core.json_path(data, "tokens")
	if fmd := core.json_path(data, "finding_md_path"); fmd != "" && fmd[0] == '/' {
		if r := ui_run(core.Markdown_Open{path = fmd}); !r.ok {
			toast_show(fmt.tprintf("Investigation (%s · %s tokens) — could not open finding.md: %s", verdict, tokens, r.error != "" ? r.error : "open failed"), err = true)
			return true
		}
	}
	toast_show(fmt.tprintf("Investigation (%s · %s tokens)", verdict, tokens))
	return true
}
