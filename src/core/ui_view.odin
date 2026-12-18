package core

// deck.view projections (docs/programmable-ide/W01-ARCHITECTURE.md DR-09, §3.2): what a Lua UI
// component's select(view) reads, one selector at a time, computed from State by these pure
// procs for both UI hosts: the window's local VM (over its replica) and the core's headless
// deckhand-ui-host (ui_supervisor.odin sends them as view.full / view.delta). One set of
// procs, so both hosts see equal JSON for equal State.
//
// Each selector is a whitelist: only the fields named here, never State's encoding, so a field
// added to State is never projected by accident. Never in a projection (the redaction rules of
// state_sections for a hub or a browser, state_wire.odin): confirmation tokens, a pending
// confirmation's command or key, the harness default flags (harness_flags.odin: they may hold a
// secret), account hashes and homes, run folders, raw buffers, terminal output. For a browser
// or a hub (scope.web / scope.hub) paths are left out too (cwd, folders). Setup's account
// rows expose only non-path, non-email labels, default and removal flags for the existing
// rename/remove actions; no account directory, provider name or sign-in details. Nothing a terminal
// printing changes is in one (output_recent, has_term, bridge_at, status_since, prog, live), so
// terminal output re-renders no component. One read beyond State: files.entries, the window's own
// scope only (never a browser's or a hub's), lists the project's files (fs_project_files, cached
// until something under the folder changes).
//
// Numbers stay within ±(2^53 - 1) (times are Unix seconds): a JS client reads them exactly and
// the hosts canonicalize the JSON (uiir.canonical_json).

import "base:runtime"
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
import "../uiir"

Ui_View_Scope :: struct {
	cache: ^Ui_View_Cache, // optional, per host; nil is the uncached reference
	timed: bool, // only the timed call of a unit benchmark skips the uncached twin
	library: ^Ui_Library, // worker-owned snapshot, immutable once ready
	web:      bool, // a browser's view: no absolute paths
	hub:      bool, // another machine's core viewing this one: no paths
	profile:  string, // "desktop" | "compact"
	width:    int, // logical points after text scaling
	platform: string, // "macos" | "linux" | "web"
	usage_as_of: i64, // window snapshot time for ages and expired windows; not a clock subscription
}

Ui_Outline_Symbol :: struct {name, kind: string, line, end_line, depth: int}
Ui_Search_Match :: struct {path, text: string, line: int}

UI_VIEW_SELECTORS := [?]string {
	"workspaces", "sessions", "agents", "tabs", "panes", "files", "docs", "jobs", "atlas", "settings", "status", "desk",
	"usage", "tools", "mods", "notifications", "attention", "client", "actions", "navigation", "library", "services",
}

// One per host. Never retain State strings: a replica can replace them between frames.
// The cached text is borrowed until that selector changes or the host closes.
Ui_View_Cache :: struct {
	sessions, history, workspaces, panes, agents, navigation, notifications, tools: Ui_View_Entry,
}

Ui_View_Entry :: struct {
	stamp, hash: u64,
	text: string,
}

ui_view_cache_free :: proc(c: ^Ui_View_Cache) {
	for e in ([]^Ui_View_Entry{&c.sessions, &c.history, &c.workspaces, &c.panes, &c.agents, &c.navigation, &c.notifications, &c.tools}) do delete(e.text, runtime.heap_allocator())
	c^ = {}
}

@(private = "file")
uv_store :: proc(e: ^Ui_View_Entry, stamp: u64, text: string) {
	delete(e.text, runtime.heap_allocator())
	e^ = {stamp, ui_view_hash(text), strings.clone(text, runtime.heap_allocator())}
}

// Hash fields separately (and lists with their lengths), not concatenated text or
// raw structs containing addresses. Use the same FNV convention as the delivery hashes.
@(private = "file")
uv_mix :: proc(h: ^u64, values: ..u64) {
	for v in values do h^ = (h^ ~ v) * 0x100000001b3
}

@(private = "file")
uv_mix_list :: proc(h: ^u64, list: []string) {
	uv_mix(h, u64(len(list)))
	for v in list do uv_mix(h, ui_view_hash(v))
}

// Saved history is the costly part of sessions (including title redaction). Changing
// the active tab must not redo it. Inputs: grouping, ids excluded because they are
// open, pin/hide order, the two listings, disk supplements and saved harness records.
@(private = "file")
uv_history_stamp :: proc(s: ^State, seed: u64) -> u64 {
	h := seed
	if len(s.sessions) + len(s.claude_disk) > 0 do uv_mix(&h, s.selected_project)
	for &p in s.projects do if p.machine == 0 && !p.missing do uv_mix(&h, p.id, u64(p.group), ui_view_hash(p.cwd))
	uv_mix_list(&h, s.sidebar.pinned_sessions[:])
	uv_mix_list(&h, s.sidebar.hidden_sessions[:])
	for &o in s.open_sessions {
		if o.pi_session_id != "" do uv_mix(&h, ui_view_hash(o.pi_session_id))
		for &t in o.tabs do if ct, ok := t.kind.(Claude_Tab); ok && ct.session_id != "" do uv_mix(&h, ui_view_hash(ct.session_id))
	}
	for list in ([][]Session{s.sessions[:], s.chats[:]}) {
		uv_mix(&h, u64(len(list)))
		for &x in list do uv_mix(&h, ui_view_hash(x.id), ui_view_hash(x.title), ui_view_hash(x.untitled), ui_view_hash(x.path), ui_view_hash(x.when_), u64(x.harness), u64(session_harness(x)), u64(x.gone), u64(time.to_unix_seconds(x.modified)))
	}
	for list in ([][]Claude_Disk{s.claude_disk[:], s.claude_disk_chats[:]}) {
		uv_mix(&h, u64(len(list)))
		for &d in list do uv_mix(&h, u64(d.listed), ui_view_hash(d.id), ui_view_hash(d.title), ui_view_hash(d.path), u64(d.harness), u64(d.gone), u64(time.to_unix_seconds(d.modified)))
	}
	for &r in s.claude_history do uv_mix(&h, ui_view_hash(r.project), ui_view_hash(r.id), ui_view_hash(r.title), ui_view_hash(r.transcript), u64(r.used), u64(r.harness))
	return h
}

// Only opt in when all inputs are known. In particular, tabs, settings, attention,
// the live explorer and control-plane views also consult independently moving stores.
@(private = "file")
uv_inputs :: proc(s: ^State, selector: string, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, current: u64) -> (entry: ^Ui_View_Entry, stamp, history: u64) {
	c := scope.cache
	if c == nil do return
	h := u64(0xcbf29ce484222325)
	uv_mix(&h, u64(scope.web), u64(scope.hub), u64(s == &state))
	switch selector {
	case "tools":
		// Browser project handles recheck the live filesystem and grants.
		if cp.tools_generation == 0 || (scope.web && !scope.hub && cp.has_project) do return
		uv_mix(&h, cp.tools_generation, cp.undo_change, ui_view_hash(cp.undo_area))
		for &a in s.mod_actions do uv_mix(&h, ui_view_hash(a.mod_id), ui_view_hash(a.action_id), ui_view_hash(a.title), ui_view_hash(a.subtitle))
		for &d in s.docs do uv_mix(&h, u64(d.id), ui_view_hash(d.path), u64(d.dirty))
		for &p in s.projects do uv_mix(&h, p.id, u64(p.group), ui_view_hash(p.cwd), ui_view_hash(p.label), ui_view_hash(p.name), u64(p.missing))
		return &c.tools, h, 0
	case "navigation":
		uv_mix(&h, ui_view_hash(s.focus_widget), u64(s.layout.left_tab), u64(s.layout.left_open), u64(s.home_open), ui_view_hash(s.page_detail.page), ui_view_hash(s.page_detail.id))
		return &c.navigation, h, 0
	case "notifications":
		for &n in s.notices.items {
			uv_mix(&h, n.id, u64(n.kind), ui_view_hash(n.title), ui_view_hash(n.place), u64(n.read), n.session, n.tab_id, ui_view_hash(n.job_id), n.machine, u64(time.to_unix_seconds(n.at)))
			if n.code != "" do uv_mix(&h, ui_view_hash(n.code), n.project_id, ui_view_hash(n.harness))
		}
		uv_mix(&h, u64(s.live.web.listening), u64(len(s.live.web.devices)))
		for &d in s.live.web.devices do uv_mix(&h, u64(d.linked), ui_view_hash(d.name))
		return &c.notifications, h, 0
	case "workspaces":
		// The picker also reads sidebar rankings; folder handles, machines and
		// docks have their own lifetimes. Only memoize the plain project list.
		if len(s.files.recent_folders) + len(s.machines) + len(s.dry_docks) + len(s.dock_recipes) > 0 || ui_focus_widget(s.focus_widget) == "picker" do return
		host := s.live.machine
		if host == "" && s == &state && !scope.hub do host = machine_here_name(cached_only = true)
		uv_mix(&h, s.selected_project, u64(s.settings.remote_machines), u64(s.layout.left_tab == .Docks), ui_view_hash(host), u64(s.sidebar.sort[.Projects]))
		uv_mix_list(&h, s.sidebar.pinned_projects[:])
		uv_mix_list(&h, s.sidebar.hidden_projects[:])
		uv_mix(&h, u64(s.settings.tidy_off))
		tidy := false
		for &p in s.projects {
			uv_mix(&h, p.id, u64(p.group), ui_view_hash(p.cwd), ui_view_hash(p.label), ui_view_hash(p.name), p.machine, u64(p.missing), u64(p.temp), u64(p.repo))
			tidy ||= p.missing || p.temp
		}
		// An open session protects its project from tidying and Forget missing.
		if tidy do for &o in s.open_sessions do if !o.home do uv_mix(&h, o.project_id)
		return &c.workspaces, h, 0
	case "panes":
		// Split previews also depend on the active session's tab distribution and room.
		uv_mix(&h, current, u64(transmute(u32)pane_centre.w), u64(transmute(u32)pane_centre.h), u64(transmute(u32)pane_centre.scale))
		for &o in s.open_sessions {
			if o.id == current do for &t in o.tabs do uv_mix(&h, t.pane)
			for tree in ([]^Pane_Tree{&o.session_tree, &o.ide}) {
				uv_mix(&h, o.id, u64(files_ad_hoc(&o)), tree.focused_pane, tree.zoomed_pane, o.active_tab, ui_view_hash(uv_tab_kind_of(&o, o.active_tab)), u64(tree.root), u64(len(tree.panes)), u64(len(tree.nodes)))
				for &p in tree.panes do uv_mix(&h, p.id, p.active, ui_view_hash(uv_tab_kind_of(&o, p.active)), u64(p.slot))
				for &n in tree.nodes do uv_mix(&h, u64(n.leaf), n.pane, n.id, u64(n.dir), u64(transmute(u32)n.ratio), u64(n.a), u64(n.b))
			}
		}
		return &c.panes, h, 0
	case "agents":
		// Side-channel panels, questions and grants can change independently.
		if len(cp.groups) + len(cp.grants) > 0 do return
		uv_mix_list(&h, cp.propose_only)
		uv_mix(&h, ui_view_hash(cp.grants_error))
		for &o in s.open_sessions do for &t in o.tabs {
			kind := tab_kind_name(t.kind)
			if kind != "pi" && kind != "claude" do continue
			if len(t.action_items) + len(t.panels) > 0 do return
			uv_mix(&h, o.id, t.id, ui_view_hash(kind), u64(t.agent), u64(t.status), u64(t.waiting), u64(t.question), u64(t.unseen), u64(len(t.blockers)), u64(tab_harness(t)), ui_view_hash(uv_tab_model(t)))
		}
		return &c.agents, h, 0
	case "sessions":
		history = uv_history_stamp(s, h)
		// In addition to history: focus, filters, open-row metadata, status and
		// rename eligibility. Re-evaluate derived status (not a State.version).
		if s.settings.remote_machines && len(s.machines) > 0 do return // live handoff targets
		x := &s.sidebar
		uv_mix(&h, history, current, s.home, u64(s.layout.left_tab), u64(s.home_open), u64(ui_focus_widget(s.focus_widget) == "atlas"), ui_view_hash(s.settings.agent_name))
		uv_mix(&h, u64(x.view), u64(x.sort[.Sessions]), u64(x.sort[.Chats]), u64(x.show_hidden), ui_view_hash(x.filter), u64(x.only_running), u64(x.only_waiting), u64(x.only_pinned))
		for &o in s.open_sessions {
			if files_ad_hoc(&o) do continue
			uv_mix(&h, o.id, o.project_id, ui_view_hash(o.title), u64(o.home), u64(o.missing), o.machine, u64(o.agent), u64(open_session_harness(&o)), o.active_tab, u64(len(o.tabs)))
			uv_mix(&h, ui_view_hash(o.pi_session_id), u64(o.shown_at), u64(comments_open_count(&o)), u64(session_quick_status(&o)), u64(o.origin_job != ""), ui_view_hash(o.cwd), u64(session_pi_tab(&o) != nil))
			for &t in o.tabs {
				v := tab_status_view(t)
				uv_mix(&h, u64(v.dot), u64(v.state), u64(t.waiting), u64(t.unseen), u64(t.question), u64(tab_open_action_items_count(t)), u64(t.agent), u64(t.status))
			}
		}
		return &c.sessions, h, history
	}
	return
}

// Exercise the uncached oracle automatically in unit binaries, never in app
// builds (including latency probes built with test hooks enabled).
when TEST_HOOKS && ODIN_TEST {
	@(thread_local)
	ui_view_checked_hits: int

	@(private = "file")
	ui_view_cache_check :: proc(s: ^State, selector: string, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, entry: ^Ui_View_Entry) {
		if scope.timed do return
		ref := scope
		ref.cache = nil
		if selector == "history" {
			rows := strings.builder_make(context.temp_allocator)
			uv_history(&rows, s, !scope.web && !scope.hub, scope.web && !scope.hub)
			assert(strings.to_string(rows) == entry.text, "stale session history")
		} else {
			text, hash := ui_view_json(s, selector, ref, cp)
			assert(text == entry.text && hash == entry.hash, fmt.tprintf("stale %s view", selector))
		}
		ui_view_checked_hits += 1
	}
}

// The selector's JSON and its hash (fnv1a64 of the text); "" and 0 for an unknown selector.
// cp: the control plane's stores (ui_control_plane.odin; nil: their lists are empty). Temp allocator.
ui_view_json :: proc(s: ^State, selector: string, scope: Ui_View_Scope, cp: ^Ui_Control_Plane = nil) -> (text: string, hash: u64) {
	cp := cp
	none: Ui_Control_Plane
	if cp == nil do cp = &none
	b := strings.builder_make(context.temp_allocator)
	paths := !scope.web && !scope.hub
	// A remote device sees the same focus as if this Mac's local IDE
	// session were absent. Keep its tab and session IDs out of commands too.
	current := s.current_session
	if !paths && current != 0 && (selector == "sessions" || selector == "tabs" || selector == "status" || selector == "desk" || selector == "actions") && files_workspace(s) != "" do current = 0
	entry, stamp, history := uv_inputs(s, selector, scope, cp, current)
	if entry != nil && entry.hash != 0 && entry.stamp == stamp {
		when TEST_HOOKS && ODIN_TEST do ui_view_cache_check(s, selector, scope, cp, entry)
		return entry.text, entry.hash
	}
	switch selector {
	case "actions":
		if scope.web && !scope.hub && (ui_focus_widget(s.focus_widget) == "palette" || settings_focus(s.focus_widget) || s.focus_widget == "shortcuts") {
			ui_palette_actions(&b, s, current, len(cp.outline) > 0)
		} else do strings.write_string(&b, `{"items":[]}`)
	case "library":
		if scope.library != nil && !scope.hub && (ui_library_wanted(s) || ui_focus_widget(s.focus_widget) == "picker" || ui_focus_widget(s.focus_widget) == "palette") {
			if x := scope.library.ready; x != nil && x.web == scope.web do return library_json(scope.library, s)
			if scope.library.worker != nil do return `{"loading":true}`, ui_view_hash(`{"loading":true}`)
		}
		return "{}", ui_view_hash("{}")
	case "navigation":
		focus := ui_focus_widget(s.focus_widget)
		uv_s(&b, `{"focus_widget":`, focus)
		if focus != s.focus_widget do uv_s(&b, `,"focus_target":`, s.focus_widget[len(focus)+1:])
		uv_s(&b, `,"left_tab":`, enum_wire_name(s.layout.left_tab))
		uv_b(&b, `,"left_open":`, s.layout.left_open)
		uv_b(&b, `,"home_open":`, s.home_open)
		// the Mods page's details drawer (mod_open.odin)
		if s.page_detail.page != "" {
			uv_s(&b, `,"page_detail":{"page":`, s.page_detail.page)
			uv_s(&b, `,"id":`, s.page_detail.id)
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, '}')
	case "workspaces":
		uv_u(&b, `{"selected":`, s.selected_project)
		uv_b(&b, `,"machines_enabled":`, s.settings.remote_machines)
		if s.layout.left_tab == .Docks do uv_b(&b, `,"docks_active":`, true)
		if !scope.hub {
			// The browser can display the host's name, never its folder paths.
			host := s.live.machine
			if host == "" && s == &state do host = machine_here_name(cached_only = true)
			uv_s(&b, `,"host":`, host)
			uv_b(&b, `,"open_folder":`, caller_may({kind = .UI, web = scope.web}, Open_Workspace{}))
			// The sidebar subscribes to workspaces, not per-tab focus changes.
			strings.write_string(&b, `,"allowed":{`)
			uv_machine_allowed(&b, scope)
			if scope.web do for id in ([]string{"reveal", "session_info", "copy_path"}) {
				fmt.sbprintf(&b, `,"%s":%v`, id, web_may_run(id, command_spec(id).who))
			}
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, `,"recent_folders":[`)
		if !scope.hub do for path, i in s.files.recent_folders {
			if i > 0 do strings.write_byte(&b, ',')
			uv_s(&b, `{"id":`, ui_web_root_id(path))
			uv_s(&b, `,"label":`, uv_base(path))
			if list_index(s.files.missing_folders[:], path) >= 0 do uv_b(&b, `,"missing":`, true)
			if paths do uv_s(&b, `,"path":`, path)
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, ']')
		uv_s(&b, `,"sort":`, enum_wire_name(s.sidebar.sort[.Projects]))
		// The library is flat, but shares the core's project order, pins and visibility rules.
		// Retained missing projects only contribute to the library cleanup action.
		ranks: map[u64]int
		if s == &state && ui_focus_widget(s.focus_widget) == "picker" {
			ranks = make(map[u64]int, context.temp_allocator)
			for row, i in sidebar_projects(all = true, filtered = false) do if row.project != nil do ranks[row.project.id] = i + 1
		}
		strings.write_string(&b, `,"items":[`)
		bases := uv_project_bases(s)
		can_launch := !scope.hub && caller_may({kind = .UI, web = scope.web}, New_Chat{}) && s.settings.remote_machines && len(s.machines) > 0
		first_project, missing_local := true, false
		for &p in s.projects {
			if p.missing {
				missing_local ||= project_forget_candidate(s, p)
				continue
			}
			if !first_project do strings.write_byte(&b, ',')
			first_project = false
			uv_u(&b, `{"id":`, p.id)
			if p.group == .Chats do uv_s(&b, `,"group":`, "chats")
			uv_s(&b, `,"label":`, uv_project_label(&p, bases, paths))
			uv_s(&b, `,"name":`, p.name)
			uv_u(&b, `,"machine":`, p.machine)
			uv_b(&b, `,"missing":`, p.missing)
			uv_b(&b, `,"repo":`, p.repo)
			uv_pin(&b, s.sidebar.pinned_projects[:], p.cwd)
			if can_launch && p.machine != 0 do for &m in s.machines do if m.no == p.machine && m.status == .Online {
				// Picker placements bind the packed id to this core run and folder.
				uv_s(&b, `,"launch_revision":`, machine_launch_revision(m.core_run, p.cwd))
			}
			if can_launch && p.machine == 0 && p.group == .Projects {
				uv_machine_targets(&b, s, &p)
			}
			reason := project_hide_reason(p, s)
			uv_b(&b, `,"hidden":`, reason == .User)
			if reason == .Temp do uv_b(&b, `,"tidied":`, true)
			if ranks != nil && p.machine == 0 && p.group == .Projects do uv_u(&b, `,"rank":`, u64(ranks[p.id]))
			if paths do uv_s(&b, `,"cwd":`, p.cwd)
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, ']')
		if missing_local && !scope.hub && caller_may({kind = .UI, web = scope.web}, Projects_Forget_Missing{}) do uv_b(&b, `,"can_forget_missing":`, true)
		// Machine actions use the same install/update state as Settings. Ssh targets stay in the
		// settings view only (the palette matches them from there), never in workspaces.
		strings.write_string(&b, `,"machines":[`)
		for &m, i in s.machines {
			if i > 0 do strings.write_byte(&b, ',')
			uv_u(&b, `{"no":`, m.no)
			uv_s(&b, `,"name":`, m.name)
			uv_s(&b, `,"status":`, enum_wire_name(m.status))
			uv_s(&b, `,"os":`, m.os)
			uv_b(&b, `,"hub_add_project":`, m.hub_add_project)
			uv_s(&b, `,"action":`, machine_action_label(m))
			label, _, _ := machine_status_text(m)
			uv_s(&b, `,"label":`, label)
			pi, claude, codex := machine_view_harnesses(&m)
			fmt.sbprintf(&b, `,"harnesses":{{"pi":%v,"claude":%v,"codex":%v}}`, pi, claude, codex)
			strings.write_byte(&b, '}')
		}
		// Dry Docks (dry_dock.odin): project is the dock's folder's project here (0: none yet), so
		// reopening one is selecting it; live_write marks a worktree or symlink
		strings.write_string(&b, `],"docks":[`)
		for &d, i in s.dry_docks {
			if i > 0 do strings.write_byte(&b, ',')
			project: u64
			for &p in s.projects do if p.machine == 0 && p.cwd == d.root_dir do project = p.id
			uv_s(&b, `{"id":`, d.id)
			uv_s(&b, `,"name":`, d.name)
			uv_u(&b, `,"workspace":`, d.workspace_id)
			uv_u(&b, `,"project":`, project)
			uv_s(&b, `,"recipe":`, d.recipe_id)
			uv_u(&b, `,"created_at":`, u64(max(d.created_at, 0)))
			uv_u(&b, `,"last_opened_at":`, u64(max(d.last_opened_at, 0)))
			if paths do uv_s(&b, `,"root":`, d.root_dir)
			strings.write_string(&b, `,"resources":[`)
			for &r, j in d.resources {
				if j > 0 do strings.write_byte(&b, ',')
				uv_s(&b, `{"alias":`, r.alias)
				uv_s(&b, `,"method":`, r.method)
				uv_s(&b, `,"branch":`, r.branch)
				uv_b(&b, `,"live_write":`, r.live_write_warning != "")
				uv_s(&b, `,"live_write_warning":`, r.live_write_warning)
				if paths {
					uv_s(&b, `,"source":`, r.source_path)
					uv_s(&b, `,"mount":`, r.mount_path)
				}
				strings.write_byte(&b, '}')
			}
			strings.write_string(&b, "]}")
		}
		strings.write_string(&b, `],"dock_recipes":[`)
		for &r, i in s.dock_recipes {
			if i > 0 do strings.write_byte(&b, ',')
			uv_s(&b, `{"id":`, r.id)
			uv_s(&b, `,"name":`, r.name)
			uv_s(&b, `,"description":`, r.description)
			uv_u(&b, `,"tools":`, u64(len(r.tool_overrides)))
			strings.write_string(&b, `,"resources":[`)
			for &x, j in r.resources {
				if j > 0 do strings.write_byte(&b, ',')
				uv_s(&b, `{"alias":`, x.alias)
				uv_s(&b, `,"method":`, x.method)
				uv_s(&b, `,"branch":`, x.branch)
				uv_b(&b, `,"live_write":`, dry_dock_live(x.method))
				if dry_dock_live(x.method) do uv_s(&b, `,"live_write_warning":`, dry_dock_live_warning(x.method))
				if paths do uv_s(&b, `,"source":`, x.source_path)
				strings.write_byte(&b, '}')
			}
			strings.write_string(&b, "]}")
		}
		strings.write_string(&b, "]}")
	case "sessions":
		uv_u(&b, `{"current":`, current)
		uv_u(&b, `,"home":`, s.home)
		tab := s.layout.left_tab
		if left_tab_is_global(tab) || (tab == .Sessions && (ui_focus_widget(s.focus_widget) == "atlas" || s.home_open)) {
			uv_b(&b, `,"global_view":`, true)
		}
		count: u64
		for &os in s.open_sessions do if !os.home && !files_ad_hoc(&os) do count += 1
		uv_u(&b, `,"count":`, count)
		// the Bridge's view and sort (W15: All / Needs you, the sort cycle, Show hidden)
		uv_s(&b, `,"view":`, enum_wire_name(s.sidebar.view))
		uv_s(&b, `,"sort":`, enum_wire_name(s.sidebar.sort[.Sessions]))
		uv_b(&b, `,"show_hidden":`, s.sidebar.show_hidden)
		uv_s(&b, `,"chat_sort":`, enum_wire_name(s.sidebar.sort[.Chats]))
		uv_s(&b, `,"filter":`, scope.hub ? "" : s.sidebar.filter)
		uv_b(&b, `,"only_running":`, !scope.hub && s.sidebar.only_running)
		uv_b(&b, `,"only_waiting":`, !scope.hub && s.sidebar.only_waiting)
		uv_b(&b, `,"only_pinned":`, !scope.hub && s.sidebar.only_pinned)
		uv_s(&b, `,"agent_name":`, s.settings.agent_name != "" ? s.settings.agent_name : AGENT_NAME_DEFAULT)
		strings.write_string(&b, `,"open":[`)
		first := true
		for &os in s.open_sessions {
			if files_ad_hoc(&os) do continue
			if !first do strings.write_byte(&b, ',')
			first = false
			uv_u(&b, `{"id":`, os.id)
			uv_u(&b, `,"project":`, os.project_id)
			title := os.title
			if os.agent == .Claude && os.machine == 0 && s == &state {
				title = uv_red(open_session_title(&os, false), paths)
				if rec, _ := claude_record(os.pi_session_id); rec != nil && !scope.hub do uv_b(&b, `,"transcript":`, rec.transcript != "")
			}
			uv_s(&b, `,"title":`, title)
			uv_b(&b, `,"home":`, os.home)
			uv_b(&b, `,"missing":`, os.missing)
			uv_u(&b, `,"machine":`, os.machine)
			uv_s(&b, `,"agent":`, enum_wire_name(os.agent))
			if os.agent == .Claude do uv_s(&b, `,"harness":`, enum_wire_name(open_session_harness(&os)))
			uv_u(&b, `,"active_tab":`, os.active_tab)
			uv_u(&b, `,"tabs":`, u64(len(os.tabs)))
			// the Bridge's row (W09 D02): pinned, recency and what needs the user, from its tabs
			waiting, unseen, question, errored, working, done := false, false, false, false, false, false
			for &t in os.tabs {
				v := tab_status_view(t)
				waiting ||= t.waiting || v.dot == .Waiting
				unseen ||= t.unseen
				question ||= t.question || v.dot == .Question || tab_open_action_items_count(t) > 0
				errored ||= t.agent == .Error || v.dot == .Error
				working ||= t.agent == .Working || v.dot == .Running
				done ||= v.state == .Done
			}
			uv_pin(&b, s.sidebar.pinned_sessions[:], os.pi_session_id)
			if os.agent == .Pi && !os.home && os.machine == 0 && os.pi_session_id != "" {
				pi := session_pi_tab(&os)
				uv_b(&b, `,"pi_rename":`, pi != nil && pi.status == .Running && pi.agent != .Unknown)
				if !scope.hub && caller_may({kind = .UI, web = scope.web}, Pi_Handoff{}) do uv_pi_handoff(&b, s, &os)
			}
			// the row's Pin / Hide (set_pinned, set_hidden by pi session id): an id, never a path
			uv_s(&b, `,"pi_session_id":`, os.pi_session_id)
			uv_b(&b, `,"hidden":`, os.pi_session_id != "" && uv_has(s.sidebar.hidden_sessions[:], os.pi_session_id))
			uv_u(&b, `,"shown_at":`, u64(max(os.shown_at, 0) / 1_000_000_000))
			if n := comments_open_count(&os); n > 0 do uv_u(&b, `,"comments":`, u64(n))
			uv_b(&b, `,"waiting":`, waiting)
			uv_b(&b, `,"unseen":`, unseen)
			uv_b(&b, `,"question":`, question)
			uv_b(&b, `,"error":`, errored)
			uv_b(&b, `,"working":`, working)
			uv_b(&b, `,"done":`, done)
			uv_s(&b, `,"quick":`, enum_wire_name(session_quick_status(&os)))
			uv_b(&b, `,"job":`, os.origin_job != "")
			if paths do uv_s(&b, `,"cwd":`, os.cwd)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, `],"listed":[`)
		for &x, i in s.sessions {
			if i > 0 do strings.write_byte(&b, ',')
			uv_s(&b, `{"id":`, uv_text(x.id, paths))
			uv_s(&b, `,"title":`, uv_text(x.title != "" ? x.title : x.untitled, paths))
			uv_s(&b, `,"when":`, x.when_)
			uv_s(&b, `,"harness":`, enum_wire_name(x.harness))
			uv_b(&b, `,"gone":`, x.gone)
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, ']')
		if scope.cache == nil {
			uv_history(&b, s, paths, scope.web && !scope.hub)
		} else {
			e := &scope.cache.history
			if e.hash == 0 || e.stamp != history {
				rows := strings.builder_make(context.temp_allocator)
				uv_history(&rows, s, paths, scope.web && !scope.hub)
				uv_store(e, history, strings.to_string(rows))
			} else {
				when TEST_HOOKS && ODIN_TEST do ui_view_cache_check(s, "history", scope, cp, e)
			}
			strings.write_string(&b, e.text)
		}
		strings.write_byte(&b, '}')
	case "agents":
		strings.write_string(&b, `{"items":[`)
		n := 0
		for &os in s.open_sessions do for &t in os.tabs {
			kind := tab_kind_name(t.kind)
			if kind != "pi" && kind != "claude" do continue
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			uv_u(&b, `{"session":`, os.id)
			uv_u(&b, `,"tab":`, t.id)
			uv_s(&b, `,"kind":`, kind)
			uv_s(&b, `,"state":`, enum_wire_name(t.agent))
			uv_s(&b, `,"status":`, enum_wire_name(t.status))
			uv_b(&b, `,"waiting":`, t.waiting)
			uv_b(&b, `,"question":`, t.question)
			uv_b(&b, `,"unseen":`, t.unseen)
			uv_u(&b, `,"blockers":`, u64(len(t.blockers)))
			uv_s(&b, `,"harness":`, enum_wire_name(tab_harness(t)))
			uv_s(&b, `,"model":`, uv_tab_model(t))
			uv_agent_side(&b, &t, paths)
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, ']')
		if !scope.hub do uv_access(&b, cp, paths) // this machine's grants: never another machine's view (grant_list)
		strings.write_byte(&b, '}')
	case "tabs":
		// Work-bar metadata, not part of status (every focus reader).
		uv_u(&b, `{"job_count":`, u64(len(s.jobs)))
		project, _ := ui_control_plane_focus(s)
		if !paths && ui_workspace_at_mac(s) do project = 0
		if project != 0 {
			sessions, jobs, tools: u64
			for &os in s.open_sessions do if !os.home && os.project_id == project && os.agent != .Files do sessions += 1
			for &job in cp.jobs do if job.owner_project == project do jobs += 1
			uv_u(&b, `,"project_sessions":`, sessions)
			uv_u(&b, `,"project_jobs":`, jobs)
			if cp.has_project && cp.project == project {
				for &tool in cp.tools do if tool.project.on do tools += 1
				uv_u(&b, `,"project_tools":`, tools)
			}
		}
		if paths && s == &state {
			if restart_bar_shows() do uv_pi_bar(&b, true)
			if reload_bar_shows() do uv_pi_bar(&b, false)
			for update in ([]bool{false, true}) do if claude_bar_shows(update) {
				msg, can := claude_reload_message(update)
				uv_s(&b, update ? `,"claude_update":{"message":` : `,"claude_reload":{"message":`, msg)
				uv_b(&b, `,"can":`, can)
				strings.write_string(&b, `,"files":[`)
				if !update do for path, i in s.reload.claude.changed {
					if i > 0 do strings.write_byte(&b, ',')
					json_quote(&b, path_tilde(path))
				}
				strings.write_string(&b, "]}")
			}
		}
		for &os in s.open_sessions do if os.id == current {
			title := os.title
			if os.agent == .Claude && os.machine == 0 && s == &state do title = uv_red(open_session_title(&os, false), paths)
			uv_s(&b, `,"session_title":`, title)
			uv_u(&b, `,"main_tab":`, session_main_tab(&os))
			uv_b(&b, `,"home":`, os.home)
			if t := session_focused_tab(&os, s); t != nil && os.machine == 0 && os.project_id == cp.project && !scope.hub && cp.applied != "" {
				uv_applied_tab(&b, t, cp, paths)
			}
			uv_u(&b, `,"pending_comments":`, u64(comments_open_count(&os)))
			if os.agent == .Files do uv_b(&b, `,"files_only":`, true)
			break
		}
		strings.write_string(&b, `,"items":[`)
		n := 0
		for &os in s.open_sessions do for &t in os.tabs {
			if !paths && files_ad_hoc(&os) do continue
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			uv_u(&b, `{"id":`, t.id)
			uv_u(&b, `,"session":`, os.id)
			uv_s(&b, `,"kind":`, tab_kind_name(t.kind))
			uv_s(&b, `,"set":`, ide_tab(&os, t.kind) ? "ide" : "session")
			uv_s(&b, `,"title":`, t.title)
			uv_s(&b, `,"status":`, enum_wire_name(t.status))
			uv_b(&b, `,"pinned":`, t.pinned)
			uv_u(&b, `,"pane":`, t.pane)
			uv_b(&b, `,"unseen":`, t.unseen)
			v := tab_status_view(t)
			uv_b(&b, `,"waiting":`, t.waiting || v.dot == .Waiting)
			uv_b(&b, `,"done":`, v.state == .Done)
			uv_u(&b, `,"machine":`, t.machine)
			// the tab strip (W09 D03): harness, agent state, dirty dot, preview, permission mode
			kind := tab_kind_name(t.kind)
			uv_s(&b, `,"harness":`, kind == "pi" || kind == "claude" ? enum_wire_name(tab_harness(t)) : "")
			uv_s(&b, `,"agent":`, enum_wire_name(t.agent))
			uv_b(&b, `,"question":`, t.question || v.dot == .Question || tab_open_action_items_count(t) > 0)
			uv_s(&b, `,"model":`, uv_tab_model(t))
			mode, preview, source, loading := "", false, false, false
			doc_path := ""
			#partial switch k in t.kind {
			case Claude_Tab:   mode = k.permission_mode
			case Editor_Tab:   preview, doc_path = k.preview, k.path
			case Markdown_Tab: source, doc_path = k.source, k.path
			case Browser_Tab:
				loading = k.loading
				// a mod's card opened it: the tab strip places Deckhand's own label (origin_label)
				if k.opened_by_mod != "" do uv_s(&b, `,"opened_by_mod":`, k.opened_by_name != "" ? k.opened_by_name : k.opened_by_mod)
			}
			doc, dirty := uv_doc(s, doc_path)
			uv_s(&b, `,"permission_mode":`, mode)
			uv_b(&b, `,"preview":`, preview)
			uv_b(&b, `,"source":`, source)
			uv_b(&b, `,"loading":`, loading)
			uv_u(&b, `,"doc":`, doc)
			uv_b(&b, `,"dirty":`, dirty)
			comments := 0
			for &c in os.comments do if c.tab_id == t.id do comments += 1
			uv_u(&b, `,"comments":`, u64(comments))
			if s.comments_ask.session == os.id && s.comments_ask.tab_id == t.id do uv_b(&b, `,"comments_ask":`, true)
			// W15: the pending comments to edit (comment_edit), their text redacted for a browser
			// ("redacted":true when that changed it)
			strings.write_string(&b, `,"comment_list":[`)
			nc := 0
			for &c in os.comments do if c.tab_id == t.id {
				if nc > 0 do strings.write_byte(&b, ',')
				nc += 1
				uv_u(&b, `{"id":`, c.id)
				text := uv_text(c.text, paths)
				uv_s(&b, `,"text":`, text)
				uv_b(&b, `,"resolved":`, c.resolved)
				// its paths shortened: an edit of this text would clobber them (the desk offers Delete only)
				if text != c.text do strings.write_string(&b, `,"redacted":true`)
				strings.write_byte(&b, '}')
			}
			strings.write_byte(&b, ']')
			// W15: a running agent tab's reload bar: "changed" (a file it reads changed: Reload) or
			// "update" (it started on an older pi or claude than the one on disk: Restart to update)
			uv_s(&b, `,"reload":`, uv_tab_reload(s, &t))
			uv_b(&b, `,"holder_lost":`, t.live.holder_lost || (s == &state && term_of(t.id) != nil && term_of(t.id).holder_lost))
			warning := t.live.claude_status
			if kind == "pi" do warning = pi_status_message(&t)
			if kind == "claude" && s == &state && t.machine == 0 {
				warning = claude_status_message(&t)
				if paths && warning != "" && harness_is_claude(tab_harness(t)) {
					if claude_hooks_silent(&t) do uv_b(&b, `,"hooks_silent":`, true)
					else do uv_s(&b, `,"update_command":`, claude_update_command_now())
				}
			}
			if s == &state && tab_is_dead(&t) {
				uv_s(&b, `,"exit_message":`, dead_tab_tip(&t))
				uv_b(&b, `,"pick_model":`, dead_tab_offers_model(&t))
			}
			strings.write_string(&b, `,"harness_warnings":[`)
			if warning != "" do json_quote(&b, uv_red(warning, paths))
			strings.write_string(&b, `],"held_texts":{"count":`)
			ct, _ := t.kind.(Claude_Tab)
			fmt.sbprintf(&b, "%d", len(ct.held))
			if paths && len(ct.held) > 0 {
				held := ct.held[0]
				if s == &state do uv_s(&b, `,"message":`, uv_red(claude_held_message(&t, &ct), paths))
				uv_u(&b, `,"id":`, held.id)
				uv_s(&b, `,"who":`, uv_red(held.who, paths))
				uv_s(&b, `,"preview":`, uv_red(cut_utf8(held.text, 160), paths))
			}
			strings.write_byte(&b, '}')
			// W15: Continue this conversation on another machine (pi_handoff): this Mac's window only
			if kind == "pi" && t.machine == 0 && !scope.hub && caller_may({kind = .UI, web = scope.web}, Pi_Handoff{}) do uv_pi_handoff(&b, s, &os)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
	case "panes":
		strings.write_string(&b, `{"sessions":[`)
		first := true
		for &os in s.open_sessions {
			if !paths && files_ad_hoc(&os) do continue
			if !first do strings.write_byte(&b, ',')
			first = false
			uv_u(&b, `{"session":`, os.id)
			for tree, i in ([]^Pane_Tree{&os.session_tree, &os.ide}) {
				active := tree_active(tree)
				if i == 0 && len(os.panes) + len(os.ide.panes) == 0 do active = os.active_tab
				uv_u(&b, i == 0 ? `,"active":` : `,"ide":{"active":`, active)
				uv_u(&b, `,"focused":`, tree.focused_pane)
				uv_u(&b, `,"zoomed":`, tree.zoomed_pane)
				uv_s(&b, `,"active_kind":`, uv_tab_kind_of(&os, active))
				strings.write_string(&b, `,"panes":[`)
				for p, j in tree.panes {
					if j > 0 do strings.write_byte(&b, ',')
					uv_u(&b, `{"id":`, p.id)
					uv_u(&b, `,"active":`, p.active)
					uv_s(&b, `,"kind":`, uv_tab_kind_of(&os, p.active)) // what the Desk's root draws it as
					uv_u(&b, `,"slot":`, u64(max(p.slot, 0)))
					if len(tree.panes) > 1 do for dir in Pane_Dir {
						if to := pane_neighbour(&os, p.id, dir); to != 0 do fmt.sbprintf(&b, `,"%s":%d`, enum_wire_name(dir), to)
					}
					strings.write_byte(&b, '}')
				}
				strings.write_byte(&b, ']')
				// Destination → source pane ID → axis letters. Only the current
				// session has a tab strip; left/right and up/down each share room.
				if os.id == current && len(tree.panes) > 0 {
					strings.write_string(&b, `,"split_axes":{`)
					for to, i in tree.panes {
						if i > 0 do strings.write_byte(&b, ',')
						fmt.sbprintf(&b, `"%d":{{`, to.id)
						for from, j in tree.panes {
							if j > 0 do strings.write_byte(&b, ',')
							fmt.sbprintf(&b, `"%d":"`, from.id)
							if _, why := pane_split_check(&os, to.id, .Right, from.id); why == "" do strings.write_byte(&b, 'x')
							if _, why := pane_split_check(&os, to.id, .Down, from.id); why == "" do strings.write_byte(&b, 'y')
							strings.write_byte(&b, '"')
						}
						strings.write_byte(&b, '}')
					}
					strings.write_byte(&b, '}')
				}
				// the layout tree (W09 D03): a leaf {"pane"}; a split {"split" (set_split's id), "dir"
				// (right: side by side; down: stacked), "per_mille" and "per_100k" (child a's share), "a", "b"}
				if tree.root >= 0 && tree.root < len(tree.nodes) {
					strings.write_string(&b, `,"layout":`)
					uv_layout(&b, tree, tree.root, 0)
				}
			}
			strings.write_string(&b, "}}")
		}
		strings.write_string(&b, "]}")
	case "files":
		uv_s(&b, `{"filter":`, scope.hub ? "" : s.files.filter)
		uv_b(&b, `,"hide_ignored":`, s.files.hide_ignored)
		uv_b(&b, `,"show_ignored":`, !s.files.hide_ignored)
		uv_u(&b, `,"roots":`, u64(len(s.files.expanded)))
		uv_u(&b, `,"checkouts":`, u64(len(s.files.checkouts)))
		// the IDE (W09 D05): the left column's tab and each checkout's folder by its name only
		uv_s(&b, `,"left_tab":`, enum_wire_name(s.layout.left_tab))
		// Browser headers can use a known branch without exporting worktree paths
		// or starting a scan. Never guess from another project's checkout.
		if scope.web && !scope.hub && s == &state && !ui_workspace_at_mac(s) {
			base := uv_files_base(s)
			for c in s.files.checkouts do if c.base == base {base = c.path; break}
			branch := ""
			for repo in wt_repos do if repo.ok do for &x in repo.checkouts do if x.path == base do branch = x.branch
			if branch != "" do uv_s(&b, `,"branch":`, branch)
		}
		// the IDE's New file / New folder (create_file, create_dir): the project's folder, the window's only
		if paths && (s.layout.left_tab == .Files || ui_focus_widget(s.focus_widget) == "palette") do uv_s(&b, `,"root":`, uv_files_root(s))
		strings.write_string(&b, `,"checkout_names":[`)
		for &c, i in s.files.checkouts {
			if i > 0 do strings.write_byte(&b, ',')
			json_quote(&b, uv_base(strings.trim_right(c.path, "/\\")))
		}
		// The absolute-path index is local only. A browser gets checkout-relative
		// names in the paged explorer, never this index or another machine's tree.
		strings.write_string(&b, `],"entries":[`)
		if paths do uv_files_entries(&b, s, preview = cp.explorer)
		strings.write_byte(&b, ']')
		if scope.web && !scope.hub && s == &state {
			if root := ui_web_files_root(); root != "" {
				uv_s(&b, `,"root":`, ui_web_root_id(root))
				// No sibling names or handles in a subfolder, just the reason switching is disabled.
				if cp.worktrees == nil && wt_where(root).common != "" && !wt_switchable_base(root) do uv_b(&b, `,"worktree_switchable":`, false)
				if viewer.undo.root == root && len(viewer.undo.ops) > 0 do uv_u(&b, `,"explorer_undo":`, viewer.undo.ops[len(viewer.undo.ops)-1].serial)
				if cp.explorer && s.layout.left_tab == .Files do uv_explorer(&b, root, cp.explorer_page, web = true)
				if ui_focus_widget(s.focus_widget) == "palette" do uv_web_preview(&b, root)
			}
		} else if paths && cp.explorer && s.layout.left_tab == .Files {
			// The live window requests the Explorer in both modes. With an in-process
			// core, s is the window's replica rather than &state.
			root := uv_files_root(s)
			if uv_project_listable(root) do uv_explorer(&b, root, cp.explorer_page)
		}
		uv_ide(&b, s, cp, paths, scope.web && !scope.hub && s == &state)
		strings.write_byte(&b, '}')
	case "docs":
		strings.write_string(&b, `{"items":[`)
		n := 0
		for &os in s.open_sessions do for &t in os.tabs {
			if !paths && files_ad_hoc(&os) do continue
			kind := tab_kind_name(t.kind)
			if kind != "editor" && kind != "markdown" && kind != "changes" do continue
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			uv_u(&b, `{"tab":`, t.id)
			uv_u(&b, `,"session":`, os.id)
			uv_s(&b, `,"kind":`, kind)
			uv_s(&b, `,"title":`, t.title)
			path, preview := "", false
			#partial switch k in t.kind {
			case Editor_Tab:   path, preview = k.path, k.preview
			case Markdown_Tab: path = k.path
			}
			doc, dirty := uv_doc(s, path)
			uv_u(&b, `,"doc":`, doc)
			uv_b(&b, `,"dirty":`, dirty)
			uv_b(&b, `,"preview":`, preview)
			uv_b(&b, `,"pinned":`, t.pinned)
			uv_s(&b, `,"name":`, uv_base(path))
			strings.write_byte(&b, '}')
		}
		// the core's open documents (doc_service.odin): by file name, never their folder
		strings.write_string(&b, `],"open":[`)
		roots: []string
		if !paths do roots = workspace_local_roots(s)
		n = 0
		for &d in s.docs {
			if workspace_local_path(s, roots, d.path) do continue
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			uv_u(&b, `{"id":`, u64(d.id))
			uv_s(&b, `,"name":`, uv_base(d.path))
			uv_b(&b, `,"dirty":`, d.dirty)
			uv_b(&b, `,"conflict":`, d.conflict)
			uv_b(&b, `,"readonly":`, d.readonly)
			uv_b(&b, `,"missing":`, d.missing)
			uv_u(&b, `,"tabs":`, u64(len(d.tabs)))
			strings.write_byte(&b, '}')
		}
		recoverable := len(s.docs_recoverable)
		for &d in s.docs_recoverable do if workspace_local_path(s, roots, d.path) do recoverable -= 1
		uv_u(&b, `],"recoverable":`, u64(recoverable))
		strings.write_byte(&b, '}')
	case "jobs":
		uv_u(&b, `{"unread":`, u64(max(s.jobs_unread, 0)))
		uv_b(&b, `,"limit_reached":`, s.jobs_limit_reached)
		uv_u(&b, `,"other_machines":`, u64(len(s.machine_jobs)))
		strings.write_string(&b, `,"items":[`)
		for &j, i in s.jobs {
			if i > 0 do strings.write_byte(&b, ',')
			uv_s(&b, `{"id":`, j.id)
			uv_s(&b, `,"name":`, j.name)
			uv_s(&b, `,"schedule":`, j.schedule)
			uv_b(&b, `,"enabled":`, j.enabled)
			uv_b(&b, `,"paused":`, j.paused)
			uv_b(&b, `,"running":`, j.running)
			uv_b(&b, `,"queued":`, j.queued)
			uv_b(&b, `,"broken":`, j.err != "")
			uv_u(&b, `,"unread":`, u64(max(j.unread, 0)))
			uv_s(&b, `,"last_status":`, j.last_status)
			uv_s(&b, `,"last_headline":`, j.last_headline)
			uv_u(&b, `,"last_at":`, u64(max(j.last_at, 0)))
			uv_u(&b, `,"next_due":`, u64(max(j.next_due, 0)))
			uv_s(&b, `,"progress":`, j.progress)
			uv_s(&b, `,"owner":`, uv_label(j.owner_name, paths)) // a project's shown name: its label (a path) when two share a name
			uv_job(&b, s, &j, cp, paths)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, `],"remote":[`)
		// Mirrored jobs are read-only. IDs are local to a machine; never join
		// one to a local job's note, runs or commands by its bare ID.
		for &j, i in s.machine_jobs {
			if i > 0 do strings.write_byte(&b, ',')
			uv_s(&b, `{"id":`, j.id)
			uv_u(&b, `,"machine":`, j.machine)
			uv_s(&b, `,"name":`, j.name)
			uv_s(&b, `,"owner_kind":`, enum_wire_name(j.owner))
			uv_s(&b, `,"owner":`, j.owner_name)
			uv_s(&b, `,"schedule":`, j.schedule)
			uv_b(&b, `,"enabled":`, j.enabled)
			uv_b(&b, `,"paused":`, j.paused)
			uv_b(&b, `,"running":`, j.running)
			uv_s(&b, `,"last_status":`, j.last_status)
			uv_s(&b, `,"last_headline":`, j.last_headline)
			strings.write_string(&b, `,"needs_you":[`)
			for why, k in j.needs_you {
				if k > 0 do strings.write_byte(&b, ',')
				json_quote(&b, why)
			}
			strings.write_string(&b, `]}`)
		}
		strings.write_byte(&b, ']')
		uv_jobs(&b, s, cp, paths)
		strings.write_byte(&b, '}')
	case "atlas":
		uv_u(&b, `{"pending":`, u64(max(s.atlas_pending, 0)))
		uv_b(&b, `,"memory_indexing":`, s.memory_indexing)
		uv_u(&b, `,"unread":`, u64(max(s.agent.unread, 0)))
		uv_b(&b, `,"open":`, s.home_open)
		uv_atlas(&b, s, cp, paths)
		strings.write_byte(&b, '}')
	case "settings":
		// a whitelist: never harness_flags (they may hold a secret), confirm policies only here
		uv_s(&b, `{"theme":`, enum_wire_name(s.settings.theme))
		uv_s(&b, `,"appearance":`, enum_wire_name(s.settings.appearance))
		uv_s(&b, `,"text_size":`, enum_wire_name(s.settings.text_size))
		uv_u(&b, `,"term_text_pt":`, u64(max(s.settings.term_text_pt, 0)))
		uv_b(&b, `,"reduce_motion":`, s.settings.reduce_motion)
		uv_b(&b, `,"dim_panes_off":`, s.settings.dim_panes_off)
		uv_b(&b, `,"can_manage_tools":`, customization_caller_may_mutate({kind = .UI, web = scope.web, hub = scope.hub}))
		uv_settings(&b, s, cp, paths)
		uv_preferences(&b, &s.settings, cp, paths)
		strings.write_byte(&b, '}')
	case "status", "desk":
		cur: ^Open_Session
		open: u64
		for &os in s.open_sessions {
			if os.id == current do cur = &os
			if !os.home && !files_ad_hoc(&os) do open += 1
		}
		active: u64
		if cur != nil do if t := session_focused_tab(cur, s); t != nil do active = t.id
		uv_u(&b, `{"current_session":`, current)
		uv_u(&b, `,"active_tab":`, active)
		// The address and mode counts need no subscription to every session or job update.
		uv_s(&b, `,"left_tab":`, enum_wire_name(s.layout.left_tab))
		if !paths && ui_workspace_at_mac(s) {
			uv_u(&b, `,"session_project":`, 0)
			if scope.web do uv_b(&b, `,"workspace_at_mac":`, true)
		} else if root := files_workspace(s); root != "" {
			uv_u(&b, `,"session_project":`, 0)
			uv_s(&b, `,"workspace":`, uv_base(root))
			if paths do uv_s(&b, `,"workspace_path":`, root)
			for &os in s.open_sessions do if os.id == s.files.back_session do uv_u(&b, `,"back_session":`, os.id)
		} else do uv_u(&b, `,"session_project":`, cur != nil ? cur.project_id : s.selected_project)
		uv_u(&b, `,"session_count":`, open)
		focus := ui_focus_widget(s.focus_widget)
		if selector == "status" {
			uv_s(&b, `,"focus_widget":`, focus)
			if focus != s.focus_widget do uv_s(&b, `,"focus_target":`, s.focus_widget[len(focus)+1:])
		} else {
			if focus == "atlas" do uv_b(&b, `,"atlas_focus":`, true)
			if s.focus_widget == "files" || s.focus_widget == "files_name" || s.focus_widget == "files_filter" do uv_b(&b, `,"files_focus":`, true)
		}
		uv_b(&b, `,"home_open":`, s.home_open)
		if s.home_open do uv_u(&b, `,"return_session":`, s.last_non_home_session)
		uv_b(&b, `,"system_light":`, s.system_light)
		uv_b(&b, `,"left_open":`, s.layout.left_open)
		uv_b(&b, `,"right_open":`, s.layout.right_open)
		uv_u(&b, `,"left_width":`, u64(max(s.layout.left_width, 0)))
		uv_u(&b, `,"right_width":`, u64(max(s.layout.right_width, 0)))
		uv_u(&b, `,"reload_gen":`, s.reload.gen)
		uv_b(&b, `,"holder_lost":`, s == &state ? holder_lost_view().lost : s.live.holder_lost.lost)
		uv_u(&b, `,"machine":`, cur != nil ? cur.machine : 0)
		if scope.web || scope.hub {
			// A hub's replica must not substitute the viewing Mac's name for its host.
			host := s.live.machine
			if host == "" && !scope.hub do host = machine_here_name()
			if host != "" do uv_s(&b, `,"host_name":`, host)
		}
		caller := Caller{kind = .UI, web = scope.web, hub = scope.hub}
		strings.write_string(&b, `,"allowed":{`)
		uv_machine_allowed(&b, scope)
		for cmd in ([]Command{Mod_Check{}, Restart_Without_Mods{}, Set_Atlas_Learns{}, Set_Prompt_Recall{}, Set_Memory_Cross_Project{}, Panel_Action{}}) {
			fmt.sbprintf(&b, `,"%s":%v`, command_type(cmd), caller_may(caller, cmd))
		}
		if scope.web {
			for id in ([]string{"job_save", "proposal_approve", "proposal_dismiss", "action_item_answer", "set_home_dir", "set_folder", "add_claude_account", "add_antigravity_account", "set_claude_account_default", "set_antigravity_account_default",
				"reveal_in_finder", "worktree_cleanup", "worktree_session", "files_set_root",
				"memory_list", "memory_curate", "memory_write", "skill_write", "instruction_plan", "instructions_set",
				"inspect_comment", "new_shell_tab", "new_claude_session", "changes_open"}) {
				allowed := web_may_run(id, command_spec(id).who)
				if id == "memory_write" || id == "skill_write" do allowed = allowed && s.settings.atlas_learns
				if id == "skill_write" && s.settings.dial_atlas_skills == .Strict do allowed = false
				fmt.sbprintf(&b, `,"%s":%v`, id, allowed)
			}
		}
		strings.write_string(&b, "}}")
	case "usage":
		// never an account's hash or home folder, nor the error text (it may name a path)
		strings.write_string(&b, `{"items":[`)
		totals: [3]Usage_Period
		for &u, i in s.usage {
			if i > 0 do strings.write_byte(&b, ',')
			uv_s(&b, `{"label":`, uv_label(u.label, paths))
			uv_s(&b, `,"source":`, enum_wire_name(u.source))
			uv_s(&b, `,"plan":`, u.plan)
			uv_s(&b, `,"status":`, enum_wire_name(u.status))
			uv_b(&b, `,"limit_hit":`, u.limit_hit)
			uv_b(&b, `,"failed":`, u.error != "")
			uv_s(&b, `,"via":`, USAGE_VIA_NAMES[u.via])
			uv_u(&b, `,"also_count":`, u64(len(u.also)))
			if u.status == .No_Limits && u.no_limits_why != "" {
				// Other provider names may be arbitrary text; only pass known kinds.
				why := u.no_limits_why
				if why != "Bedrock" && why != "Vertex" && why != "Foundry" && why != "a gateway" do why = "other"
				uv_s(&b, `,"no_limits_why":`, why)
			}
			if scope.usage_as_of > 0 && u.read_at > 0 {
				uv_s(&b, `,"age":`, usage_age_text(u.read_at, scope.usage_as_of))
				uv_b(&b, `,"stale":`, usage_stale(u.read_at, scope.usage_as_of))
			}
			uv_u(&b, `,"windows":`, u64(len(u.windows)))
			// the Usage dashboard (W09): each limit window's share, length and reset; credits as said
			uv_s(&b, `,"credits":`, u.credits)
			uv_s(&b, `,"extra_spend":`, strings.has_prefix(u.credits, "extra usage") ? uv_text(u.credits, paths) : "")
			uv_s(&b, `,"provider":`, uv_text(u.provider, paths))
			uv_periods(&b, u.today, u.week, u.month)
			usage_period_add(&totals[0], u.today)
			usage_period_add(&totals[1], u.week)
			usage_period_add(&totals[2], u.month)
			strings.write_string(&b, `,"models":[`)
			for &m, j in u.models {
				if j > 0 do strings.write_byte(&b, ',')
				uv_s(&b, `{"model":`, uv_text(m.model, paths))
				uv_periods(&b, m.today, m.week, m.month)
				strings.write_byte(&b, '}')
			}
			strings.write_byte(&b, ']')
			uv_b(&b, `,"reading":`, u.reading)
			uv_u(&b, `,"read_at":`, u64(max(u.read_at, 0)))
			strings.write_string(&b, `,"bars":[`)
			for &w, j in u.windows {
				if j > 0 do strings.write_byte(&b, ',')
				uv_s(&b, `{"name":`, w.name)
				uv_b(&b, `,"known":`, w.used_percent >= 0)
				uv_u(&b, `,"used":`, u64(clamp(w.used_percent, 0, 100) + 0.5))
				uv_u(&b, `,"window_mins":`, u64(max(w.window_mins, 0)))
				uv_u(&b, `,"resets_at":`, u64(max(w.resets_at, 0)))
				uv_s(&b, `,"label":`, usage_window_label(w.window_mins))
				if usage_reset_passed(w, u.read_at, scope.usage_as_of) do uv_b(&b, `,"passed":`, true)
				strings.write_byte(&b, '}')
			}
			strings.write_byte(&b, ']')
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, ']')
		uv_b(&b, `,"folded":`, s.sidebar.folded[.Usage])
		// Already counted in account totals. The breakdown is for the open
		// dashboard only; private role labels never go to a linked client.
		sub := s.usage_subagents
		if s.focus_widget == "usage" && (sub.subagent_month.turns > 0 || len(sub.roles) > 0) {
			strings.write_string(&b, `,"breakdown":{"parent":{`)
			uv_periods(&b, sub.parent_today, sub.parent_week, sub.parent_month, first = true)
			strings.write_string(&b, `},"subagents":{`)
			uv_periods(&b, sub.subagent_today, sub.subagent_week, sub.subagent_month, first = true)
			strings.write_string(&b, `},"roles":[`)
			for &role, i in sub.roles {
				if i > 0 do strings.write_byte(&b, ',')
				uv_s(&b, `{"name":`, paths ? role.role : fmt.tprintf("Role %d", i+1))
				uv_u(&b, `,"today_runs":`, u64(max(0, role.today_runs)))
				uv_u(&b, `,"week_runs":`, u64(max(0, role.week_runs)))
				uv_u(&b, `,"month_runs":`, u64(max(0, role.runs)))
				uv_u(&b, `,"avg_ms":`, u64(max(0, role.avg_duration_ms)))
				uv_periods(&b, role.today, role.week, role.month)
				strings.write_byte(&b, '}')
			}
			strings.write_string(&b, `]}`)
		}
		strings.write_string(&b, `,"totals":{`)
		uv_periods(&b, totals[0], totals[1], totals[2], first = true)
		strings.write_string(&b, "}}")
	case "tools":
		strings.write_string(&b, `{"actions":[`)
		for &a, i in s.mod_actions {
			if i > 0 do strings.write_byte(&b, ',')
			uv_s(&b, `{"mod":`, a.mod_id)
			uv_s(&b, `,"id":`, a.action_id)
			uv_s(&b, `,"title":`, a.title)
			uv_s(&b, `,"subtitle":`, a.subtitle)
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, ']')
		uv_tools(&b, s, cp, paths, scope.web && !scope.hub && s == &state)
		strings.write_byte(&b, '}')
	case "mods":
		uv_u(&b, `{"panels":`, u64(len(s.mod_panels)))
		uv_u(&b, `,"bars":`, u64(len(s.mod_bars)))
		uv_u(&b, `,"styles":`, u64(len(s.mod_styles)))
		uv_u(&b, `,"actions":`, u64(len(s.mod_actions)))
		uv_b(&b, `,"enabled":`, s.settings.mods_enabled)
		uv_b(&b, `,"paused":`, s.settings.mods_paused)
		uv_b(&b, `,"allow_hide_rows":`, s.settings.mod_allow_hide_rows)
		uv_s(&b, `,"dial":`, enum_wire_name(s.settings.dial_mods))
		strings.write_string(&b, `,"items":[`)
		n := 0
		for &t in cp.tools {
			if t.global.kind != "mods" do continue
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			uv_s(&b, `{"id":`, t.global.id)
			uv_s(&b, `,"name":`, t.name)
			uv_s(&b, `,"owner":`, t.owner)
			uv_b(&b, `,"on":`, t.global.on)
			uv_s(&b, `,"source":`, RESOLVE_SOURCE_NAMES[t.global.source])
			uv_b(&b, `,"locked":`, t.locked)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
	case "services":
		// The Services page (ui/deckhand/components/services.lua; docs/plans/mods-and-services.md
		// §4.9): this Mac's services as State.services holds them (services_run.odin), what the
		// caller may do with them (the command table's who and caller_may: save and delete at this
		// Mac only), and whether they can run (Keep sessions running). Never another machine's
		// core's: a hub's scope lists none (§4.11). A browser's notes name no path.
		caller := Caller{kind = .UI, web = scope.web, hub = scope.hub}
		uv_b(&b, `{"keep_sessions":`, s.settings.keep_sessions)
		uv_u(&b, `,"max":`, SERVICES_MAX)
		uv_b(&b, `,"may_run":`, caller_may(caller, Service_Start_Cmd{}))
		uv_b(&b, `,"may_save":`, caller_may(caller, Service_Save{}))
		uv_b(&b, `,"may_delete":`, caller_may(caller, Service_Delete{}))
		strings.write_string(&b, `,"items":[`)
		if !scope.hub do for &r, i in s.services {
			if i > 0 do strings.write_byte(&b, ',')
			uv_s(&b, `{"id":`, r.id)
			uv_s(&b, `,"name":`, r.name)
			uv_s(&b, `,"description":`, uv_text(r.description, paths))
			uv_s(&b, `,"owner":`, r.owner)
			uv_s(&b, `,"status":`, enum_wire_name(r.status))
			uv_s(&b, `,"health":`, r.health)
			strings.write_string(&b, `,"ports":[`)
			for p, j in r.ports {
				if j > 0 do strings.write_byte(&b, ',')
				strings.write_int(&b, p)
			}
			strings.write_byte(&b, ']')
			uv_s(&b, `,"open":`, r.open)
			uv_u(&b, `,"pid":`, u64(max(r.pid, 0)))
			if r.started_at > 0 {
				// a local clock time, not an age: a view never ticks with the clock
				MONTHS := [12]string{"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"}
				c, _ := unix_to_local(r.started_at)
				uv_s(&b, `,"since":`, fmt.tprintf("%s %d, %02d:%02d", MONTHS[clamp(c.month, 1, 12) - 1], c.day, c.hour, c.minute))
			}
			uv_u(&b, `,"restarts":`, u64(r.restarts))
			uv_b(&b, `,"last_exit":{"known":`, r.last_exit.known)
			fmt.sbprintf(&b, `,"code":%d,"signal":%d}}`, r.last_exit.code, r.last_exit.signal)
			uv_b(&b, `,"changed":`, r.changed)
			uv_b(&b, `,"stopped_by_user":`, r.stopped_by_user)
			uv_s(&b, `,"start":`, enum_wire_name(r.start))
			uv_s(&b, `,"restart":`, enum_wire_name(r.restart))
			uv_b(&b, `,"wildcard":`, r.wildcard)
			uv_s(&b, `,"note":`, uv_text(r.note, paths))
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
	case "notifications":
		unread := 0
		for &n in s.notices.items do if !n.read do unread += 1
		uv_u(&b, `{"unread":`, u64(unread))
		strings.write_string(&b, `,"items":[`)
		for i := len(s.notices.items) - 1; i >= 0; i -= 1 { // newest first
			n := &s.notices.items[i]
			if i < len(s.notices.items) - 1 do strings.write_byte(&b, ',')
			uv_u(&b, `{"id":`, n.id)
			uv_s(&b, `,"kind":`, enum_wire_name(n.kind))
			uv_s(&b, `,"title":`, n.title)
			uv_s(&b, `,"place":`, n.place)
			if n.code != "" {
				uv_s(&b, `,"code":`, n.code)
				uv_u(&b, `,"project_id":`, n.project_id)
				uv_s(&b, `,"harness":`, n.harness)
			}
			uv_b(&b, `,"read":`, n.read)
			uv_u(&b, `,"session":`, n.session)
			uv_u(&b, `,"tab":`, n.tab_id)
			uv_s(&b, `,"job":`, n.job_id)
			uv_u(&b, `,"machine":`, n.machine)
			uv_u(&b, `,"at":`, u64(max(time.to_unix_seconds(n.at), 0)))
			strings.write_byte(&b, '}')
		}
		// web access and explicit handoff (W09 D05): which paired browser holds the view, by name
		w := &s.live.web
		viewer := ""
		for &d in w.devices do if d.linked do viewer = d.name
		uv_b(&b, `],"web":{"listening":`, w.listening)
		uv_u(&b, `,"devices":`, u64(len(w.devices)))
		uv_s(&b, `,"viewer":`, viewer)
		strings.write_string(&b, `,"push":"per_browser"}}`)
	case "attention":
		// a confirmation's id, summary and class: never its token, command or key
		strings.write_string(&b, `{"confirmations":[`)
		first := true
		for &p in s.pending_confirmations {
			if scope.web && confirmation_mac_only(p.command) do continue
			if !first do strings.write_byte(&b, ',')
			first = false
			uv_u(&b, `{"id":`, p.id)
			// A browser can take the view after a prompt was parked on the Mac.
			summary := scope.hub ? hub_confirmation_summary(s, p.command, p.summary) : p.summary
			uv_s(&b, `,"summary":`, scope.web ? uv_red(summary, false) : summary)
			uv_s(&b, `,"class":`, enum_wire_name(p.class))
			strings.write_byte(&b, '}')
		}
		waiting, unseen, questions, errors := 0, 0, 0, 0
		for &os in s.open_sessions do for &t in os.tabs {
			if !paths && files_ad_hoc(&os) do continue
			dot := tab_status_view(t).dot
			if t.waiting || dot == .Waiting do waiting += 1
			if t.unseen do unseen += 1
			if t.agent == .Error || dot == .Error do errors += 1
			for &x in t.action_items do if x.status == .Open do questions += 1
		}
		uv_u(&b, `],"waiting":`, u64(waiting))
		uv_u(&b, `,"unseen":`, u64(unseen))
		uv_u(&b, `,"questions":`, u64(questions))
		uv_u(&b, `,"errors":`, u64(errors))
		// The Bridge needs the count, not Atlas's full inbox, history and audit log.
		uv_u(&b, `,"pending_proposals":`, u64(max(0, cp.atlas.proposals.count)))
		uv_u(&b, `,"needing_you":`, u64(len(needing_you(hub = scope.hub, questions = true, snapshot = s))))
		if s == &state && !scope.hub && scope.profile != "compact" {
			strings.write_string(&b, `,"session_keys":[`)
			for id, i in sidebar_session_keys() {
				if id == 0 do break
				if i > 0 do strings.write_byte(&b, ',')
				strings.write_u64(&b, id)
			}
			strings.write_byte(&b, ']')
		}
		uv_b(&b, `,"comments_ask":`, s.comments_ask != {})
		uv_b(&b, `,"holder_ask":`, s.holder_ask.pid != 0)
		strings.write_byte(&b, '}')
	case "client":
		uv_s(&b, `{"profile":`, scope.profile != "" ? scope.profile : "desktop")
		platform := scope.platform != "" ? scope.platform : scope.web ? "web" : ODIN_OS == .Darwin ? "macos" : "linux"
		uv_s(&b, `,"platform":`, platform)
		uv_s(&b, `,"width_class":`, scope.profile == "compact" ? "narrow" : uiir.width_class(scope.width))
		uv_b(&b, `,"caps":{"surfaces":true,"local_window":`, !scope.web && platform == "macos")
		strings.write_string(&b, `}}`)
	case:
		return "", 0
	}
	text = strings.to_string(b)
	if entry != nil {
		uv_store(entry, stamp, text)
		return entry.text, entry.hash
	}
	return text, ui_view_hash(text)
}

// The core lists pi files for the selected project and Chats. Its saved harness records
// cover all projects; a disk scan supplements the two lists without duplicating a record.
@(private = "file")
uv_history :: proc(b: ^strings.Builder, s: ^State, paths, browser: bool) {
	projects := make(map[string]u64, context.temp_allocator)
	chat_id: u64
	for &p in s.projects do if p.machine == 0 && !p.missing {
		projects[p.cwd] = p.id
		if p.group == .Chats do chat_id = p.id
	}
	seen := make(map[string]bool, context.temp_allocator)
	for &o in s.open_sessions {
		seen[o.pi_session_id] = true
		for &t in o.tabs do if ct, ok := t.kind.(Claude_Tab); ok do seen[ct.session_id] = true
	}
	for chat in ([]bool{false, true}) {
		strings.write_string(b, chat ? `,"chat_history":[` : `,"history":[`)
		pid := chat ? chat_id : s.selected_project
		list := chat ? s.chats[:] : s.sessions[:]
		disk := chat ? s.claude_disk_chats[:] : s.claude_disk[:]
		n := 0
		for source in 0 ..< 3 {
			count := source == 0 ? len(list) : source == 1 ? len(disk) : len(s.claude_history)
			for i in 0 ..< count {
				project := pid
				x: Session
				switch source {
				case 0: x = list[i]
				case 1:
					d := &disk[i]
					if !d.listed do continue
					x = {id = d.id, title = d.title, path = d.path, harness = d.harness, modified = d.modified, gone = d.gone}
				case 2:
					r := &s.claude_history[i]
					project = projects[r.project]
					x = {id = r.id, title = r.title, path = r.transcript, modified = time.unix(r.used, 0), harness = r.harness}
				}
				if project == 0 || (project == chat_id) != chat || x.id == "" || seen[x.id] do continue
				seen[x.id] = true
				if n > 0 do strings.write_byte(b, ',')
				n += 1
				uv_s(b, `{"id":`, uv_text(x.id, paths))
				uv_s(b, `,"title":`, uv_red(x.title != "" ? x.title : x.untitled, paths))
				uv_s(b, `,"harness":`, enum_wire_name(session_harness(x)))
				uv_u(b, `,"updated_ts":`, u64(max(0, time.to_unix_seconds(x.modified))))
				uv_s(b, `,"created":`, x.when_)
				uv_u(b, `,"project_id":`, project)
				uv_b(b, `,"gone":`, x.gone)
				uv_pin(b, s.sidebar.pinned_sessions[:], x.id)
				uv_b(b, `,"hidden":`, uv_has(s.sidebar.hidden_sessions[:], x.id))
				if chat && x.path != "" do uv_s(b, `,"memory_id":`, memory_session_id(x.path))
				if source == 2 do uv_b(b, `,"record":`, true)
				if paths {
					uv_s(b, `,"resume_id":`, x.id)
					if source == 0 && x.path != "" do uv_s(b, `,"session_path":`, x.path)
				}
				if (paths || browser) && session_harness(x) != .Pi && s == &state {
					if rec, _ := claude_record(x.id); rec != nil {
						if source != 2 do uv_b(b, `,"record":`, true)
						uv_b(b, `,"transcript":`, rec.transcript != "")
					}
				}
				strings.write_byte(b, '}')
			}
		}
		strings.write_byte(b, ']')
	}
}

@(private = "file")
uv_periods :: proc(b: ^strings.Builder, today, week, month: Usage_Period, first := false) {
	keys := [3]string{`"today":{"tokens":`, `"week":{"tokens":`, `"month":{"tokens":`}
	for p, i in ([3]Usage_Period{today, week, month}) {
		if !first || i > 0 do strings.write_byte(b, ',')
		uv_u(b, keys[i], u64(max(0, usage_period_tokens(p))))
		uv_u(b, `,"input":`, u64(max(0, p.input)))
		uv_u(b, `,"output":`, u64(max(0, p.output)))
		uv_u(b, `,"cache_read":`, u64(max(0, p.cache_read)))
		uv_u(b, `,"cache_write":`, u64(max(0, p.cache_write)))
		uv_u(b, `,"turns":`, u64(max(0, p.turns)))
		fmt.sbprintf(b, `,"cost":%g}}`, p.cost)
	}
}

UI_VIEW_FILES_MAX :: 500 // the Project Files entries projected at most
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

// The window's work bar covers all affected pi tabs, including those behind a shell.
// Changed paths and background work descriptions stay in the local view.
@(private = "file")
uv_pi_bar :: proc(b: ^strings.Builder, restart: bool) {
	msg, can := reload_message(restart)
	uv_s(b, restart ? `,"pi_update":{"message":` : `,"pi_reload":{"message":`, msg)
	uv_b(b, `,"can":`, can)
	lines := make([dynamic]string, context.temp_allocator)
	if !restart {
		for path in state.reload.changed do append(&lines, path_tilde(path))
		if state.reload.changed_more > 0 do append(&lines, fmt.tprintf("+%d more files", state.reload.changed_more))
	}
	want := restart ? Reload_Op.Restart : Reload_Op.Reload
	for &s in state.open_sessions {
		t := session_pi_tab(&s)
		if t == nil || t.machine != 0 do continue
		what: string
		switch {
		case reload_step_is(t, restart): what = restart ? "restarting" : "reloading"
		case t.status != .Running: continue
		case t.reload.queued == want:
			what = len(t.blockers) > 0 ? fmt.tprintf("waits for %s", t.blockers[0]) : t.waiting ? "waiting for you: when idle" : t.agent == .Working ? "working: when idle" : "when idle"
		case restart ? reload_outdated(t) : t.reload.stale:
			switch reload_class(t) {
			case .Idle:
				what = "idle"
				if restart do what = reload_version_outdated(t) ? fmt.tprintf("idle, on pi %s", t.reload.version) : t.reload.integration_stale ? "idle, on an older Deckhand version" : t.reload.tools_stale ? "idle, started with other pi tools" : "idle, started with other pi extensions"
			case .Busy: what = t.waiting ? "waiting for you" : "working"
			case .Blocked: what = fmt.tprintf("background work: %s", t.blockers[0])
			case .No_Bridge: what = "no status from its bridge"
			}
		case t.reload.note != "" && restart == strings.has_prefix(t.reload.note, "restart"): what = t.reload.note
		case: continue
		}
		append(&lines, fmt.tprintf("%s — %s", session_where(&s), what))
	}
	strings.write_string(b, `,"details":[`)
	for line, i in lines {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, line)
	}
	strings.write_string(b, "]}")
}

// A running agent tab's reload bar (W15): "update" when it started on another pi (or claude) than
// the one on disk now, or on an older core's bundled pi integration; "changed" when a file it
// reads at start changed since; "" otherwise (reload.odin, claude_reload.odin: the same tests,
// over s).
uv_tab_reload :: proc(s: ^State, t: ^Tab) -> string {
	if t.status != .Running || t.machine != 0 do return ""
	#partial switch _ in t.kind {
	case Pi_Tab:
		v := s.reload.pi_version
		if (v != "" && t.reload.version != "" && t.reload.version != v) || t.reload.integration_stale || t.reload.tools_stale do return "update"
	case Claude_Tab:
		h := tab_harness(t^)
		if h == .Agy do return "" // Antigravity tabs have no reload bar yet (claude_reload.odin refuses it)
		if !harness_is_claude(h) do return t.reload.stale ? "changed" : ""
		v := s.reload.claude.ident
		if v != "" && t.reload.version != "" && t.reload.version != v do return "update"
	case:
		return ""
	}
	return t.reload.stale ? "changed" : ""
}

// Mirror status.allowed in workspaces so a tab focus change does not invalidate the Bridge.
@(private = "file")
uv_machine_allowed :: proc(b: ^strings.Builder, scope: Ui_View_Scope) {
	caller := Caller{kind = .UI, web = scope.web, hub = scope.hub}
	for cmd, i in ([]Command{Machine_Connect{}, Machine_Add{}, Machine_Remove{}, Machine_Rename{}, Machine_Login{}, Machine_Install{}, Machine_Linger{}, Machine_Open_Page{}, Set_Remote_Machines{}, Set_Machines_Reachable{}, Add_Project{}, New_Chat{}, Pi_Handoff{}}) {
		if i > 0 do strings.write_byte(b, ',')
		fmt.sbprintf(b, `"%s":%v`, command_type(cmd), caller_may(caller, cmd))
	}
}

// Fresh launches and transcript copies have independent budgets. Preserve the
// existing fresh rows; extra continuation choices and their counts are not
// fresh launches. A paired browser uses these labels even when it cannot copy.
@(private = "file")
uv_machine_targets :: proc(b: ^strings.Builder, s: ^State, p: ^Project) {
	fresh := handoff_project_targets(s, p)
	copies := handoff_project_targets(s, p, conversation = true)
	strings.write_string(b, `,"targets":[`)
	first := true
	for targets, kind in ([][]Handoff_Target{fresh, copies}) {
		for target in targets {
			shared := false
			if target.project_id != 0 {
				for other in (kind == 0 ? copies : fresh) do if target.project_id == other.project_id {
					shared = true
					break
				}
			}
			if kind == 1 && shared do continue
			if !first do strings.write_byte(b, ',')
			first = false
			uv_u(b, `{"project_id":`, target.project_id)
			uv_s(b, `,"label":`, target.label)
			uv_s(b, `,"run":`, target.run)
			uv_s(b, `,"folder":`, target.folder)
			if kind == 1 do uv_b(b, `,"continue_only":`, true)
			if shared || (kind == 1 && target.project_id != 0) do uv_b(b, `,"can_continue":`, true)
			strings.write_byte(b, '}')
		}
	}
	strings.write_byte(b, ']')
}

// Continue this conversation on <machine> (W15; pi_handoff.odin): os's pi session goes to a project
// of the same folder name on an online machine that takes one, as pi_handoff_targets lists them
// (over s; whether its transcript file is here the core checks when it is asked). `,"handoff":[...]`:
// each pi_handoff's own arguments {project_id, pi_session_id, to_project_id, run, folder}, then the
// row's machine and label; nothing for a session that cannot go anywhere.
uv_pi_handoff :: proc(b: ^strings.Builder, s: ^State, os: ^Open_Session) {
	if !s.settings.remote_machines || len(s.machines) == 0 || os.home || os.machine != 0 || os.pi_session_id == "" do return
	if id_machine(os.project_id) != 0 do return
	project: ^Project
	for &p in s.projects do if p.id == os.project_id && p.machine == 0 && p.group == .Projects do project = &p
	if project == nil || handoff_name(project.cwd) == "" do return
	strings.write_string(b, `,"handoff":[`)
	first := true
	for target in handoff_project_targets(s, project, conversation = true) {
		if !first do strings.write_byte(b, ',')
		first = false
		if target.project_id == 0 {
			uv_s(b, `{"to_project_id":0,"label":`, target.label)
		} else {
			uv_u(b, `{"project_id":`, os.project_id)
			uv_s(b, `,"pi_session_id":`, os.pi_session_id)
			uv_u(b, `,"to_project_id":`, target.project_id)
			uv_s(b, `,"run":`, target.run)
			uv_s(b, `,"folder":`, target.folder)
			uv_u(b, `,"machine":`, target.machine)
			uv_s(b, `,"label":`, strings.trim_prefix(target.label, "New session on "))
		}
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
}

@(private = "file")
uv_project_listable :: proc(root: string) -> bool {
	if strings.trim_right(root, "/") == "" || !cos.is_dir(root) do return false
	home := strings.trim_right(cos.get_env("HOME", context.temp_allocator), "/")
	return home == "" || (root != home && root != fs_real(home))
}

@(private = "file")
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
	page := clamp(requested, 0, max(0, len(rows)-1) / UI_VIEW_FILES_MAX)
	start := page * UI_VIEW_FILES_MAX
	uv_u(b, `,"page":`, u64(page))
	uv_u(b, `,"pages":`, u64((len(rows) + UI_VIEW_FILES_MAX - 1) / UI_VIEW_FILES_MAX))
	prefix := strings.concatenate({root, "/"}, context.temp_allocator)
	strings.write_string(b, `,"visible":[`)
	n := 0
	for r in rows[start:min(start + UI_VIEW_FILES_MAX, len(rows))] {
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

ui_view_hash :: proc(text: string) -> u64 {
	h := u64(0xcbf29ce484222325)
	for i in 0 ..< len(text) do h = (h ~ u64(text[i])) * 0x100000001b3
	return h == 0 ? 1 : h
}

@(private = "file")
uv_u :: proc(b: ^strings.Builder, key: string, v: u64) {
	strings.write_string(b, key)
	strings.write_u64(b, min(v, 1 << 53 - 1))
}

@(private)
uv_s :: proc(b: ^strings.Builder, key, v: string) {
	strings.write_string(b, key)
	json_quote(b, v)
}

@(private = "file")
uv_pin :: proc(b: ^strings.Builder, pins: []string, key: string) {
	index := key != "" ? list_index(pins, key) : -1
	uv_b(b, `,"pinned":`, index >= 0)
	if index >= 0 {
		uv_u(b, `,"pin_index":`, u64(index))
		uv_u(b, `,"pin_count":`, u64(len(pins)))
	}
}

@(private = "file")
uv_has :: proc(list: []string, x: string) -> bool {
	if x == "" do return false
	for y in list do if y == x do return true
	return false
}

// Cache the expensive part alongside the resolution it describes. Even the
// local view uses file names, not paths, and never includes instruction text.
uv_applied_evidence :: proc(cp: ^Ui_Control_Plane) -> string {
	if cp.harness == "" do return ""
	b := strings.builder_make(context.temp_allocator)
	for &x in cp.plans do if x.plan.harness == cp.harness {
		uv_s(&b, `,"evidence":`, x.evidence)
		strings.write_string(&b, `,"instructions":[`)
		n := 0
		for &l in x.plan.layers {
			if l.delivery == .Excluded || l.digest == "" do continue
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			source := "harness"
			if l.kind == .Shared do source = "global"
			if l.kind == .Project || (l.kind == .Native_Unmanaged && cp.workspace != "" && within(l.path, cp.workspace)) do source = "project"
			uv_s(&b, `{"name":`, uv_base(l.path))
			uv_s(&b, `,"source":`, source)
			uv_s(&b, `,"delivery":`, INSTRUCTION_DELIVERY_NAMES[l.delivery])
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, ']')
		break
	}
	if cp.catalog_error == "" && cp.has_project {
		strings.write_string(&b, `,"skills":[`)
		n := 0
		for &t in cp.tools {
			r := &t.project
			if r.kind != "skills" || !r.on do continue
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			uv_s(&b, `{"name":`, uv_label(t.name, false))
			uv_s(&b, `,"source":`, t.local || r.source == .Workspace || r.source == .Template ? "project" : "global")
			// The catalog digest belongs to a workspace/harness pair, not this tab.
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, ']')
	}
	return strings.to_string(b)
}

// Only live fields come from the focused tab. Never infer a launched model or
// account from today's defaults; pi does not retain even the per-tab arguments.
@(private = "file")
uv_applied_tab :: proc(b: ^strings.Builder, t: ^Tab, cp: ^Ui_Control_Plane, paths: bool) {
	if tab_kind_name(t.kind) != "pi" && tab_kind_name(t.kind) != "claude" do return
	if enum_wire_name(tab_harness(t^)) != cp.harness do return
	uv_u(b, `,"applied":{"tab":`, t.id)
	uv_s(b, `,"harness":`, cp.harness)
	uv_s(b, `,"model":`, uv_text(uv_tab_model(t^), false))
	for &h in cp.harnesses do if h.id == cp.harness {
		uv_u(b, `,"flag_count":`, u64(h.flag_count))
		#partial switch k in t.kind {
		case Pi_Tab: uv_s(b, `,"thinking":`, uv_label(k.thinking, false))
		case Claude_Tab:
			n := 0
			for a in k.args do if strings.has_prefix(a, "-") do n += 1
			uv_u(b, `,"overrides":`, u64(n))
			label := k.account == "" ? h.shell_account : ""
			for dir, i in h.account_dirs do if dir == k.account && dir != "" do label = h.accounts[i]
			if strings.index_any(label, "/\\") < 0 && (paths || !strings.contains(label, "@")) do uv_s(b, `,"account":`, label)
		}
		break
	}
	strings.write_string(b, cp.applied)
	strings.write_byte(b, '}')
}

// The model an agent tab last reported ("" = not said).
@(private = "file")
uv_tab_model :: proc(t: Tab) -> string {
	#partial switch k in t.kind {
	case Pi_Tab:     return k.model
	case Claude_Tab: return k.model
	}
	return ""
}

// An agent tab's side channel for the Inspector (W09 D04): its open questions (action items) and
// its panels (Crew, Todos, Background shells …) as rows. Never a row's worktree folder; for a
// browser or a hub every path in a text is its last part (uv_text).
@(private = "file")
uv_agent_side :: proc(b: ^strings.Builder, t: ^Tab, paths: bool) {
	strings.write_string(b, `,"action_items":[`)
	for &x, i in t.action_items {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, x.id)
		uv_u(b, `,"rev":`, x.rev)
		uv_s(b, `,"title":`, uv_text(x.title, paths))
		uv_s(b, `,"context":`, uv_text(x.body, paths))
		uv_s(b, `,"mode":`, enum_wire_name(x.mode))
		uv_s(b, `,"status":`, enum_wire_name(x.status))
		uv_b(b, `,"free_text":`, x.allow_free_text)
		strings.write_string(b, `,"options":[`)
		for &o, j in x.options {
			if j > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"label":`, uv_text(o.label, paths))
			uv_s(b, `,"description":`, uv_text(o.description, paths))
			strings.write_byte(b, '}')
		}
		strings.write_string(b, "]}")
	}
	strings.write_string(b, `],"panels":[`)
	for &p, i in t.panels {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, p.id)
		uv_s(b, `,"title":`, uv_text(p.title, paths))
		strings.write_string(b, `,"rows":[`)
		for &r, j in p.rows {
			if j > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"id":`, uv_text(r.id, paths))
			uv_s(b, `,"text":`, uv_text(r.text, paths))
			uv_s(b, `,"title":`, uv_text(r.title, paths))
			uv_s(b, `,"subtitle":`, uv_text(r.subtitle, paths))
			uv_s(b, `,"badge":`, uv_text(r.badge, paths))
			uv_s(b, `,"tone":`, enum_wire_name(r.tone))
			uv_b(b, `,"head":`, r.head)
			uv_u(b, `,"indent":`, u64(clamp(r.indent, 0, PANEL_INDENT_MAX)))
			if p.id == "subagents" && len(r.chips) > 0 {
				strings.write_string(b, `,"chips":[`)
				for &chip, k in r.chips {
					if k > 0 do strings.write_byte(b, ',')
					json_quote(b, uv_red(chip.label, paths))
				}
				strings.write_byte(b, ']')
			}
			uv_row_details(b, &r, paths)
			strings.write_string(b, `,"actions":[`)
			for &a, k in r.actions {
				if k > 0 do strings.write_byte(b, ',')
				uv_s(b, `{"id":`, uv_text(a.id, paths))
				uv_s(b, `,"label":`, uv_text(a.label, paths))
				uv_b(b, `,"asks":`, a.confirm) // the row action asks to confirm first (never a token: "confirm" is one on the wire)
				uv_s(b, `,"prompt":`, uv_text(a.prompt, paths))
				strings.write_byte(b, '}')
			}
			strings.write_string(b, "]}")
		}
		strings.write_string(b, "]}")
	}
	strings.write_byte(b, ']')
}

// A row's details for its dialog (docs/PROTOCOL.md §5), each only when set: whether its
// default action opens it (clickable), its cost, start and end, task, output, cwd, exit code,
// skills, tokens, context and thinking. The task and output are the agent's text: their secrets
// were masked as they arrived (panel_row_sanitize); paths are cut to their last part for a browser
// or a hub, as the row's text is; never logged.
@(private = "file")
uv_row_details :: proc(b: ^strings.Builder, r: ^Panel_Row, paths: bool) {
	uv_b(b, `,"clickable":`, r.clickable)
	if r.cost_text != "" do uv_s(b, `,"cost":`, r.cost_text)
	if r.started_ms > 0 {
		uv_u(b, `,"started_ms":`, u64(r.started_ms))
		// "14:05" in this Mac's time zone: for its own window only (a browser or hub may be elsewhere)
		if paths do uv_s(b, `,"started_at":`, iso_local(r.started_ms / 1000)[11:16])
	}
	if r.ended_ms > 0 do uv_u(b, `,"ended_ms":`, u64(r.ended_ms))
	if r.task != "" do uv_s(b, `,"task":`, uv_text(r.task, paths)) // its secrets masked as it arrived
	if r.output != "" do uv_s(b, `,"output":`, uv_text(r.output, paths))
	if r.cwd != "" do uv_s(b, `,"cwd":`, uv_text(r.cwd, paths))
	if code, has := r.exit_code.?; has do fmt.sbprintf(b, `,"exit_code":%d`, code)
	if len(r.skills) > 0 {
		strings.write_string(b, `,"skills":[`)
		for k, i in r.skills {
			if i > 0 do strings.write_byte(b, ',')
			json_quote(b, k)
		}
		strings.write_byte(b, ']')
	}
	if r.tokens_in > 0 do uv_u(b, `,"tokens_in":`, u64(r.tokens_in))
	if r.tokens_out > 0 do uv_u(b, `,"tokens_out":`, u64(r.tokens_out))
	if r.tokens_cache > 0 do uv_u(b, `,"tokens_cache":`, u64(r.tokens_cache))
	if r.context_tokens > 0 do uv_u(b, `,"context_tokens":`, u64(r.context_tokens))
	if r.context_limit > 0 do uv_u(b, `,"context_limit":`, u64(r.context_limit))
	if r.thinking != "" do uv_s(b, `,"thinking":`, r.thinking)
}

// The kind of a session's tab ("" when it has none of that id).
@(private = "file")
uv_tab_kind_of :: proc(os: ^Open_Session, tab: u64) -> string {
	for &t in os.tabs do if t.id == tab do return tab_kind_name(t.kind)
	return ""
}

@(private = "file")
uv_layout :: proc(b: ^strings.Builder, os: ^Pane_Tree, i, depth: int) {
	n := os.nodes[i]
	if n.leaf || depth > PANES_MAX || n.a < 0 || n.a >= len(os.nodes) || n.b < 0 || n.b >= len(os.nodes) {
		uv_u(b, `{"pane":`, n.pane)
		strings.write_byte(b, '}')
		return
	}
	uv_u(b, `{"split":`, n.id)
	uv_s(b, `,"dir":`, enum_wire_name(n.dir))
	uv_u(b, `,"per_mille":`, u64(clamp(int(n.ratio * 1000 + 0.5), 0, 1000)))
	// the same share finer: a pane drawn from per_mille alone may be a point off the core's rect
	uv_u(b, `,"per_100k":`, u64(clamp(int(n.ratio * 100000 + 0.5), 0, 100000)))
	strings.write_string(b, `,"a":`)
	uv_layout(b, os, n.a, depth + 1)
	strings.write_string(b, `,"b":`)
	uv_layout(b, os, n.b, depth + 1)
	strings.write_byte(b, '}')
}

@(private)
uv_b :: proc(b: ^strings.Builder, key: string, v: bool) {
	strings.write_string(b, key)
	strings.write_string(b, v ? "true" : "false")
}

// ---- the control plane (W10: Settings, Instructions, Tools, Templates, Agent access) ----

// A text for a scope: without paths, every path in it is its last part ("/Users/x/repo/AGENTS.md"
// -> "AGENTS.md"): a reason or a conflict that names a file. A path starts at "/", "~/" or "C:\"
// after a start, a space or a mark ("(", a quote, "file://", "project:"), runs to a quote, a
// paren, a bracket or a line end, and across a space only to a word that goes on with a "/" (a
// folder with a space: "/Users/jane doe/x" is one path). Text without a path stays as it is.
@(private = "file")
uv_text :: proc(text: string, paths: bool) -> string {
	if paths || strings.index_any(text, "/\\") < 0 do return text
	b := strings.builder_make(context.temp_allocator)
	i := 0
	for i < len(text) {
		if !uv_path_at(text, i) {
			strings.write_byte(&b, text[i])
			i += 1
			continue
		}
		end := uv_path_end(text, i)
		p := text[i:end]
		core := strings.trim_right(p, ".,:;!?/\\")
		strings.write_string(&b, uv_base(core))
		strings.write_string(&b, p[len(core):])
		i = end
	}
	return strings.to_string(b)
}

@(private = "file")
uv_word_char :: proc(c: u8) -> bool {
	return c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '_' || c == '.' || c == '-'
}

@(private = "file")
uv_path_end_char :: proc(c: u8) -> bool {
	switch c {
	case '\n', '\r', '"', '\'', '`', '(', ')', '[', ']', '<', '>', '{', '}', '|':
		return true
	}
	return false
}

// Does a path start at text[i] (uv_text)?
@(private = "file")
uv_path_at :: proc(text: string, i: int) -> bool {
	if i > 0 && uv_word_char(text[i - 1]) do return false
	c := text[i]
	next := i + 1 < len(text) ? text[i + 1] : 0
	switch {
	case c == '/':
		return true
	case c == '~':
		return next == '/'
	case (c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z') && next == ':':
		return i + 2 < len(text) && (text[i + 2] == '\\' || text[i + 2] == '/')
	}
	return false
}

// Where the path that starts at text[i] ends (uv_text).
@(private = "file")
uv_path_end :: proc(text: string, i: int) -> int {
	j := i
	for {
		for j < len(text) && text[j] != ' ' && text[j] != '\t' && !uv_path_end_char(text[j]) do j += 1
		if j >= len(text) || uv_path_end_char(text[j]) do return j
		// a space: the path goes on only to a word that goes on with a separator ("doe/My")
		k := j
		for k < len(text) && (text[k] == ' ' || text[k] == '\t') do k += 1
		w := k
		for w < len(text) && text[w] != ' ' && text[w] != '\t' && text[w] != '/' && text[w] != '\\' && !uv_path_end_char(text[w]) do w += 1
		if w >= len(text) || w == k || (text[w] != '/' && text[w] != '\\') do return j
		j = w
	}
}

// A file's last part (never its folder).
@(private = "file")
uv_base :: proc(path: string) -> string {
	if i := strings.last_index_any(path, "/\\"); i >= 0 do return path[i + 1:]
	return path
}

// What project_display_bases counts, over s (not the global State): the listed projects without a
// rename, by their folder's name. Every such project counts (the sidebar also leaves out hidden
// ones): at worst a project shows its label, which uv_project_label keeps from a browser.
@(private = "file")
uv_project_bases :: proc(s: ^State) -> map[string]Project_Display_Base {
	bases := make(map[string]Project_Display_Base, context.temp_allocator)
	for &q in s.projects {
		if q.group != .Projects || q.missing || q.name != "" do continue
		base := filepath.base(q.cwd)
		if cur, ok := bases[base]; ok {
			if cur.id != q.id do bases[base] = {count = cur.count + 1, id = cur.id}
		} else {
			bases[base] = {count = 1, id = q.id}
		}
	}
	return bases
}

// A project's name as the sidebar shows it (project_display_cached: its rename, else its folder's
// name, else (two of one name) its label), never Project.label as it is: that is its folder
// (short_label), so a browser or a hub gets only the folder's last part.
@(private = "file")
uv_project_label :: proc(p: ^Project, bases: map[string]Project_Display_Base, paths: bool) -> string {
	return uv_label(project_display_cached(p^, bases), paths)
}

// An account's label for a scope: a label that is a folder (two accounts of one name: the later
// is labelled by its folder, path_tilde) is its folder's name for a browser or a hub.
@(private = "package")
uv_label :: proc(label: string, paths: bool) -> string {
	if paths || strings.index_any(label, "/\\") < 0 do return label
	return uv_base(strings.trim_right(label, "/\\"))
}

// An agent profile without its account digest ("work-0123456789abcdef" -> "work"): the digest
// of an account folder is never shown (delegation_account_profile).
@(private = "file")
uv_profile :: proc(profile: string) -> string {
	n := len(profile)
	if n < 18 || profile[n - 17] != '-' do return profile
	for c in transmute([]u8)profile[n - 16:] do if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f') do return profile
	return profile[:n - 17]
}

@(private = "file")
uv_arr :: proc(b: ^strings.Builder, key: string, items: []string) {
	strings.write_string(b, key)
	strings.write_byte(b, '[')
	for x, i in items {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, x)
	}
	strings.write_byte(b, ']')
}

// A setting's current value (`,"value":…`), when Deckhand has one to show; never a flag or a
// confirmation policy, and no folder for a browser or a hub.
@(private = "file")
uv_setting_value :: proc(b: ^strings.Builder, s: ^State, row: ^Setting, cp: ^Ui_Control_Plane, paths: bool) {
	st := &s.settings
	B :: proc(b: ^strings.Builder, v: bool) {uv_b(b, `,"value":`, v)}
	S :: proc(b: ^strings.Builder, v: string) {uv_s(b, `,"value":`, v)}
	switch row.id {
	case "appearance":              S(b, enum_wire_name(st.appearance))
	case "look":                    S(b, enum_wire_name(st.theme))
	case "text_size":               S(b, enum_wire_name(st.text_size))
	case "term_text":               uv_u(b, `,"value":`, u64(max(st.term_text_pt, 0)))
	case "reduce_motion":           B(b, st.reduce_motion)
	case "dim_panes":               B(b, !st.dim_panes_off)
	case "prompt_rail":             B(b, !st.prompt_rail_off)
	case "update_checks":           B(b, !s.live.update.checks_off)
	case "keep_sessions":           B(b, st.keep_sessions)
	case "separate_core":           B(b, st.separate_core)
	case "tidy_projects":           B(b, !st.tidy_off)
	case "main_folder":             if paths do S(b, st.home_dir)
	case "bell_dock":               B(b, !st.bell_dock_off)
	case "agent_notify":            B(b, !st.notify_off)
	case "claude_skip_permissions": B(b, st.claude_skip_permissions)
	case "claude_inline":           B(b, !st.claude_inline_off)
	case "claude_usage_statusline": B(b, !st.claude_usage_statusline_off)
	case "claude_usage_background": B(b, !st.claude_usage_background_off)
	case "codex_full_access":       B(b, st.codex_full_access)
	case "codex_inline":            B(b, !st.codex_inline_off)
	case "pi_inline":               B(b, !st.pi_inline_off)
	case "agent_name":              S(b, st.agent_name != "" ? st.agent_name : AGENT_NAME_DEFAULT)
	case "atlas_model":             S(b, st.agent_model)
	case "atlas_learns":            B(b, st.atlas_learns)
	case "prompt_recall_enabled":   B(b, st.prompt_recall_enabled)
	case "memory_cross_project":    B(b, st.memory_cross_project)
	case "dial_mods":               S(b, enum_wire_name(st.dial_mods))
	case "dial_atlas_memory":       S(b, enum_wire_name(st.dial_atlas_memory))
	case "dial_atlas_skills":       S(b, enum_wire_name(st.dial_atlas_skills))
	case "memory_fts_retention_days": uv_u(b, `,"value":`, u64(max(st.memory_fts_retention_days, 0)))
	case "jobs_paused":             B(b, st.jobs_paused)
	case "pi_path":                 if paths do S(b, st.pi_path)
	case "mods_enabled":            B(b, st.mods_enabled)
	case "mod_allow_hide_rows":     B(b, st.mod_allow_hide_rows)
	case "remote_machines":         B(b, st.remote_machines)
	case "web_access":              B(b, st.web_access)
	case "web_listen":              if paths do S(b, st.web_listen)
	case "machines_reachable":      B(b, st.machines_reachable)
	case:
		if row.ext == "" do return
		for e in cp.pi_extensions do if e.name == row.ext {
			B(b, e.on)
			return
		}
		for c in st.pi_extensions do if c.name == row.ext {
			B(b, c.on)
			return
		}
	}
}

// The settings registry (all of SETTINGS, its sections and groups, as the page shows them),
// the looks, the harnesses, machines, web access, the safety dials and updates.
@(private = "file")
uv_settings :: proc(b: ^strings.Builder, s: ^State, cp: ^Ui_Control_Plane, paths: bool) {
	// A Crew destination is a registered local project, not a tab's working directory.
	if paths && cp.has_project {
		for &p in s.projects do if p.id == cp.project && p.machine == 0 && p.group == .Projects && !p.temp && !p.missing && p.cwd != "" {
			uv_s(b, `,"subagent_project":`, p.cwd)
			break
		}
	}
	uv_u(b, `,"count":`, u64(len(SETTINGS)))
	uv_s(b, `,"last_harness":`, enum_wire_name(s.settings.last_harness))
	strings.write_string(b, `,"groups":[`)
	for g in Setting_Group {
		if g != min(Setting_Group) do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, enum_wire_name(g))
		uv_s(b, `,"name":`, SETTING_GROUP_NAMES[g])
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"sections":[`)
	for sec in Setting_Section {
		if sec != min(Setting_Section) do strings.write_byte(b, ',')
		rows := 0
		for &r in SETTINGS do if r.section == sec do rows += 1
		uv_s(b, `{"id":`, enum_wire_name(sec))
		uv_s(b, `,"name":`, SETTING_SECTION_NAMES[sec])
		uv_s(b, `,"group":`, enum_wire_name(SETTING_SECTION_GROUP[sec]))
		uv_s(b, `,"keywords":`, SETTING_SECTION_KEYWORDS[sec])
		uv_u(b, `,"rows":`, u64(rows))
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"items":[`)
	for &r, i in SETTINGS {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, r.id)
		uv_s(b, `,"section":`, enum_wire_name(r.section))
		uv_s(b, `,"card":`, r.card)
		uv_s(b, `,"label":`, r.label)
		uv_s(b, `,"hint":`, r.hint)
		uv_s(b, `,"keywords":`, r.keywords)
		uv_s(b, `,"kind":`, enum_wire_name(r.kind))
		uv_s(b, `,"applies":`, enum_wire_name(r.applies))
		uv_s(b, `,"badge":`, SETTING_APPLIES_BADGES[r.applies])
		uv_b(b, `,"this_mac_only":`, setting_this_mac_only(&r))
		uv_b(b, `,"read_only":`, r.read_only)
		uv_b(b, `,"atlas":`, r.atlas)
		uv_s(b, `,"action":`, r.action)
		uv_s(b, `,"command":`, r.command)
		uv_s(b, `,"ext":`, r.ext)
		uv_arr(b, `,"also":`, r.also)
		strings.write_string(b, `,"choices":[`)
		for c, j in r.choices {
			if j > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"action":`, c.action)
			uv_s(b, `,"name":`, c.name)
			strings.write_byte(b, '}')
		}
		strings.write_byte(b, ']')
		uv_setting_value(b, s, &r, cp, paths)
		strings.write_byte(b, '}')
	}
	// the looks: the Lua package's (ui/deckhand/themes) and the compiled ones they mirror
	LOOKS :: [?][3]string{{"study06", "Study 06", "look_study06"}, {"graphite", "Graphite", "look_graphite"}, {"warm", "Warm", "look_warm"}, {"ghostty", "Ghostty", "look_ghostty"}}
	strings.write_string(b, `],"looks":[`)
	for l, i in LOOKS {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, l[0])
		uv_s(b, `,"name":`, l[1])
		uv_s(b, `,"theme":`, strings.concatenate({"deckhand.", l[0]}, context.temp_allocator))
		uv_s(b, `,"action":`, l[2])
		uv_b(b, `,"current":`, l[0] == enum_wire_name(s.settings.theme))
		strings.write_string(b, `,"appearances":["dark","light"]}`)
	}
	uv_u(b, `],"undo":{"change_id":`, cp.undo_change)
	uv_s(b, `,"area":`, cp.undo_area)
	if cp.undo_area == "harnesses" do uv_u(b, `,"project_id":`, cp.undo_project)
	uv_b(b, `},"project_harnesses_invalid":`, cp.project_harnesses_invalid)
	strings.write_string(b, `,"harnesses":[`)
	bases := uv_project_bases(s)
	labels := make(map[u64]string, context.temp_allocator)
	for &p in s.projects do if p.machine == 0 && p.group == .Projects do labels[p.id] = uv_project_label(&p, bases, paths)
	for &h, i in cp.harnesses {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, h.id)
		uv_s(b, `,"name":`, h.name)
		uv_b(b, `,"installed":`, h.installed)
		uv_s(b, `,"state":`, h.state)
		uv_s(b, `,"version":`, h.version)
		uv_b(b, `,"signed_out":`, h.signed_out)
		uv_b(b, `,"update_available":`, h.state == "too_old")
		uv_u(b, `,"flag_count":`, u64(h.flag_count))
		uv_s(b, `,"instruction_mode":`, h.instruction_mode)
		if cp.catalog_error == "" {
			for name, j in ([]string{"global_tools", "project_tools"}) {
				if j == 1 && !cp.has_project do break
				counts := j == 0 ? h.global_tools : h.project_tools
				fmt.sbprintf(b, `,"%s":{{"skills":%d,"subagents":%d,"extensions":%d,"mcp":%d,"prompts":%d}}`, name, counts[.Skills], counts[.Subagents], counts[.Extensions], counts[.MCP], counts[.Prompts])
			}
		}
		strings.write_string(b, `,"projects":[`)
		listed_project := false
		for &p in h.projects {
			label, listed := labels[p.project_id]
			if !listed do continue
			if listed_project do strings.write_byte(b, ',')
			listed_project = true
			uv_u(b, `{"project_id":`, p.project_id)
			uv_s(b, `,"name":`, label)
			uv_s(b, `,"account":`, !paths && strings.index_any(p.account, "/\\@") >= 0 ? "" : p.account)
			uv_s(b, `,"account_source":`, p.account_source)
			uv_s(b, `,"model_source":`, p.model_source)
			uv_s(b, `,"thinking_source":`, p.thinking_source)
			uv_s(b, `,"flags_source":`, p.flags_source)
			uv_u(b, `,"flag_count":`, u64(p.flag_count))
			if paths {
				uv_s(b, `,"model":`, p.model)
				uv_s(b, `,"thinking":`, p.thinking)
				uv_s(b, `,"flags":`, p.flags)
			}
			strings.write_byte(b, '}')
		}
		strings.write_string(b, `],"accounts":[`)
		listed := false
		for a in h.accounts {
			if !paths && strings.contains(a, "@") do continue
			if listed do strings.write_byte(b, ',')
			json_quote(b, uv_label(a, paths))
			listed = true
		}
		uv_s(b, `],"chosen":`, !paths && strings.contains(h.chosen, "@") ? "" : uv_label(h.chosen, paths))
		if !paths && strings.contains(h.launch_account, "@") do uv_b(b, `,"account_hidden":`, true)
		else if h.launch_account != "" do uv_s(b, `,"launch_account":`, uv_label(h.launch_account, paths))
		if h.project_account != "" && (paths || !strings.contains(h.project_account, "@")) do uv_s(b, `,"project_account":`, uv_label(h.project_account, paths))
		src := h.id == "agy" ? "antigravity" : h.id
		plan, usage := "", ""
		for &u in s.usage do if enum_wire_name(u.source) == src {
			plan, usage = u.plan, enum_wire_name(u.status)
			break
		}
		uv_s(b, `,"plan":`, plan)
		uv_s(b, `,"usage":`, usage)
		strings.write_byte(b, '}')
	}
	uv_b(b, `],"machines":{"enabled":`, s.settings.remote_machines)
	uv_b(b, `,"reachable":`, s.settings.machines_reachable)
	strings.write_string(b, `,"items":[`)
	for &m, i in s.machines {
		if i > 0 do strings.write_byte(b, ',')
		uv_u(b, `{"no":`, m.no)
		uv_s(b, `,"name":`, m.name)
		uv_s(b, `,"status":`, enum_wire_name(m.status))
		label, why, raw := machine_status_text(m)
		uv_s(b, `,"label":`, label)
		uv_s(b, `,"action":`, machine_action_label(m))
		if !paths && m.status == .Offline do why, _ = machine_offline_why(m.error, m.name)
		if why != "" do uv_s(b, `,"why":`, uv_red(why, paths))
		if paths && raw != "" do uv_s(b, `,"raw":`, raw)
		uv_s(b, `,"version":`, m.version)
		uv_s(b, `,"update":`, enum_wire_name(m.update))
		uv_s(b, `,"os":`, m.os)
		uv_s(b, `,"arch":`, m.arch)
		uv_b(b, `,"codex":`, m.codex)
		uv_b(b, `,"agy":`, m.agy)
		if paths do uv_s(b, `,"target":`, m.target)
		strings.write_byte(b, '}')
	}
	w := &s.live.web
	uv_b(b, `]},"web":{"enabled":`, s.settings.web_access)
	uv_b(b, `,"listening":`, w.listening)
	uv_b(b, `,"failed":`, w.error != "")
	uv_b(b, `,"pairing":`, w.pairing > 0)
	if paths do uv_s(b, `,"address":`, w.address)
	strings.write_string(b, `,"devices":[`)
	for &d, i in w.devices {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, d.id)
		uv_s(b, `,"name":`, d.name)
		uv_u(b, `,"paired":`, u64(max(d.paired, 0)))
		uv_u(b, `,"last_seen":`, u64(max(d.last_seen, 0)))
		uv_b(b, `,"linked":`, d.linked)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"push":"per_browser"}`)
	st := &s.settings
	uv_s(b, `,"safety":{"dial_mods":`, enum_wire_name(st.dial_mods))
	uv_s(b, `,"dial_atlas_memory":`, enum_wire_name(st.dial_atlas_memory))
	uv_s(b, `,"dial_atlas_skills":`, enum_wire_name(st.dial_atlas_skills))
	uv_b(b, `,"atlas_learns":`, st.atlas_learns)
	uv_b(b, `,"mods_enabled":`, st.mods_enabled)
	uv_b(b, `,"mods_paused":`, st.mods_paused)
	uv_arr(b, `,"propose_only":`, cp.propose_only)
	u := &s.live.update
	uv_s(b, `},"updates":{"current":`, u.current)
	uv_s(b, `,"phase":`, enum_wire_name(u.phase))
	uv_s(b, `,"latest":`, u.release.version)
	uv_b(b, `,"offered":`, u.offered)
	uv_b(b, `,"dismissed":`, u.dismissed)
	uv_s(b, `,"message":`, uv_text(u.message, paths))
	uv_s(b, `,"effects":`, uv_text(u.effects, paths))
	uv_b(b, `,"checks_off":`, u.checks_off)
	uv_b(b, `,"can_install":`, u.can_install)
	uv_s(b, `,"cannot":`, uv_text(u.cannot, paths))
	uv_b(b, `,"signed":`, u.release.has_sig)
	uv_b(b, `,"checksum":`, u.release.has_sha)
	uv_u(b, `,"last_ok":`, u64(max(u.last_ok, 0)))
	strings.write_string(b, `},"shortcuts":{"action":"shortcuts","widget":"shortcuts"}`)
}

@(private = "file")
uv_resolution :: proc(b: ^strings.Builder, key: string, r: ^Tool_Resolution, paths: bool) {
	strings.write_string(b, key)
	uv_b(b, `{"on":`, r.on)
	uv_s(b, `,"source":`, RESOLVE_SOURCE_NAMES[r.source])
	uv_s(b, `,"reason":`, uv_text(r.reason, paths))
	uv_s(b, `,"global":`, ACTIVATION_MODE_NAMES[r.activation.global])
	uv_s(b, `,"workspace":`, ACTIVATION_MODE_NAMES[r.activation.workspace])
	uv_s(b, `,"origin":`, r.activation.origin)
	uv_s(b, `,"runtime":`, TOOL_RUNTIME_STATE_NAMES[r.runtime])
	uv_s(b, `,"apply":`, CAP_APPLY_NAMES[r.apply])
	uv_s(b, `,"next_action":`, r.next_action)
	strings.write_string(b, `,"steps":[`)
	for x, i in r.steps {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"step":`, x.step)
		uv_s(b, `,"outcome":`, uv_text(x.outcome, paths))
		strings.write_byte(b, '}')
	}
	strings.write_string(b, "]}")
}

// The open document of a file (doc_service.odin's row in State.docs), 0 if none.
@(private = "file")
uv_doc :: proc(s: ^State, path: string) -> (id: u64, dirty: bool) {
	if path == "" do return
	for &d in s.docs do if d.path == path do return u64(d.id), d.dirty
	return
}

@(private = "file")
uv_workspace_label :: proc(w: ^Ui_Cp_Workspace, paths: bool) -> string {
	return w.label != "" ? uv_label(w.label, paths) : paths ? w.key : uv_base(w.key)
}

// The tool library: kinds, adapters, the capability matrix, every definition resolved globally
// and in the focused project, the workspace comparison, setup templates and their links, and the
// effective instruction plans.
@(private = "file")
uv_tools :: proc(b: ^strings.Builder, s: ^State, cp: ^Ui_Control_Plane, paths, browser: bool) {
	strings.write_string(b, `,"kinds":[`)
	for k in Cap_Kind {
		if k != min(Cap_Kind) do strings.write_byte(b, ',')
		json_quote(b, CAP_KIND_NAMES[k])
	}
	strings.write_string(b, `],"adapters":[`)
	for a, i in harness_adapters() {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, a.id)
		uv_s(b, `,"name":`, a.name)
		uv_b(b, `,"builtin":`, a.builtin)
		strings.write_string(b, `,"order":[`)
		for k, j in a.instruction_order {
			if j > 0 do strings.write_byte(b, ',')
			json_quote(b, INSTRUCTION_LAYER_KIND_NAMES[k])
		}
		strings.write_byte(b, ']')
		uv_arr(b, `,"native_files":`, a.native_files)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"caps":[`)
	for r, i in harness_caps_rows() {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"harness":`, r.harness)
		uv_s(b, `,"kind":`, CAP_KIND_NAMES[r.kind])
		strings.write_string(b, `,"ops":[`)
		n := 0
		for op in r.ops {
			if n > 0 do strings.write_byte(b, ',')
			n += 1
			json_quote(b, CAP_OP_NAMES[op])
		}
		strings.write_byte(b, ']')
		uv_s(b, `,"apply":`, CAP_APPLY_NAMES[r.apply])
		uv_s(b, `,"note":`, r.note)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"project":`)
	if cp.has_project {
		label := ""
		bases := uv_project_bases(s)
		for &p in s.projects do if p.id == cp.project do label = uv_project_label(&p, bases, paths)
		uv_u(b, `{"id":`, cp.project)
		uv_s(b, `,"label":`, label)
		uv_s(b, `,"harness":`, cp.harness)
		if paths do uv_s(b, `,"workspace":`, cp.workspace)
		strings.write_byte(b, '}')
	} else do strings.write_string(b, "null")
	uv_s(b, `,"catalog":{"error":`, uv_text(cp.catalog_error, paths))
	strings.write_string(b, `,"items":[`)
	for &t, i in cp.tools {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, t.global.id)
		uv_s(b, `,"name":`, t.name)
		uv_s(b, `,"kind":`, t.global.kind)
		uv_s(b, `,"owner":`, t.owner)
		uv_s(b, `,"origin":`, paths ? t.origin : uv_base(t.origin))
		uv_s(b, `,"version":`, t.version)
		uv_b(b, `,"local":`, t.local)
		uv_b(b, `,"locked":`, t.locked)
		uv_b(b, `,"found_by_harness":`, t.found_by_harness)
		if paths && t.global.kind == "prompts" {
			doc, dirty := uv_doc(s, t.origin)
			uv_u(b, `,"doc":`, doc)
			uv_b(b, `,"dirty":`, dirty)
		}
		uv_b(b, `,"assign":{"all":`, t.all)
		uv_u(b, `,"on":`, u64(t.on))
		uv_u(b, `,"of":`, u64(t.of))
		if cp.assignments {
			strings.write_string(b, `,"projects":[`)
			for p, j in t.projects {
				if j > 0 do strings.write_byte(b, ',')
				uv_u(b, `{"ws":`, p.ws.project)
				uv_s(b, `,"label":`, uv_workspace_label(p.ws, paths))
				uv_s(b, `,"set":`, ACTIVATION_MODE_NAMES[p.set])
				uv_b(b, `,"on":`, p.on)
				uv_s(b, `,"why":`, uv_text(p.why, paths))
				strings.write_byte(b, '}')
			}
			strings.write_byte(b, ']')
		}
		strings.write_byte(b, '}')
		uv_resolution(b, `,"global":`, &t.global, paths)
		if cp.has_project do uv_resolution(b, `,"here":`, &t.project, paths)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, "]}")
	if cp.assignments {
		strings.write_string(b, `,"compare":{"workspaces":[`)
		for &w, i in cp.workspaces {
			if i > 0 do strings.write_byte(b, ',')
			uv_u(b, `{"project":`, w.project)
			uv_s(b, `,"label":`, uv_workspace_label(&w, paths))
			if paths do uv_s(b, `,"key":`, w.key)
			strings.write_byte(b, '}')
		}
		strings.write_string(b, `],"rows":[`)
		for &c, i in cp.compare {
			if i > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"id":`, c.id)
			uv_b(b, `,"global_on":`, c.global_on)
			uv_b(b, `,"differs":`, c.differs)
			strings.write_string(b, `,"cells":[`)
			for x, j in c.cells {
				if j > 0 do strings.write_byte(b, ',')
				uv_b(b, `{"on":`, x.on)
				uv_s(b, `,"source":`, RESOLVE_SOURCE_NAMES[x.source])
				strings.write_byte(b, '}')
			}
			strings.write_string(b, "]}")
		}
		strings.write_string(b, "]}")
	}
	uv_s(b, `,"templates":{"error":`, uv_text(cp.templates_error, paths))
	strings.write_string(b, `,"items":[`)
	for &t, i in cp.templates {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, t.id)
		uv_u(b, `,"rev":`, t.rev)
		uv_s(b, `,"name":`, t.name)
		uv_s(b, `,"harness":`, t.harness)
		uv_s(b, `,"model":`, t.model)
		uv_s(b, `,"source":`, t.provenance.source)
		uv_s(b, `,"created_from":`, uv_text(t.provenance.created_from, paths))
		uv_u(b, `,"history":`, u64(len(t.history)))
		strings.write_string(b, `,"selections":[`)
		for x, j in t.selections {
			if j > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"id":`, x.id)
			uv_s(b, `,"mode":`, x.mode)
			strings.write_byte(b, '}')
		}
		strings.write_string(b, "]}")
	}
	strings.write_string(b, `],"links":[`)
	for &l, i in cp.links {
		if i > 0 do strings.write_byte(b, ',')
		uv_u(b, `{"project":`, l.project)
		uv_s(b, `,"label":`, l.label != "" ? uv_label(l.label, paths) : paths ? l.link.project_id : uv_base(l.link.project_id))
		if paths do uv_s(b, `,"key":`, l.link.project_id)
		uv_s(b, `,"template":`, l.link.template_id)
		uv_s(b, `,"mode":`, l.link.mode)
		uv_u(b, `,"pinned_rev":`, l.link.pinned_rev)
		uv_u(b, `,"applied_rev":`, l.link.applied_rev)
		strings.write_string(b, `,"overrides":[`)
		for x, j in l.link.overrides {
			if j > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"id":`, x.id)
			uv_s(b, `,"mode":`, x.mode)
			strings.write_byte(b, '}')
		}
		uv_u(b, `],"preview":{"rev":`, l.preview.rev)
		strings.write_string(b, `,"items":[`)
		for x, j in l.preview.items {
			if j > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"id":`, x.id)
			uv_s(b, `,"mode":`, x.mode)
			uv_s(b, `,"status":`, TEMPLATE_SYNC_STATUS_NAMES[x.status])
			uv_s(b, `,"reason":`, uv_text(x.reason, paths))
			uv_b(b, `,"change":`, x.change)
			strings.write_byte(b, '}')
		}
		uv_arr(b, `],"removed":`, l.preview.removed[:])
		strings.write_string(b, "}}")
	}
	doc, dirty := uv_doc(s, cp.shared_path)
	uv_u(b, `]},"instructions":{"shared":{"doc":`, doc)
	uv_b(b, `,"dirty":`, dirty)
	uv_b(b, `,"present":`, cp.shared_path != "")
	if paths do uv_s(b, `,"path":`, cp.shared_path)
	strings.write_string(b, `},"project_files":[`)
	// Use the exact path even for an instruction file that hasn't been created.
	root := browser && cp.has_project ? ui_web_files_root() : ""
	if (paths || browser) && cp.has_project && cp.workspace != "" do for name, i in PROJECT_INSTRUCTION_FILES {
		if i > 0 do strings.write_byte(b, ',')
		path := fmt.tprintf("%s/%s", strings.trim_right(cp.workspace, "/"), name)
		d, changed := uv_doc(s, path)
		uv_s(b, `{"name":`, name)
		uv_b(b, `,"present":`, cp.project_files_present[i])
		if paths {
			uv_s(b, `,"path":`, path)
			uv_u(b, `,"doc":`, d)
			uv_b(b, `,"dirty":`, changed)
		} else if root != cp.workspace {
			uv_s(b, `,"reason":`, "Switch Files to the project checkout")
		} else {
			create: bool
			if handle := ui_web_project_file(root, name, &create); handle != "" {
				uv_s(b, `,"handle":`, handle)
				if create do uv_b(b, `,"create":`, true)
			} else do uv_s(b, `,"reason":`, "Project file unavailable in Files")
		}
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"plans":[`)
	for &p, i in cp.plans {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"harness":`, p.plan.harness)
		for &h in cp.harnesses do if h.id == p.plan.harness do uv_s(b, `,"mode":`, h.instruction_mode)
		uv_s(b, `,"apply":`, CAP_APPLY_NAMES[p.plan.apply])
		uv_s(b, `,"evidence":`, p.evidence)
		uv_s(b, `,"reason":`, uv_text(p.reason, paths))
		uv_u(b, `,"change_id":`, p.change_id)
		uv_u(b, `,"bytes":`, u64(len(p.plan.managed_text)))
		if paths do uv_s(b, `,"destination":`, p.destination)
		strings.write_string(b, `,"conflicts":[`)
		for x, j in p.plan.conflicts {
			if j > 0 do strings.write_byte(b, ',')
			json_quote(b, uv_text(x, paths))
		}
		strings.write_string(b, `],"layers":[`)
		for &l, j in p.plan.layers {
			if j > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"kind":`, INSTRUCTION_LAYER_KIND_NAMES[l.kind])
			uv_s(b, `,"delivery":`, INSTRUCTION_DELIVERY_NAMES[l.delivery])
			uv_s(b, `,"reason":`, uv_text(l.reason, paths))
			uv_u(b, `,"bytes":`, u64(max(l.bytes, 0)))
			uv_b(b, `,"present":`, l.digest != "")
			uv_s(b, `,"name":`, uv_base(l.path))
			ldoc, ldirty := uv_doc(s, l.path)
			uv_u(b, `,"doc":`, ldoc)
			uv_b(b, `,"dirty":`, ldirty)
			if paths do uv_s(b, `,"path":`, l.path)
			strings.write_byte(b, '}')
		}
		strings.write_string(b, "]}")
	}
	uv_arr(b, `],"unsupported":`, cp.unsupported)
	uv_u(b, `},"undo":{"change_id":`, cp.undo_change)
	uv_s(b, `,"area":`, cp.undo_area)
	strings.write_byte(b, '}')
}

// Agent access (D16): who may change what, where, until when; the history groups to undo. No
// account digest in a profile; a file target's path only for this Mac's window.
@(private = "file")
uv_access :: proc(b: ^strings.Builder, cp: ^Ui_Control_Plane, paths: bool) {
	target :: proc(b: ^strings.Builder, tg: Grant_Target, paths: bool) {
		uv_s(b, `{"kind":`, GRANT_TARGET_KIND_NAMES[tg.kind])
		if tg.kind == .File && !paths {
			uv_s(b, `,"id":`, "")
			uv_s(b, `,"label":`, "a file on this Mac")
		} else {
			uv_s(b, `,"id":`, tg.id)
			uv_s(b, `,"label":`, tg.kind == .File ? uv_base(tg.id) : tg.id)
		}
		strings.write_byte(b, '}')
	}
	uv_s(b, `,"access":{"error":`, uv_text(cp.grants_error, paths))
	uv_arr(b, `,"propose_only":`, cp.propose_only)
	strings.write_string(b, `,"grants":[`)
	for &x, i in cp.grants {
		g := &x.grant
		if i > 0 do strings.write_byte(b, ',')
		uv_u(b, `{"id":`, g.id)
		uv_s(b, `,"harness":`, g.agent.harness)
		uv_s(b, `,"profile":`, uv_profile(g.agent.profile))
		uv_s(b, `,"machine":`, g.machine)
		strings.write_string(b, `,"actions":[`)
		n := 0
		for a in g.actions {
			if n > 0 do strings.write_byte(b, ',')
			n += 1
			json_quote(b, GRANT_ACTION_NAMES[a])
		}
		strings.write_string(b, `],"targets":[`)
		for tg, j in g.targets {
			if j > 0 do strings.write_byte(b, ',')
			target(b, tg, paths)
		}
		uv_s(b, `],"duration":`, GRANT_DURATION_NAMES[g.duration])
		uv_s(b, `,"created_from":`, GRANT_SOURCE_NAMES[g.created_from])
		uv_u(b, `,"created_ts":`, u64(max(g.created_ts, 0)))
		uv_u(b, `,"last_used_ts":`, u64(max(g.last_used_ts, 0)))
		uv_s(b, `,"state":`, x.state)
		uv_s(b, `,"ended":`, uv_text(g.ended, paths))
		uv_u(b, `,"groups":`, u64(max(g.groups, 0)))
		uv_u(b, `,"undone_groups":`, u64(max(g.undone_groups, 0)))
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"groups":[`)
	for &g, i in cp.groups {
		if i > 0 do strings.write_byte(b, ',')
		uv_u(b, `{"id":`, g.id)
		uv_u(b, `,"grant":`, g.grant_id)
		strings.write_string(b, `,"target":`)
		target(b, g.target, paths)
		uv_u(b, `,"opened_ts":`, u64(max(g.opened_ts, 0)))
		uv_u(b, `,"last_ts":`, u64(max(g.last_ts, 0)))
		uv_u(b, `,"commits":`, u64(max(g.commits, 0)))
		uv_s(b, `,"state":`, GRANT_GROUP_STATE_NAMES[g.state])
		strings.write_byte(b, '}')
	}
	strings.write_string(b, "]}")
}

// ---- W11 automation: Atlas (D10, with the Ship's Log) and Jobs (D11) ----

// A number that may be negative or fractional, as a whole number (minutes, rates: display only).
@(private = "file")
uv_n :: proc(b: ^strings.Builder, key: string, v: f64) {
	uv_u(b, key, v > 0 ? u64(v + 0.5) : 0)
}

// A text the user reads in a list: its secrets redacted (redact_secrets), and for a browser or
// a hub its paths by their last part (uv_text).
@(private)
uv_red :: proc(text: string, paths: bool) -> string {
	if text == "" do return ""
	return uv_text(redact_secrets(text), paths)
}

// Atlas's home tab (its pi, the Chat's terminal): the Home session's first pi tab (0 = none).
@(private = "file")
uv_atlas_tab :: proc(s: ^State) -> (session, tab: u64) {
	for &os in s.open_sessions {
		if !os.home && os.id != s.home do continue
		for &t in os.tabs do if _, is := t.kind.(Pi_Tab); is do return os.id, t.id
		return os.id, 0
	}
	return s.home, 0
}

@(private = "file")
uv_atlas :: proc(b: ^strings.Builder, s: ^State, cp: ^Ui_Control_Plane, paths: bool) {
	st := &s.settings
	a := &cp.atlas
	session, tab := uv_atlas_tab(s)
	uv_s(b, `,"status":{"model":`, uv_text(st.agent_model, paths))
	uv_u(b, `,"pending_proposals":`, u64(max(0, a.proposals.count)))
	uv_s(b, `},"notes_warning":`, uv_red(a.notes_warning, paths))
	strings.write_string(b, `,"dismissed_log":[`)
	for &d, i in a.dismissed.entries {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, uv_label(d.id, paths))
		uv_s(b, `,"summary":`, uv_red(d.summary, paths))
		uv_s(b, `,"reason":`, uv_red(d.reason, paths))
		uv_u(b, `,"created_ts":`, u64(max(d.created_ts, 0)))
		strings.write_byte(b, '}')
	}
	uv_s(b, `],"name":`, st.agent_name != "" ? st.agent_name : AGENT_NAME_DEFAULT)
	uv_u(b, `,"session":`, session)
	uv_u(b, `,"tab":`, tab)
	uv_b(b, `,"gathered":`, cp.gathered)
	uv_s(b, `,"safety":{"dial_mods":`, enum_wire_name(st.dial_mods))
	uv_s(b, `,"dial_atlas_memory":`, enum_wire_name(st.dial_atlas_memory))
	uv_s(b, `,"dial_atlas_skills":`, enum_wire_name(st.dial_atlas_skills))
	uv_b(b, `,"atlas_learns":`, st.atlas_learns)
	uv_b(b, `,"mods_enabled":`, st.mods_enabled)
	uv_b(b, `,"mods_paused":`, st.mods_paused)
	strings.write_byte(b, '}')
	// the Inbox
	uv_s(b, `,"inbox":{"error":`, uv_red(a.proposals_error, paths))
	uv_u(b, `,"count":`, u64(max(a.proposals.count, 0)))
	strings.write_string(b, `,"items":[`)
	inbox_items := 0
	for &p in a.proposals.proposals {
		if !proposal_is_active_kind(p.kind) do continue
		inbox_items += 1
		if inbox_items > 1 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, p.id)
		uv_s(b, `,"kind":`, p.kind)
		uv_b(b, `,"retired":`, false)
		uv_s(b, `,"summary":`, uv_red(p.summary, paths))
		uv_u(b, `,"created_ts":`, u64(max(p.created_ts, 0)))
		uv_s(b, `,"why":`, uv_red(p.why, paths))
		uv_s(b, `,"scope":`, uv_red(proposal_format_inline_scope(p.scope_projects, p.scope_harnesses, p.scope_models), paths))
		uv_u(b, `,"seen_sessions":`, u64(max(p.seen_sessions, 0)))
		uv_s(b, `,"provenance":`, "atlas")
		uv_s(b, `,"delivery":`, uv_red(p.delivery, paths))
		uv_s(b, `,"target":`, uv_base(p.target_file))
		uv_s(b, `,"preview":`, uv_red(p.preview, paths))
		uv_s(b, `,"conflict":`, uv_red(p.conflict_note, paths))
		uv_s(b, `,"similar":`, uv_red(p.similar_to, paths))
		uv_s(b, `,"custom":`, p.custom_cmd_type) // the command's type only: never its arguments
		strings.write_byte(b, '}')
	}
	uv_u(b, `]},"undo":{"change_id":`, cp.undo_area == "atlas" ? cp.undo_change : 0)
	// Memory: the switches, the index and the newest notes
	uv_b(b, `},"memory":{"indexing":`, s.memory_indexing)
	uv_b(b, `,"atlas_learns":`, st.atlas_learns)
	uv_b(b, `,"prompt_recall":`, st.prompt_recall_enabled)
	uv_b(b, `,"cross_project":`, st.memory_cross_project)
	uv_u(b, `,"fts_retention_days":`, u64(max(st.memory_fts_retention_days, 0)))
	uv_s(b, `,"error":`, uv_red(a.memory_error, paths))
	uv_u(b, `,"total":`, u64(max(a.memory.total, 0)))
	uv_b(b, `,"has_more":`, a.memory.has_more)
	uv_s(b, `,"next_cursor":`, uv_text(a.memory.next_cursor, paths))
	m := &a.memory.capacities
	uv_u(b, `,"capacities":{"user_used":`, u64(max(m.user_used, 0)))
	uv_u(b, `,"user_cap":`, u64(max(m.user_cap, 0)))
	uv_u(b, `,"memory_used":`, u64(max(m.memory_used, 0)))
	uv_u(b, `,"memory_cap":`, u64(max(m.memory_cap, 0)))
	strings.write_string(b, `},"recent":[`)
	uv_memory_items(b, a.memory.items, paths)
	// the Ship's Log (Activity & Audit): the ledger's changes, newest first, and adoptions
	uv_s(b, `]},"log":{"error":`, uv_red(a.ledger_error != "" ? a.ledger_error : a.ledger.reject_reason, paths))
	uv_b(b, `,"rejected":`, a.ledger.rejected)
	strings.write_string(b, `,"items":[`)
	for &c, i in a.ledger.changes {
		if i > 0 do strings.write_byte(b, ',')
		uv_u(b, `{"change_id":`, c.change_id)
		uv_u(b, `,"ts":`, u64(max(c.ts, 0)))
		uv_s(b, `,"actor":`, uv_red(c.who, paths))
		uv_s(b, `,"kind":`, c.kind)
		uv_s(b, `,"action":`, c.action)
		uv_s(b, `,"entry":`, paths ? c.entry_id : uv_base(c.entry_id))
		uv_s(b, `,"summary":`, uv_red(c.diff_summary != "" ? c.diff_summary : c.why, paths))
		uv_s(b, `,"why":`, uv_red(c.why, paths))
		uv_b(b, `,"undoable":`, c.undoable)
		uv_u(b, `,"linked":`, c.linked_change_id)
		strings.write_byte(b, '}')
	}
	uv_s(b, `],"adoptions_error":`, uv_red(a.adoptions_error, paths))
	strings.write_string(b, `,"adoptions":[`)
	for &x, i in a.adoptions.adoptions {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, x.id)
		uv_s(b, `,"kind":`, x.kind)
		uv_s(b, `,"harness":`, x.harness)
		uv_s(b, `,"name":`, uv_base(strings.trim_right(x.source_path, "/\\")))
		uv_u(b, `,"ts":`, u64(max(x.ts, 0)))
		uv_b(b, `,"restored":`, x.restored)
		uv_b(b, `,"archived":`, x.archived)
		if paths {
			uv_s(b, `,"source":`, x.source_path)
			uv_s(b, `,"dest":`, x.dest_path)
		}
		strings.write_byte(b, '}')
	}
	// Mods: each with what may be done to it now
	uv_b(b, `]},"mods":{"enabled":`, a.mods.enabled || st.mods_enabled)
	uv_b(b, `,"paused":`, st.mods_paused)
	uv_s(b, `,"dial":`, enum_wire_name(st.dial_mods))
	uv_s(b, `,"error":`, uv_red(a.mods_error, paths))
	uv_b(b, `,"loading":`, a.mods_loading) // a window's core has not sent its list yet
	strings.write_string(b, `,"items":[`)
	for &x, i in a.mods.mods {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, x.id)
		uv_s(b, `,"name":`, x.name)
		uv_s(b, `,"version":`, x.version)
		uv_s(b, `,"description":`, uv_red(x.description, paths))
		uv_s(b, `,"created_by":`, x.created_by)
		uv_s(b, `,"status":`, x.status)
		uv_s(b, `,"hold":`, x.hold)
		uv_s(b, `,"hash":`, x.hash)
		uv_s(b, `,"approved_hash":`, x.approved_hash)
		uv_b(b, `,"has_previous":`, x.has_previous)
		uv_arr(b, `,"caps":`, x.caps)
		uv_arr(b, `,"pending_caps":`, x.pending_caps)
		uv_u(b, `,"errors":`, u64(max(x.errors, 0)))
		uv_s(b, `,"last_error":`, uv_red(x.last_error, paths))
		uv_b(b, `,"archived":`, x.archived)
		// its card on the Mods page (mod_open.odin): glyph, what a click does (from the approved
		// version) and that in Deckhand's words, its uses and when it was last used ("" never)
		uv_s(b, `,"icon":`, x.icon)
		uv_s(b, `,"open":`, x.open)
		title := ""
		if kind, target, ok := mod_open_parse(x.open); ok && kind == .Action do for a in x.actions do if a.action_id == target do title = a.title
		uv_s(b, `,"open_label":`, mod_open_label(x.open, title))
		uv_s(b, `,"claim":`, uv_red(x.claim, paths))
		uv_u(b, `,"use_count":`, u64(max(x.use_count, 0)))
		uv_s(b, `,"last_used":`, usage_age_text(x.last_used_ts, time.now()._nsec / 1_000_000_000))
		strings.write_string(b, `,"actions":[`)
		for a, j in x.actions {
			if j > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"id":`, a.action_id)
			uv_s(b, `,"title":`, a.title)
			strings.write_byte(b, '}')
		}
		strings.write_string(b, "]}")
	}
	strings.write_string(b, "]}")
}

// One job's row beyond what it had (W11): its owner kind and project, its note's limits, model
// and prompt, where it runs (this Mac's window only; never its run folders), and its run history.
@(private = "file")
uv_job :: proc(b: ^strings.Builder, s: ^State, j: ^Job_Row, cp: ^Ui_Control_Plane, paths: bool) {
	v: ^Job_View
	for &x in cp.jobs do if x.id == j.id do v = &x
	uv_s(b, `,"owner_kind":`, enum_wire_name(j.owner))
	// the owning project: the core's Job_View, else the row's own (the window's view has no
	// snapshot: its Project scope must still list the workspace's jobs)
	owner := v != nil ? v.owner_project : 0
	if v == nil do if o := job_owner_of(j^, owner_projects()); o.kind == .Project do owner = o.project
	uv_u(b, `,"owner_project":`, owner)
	uv_s(b, `,"for_project":`, paths ? j.project : uv_base(j.project))
	uv_u(b, `,"machine":`, j.machine)
	uv_s(b, `,"paused_why":`, uv_red(j.paused_why, paths))
	uv_s(b, `,"error":`, uv_red(j.err, paths))
	strings.write_string(b, `,"warnings":[`)
	for w, i in j.warnings {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, uv_red(w, paths))
	}
	strings.write_string(b, `],"needs_you":[`)
	for w, i in j.needs_you {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, uv_red(w, paths))
	}
	strings.write_string(b, `],"history":[`)
	for w, i in j.recent {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, uv_red(w, paths))
	}
	strings.write_byte(b, ']')
	uv_s(b, `,"last_run":`, j.last_run)
	uv_s(b, `,"harness":`, "pi") // a job's agent is pi (jobs_run.odin)
	if paths do uv_s(b, `,"folder":`, j.folder) // never its run folder (the header's rule, every scope)
	uv_job_preview(b, j, paths)
}

@(private = "package")
uv_job_preview :: proc(b: ^strings.Builder, j: ^Job_Row, paths: bool) {
	// Valid definitions always have a step. A pre-preview core supplies none;
	// its zero-value access and notification enums are not actual settings.
	if j.steps == 0 do return
	uv_s(b, `,"model":`, uv_text(j.model, paths))
	uv_s(b, `,"prompt":`, uv_text(j.preview, paths))
	uv_s(b, `,"access":`, enum_wire_name(j.access))
	uv_s(b, `,"notify":`, enum_wire_name(j.notify))
	uv_u(b, `,"timeout":`, u64(max(j.timeout, 0)))
	uv_u(b, `,"max_turns":`, u64(max(j.max_turns, 0)))
	uv_u(b, `,"steps":`, u64(max(j.steps, 0)))
}

// The jobs' globals. Owner choices come from workspaces.items, never another scan of s.projects.
@(private = "file")
uv_jobs :: proc(b: ^strings.Builder, s: ^State, cp: ^Ui_Control_Plane, paths: bool) {
	l := &s.settings.job_limits
	uv_b(b, `,"paused":`, s.settings.jobs_paused)
	uv_u(b, `,"limits":{"timeout":`, u64(max(l.timeout, 0)))
	uv_u(b, `,"concurrency":`, u64(max(l.concurrency, 0)))
	uv_u(b, `,"max_turns":`, u64(max(l.max_turns, 0)))
	strings.write_string(b, `},"runs":[`)
	n := 0
	for &v in cp.jobs {
		if !v.running do continue
		if n > 0 do strings.write_byte(b, ',')
		n += 1
		uv_s(b, `{"id":`, v.run)
		uv_s(b, `,"job_id":`, v.id)
		uv_s(b, `,"status":`, "running")
		uv_u(b, `,"started_at":`, u64(max(v.started, 0)))
		uv_u(b, `,"duration":`, u64(max(v.duration, 0)))
		uv_u(b, `,"turns":`, u64(max(v.turns, 0)))
		uv_u(b, `,"exit_code":`, u64(max(v.exit_code, 0)))
		uv_s(b, `,"log_tail":`, uv_text(v.log_tail, paths)) // redacted (jobs_view), no folder for a browser or a hub
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
}

// Absent means no collision. Crew only needs to distinguish pi precedence from a
// name collision; don't forward the detailed account and file lists.
@(private = "file")
uv_subagent_collision :: proc(b: ^strings.Builder, shadows: []Atlas_Wire_Subagent_Shadow) {
	if len(shadows) == 0 do return
	for &x in shadows do if x.pi_native_wins {
		uv_b(b, `,"pi_native_wins":`, true)
		return
	}
	uv_b(b, `,"pi_native_wins":`, false)
}

// Current editing choices, separate from the display labels in SETTINGS. Sensitive
// fields (flags, one-time pairing reply) live only in the bundled window selector.
@(private = "file")
uv_preferences :: proc(b: ^strings.Builder, st: ^Settings, cp: ^Ui_Control_Plane, paths: bool) {
	uv_s(b, `,"agent_name":`, uv_text(st.agent_name != "" ? st.agent_name : AGENT_NAME_DEFAULT, paths))
	uv_u(b, `,"memory_fts_retention":`, u64(max(0, st.memory_fts_retention_days)))
	if paths {
		uv_s(b, `,"pi_path":`, st.pi_path)
		uv_s(b, `,"web_listen":`, st.web_listen)
	}
	strings.write_string(b, `,"choices":{"safety":["strict","balanced","free"],"confirm_policy":["ask","trusted","auto"],"close_confirm":["auto","always","never"],"memory_fts_retention":[30,90,365,0]`)
	uv_arr(b, `,"os":`, slice.enumerated_array(&OS_WHEN_NAMES)[1:])
	uv_arr(b, `,"sound":`, slice.enumerated_array(&BELL_SOUND_NAMES)[1:])
	strings.write_string(b, `,"models":[`)
	for m, i in cp.models {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, uv_text(m.id, paths))
		uv_b(b, `,"thinking":`, m.thinking)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `]},"notifications":[`)
	for g, i in Bell_Group {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"kind":`, enum_wire_name(g))
		uv_b(b, `,"bell":`, g not_in st.bell_off)
		uv_s(b, `,"os":`, OS_WHEN_NAMES[bell_os_when(st^, g)])
		uv_s(b, `,"sound":`, BELL_SOUND_NAMES[bell_sound_of(st^, g)])
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"confirm_policy":[`)
	if paths do for caller in ([]Caller_Kind{.Script, .Control, .Panel}) do for class in Command_Class {
		if caller != .Script || class != min(Command_Class) do strings.write_byte(b, ',')
		uv_s(b, `{"caller":`, enum_wire_name(caller))
		uv_s(b, `,"class":`, enum_wire_name(class))
		uv_s(b, `,"mode":`, enum_wire_name(st.confirm[caller][class]))
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"close_confirm":[`)
	for kind, i in Tab_Kind_Id {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"tab_kind":`, enum_wire_name(kind))
		uv_s(b, `,"rule":`, enum_wire_name(st.confirm_close[kind]))
		strings.write_byte(b, '}')
	}
	l := st.job_limits
	fmt.sbprintf(b, `],"job_limits":{{"max_cost":%g,"timeout":%d,"max_turns":%d,"day":%g,"week":%g,"month":%g,"concurrency":%d,"loop_calls":%d,"stall":%d,"fail_pause":%d}}`, l.max_cost, l.timeout, l.max_turns, l.day, l.week, l.month, l.concurrency, l.loop_calls, l.stall, l.fail_pause)
	for id in ([]string{"claude", "codex", "agy"}) {
		fmt.sbprintf(b, `,"%s_accounts":[`, id)
		for &h in cp.harnesses do if h.id == id {
			if id == "codex" && !h.installed do continue
			listed := false
			if id == "agy" {
				for a in h.agy_accounts {
					// An account command accepts a label. Never turn a path into a
					// basename here: it might address a different account.
					if !paths && strings.index_any(a.label, "/\\@") >= 0 do continue
					if listed do strings.write_byte(b, ',')
					listed = true
					uv_s(b, `{"id":`, paths ? a.name : a.label)
					uv_s(b, `,"name":`, a.label)
					uv_b(b, `,"is_default":`, a.chosen)
					uv_b(b, `,"can_remove":`, a.source != .Default && !a.keyring)
					if paths {
						uv_s(b, `,"method":`, agy_method_label(a.method))
						uv_s(b, `,"sign_in":`, enum_wire_name(a.sign_in))
						if a.models >= 0 do uv_u(b, `,"models":`, u64(a.models))
						if a.missing do uv_b(b, `,"missing":`, true)
					}
					strings.write_byte(b, '}')
				}
				continue
			}
			for a, i in h.accounts {
				if !paths && strings.index_any(a, "/\\@") >= 0 do continue
				if listed do strings.write_byte(b, ',')
				listed = true
				uv_s(b, `{"id":`, a)
				uv_s(b, `,"name":`, a)
				uv_b(b, `,"is_default":`, a == h.chosen)
				uv_b(b, `,"can_remove":`, a != h.shell_account)
				if paths && id == "codex" && i < len(h.codex_login) do uv_s(b, `,"sign_in":`, enum_wire_name(h.codex_login[i]))
				strings.write_byte(b, '}')
			}
		}
		strings.write_byte(b, ']')
	}
	strings.write_string(b, `,"plugins":[`)
	for x, i in cp.plugins {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"harness":`, x.harness)
		uv_s(b, `,"account":`, uv_label(x.account, paths))
		uv_s(b, `,"name":`, uv_red(x.name, paths))
		uv_b(b, `,"enabled":`, x.enabled)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"mcp_servers":[`)
	for x, i in cp.mcp {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"harness":`, x.harness)
		uv_s(b, `,"account":`, uv_label(x.account, paths))
		uv_s(b, `,"name":`, uv_red(x.name, paths))
		uv_s(b, `,"transport":`, uv_label(x.transport, paths))
		if paths do uv_s(b, `,"origin":`, x.origin)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"skills":[`)
	for &x, i in cp.skills.deckhand_skills {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, uv_label(x.name, paths))
		uv_s(b, `,"name":`, uv_label(x.name, paths))
		uv_s(b, `,"scope":`, len(x.scope_projects) > 0 ? "project" : "global")
		uv_s(b, `,"harness":`, uv_text(strings.join(x.scope_harnesses, ",", context.temp_allocator), paths))
		uv_s(b, `,"source":"deckhand","status":`, x.status)
		uv_b(b, `,"trusted":`, !x.assets.has_assets || (x.assets.trusted && !x.assets.dirty))
		uv_b(b, `,"enabled":`, !x.scope_invalid && x.status == "active")
		uv_u(b, `,"version":`, u64(max(0, x.version)))
		if paths {
			uv_s(b, `,"path":`, x.path)
			uv_s(b, `,"description":`, x.description)
			uv_b(b, `,"locked":`, x.locked)
			uv_arr(b, `,"projects":`, x.scope_projects)
			uv_b(b, `,"scope_invalid":`, x.scope_invalid)
		}
		strings.write_byte(b, '}')
	}
	for &x, i in cp.skills.native_skills {
		if i + len(cp.skills.deckhand_skills) > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, fmt.tprintf("native:%s:%d", uv_label(x.harness, paths), i))
		uv_s(b, `,"name":`, uv_label(x.name, paths))
		uv_s(b, `,"scope":"native","source":"native","harness":`, uv_label(x.harness, paths))
		uv_b(b, `,"trusted":false,"enabled":`, !x.already_in_deckhand)
		if paths do uv_s(b, `,"path":`, x.source_path)
		strings.write_byte(b, '}')
	}
	if paths {
		strings.write_string(b, `],"subagent_templates":[`)
		for &x, i in cp.profiles.templates {
			if i > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"id":`, x.id)
			uv_s(b, `,"title":`, x.title)
			uv_s(b, `,"description":`, x.description)
			strings.write_byte(b, '}')
		}
		strings.write_string(b, `],"subagent_native":[`)
		for &x, i in cp.profiles.custom_files {
			if i > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"name":`, x.name)
			uv_s(b, `,"harness":`, x.harness)
			uv_s(b, `,"scope":`, x.scope_kind)
			uv_s(b, `,"project_cwd":`, x.project_path)
			uv_s(b, `,"path":`, x.path)
			uv_b(b, `,"already_in_deckhand":`, x.already_in_deckhand)
			uv_subagent_collision(b, x.shadows)
			strings.write_byte(b, '}')
		}
	}
	strings.write_string(b, `],"subagent_profiles":[`)
	n := 0
	for archived in ([]bool{false, true}) {
		rows := archived ? cp.profiles.archived : cp.profiles.profiles
		for &x in rows {
			if n > 0 do strings.write_byte(b, ',')
			n += 1
			uv_s(b, `{"id":`, uv_label(x.slug, paths))
			uv_s(b, `,"name":`, uv_text(x.title != "" ? x.title : x.slug, paths))
			uv_s(b, `,"role":`, uv_label(x.role, paths))
			uv_s(b, `,"scope":`, x.scope_kind)
			uv_s(b, `,"model":`, uv_text(x.model, paths))
			uv_b(b, `,"archived":`, archived)
			uv_b(b, `,"builtin":`, x.is_builtin)
			if paths {
				uv_s(b, `,"project_cwd":`, x.project_path)
				uv_s(b, `,"path":`, x.path)
				// The local library describes sharing, never the prompt itself.
				uv_s(b, `,"mode":`, x.mode)
				uv_s(b, `,"thinking":`, x.thinking)
				uv_b(b, `,"customized":`, x.customized)
				uv_u(b, `,"lines":`, u64(x.lines))
				uv_u(b, `,"estimated_tokens":`, u64(x.estimated_tokens))
				uv_arr(b, `,"harnesses":`, x.harnesses)
				uv_arr(b, `,"projects":`, x.projects)
				uv_s(b, `,"description":`, x.description)
				uv_s(b, `,"hash":`, x.exists ? x.hash : SUBAGENT_PROFILE_HASH_ABSENT)
				uv_subagent_collision(b, x.shadowed_by)
			}
			strings.write_byte(b, '}')
		}
	}
	strings.write_string(b, `],"harness_overlays":[`)
	for &x, i in cp.overlays.overlays {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, uv_label(x.overlay_id, paths))
		uv_s(b, `,"harness":`, uv_label(x.harness, paths))
		uv_s(b, `,"scope":`, uv_label(x.owner_kind, paths))
		uv_s(b, `,"row_id":`, uv_label(x.row_id, paths))
		uv_s(b, `,"status":`, x.status)
		uv_s(b, `,"content":{"min_version":`, uv_label(x.min_version, paths))
		if paths {
			uv_s(b, `,"install_cmd":`, uv_red(x.install_cmd, paths))
			uv_s(b, `,"update_cmd":`, uv_red(x.update_cmd, paths))
		}
		strings.write_string(b, "}}")
	}
	strings.write_byte(b, ']')
}


@(private = "file")
uv_ide :: proc(b: ^strings.Builder, s: ^State, cp: ^Ui_Control_Plane, paths, browser: bool) {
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
			if browser && !view.diff_loading && view.diff_gen != 0 && !f.binary {
				uv_s(b, `,"diff":`, view.diff)
				uv_s(b, `,"diff_notice":`, view.notice)
			}
		}
		fmt.sbprintf(b, `,"additions":%d,"deletions":%d}}`, f.added, f.removed)
	}
	strings.write_string(b, "]}")
}

// First page and private Load more replies share one allowlist and redaction policy.
@(private)
uv_memory_items :: proc(b: ^strings.Builder, items: []Atlas_Wire_Memory_Item, paths: bool) {
	for &x, i in items {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, x.id)
		uv_u(b, `,"version":`, u64(max(x.version, 0)))
		uv_s(b, `,"tier":`, x.tier)
		uv_s(b, `,"kind":`, x.kind)
		uv_s(b, `,"source":`, uv_red(x.source, paths))
		uv_s(b, `,"project":`, paths ? x.project : uv_base(x.project))
		uv_s(b, `,"date":`, x.date)
		uv_b(b, `,"locked":`, x.locked)
		uv_s(b, `,"file":`, paths ? x.file : uv_base(x.file))
		uv_s(b, `,"preview":`, uv_red(x.preview, paths))
		uv_s(b, `,"title":`, uv_red(x.preview, paths))
		uv_s(b, `,"body":`, uv_red(x.text, paths))
		uv_b(b, `,"archived":`, x.archived)
		strings.write_byte(b, '}')
	}
}
