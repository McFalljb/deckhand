package core

import "core:fmt"
import "core:slice"
import "core:strings"
import "core:time"

@(private)
uv_view_actions :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, current: u64) {
	if scope.web && !scope.hub && (ui_focus_widget(s.focus_widget) == "palette" || settings_focus(s.focus_widget) || s.focus_widget == "shortcuts") {
		ui_palette_actions(b, s, current, len(cp.outline) > 0)
	} else do strings.write_string(b, `{"items":[]}`)
}

@(private)
uv_view_library :: proc(s: ^State, scope: Ui_View_Scope) -> (string, u64) {
	if scope.library != nil && !scope.hub && (ui_library_wanted(s) || ui_focus_widget(s.focus_widget) == "picker" || ui_focus_widget(s.focus_widget) == "palette") {
		if x := scope.library.ready; x != nil && x.web == scope.web do return library_json(scope.library, s)
		if scope.library.worker != nil do return `{"loading":true}`, ui_view_hash(`{"loading":true}`)
	}
	return "{}", ui_view_hash("{}")
}

@(private)
uv_view_navigation :: proc(b: ^strings.Builder, s: ^State) {
	focus := ui_focus_widget(s.focus_widget)
	uv_s(b, `{"focus_widget":`, focus)
	if focus != s.focus_widget do uv_s(b, `,"focus_target":`, s.focus_widget[len(focus)+1:])
	uv_s(b, `,"left_tab":`, enum_wire_name(s.layout.left_tab))
	uv_b(b, `,"left_open":`, s.layout.left_open)
	uv_b(b, `,"home_open":`, s.home_open)
	// the Mods page's details drawer (mod_open.odin)
	if s.page_detail.page != "" {
		uv_s(b, `,"page_detail":{"page":`, s.page_detail.page)
		uv_s(b, `,"id":`, s.page_detail.id)
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, '}')
}

@(private)
uv_view_workspaces :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, paths: bool) {
	uv_u(b, `{"selected":`, s.selected_project)
	uv_b(b, `,"machines_enabled":`, s.settings.remote_machines)
	if s.layout.left_tab == .Docks do uv_b(b, `,"docks_active":`, true)
	if !scope.hub {
		// The browser can display the host's name, never its folder paths.
		host := s.live.machine
		if host == "" && s == &state do host = machine_here_name(cached_only = true)
		uv_s(b, `,"host":`, host)
		uv_b(b, `,"open_folder":`, caller_may({kind = .UI, web = scope.web}, Open_Workspace{}))
		// The sidebar subscribes to workspaces, not per-tab focus changes.
		strings.write_string(b, `,"allowed":{`)
		uv_machine_allowed(b, scope)
		if scope.web do for id in ([]string{"reveal", "session_info", "copy_path"}) {
			fmt.sbprintf(b, `,"%s":%v`, id, web_may_run(id, command_spec(id).who))
		}
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `,"recent_folders":[`)
	if !scope.hub do for path, i in s.files.recent_folders {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, ui_web_root_id(path))
		uv_s(b, `,"label":`, uv_base(path))
		if list_index(s.files.missing_folders[:], path) >= 0 do uv_b(b, `,"missing":`, true)
		if paths do uv_s(b, `,"path":`, path)
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
	uv_s(b, `,"sort":`, enum_wire_name(s.sidebar.sort[.Projects]))
	// The library is flat, but shares the core's project order, pins and visibility rules.
	// Retained missing projects only contribute to the library cleanup action.
	ranks: map[u64]int
	if s == &state && ui_focus_widget(s.focus_widget) == "picker" {
		ranks = make(map[u64]int, context.temp_allocator)
		for row, i in sidebar_projects(all = true, filtered = false) do if row.project != nil do ranks[row.project.id] = i + 1
	}
	strings.write_string(b, `,"items":[`)
	bases := project_display_bases_of(s, check_hidden = false)
	// Redaction may collapse distinct labels to the same basename. Count only
	// emitted rows and keep machines in separate namespaces.
	Display :: struct {machine: u64, name: string}
	counts := make(map[Display]int, context.temp_allocator)
	labels := make([]string, len(s.projects), context.temp_allocator)
	displays := make([]Display, len(s.projects), context.temp_allocator)
	for &p, i in s.projects {
		if p.missing do continue
		labels[i] = uv_project_label(&p, bases, paths)
		name := p.name != "" ? uv_text(p.name, paths) : labels[i]
		if name == "" do name = uv_base(strings.trim_right(p.cwd, "/\\"))
		displays[i] = {p.machine, name != "" ? name : "Project"}
		if p.group != .Chats do counts[displays[i]] += 1
	}
	can_launch := !scope.hub && caller_may({kind = .UI, web = scope.web}, New_Chat{}) && s.settings.remote_machines && len(s.machines) > 0
	first_project, missing_local := true, false
	for &p, i in s.projects {
		if p.missing {
			missing_local ||= project_forget_candidate(s, p)
			continue
		}
		if !first_project do strings.write_byte(b, ',')
		first_project = false
		uv_u(b, `{"id":`, p.id)
		if p.group == .Chats do uv_s(b, `,"group":`, "chats")
		uv_s(b, `,"label":`, labels[i])
		uv_s(b, `,"name":`, p.name)
		uv_u(b, `,"machine":`, p.machine)
		uv_b(b, `,"missing":`, p.missing)
		uv_b(b, `,"repo":`, p.repo)
		uv_pin(b, s.sidebar.pinned_projects[:], p.cwd)
		if can_launch && p.machine != 0 do for &m in s.machines do if m.no == p.machine && m.status == .Online {
			// Picker placements bind the packed id to this core run and folder.
			uv_s(b, `,"launch_revision":`, machine_launch_revision(m.core_run, p.cwd))
		}
		if can_launch && p.machine == 0 && p.group == .Projects {
			uv_machine_targets(b, s, &p)
		}
		reason := project_hide_reason(p, s)
		uv_b(b, `,"hidden":`, reason == .User)
		if reason == .Temp do uv_b(b, `,"tidied":`, true)
		ranked := ranks != nil && p.machine == 0 && p.group == .Projects
		if ranked do uv_u(b, `,"rank":`, u64(ranks[p.id]))
		kind := p.group == .Chats ? "chat" : "project"
		if p.machine == 0 && p.group != .Chats do for &d in s.dry_docks do if d.root_dir == p.cwd do kind = "dry_dock"
		uv_s(b, `,"kind":`, kind)
		uv_b(b, `,"listed":`, p.group != .Chats && (ranked ? ranks[p.id] > 0 : reason == .None))
		display := displays[i]
		uv_s(b, `,"display":`, p.group != .Chats && counts[display] > 1 ? fmt.tprintf("%s · #%d", display.name, p.id) : display.name)
		if paths do uv_s(b, `,"cwd":`, p.cwd)
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
	if missing_local && !scope.hub && caller_may({kind = .UI, web = scope.web}, Projects_Forget_Missing{}) do uv_b(b, `,"can_forget_missing":`, true)
	// Machine actions use the same install/update state as Settings. Ssh targets stay in the
	// settings view only (the palette matches them from there), never in workspaces.
	strings.write_string(b, `,"machines":[`)
	for &m, i in s.machines {
		if i > 0 do strings.write_byte(b, ',')
		uv_u(b, `{"no":`, m.no)
		uv_s(b, `,"name":`, m.name)
		uv_s(b, `,"status":`, enum_wire_name(m.status))
		uv_s(b, `,"os":`, m.os)
		uv_b(b, `,"hub_add_project":`, m.hub_add_project)
		uv_s(b, `,"action":`, machine_action_label(m))
		label, _, _ := machine_status_text(m)
		uv_s(b, `,"label":`, label)
		pi, claude, codex := machine_view_harnesses(&m)
		fmt.sbprintf(b, `,"harnesses":{{"pi":%v,"claude":%v,"codex":%v}}`, pi, claude, codex)
		strings.write_byte(b, '}')
	}
	// Dry Docks (dry_dock.odin): project is the dock's folder's project here (0: none yet), so
	// reopening one is selecting it; live_write marks a worktree or symlink
	strings.write_string(b, `],"docks":[`)
	for &d, i in s.dry_docks {
		if i > 0 do strings.write_byte(b, ',')
		project: u64
		for &p in s.projects do if p.machine == 0 && p.cwd == d.root_dir do project = p.id
		uv_s(b, `{"id":`, d.id)
		uv_s(b, `,"name":`, d.name)
		uv_u(b, `,"workspace":`, d.workspace_id)
		uv_u(b, `,"project":`, project)
		uv_s(b, `,"recipe":`, d.recipe_id)
		uv_u(b, `,"created_at":`, u64(max(d.created_at, 0)))
		uv_u(b, `,"last_opened_at":`, u64(max(d.last_opened_at, 0)))
		if paths do uv_s(b, `,"root":`, d.root_dir)
		strings.write_string(b, `,"resources":[`)
		for &r, j in d.resources {
			if j > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"alias":`, r.alias)
			uv_s(b, `,"method":`, r.method)
			uv_s(b, `,"branch":`, r.branch)
			uv_b(b, `,"live_write":`, r.live_write_warning != "")
			uv_s(b, `,"live_write_warning":`, r.live_write_warning)
			if paths {
				uv_s(b, `,"source":`, r.source_path)
				uv_s(b, `,"mount":`, r.mount_path)
			}
			strings.write_byte(b, '}')
		}
		strings.write_string(b, "]}")
	}
	strings.write_string(b, `],"dock_recipes":[`)
	for &r, i in s.dock_recipes {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, r.id)
		uv_s(b, `,"name":`, r.name)
		uv_s(b, `,"description":`, r.description)
		uv_u(b, `,"tools":`, u64(len(r.tool_overrides)))
		strings.write_string(b, `,"resources":[`)
		for &x, j in r.resources {
			if j > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"alias":`, x.alias)
			uv_s(b, `,"method":`, x.method)
			uv_s(b, `,"branch":`, x.branch)
			uv_b(b, `,"live_write":`, dry_dock_live(x.method))
			if dry_dock_live(x.method) do uv_s(b, `,"live_write_warning":`, dry_dock_live_warning(x.method))
			if paths do uv_s(b, `,"source":`, x.source_path)
			strings.write_byte(b, '}')
		}
		strings.write_string(b, "]}")
	}
	strings.write_string(b, "]}")
}

@(private)
uv_view_sessions :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, paths: bool, current: u64, history: u64) {
	uv_u(b, `{"current":`, current)
	uv_u(b, `,"home":`, s.home)
	tab := s.layout.left_tab
	if left_tab_is_global(tab) || (tab == .Sessions && (ui_focus_widget(s.focus_widget) == "atlas" || s.home_open)) {
		uv_b(b, `,"global_view":`, true)
	}
	count: u64
	for &os in s.open_sessions do if !os.home && !files_ad_hoc(&os) do count += 1
	uv_u(b, `,"count":`, count)
	// the Bridge's view and sort (W15: All / Needs you, the sort cycle, Show hidden)
	uv_s(b, `,"view":`, enum_wire_name(s.sidebar.view))
	uv_s(b, `,"sort":`, enum_wire_name(s.sidebar.sort[.Sessions]))
	uv_b(b, `,"show_hidden":`, s.sidebar.show_hidden)
	uv_s(b, `,"chat_sort":`, enum_wire_name(s.sidebar.sort[.Chats]))
	uv_s(b, `,"filter":`, scope.hub ? "" : s.sidebar.filter)
	uv_b(b, `,"only_running":`, !scope.hub && s.sidebar.only_running)
	uv_b(b, `,"only_waiting":`, !scope.hub && s.sidebar.only_waiting)
	uv_b(b, `,"only_pinned":`, !scope.hub && s.sidebar.only_pinned)
	uv_s(b, `,"agent_name":`, s.settings.agent_name != "" ? s.settings.agent_name : AGENT_NAME_DEFAULT)
	strings.write_string(b, `,"open":[`)
	// Rank only emitted rows, using the same scope-safe title and whole seconds
	// as the wire. Sort pointers so the emitted array retains its original order.
	Row :: struct {
		os: ^Open_Session,
		title, name, tier: string,
		shown: u64,
		waiting, unseen, question, errored, working, done: bool,
		quick: Row_Status,
		rank, recent, named, created, attention: int,
	}
	rows := make([dynamic]Row, 0, len(s.open_sessions), context.temp_allocator)
	for &os in s.open_sessions {
		if files_ad_hoc(&os) do continue
		r := Row{os = &os, title = os.title, shown = u64(max(os.shown_at, 0) / 1_000_000_000)}
		if os.agent == .Claude && os.machine == 0 && s == &state do r.title = uv_red(open_session_title(&os, false), paths)
		r.name = strings.to_lower(r.title != "" ? r.title : "Untitled session", context.temp_allocator)
		// the Bridge's row (W09 D02): pinned, recency and what needs the user, from its tabs
		for &t in os.tabs {
			v := tab_status_view(t)
			r.waiting ||= t.waiting || v.dot == .Waiting
			r.unseen ||= t.unseen
			r.question ||= t.question || v.dot == .Question || tab_open_action_items_count(t) > 0
			r.errored ||= t.agent == .Error || v.dot == .Error
			r.working ||= t.agent == .Working || v.dot == .Running
			r.done ||= v.state == .Done
		}
		r.quick = session_quick_status(&os)
		waiting := r.waiting || (r.quick == .Waiting && !r.question)
		working := !waiting && (r.working || r.quick == .Running)
		needs := waiting || r.errored || (r.question && !working)
		r.tier = needs ? "needs_you" : working ? "working" : "done"
		r.rank = needs ? 1 : r.unseen ? 2 : working ? 3 : 4
		append(&rows, r)
	}
	order := make([]^Row, len(rows), context.temp_allocator)
	for &r, i in rows do order[i] = &r
	slice.sort_by(order, proc(a, b: ^Row) -> bool {return a.shown != b.shown ? a.shown > b.shown : a.os.id < b.os.id})
	for r, i in order do r.recent = i + 1
	slice.sort_by(order, proc(a, b: ^Row) -> bool {return a.name != b.name ? a.name < b.name : a.os.id < b.os.id})
	for r, i in order do r.named = i + 1
	slice.sort_by(order, proc(a, b: ^Row) -> bool {return a.os.id > b.os.id})
	for r, i in order do r.created = i + 1
	slice.sort_by(order, proc(a, b: ^Row) -> bool {return a.rank != b.rank ? a.rank < b.rank : a.recent < b.recent})
	for r, i in order do r.attention = i + 1
	for &r, i in rows {
		os := r.os
		if i > 0 do strings.write_byte(b, ',')
		uv_u(b, `{"id":`, os.id)
		uv_u(b, `,"project":`, os.project_id)
		if os.agent == .Claude && os.machine == 0 && s == &state {
			if rec, _ := agent_record(os.pi_session_id); rec != nil && !scope.hub do uv_b(b, `,"transcript":`, rec.transcript != "")
		}
		uv_s(b, `,"title":`, r.title)
		uv_b(b, `,"home":`, os.home)
		uv_b(b, `,"missing":`, os.missing)
		uv_u(b, `,"machine":`, os.machine)
		uv_s(b, `,"agent":`, enum_wire_name(os.agent))
		if os.agent == .Claude do uv_s(b, `,"harness":`, enum_wire_name(open_session_harness(os)))
		uv_u(b, `,"active_tab":`, os.active_tab)
		uv_u(b, `,"tabs":`, u64(len(os.tabs)))
		uv_pin(b, s.sidebar.pinned_sessions[:], os.pi_session_id)
		if os.agent == .Pi && !os.home && os.machine == 0 && os.pi_session_id != "" {
			pi := session_pi_tab(os)
			uv_b(b, `,"pi_rename":`, pi != nil && pi.status == .Running && pi.agent != .Unknown)
			if !scope.hub && caller_may({kind = .UI, web = scope.web}, Pi_Handoff{}) do uv_pi_handoff(b, s, os)
		}
		// the row's Pin / Hide (set_pinned, set_hidden by pi session id): an id, never a path
		uv_s(b, `,"pi_session_id":`, os.pi_session_id)
		uv_b(b, `,"hidden":`, os.pi_session_id != "" && uv_has(s.sidebar.hidden_sessions[:], os.pi_session_id))
		uv_u(b, `,"shown_at":`, r.shown)
		if n := comments_open_count(os); n > 0 do uv_u(b, `,"comments":`, u64(n))
		uv_b(b, `,"waiting":`, r.waiting)
		uv_b(b, `,"unseen":`, r.unseen)
		uv_b(b, `,"question":`, r.question)
		uv_b(b, `,"error":`, r.errored)
		uv_b(b, `,"working":`, r.working)
		uv_b(b, `,"done":`, r.done)
		uv_s(b, `,"quick":`, enum_wire_name(r.quick))
		uv_s(b, `,"attention_tier":`, r.tier)
		uv_u(b, `,"attention_rank":`, u64(r.rank))
		fmt.sbprintf(b, `,"sort_order":{{"recent":%d,"name":%d,"created":%d,"attention":%d}}`, r.recent, r.named, r.created, r.attention)
		uv_b(b, `,"job":`, os.origin_job != "")
		if paths do uv_s(b, `,"cwd":`, os.cwd)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"listed":[`)
	for &x, i in s.sessions {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, uv_text(x.id, paths))
		uv_s(b, `,"title":`, uv_text(x.title != "" ? x.title : x.untitled, paths))
		uv_s(b, `,"when":`, x.when_)
		uv_s(b, `,"harness":`, enum_wire_name(x.harness))
		uv_b(b, `,"gone":`, x.gone)
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
	if scope.cache == nil {
		uv_history(b, s, paths, scope.web && !scope.hub)
	} else {
		e := &scope.cache.history
		if e.hash == 0 || e.stamp != history {
			rows := strings.builder_make(context.temp_allocator)
			uv_history(&rows, s, paths, scope.web && !scope.hub)
			uv_store(e, history, strings.to_string(rows))
		} else {
			when TEST_HOOKS && ODIN_TEST do ui_view_cache_check(s, "history", scope, cp, e)
		}
		strings.write_string(b, e.text)
	}
	strings.write_byte(b, '}')
}

// A zero tab id selects session-level comments (including Inspect UI).
@(private = "file")
uv_comment_list :: proc(b: ^strings.Builder, os: ^Open_Session, tab_id: u64, paths: bool) {
	nc := 0
	for &c in os.comments do if c.tab_id == tab_id {
		if nc > 0 do strings.write_byte(b, ',')
		nc += 1
		uv_u(b, `{"id":`, c.id)
		text := paths ? c.text : uv_red(c.text, false)
		uv_s(b, `,"text":`, text)
		uv_b(b, `,"resolved":`, c.resolved)
		if c.file != "" {
			uv_s(b, `,"file":`, uv_red(c.file, paths))
			uv_u(b, `,"line":`, u64(max(0, c.line)))
		}
		// its paths shortened: an edit of this text would clobber them (the desk offers Delete only)
		if text != c.text do strings.write_string(b, `,"redacted":true`)
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
}

@(private)
uv_view_tabs :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, paths: bool, current: u64) {
	// Work-bar metadata, not part of status (every focus reader).
	uv_u(b, `{"job_count":`, u64(len(s.jobs)))
	project, _ := ui_control_plane_focus(s)
	if !paths && ui_workspace_at_mac(s) do project = 0
	if project != 0 {
		sessions, jobs, tools: u64
		for &os in s.open_sessions do if !os.home && os.project_id == project && os.agent != .Files do sessions += 1
		for &job in cp.jobs do if job.owner_project == project do jobs += 1
		uv_u(b, `,"project_sessions":`, sessions)
		uv_u(b, `,"project_jobs":`, jobs)
		if cp.has_project && cp.project == project {
			for &tool in cp.tools do if tool.project.on do tools += 1
			uv_u(b, `,"project_tools":`, tools)
		}
	}
	if paths && s == &state {
		if restart_bar_shows() do uv_pi_bar(b, true)
		if reload_bar_shows() do uv_pi_bar(b, false)
		for update in ([]bool{false, true}) do if claude_bar_shows(update) {
			msg, can := claude_reload_message(update)
			uv_s(b, update ? `,"claude_update":{"message":` : `,"claude_reload":{"message":`, msg)
			uv_b(b, `,"can":`, can)
			strings.write_string(b, `,"files":[`)
			if !update do for path, i in s.reload.claude.changed {
				if i > 0 do strings.write_byte(b, ',')
				json_quote(b, path_tilde(path))
			}
			strings.write_string(b, "]}")
		}
	}
	for &os in s.open_sessions do if os.id == current {
		title := os.title
		if os.agent == .Claude && os.machine == 0 && s == &state do title = uv_red(open_session_title(&os, false), paths)
		uv_s(b, `,"session_title":`, title)
		uv_u(b, `,"main_tab":`, session_main_tab(&os))
		uv_b(b, `,"home":`, os.home)
		if t := session_focused_tab(&os, s); t != nil && os.machine == 0 && os.project_id == cp.project && !scope.hub && cp.applied != "" {
			uv_applied_tab(b, t, cp, paths)
		}
		uv_u(b, `,"pending_comments":`, u64(comments_open_count(&os)))
		strings.write_string(b, `,"session_comments":[`)
		uv_comment_list(b, &os, 0, paths)
		if os.agent == .Files do uv_b(b, `,"files_only":`, true)
		break
	}
	strings.write_string(b, `,"items":[`)
	n := 0
	for &os in s.open_sessions do for &t in os.tabs {
		if !paths && files_ad_hoc(&os) do continue
		if n > 0 do strings.write_byte(b, ',')
		n += 1
		uv_u(b, `{"id":`, t.id)
		uv_u(b, `,"session":`, os.id)
		uv_s(b, `,"kind":`, tab_kind_name(t.kind))
		uv_s(b, `,"set":`, ide_tab(&os, t.kind) ? "ide" : "session")
		uv_s(b, `,"title":`, t.title)
		uv_s(b, `,"status":`, enum_wire_name(t.status))
		uv_b(b, `,"pinned":`, t.pinned)
		uv_u(b, `,"pane":`, t.pane)
		uv_b(b, `,"unseen":`, t.unseen)
		v := tab_status_view(t)
		uv_b(b, `,"waiting":`, t.waiting || v.dot == .Waiting)
		uv_b(b, `,"done":`, v.state == .Done)
		uv_u(b, `,"machine":`, t.machine)
		// the tab strip (W09 D03): harness, agent state, dirty dot, preview, permission mode
		kind := tab_kind_name(t.kind)
		uv_s(b, `,"harness":`, kind == "pi" || kind == "claude" ? enum_wire_name(tab_harness(t)) : "")
		uv_s(b, `,"agent":`, enum_wire_name(t.agent))
		uv_b(b, `,"question":`, t.question || v.dot == .Question || tab_open_action_items_count(t) > 0)
		uv_s(b, `,"model":`, uv_tab_model(t))
		mode, preview, source, loading := "", false, false, false
		doc_path := ""
		#partial switch k in t.kind {
		case Agent_Tab:   mode = k.permission_mode
		case Editor_Tab:   preview, doc_path = k.preview, k.path
		case Markdown_Tab: source, doc_path = k.source, k.path
		case Browser_Tab:
			loading = k.loading
			// a mod's card opened it: the tab strip places Deckhand's own label (origin_label)
			if k.opened_by_mod != "" do uv_s(b, `,"opened_by_mod":`, k.opened_by_name != "" ? k.opened_by_name : k.opened_by_mod)
		}
		doc, dirty := uv_doc(s, doc_path)
		uv_s(b, `,"permission_mode":`, mode)
		uv_b(b, `,"preview":`, preview)
		uv_b(b, `,"source":`, source)
		uv_b(b, `,"loading":`, loading)
		uv_u(b, `,"doc":`, doc)
		uv_b(b, `,"dirty":`, dirty)
		comments := 0
		for &c in os.comments do if c.tab_id == t.id do comments += 1
		uv_u(b, `,"comments":`, u64(comments))
		if s.comments_ask.session == os.id && s.comments_ask.tab_id == t.id do uv_b(b, `,"comments_ask":`, true)
		// W15: the pending comments to edit (comment_edit), their text redacted for a browser
		// ("redacted":true when that changed it)
		strings.write_string(b, `,"comment_list":[`)
		uv_comment_list(b, &os, t.id, paths)
		// W15: a running agent tab's reload bar: "changed" (a file it reads changed: Reload) or
		// "update" (it started on an older pi or claude than the one on disk: Restart to update)
		uv_s(b, `,"reload":`, uv_tab_reload(s, &t))
		uv_b(b, `,"holder_lost":`, t.live.holder_lost || (s == &state && term_of(t.id) != nil && term_of(t.id).holder_lost))
		warning := t.live.claude_status
		if kind == "pi" do warning = pi_status_message(&t)
		if kind == "claude" && s == &state && t.machine == 0 {
			warning = claude_status_message(&t)
			if paths && warning != "" && harness_is_claude(tab_harness(t)) {
				if claude_hooks_silent(&t) do uv_b(b, `,"hooks_silent":`, true)
				else do uv_s(b, `,"update_command":`, claude_update_command_now())
			}
		}
		if s == &state && tab_is_dead(&t) {
			uv_s(b, `,"exit_message":`, dead_tab_tip(&t))
			uv_b(b, `,"pick_model":`, dead_tab_offers_model(&t))
		}
		strings.write_string(b, `,"harness_warnings":[`)
		if warning != "" do json_quote(b, uv_red(warning, paths))
		strings.write_string(b, `],"held_texts":{"count":`)
		ct, _ := t.kind.(Agent_Tab)
		fmt.sbprintf(b, "%d", len(ct.held))
		if paths && len(ct.held) > 0 {
			held := ct.held[0]
			if s == &state do uv_s(b, `,"message":`, uv_red(claude_held_message(&t, &ct), paths))
			uv_u(b, `,"id":`, held.id)
			uv_s(b, `,"who":`, uv_red(held.who, paths))
			uv_s(b, `,"preview":`, uv_red(cut_utf8(held.text, 160), paths))
		}
		strings.write_byte(b, '}')
		uv_b(b, `,"peer_muted":`, t.peer_muted)
		uv_b(b, `,"peer_supported":`, uv_tab_peer_supported(s, &os, &t))
		strings.write_string(b, `,"peer_notices":[`)
		for &pn, pni in t.peer_notices {
			if pni > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"mail_id":`, pn.mail_id)
			uv_s(b, `,"ask_id":`, pn.ask_id)
			uv_u(b, `,"from_tab":`, pn.from_tab)
			uv_s(b, `,"from_harness":`, pn.from_harness)
			uv_s(b, `,"from_title":`, uv_red(pn.from_title, paths))
			uv_b(b, `,"awaiting":`, pn.awaiting)
			uv_u(b, `,"bytes":`, u64(max(0, pn.bytes)))
			strings.write_byte(b, '}')
		}
		strings.write_byte(b, ']')
		// W15: Continue this conversation on another machine (pi_handoff): this Mac's window only
		if kind == "pi" && t.machine == 0 && !scope.hub && caller_may({kind = .UI, web = scope.web}, Pi_Handoff{}) do uv_pi_handoff(b, s, &os)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, "]}")
}

@(private)
uv_view_panes :: proc(b: ^strings.Builder, s: ^State, paths: bool, current: u64) {
	strings.write_string(b, `{"sessions":[`)
	first := true
	for &os in s.open_sessions {
		if !paths && files_ad_hoc(&os) do continue
		if !first do strings.write_byte(b, ',')
		first = false
		uv_u(b, `{"session":`, os.id)
		for tree, i in ([]^Pane_Tree{&os.session_tree, &os.ide}) {
			active := tree_active(tree)
			if i == 0 && len(os.panes) + len(os.ide.panes) == 0 do active = os.active_tab
			uv_u(b, i == 0 ? `,"active":` : `,"ide":{"active":`, active)
			uv_u(b, `,"focused":`, tree.focused_pane)
			uv_u(b, `,"zoomed":`, tree.zoomed_pane)
			uv_s(b, `,"active_kind":`, uv_tab_kind_of(&os, active))
			strings.write_string(b, `,"panes":[`)
			for p, j in tree.panes {
				if j > 0 do strings.write_byte(b, ',')
				uv_u(b, `{"id":`, p.id)
				uv_u(b, `,"active":`, p.active)
				uv_s(b, `,"kind":`, uv_tab_kind_of(&os, p.active)) // what the Desk's root draws it as
				uv_u(b, `,"slot":`, u64(max(p.slot, 0)))
				if len(tree.panes) > 1 do for dir in Pane_Dir {
					if to := pane_neighbour(&os, p.id, dir); to != 0 do fmt.sbprintf(b, `,"%s":%d`, enum_wire_name(dir), to)
				}
				strings.write_byte(b, '}')
			}
			strings.write_byte(b, ']')
			// Destination → source pane ID → axis letters. Only the current
			// session has a tab strip; left/right and up/down each share room.
			if os.id == current && len(tree.panes) > 0 {
				strings.write_string(b, `,"split_axes":{`)
				for to, i in tree.panes {
					if i > 0 do strings.write_byte(b, ',')
					fmt.sbprintf(b, `"%d":{{`, to.id)
					for from, j in tree.panes {
						if j > 0 do strings.write_byte(b, ',')
						fmt.sbprintf(b, `"%d":"`, from.id)
						if _, why := pane_split_check(&os, to.id, .Right, from.id); why == "" do strings.write_byte(b, 'x')
						if _, why := pane_split_check(&os, to.id, .Down, from.id); why == "" do strings.write_byte(b, 'y')
						strings.write_byte(b, '"')
					}
					strings.write_byte(b, '}')
				}
				strings.write_byte(b, '}')
			}
			// the layout tree (W09 D03): a leaf {"pane"}; a split {"split" (set_split's id), "dir"
			// (right: side by side; down: stacked), "per_mille" and "per_100k" (child a's share), "a", "b"}
			if tree.root >= 0 && tree.root < len(tree.nodes) {
				strings.write_string(b, `,"layout":`)
				uv_layout(b, tree, tree.root, 0)
			}
		}
		strings.write_string(b, "}}")
	}
	strings.write_string(b, "]}")
}

@(private)
uv_view_status :: proc(b: ^strings.Builder, s: ^State, selector: Ui_View_Selector, scope: Ui_View_Scope, paths: bool, current: u64) {
	cur: ^Open_Session
	open: u64
	for &os in s.open_sessions {
		if os.id == current do cur = &os
		if !os.home && !files_ad_hoc(&os) do open += 1
	}
	active: u64
	if cur != nil do if t := session_focused_tab(cur, s); t != nil do active = t.id
	uv_u(b, `{"current_session":`, current)
	uv_u(b, `,"active_tab":`, active)
	// The address and mode counts need no subscription to every session or job update.
	uv_s(b, `,"left_tab":`, enum_wire_name(s.layout.left_tab))
	if !paths && ui_workspace_at_mac(s) {
		uv_u(b, `,"session_project":`, 0)
		if scope.web do uv_b(b, `,"workspace_at_mac":`, true)
	} else if root := files_workspace(s); root != "" {
		uv_u(b, `,"session_project":`, 0)
		uv_s(b, `,"workspace":`, uv_base(root))
		if paths do uv_s(b, `,"workspace_path":`, root)
		for &os in s.open_sessions do if os.id == s.files.back_session do uv_u(b, `,"back_session":`, os.id)
	} else do uv_u(b, `,"session_project":`, cur != nil ? cur.project_id : s.selected_project)
	uv_u(b, `,"session_count":`, open)
	focus := ui_focus_widget(s.focus_widget)
	if selector == .Status {
		uv_s(b, `,"focus_widget":`, focus)
		if focus != s.focus_widget do uv_s(b, `,"focus_target":`, s.focus_widget[len(focus)+1:])
	} else {
		if focus == "atlas" do uv_b(b, `,"atlas_focus":`, true)
		if s.focus_widget == "files" || s.focus_widget == "files_name" || s.focus_widget == "files_filter" do uv_b(b, `,"files_focus":`, true)
	}
	uv_b(b, `,"home_open":`, s.home_open)
	if s.home_open do uv_u(b, `,"return_session":`, s.last_non_home_session)
	uv_b(b, `,"system_light":`, s.system_light)
	uv_b(b, `,"left_open":`, s.layout.left_open)
	uv_b(b, `,"right_open":`, s.layout.right_open)
	uv_u(b, `,"left_width":`, u64(max(s.layout.left_width, 0)))
	uv_u(b, `,"right_width":`, u64(max(s.layout.right_width, 0)))
	uv_u(b, `,"reload_gen":`, s.reload.gen)
	uv_b(b, `,"holder_lost":`, s == &state ? holder_lost_view().lost : s.live.holder_lost.lost)
	uv_u(b, `,"machine":`, cur != nil ? cur.machine : 0)
	if scope.web || scope.hub {
		// A hub's replica must not substitute the viewing Mac's name for its host.
		host := s.live.machine
		if host == "" && !scope.hub do host = machine_here_name()
		if host != "" do uv_s(b, `,"host_name":`, host)
	}
	caller := Caller{kind = .UI, web = scope.web, hub = scope.hub}
	strings.write_string(b, `,"allowed":{`)
	uv_machine_allowed(b, scope)
	for cmd in ([]Command{Mod_Check{}, Restart_Without_Mods{}, Set_Atlas_Learns{}, Set_Prompt_Recall{}, Set_Project_Memory_Link{}, Memory_Timeline{}, Memory_Forget_Block{}, Panel_Action{}, Action_Item_Answer{}}) {
		fmt.sbprintf(b, `,"%s":%v`, command_type(cmd), caller_may(caller, cmd))
	}
	if scope.web {
		for id in ([]string{"job_save", "proposal_approve", "proposal_dismiss", "set_home_dir", "set_folder", "add_claude_account", "add_antigravity_account", "set_claude_account_default", "set_antigravity_account_default",
			"reveal_in_finder", "worktree_cleanup", "worktree_session", "files_set_root",
			"memory_list", "memory_curate", "memory_write", "skill_write", "instruction_plan", "instructions_set",
			"inspect_comment", "new_shell_tab", "new_claude_session", "changes_open"}) {
			allowed := web_may_run(id, command_spec(id).who)
			if id == "memory_write" || id == "skill_write" do allowed = allowed && s.settings.atlas_learns
			if id == "skill_write" && s.settings.dial_atlas_skills == .Strict do allowed = false
			fmt.sbprintf(b, `,"%s":%v`, id, allowed)
		}
	}
	strings.write_string(b, "}}")
}

@(private)
uv_view_client :: proc(b: ^strings.Builder, scope: Ui_View_Scope) {
	uv_s(b, `{"profile":`, scope.profile != "" ? scope.profile : "desktop")
	platform := scope.platform != "" ? scope.platform : scope.web ? "web" : ODIN_OS == .Darwin ? "macos" : "linux"
	uv_s(b, `,"platform":`, platform)
	uv_s(b, `,"width_class":`, scope.profile == "compact" ? "narrow" : ui_view_width_class(scope.width))
	uv_b(b, `,"caps":{"surfaces":true,"local_window":`, !scope.web && !scope.hub && platform == "macos") // a hub views another Mac
	strings.write_string(b, `}}`)
}

// The core lists pi files for the selected project and Chats. Its saved harness records
// cover all projects; a disk scan supplements the two lists without duplicating a record.
@(private)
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
		for &t in o.tabs do if ct, ok := t.kind.(Agent_Tab); ok do seen[ct.session_id] = true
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
					if rec, _ := agent_record(x.id); rec != nil {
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
	case Agent_Tab:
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

// Whether a tab is an eligible live local peer messaging participant (matches peer_endpoint_of in
// peer_mail.odin): running local Pi, Claude Code, Codex (with hooks/MCP; never plain-mode old
// Codex), or Copilot tab in a .Projects session or Atlas Home.
@(private)
uv_tab_peer_supported :: proc(s: ^State, os: ^Open_Session, t: ^Tab) -> bool {
	if s == nil || os == nil || t == nil do return false
	if os.machine != 0 || t.machine != 0 do return false
	if t.status != .Running do return false
	if !os.home {
		found := false
		for &p in s.projects {
			if p.id == os.project_id {
				if p.machine != 0 || p.group != .Projects do return false
				found = true
				break
			}
		}
		if !found do return false
	}
	switch k in t.kind {
	case Pi_Tab:
		return true
	case Agent_Tab:
		h := agent_tab_harness(k.harness)
		if h == .Agy do return false
		if h == .Codex {
			if replica_process ? t.live.codex_plain : codex_plain_version(t.id) != "" do return false
		}
		return h == .Claude || h == .Codex || h == .Copilot
	case Shell_Tab, Editor_Tab, Changes_Tab, Markdown_Tab, Browser_Tab, App_Tab, Atlas_View_Tab:
		return false
	}
	return false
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
		case Agent_Tab:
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
@(private)
uv_tab_model :: proc(t: Tab) -> string {
	#partial switch k in t.kind {
	case Pi_Tab:     return k.model
	case Agent_Tab: return k.model
	}
	return ""
}

// The kind of a session's tab ("" when it has none of that id).
@(private)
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
