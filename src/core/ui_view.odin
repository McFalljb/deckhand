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
// Numbers stay within ±(2^53 - 1) (times are Unix seconds): a JS client reads them exactly. The
// text is already canonical for a client: one encoder per selector, fields in a fixed order, no
// spaces, so equal State gives equal bytes and ui_view_hash (fnv1a64 of the text) names it.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:time"

Ui_View_Scope :: struct {
	cache: ^Ui_View_Cache, // optional, per host; nil is the uncached reference
	timed: bool, // only the timed call of a unit benchmark skips the uncached twin
	library: ^Ui_Library, // worker-owned snapshot, immutable once ready
	web:      bool, // a browser's view: no absolute paths
	hub:      bool, // another machine's core viewing this one: no paths
	profile:  string, // "desktop" | "compact"
	width:    int, // logical points after text scaling
	platform: string, // "macos" | "linux" | "windows" | "web"
	usage_as_of: i64, // window snapshot time for ages and expired windows; not a clock subscription
	mod:      bool, // a mod's view stream: never the user's selected change, its diff or search hits
	diff_max: int, // bytes of the selected change's diff at most (0: what a Lua tree's text holds, UI_LUA_DIFF_MAX)
}

Ui_Outline_Symbol :: struct {name, kind: string, line, end_line, depth: int}
Ui_Search_Match :: struct {path, text: string, line: int}

Ui_View_Selector :: enum {
	Workspaces, Sessions, Agents, Tabs, Panes, Files, Docs, Jobs, Atlas, Settings, Status, Desk,
	Usage, Tools, Notifications, Attention, Client, Actions, Navigation, Library, Services,
}

Ui_View_Selector_Decl :: struct {
	name: string,
	bundled_only: bool,
	keys: []string, // union of top-level fields across all scopes and states
}

UI_VIEW_SELECTOR_DECLS := [Ui_View_Selector]Ui_View_Selector_Decl {
	.Workspaces = {"workspaces", false, {
		"selected", "machines_enabled", "docks_active", "host", "open_folder", "allowed", "recent_folders", "sort",
		"items", "can_forget_missing", "machines", "docks", "dock_recipes",
	}},
	.Sessions = {"sessions", false, {
		"current", "home", "global_view", "count", "view", "sort", "show_hidden", "chat_sort", "filter", "only_running",
		"only_waiting", "only_pinned", "agent_name", "open", "listed", "history", "chat_history",
	}},
	.Agents = {"agents", false, {"items", "access"}},
	.Tabs = {"tabs", false, {
		"job_count", "project_sessions", "project_jobs", "project_tools", "pi_update", "pi_reload", "claude_update",
		"claude_reload", "session_title", "main_tab", "home", "applied", "pending_comments", "session_comments", "files_only", "items",
	}},
	.Panes = {"panes", false, {"sessions"}},
	.Files = {"files", false, {
		"filter", "hide_ignored", "show_ignored", "roots", "checkouts", "left_tab", "branch", "root", "checkout_names",
		"entries", "worktree_switchable", "explorer_undo", "loading", "filter_pending", "terminal_here", "page",
		"pages", "visible", "preview", "outline_symbols", "search_results", "worktrees", "worktree_default_branch",
		"worktree_branches", "changes",
	}},
	.Docs = {"docs", false, {"items", "open", "recoverable"}},
	.Jobs = {"jobs", false, {"unread", "limit_reached", "other_machines", "items", "remote", "paused", "limits", "runs"}},
	.Atlas = {"atlas", false, {
		"pending", "memory_indexing", "unread", "open", "status", "notes_warning", "dismissed_log", "name", "session",
		"tab", "gathered", "safety", "inbox", "undo", "memory", "log", "mods",
	}},
	.Settings = {"settings", false, {
		"theme", "appearance", "text_size", "term_text_pt", "reduce_motion", "dim_panes_off", "can_manage_tools",
		"subagent_project", "count", "last_harness", "groups", "sections", "items", "looks", "undo",
		"project_harnesses_invalid", "memory_projects", "harnesses", "machines", "web", "safety", "updates", "shortcuts", "agent_name",
		"memory_fts_retention", "pi_path", "web_listen", "choices", "notifications", "confirm_policy", "close_confirm",
		"job_limits", "claude_accounts", "codex_accounts", "agy_accounts", "plugins", "mcp_servers", "skills",
		"subagent_templates", "subagent_native", "subagent_profiles", "harness_overlays",
	}},
	.Status = {"status", false, {
		"current_session", "active_tab", "left_tab", "session_project", "workspace_at_mac", "workspace",
		"workspace_path", "back_session", "session_count", "focus_widget", "focus_target", "home_open",
		"return_session", "system_light", "left_open", "right_open", "left_width", "right_width", "reload_gen",
		"holder_lost", "machine", "host_name", "allowed",
	}},
	.Desk = {"desk", false, {
		"current_session", "active_tab", "left_tab", "session_project", "workspace_at_mac", "workspace",
		"workspace_path", "back_session", "session_count", "atlas_focus", "files_focus", "home_open", "return_session",
		"system_light", "left_open", "right_open", "left_width", "right_width", "reload_gen", "holder_lost", "machine",
		"host_name", "allowed",
	}},
	.Usage = {"usage", false, {"items", "folded", "breakdown", "totals"}},
	.Tools = {"tools", false, {
		"actions", "kinds", "adapters", "caps", "project", "catalog", "compare", "templates", "instructions", "undo",
	}},
	.Notifications = {"notifications", false, {"unread", "items", "web"}},
	.Attention = {"attention", false, {
		"confirmations", "waiting", "unseen", "questions", "errors", "pending_proposals", "inbox_pending", "needing_you", "session_keys",
		"comments_ask", "holder_ask",
	}},
	.Client = {"client", false, {"profile", "platform", "width_class", "caps"}},
	.Actions = {"actions", false, {"allowed", "items"}},
	.Navigation = {"navigation", false, {"focus_widget", "focus_target", "left_tab", "left_open", "home_open", "page_detail"}},
	.Library = {"library", true, {"loading", "branches", "history", "bridge_mirrors", "repositories"}},
	.Services = {"services", false, {"keep_sessions", "max", "may_run", "may_save", "may_delete", "items"}},
}

// Preserve the hosts' dense delivery order without a second list of names.
UI_VIEW_SELECTORS: [len(UI_VIEW_SELECTOR_DECLS)]string

@(init)
ui_view_selectors_init :: proc "contextless" () {
	context = runtime.default_context()
	for decl, id in UI_VIEW_SELECTOR_DECLS {
		assert(decl.name != "" && len(decl.keys) > 0)
		UI_VIEW_SELECTORS[int(id)] = decl.name
	}
}

@(private = "file")
uv_selector :: proc(name: string) -> (Ui_View_Selector, bool) {
	for sel, i in UI_VIEW_SELECTORS do if sel == name do return Ui_View_Selector(i), true
	return {}, false
}

// May this caller read the selector? A bundled_only one (the library: session history across
// every account; queued_answers, the user's drafted replies) never reaches a mod's context (view_stream.odin; the window's mod contexts get
// the same rule from view.full's bundled_only list); an unknown selector nobody reads. Everything
// else follows the scope's own redaction (web, hub).
ui_view_selector_for :: proc(selector: string, caller: Caller) -> bool {
	if selector == "queued_answers" do return caller.kind != .Mod // the bundled answer component's drafts
	id, known := uv_selector(selector)
	if !known do return false
	return caller.kind != .Mod || !UI_VIEW_SELECTOR_DECLS[id].bundled_only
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

@(private)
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
		for &t in o.tabs do if ct, ok := t.kind.(Agent_Tab); ok && ct.session_id != "" do uv_mix(&h, ui_view_hash(ct.session_id))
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
uv_inputs :: proc(s: ^State, selector: Ui_View_Selector, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, current: u64) -> (entry: ^Ui_View_Entry, stamp, history: u64) {
	c := scope.cache
	if c == nil do return
	h := u64(0xcbf29ce484222325)
	uv_mix(&h, u64(scope.web), u64(scope.hub), u64(s == &state))
	#partial switch selector {
	case .Tools:
		// Browser project handles recheck the live filesystem and grants.
		if cp.tools_generation == 0 || (scope.web && !scope.hub && cp.has_project) do return
		uv_mix(&h, cp.tools_generation, cp.undo_change, ui_view_hash(cp.undo_area))
		for &a in s.mod_actions do uv_mix(&h, ui_view_hash(a.mod_id), ui_view_hash(a.action_id), ui_view_hash(a.title), ui_view_hash(a.subtitle))
		for &d in s.docs do uv_mix(&h, u64(d.id), ui_view_hash(d.path), u64(d.dirty))
		for &p in s.projects do uv_mix(&h, p.id, u64(p.group), ui_view_hash(p.cwd), ui_view_hash(p.label), ui_view_hash(p.name), u64(p.missing))
		return &c.tools, h, 0
	case .Navigation:
		uv_mix(&h, ui_view_hash(s.focus_widget), u64(s.layout.left_tab), u64(s.layout.left_open), u64(s.home_open), ui_view_hash(s.page_detail.page), ui_view_hash(s.page_detail.id))
		return &c.navigation, h, 0
	case .Notifications:
		for &n in s.notices.items {
			uv_mix(&h, n.id, u64(n.kind), ui_view_hash(n.title), ui_view_hash(n.place), u64(n.read), n.session, n.tab_id, ui_view_hash(n.job_id), n.machine, u64(time.to_unix_seconds(n.at)))
			if n.code != "" do uv_mix(&h, ui_view_hash(n.code), n.project_id, ui_view_hash(n.harness))
		}
		uv_mix(&h, u64(s.live.web.listening), u64(len(s.live.web.devices)))
		for &d in s.live.web.devices do uv_mix(&h, u64(d.linked), ui_view_hash(d.name))
		return &c.notifications, h, 0
	case .Workspaces:
		// The picker also reads sidebar rankings; folder handles, machines and
		// docks have their own lifetimes. Only memoize the plain project list (no dock kinds or picker visibility overrides).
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
	case .Panes:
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
	case .Agents:
		// Side-channel panels, questions and grants can change independently.
		if len(cp.groups) + len(cp.grants) > 0 do return
		uv_mix_list(&h, cp.propose_only)
		uv_mix(&h, ui_view_hash(cp.grants_error))
		for &o in s.open_sessions do for &t in o.tabs {
			kind := tab_kind_name(t.kind)
			if kind != "pi" && kind != "claude" do continue
			if len(t.action_items) + len(t.panels) > 0 do return
			uv_mix(&h, o.id, t.id, ui_view_hash(kind), u64(t.agent), u64(t.status), u64(t.waiting), u64(t.question), u64(t.unseen), u64(tab_open_action_items_count(t)), u64(len(t.blockers)), u64(tab_harness(t)), ui_view_hash(uv_tab_model(t)), ui_view_hash(t.prog.msg))
		}
		return &c.agents, h, 0
	case .Sessions:
		history = uv_history_stamp(s, h)
		// In addition to history: focus, filters, open-row metadata, status and
		// rename eligibility. History includes Claude titles; tab status, shown_at,
		// id and title below cover attention and every sort ordinal.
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

	@(private)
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
	id, known := uv_selector(selector)
	if !known do return "", 0
	cp := cp
	none: Ui_Control_Plane
	if cp == nil do cp = &none
	b := strings.builder_make(context.temp_allocator)
	paths := !scope.web && !scope.hub
	// A remote device sees the same focus as if this Mac's local IDE
	// session were absent. Keep its tab and session IDs out of commands too.
	current := s.current_session
	if !paths && current != 0 && (id == .Sessions || id == .Tabs || id == .Status || id == .Desk || id == .Actions) && files_workspace(s) != "" do current = 0
	entry, stamp, history := uv_inputs(s, id, scope, cp, current)
	if entry != nil && entry.hash != 0 && entry.stamp == stamp {
		when TEST_HOOKS && ODIN_TEST do ui_view_cache_check(s, selector, scope, cp, entry)
		return entry.text, entry.hash
	}
	switch id {
	case .Actions: uv_view_actions(&b, s, scope, cp, current)
	case .Library: return uv_view_library(s, scope)
	case .Navigation: uv_view_navigation(&b, s)
	case .Workspaces: uv_view_workspaces(&b, s, scope, paths)
	case .Sessions: uv_view_sessions(&b, s, scope, cp, paths, current, history)
	case .Agents: uv_view_agents(&b, s, scope, cp, paths)
	case .Tabs: uv_view_tabs(&b, s, scope, cp, paths, current)
	case .Panes: uv_view_panes(&b, s, paths, current)
	case .Files: uv_view_files(&b, s, scope, cp, paths)
	case .Docs: uv_view_docs(&b, s, paths)
	case .Jobs: uv_view_jobs(&b, s, cp, paths)
	case .Atlas: uv_view_atlas(&b, s, cp, paths)
	case .Settings: uv_view_settings(&b, s, scope, cp, paths)
	case .Status, .Desk: uv_view_status(&b, s, id, scope, paths, current)
	case .Usage: uv_view_usage(&b, s, scope, paths)
	case .Tools: uv_view_tools(&b, s, scope, cp, paths)
	case .Services: uv_view_services(&b, s, scope, paths)
	case .Notifications: uv_view_notifications(&b, s)
	case .Attention: uv_view_attention(&b, s, scope, cp, paths)
	case .Client: uv_view_client(&b, scope)
	}
	text = strings.to_string(b)
	if entry != nil {
		uv_store(entry, stamp, text)
		return entry.text, entry.hash
	}
	return text, ui_view_hash(text)
}

// Width in logical points after text scaling, as a client's layout class (an older subscription
// has no size: wide). The same rule as the Lua hosts' (src/uiir width_class), kept here so the
// core's projections need no UI package.
ui_view_width_class :: proc(width: int) -> string {
	if width <= 0 || width >= 1200 do return "wide"
	return width >= 960 ? "medium" : "narrow"
}

ui_view_hash :: proc(text: string) -> u64 {
	h := u64(0xcbf29ce484222325)
	for i in 0 ..< len(text) do h = (h ~ u64(text[i])) * 0x100000001b3
	return h == 0 ? 1 : h
}

@(private)
uv_u :: proc(b: ^strings.Builder, key: string, v: u64) {
	strings.write_string(b, key)
	strings.write_u64(b, min(v, 1 << 53 - 1))
}

@(private)
uv_s :: proc(b: ^strings.Builder, key, v: string) {
	strings.write_string(b, key)
	json_quote(b, v)
}

@(private)
uv_pin :: proc(b: ^strings.Builder, pins: []string, key: string) {
	index := key != "" ? list_index(pins, key) : -1
	uv_b(b, `,"pinned":`, index >= 0)
	if index >= 0 {
		uv_u(b, `,"pin_index":`, u64(index))
		uv_u(b, `,"pin_count":`, u64(len(pins)))
	}
}

@(private)
uv_has :: proc(list: []string, x: string) -> bool {
	if x == "" do return false
	for y in list do if y == x do return true
	return false
}

@(private)
uv_b :: proc(b: ^strings.Builder, key: string, v: bool) {
	strings.write_string(b, key)
	strings.write_string(b, v ? "true" : "false")
}

// A text for a scope: without paths, every path in it is its last part ("/Users/x/repo/AGENTS.md"
// -> "AGENTS.md"): a reason or a conflict that names a file. A path starts at "/", "~/" or "C:\"
// after a start, a space or a mark ("(", a quote, "file://", "project:"), runs to a quote, a
// paren, a bracket or a line end, and across a space only to a word that goes on with a "/" (a
// folder with a space: "/Users/jane doe/x" is one path). Text without a path stays as it is.
@(private)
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
@(private)
uv_base :: proc(path: string) -> string {
	if i := strings.last_index_any(path, "/\\"); i >= 0 do return path[i + 1:]
	return path
}

// A project's name as the sidebar shows it (project_display_cached: its rename, else its folder's
// name, else (two of one name) its label), never Project.label as it is: that is its folder
// (short_label), so a browser or a hub gets only the folder's last part.
@(private)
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
@(private)
uv_profile :: proc(profile: string) -> string {
	n := len(profile)
	if n < 18 || profile[n - 17] != '-' do return profile
	for c in transmute([]u8)profile[n - 16:] do if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f') do return profile
	return profile[:n - 17]
}

@(private)
uv_arr :: proc(b: ^strings.Builder, key: string, items: []string) {
	strings.write_string(b, key)
	strings.write_byte(b, '[')
	for x, i in items {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, x)
	}
	strings.write_byte(b, ']')
}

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
