package core

import "core:fmt"
import "core:strings"
import "core:time"

@(private)
uv_view_agents :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, paths: bool) {
	strings.write_string(b, `{"items":[`)
	n := 0
	for &os in s.open_sessions do for &t in os.tabs {
		kind := tab_kind_name(t.kind)
		if kind != "pi" && kind != "claude" do continue
		if n > 0 do strings.write_byte(b, ',')
		n += 1
		uv_u(b, `{"session":`, os.id)
		uv_u(b, `,"tab":`, t.id)
		uv_s(b, `,"kind":`, kind)
		uv_s(b, `,"state":`, enum_wire_name(t.agent))
		uv_s(b, `,"status":`, enum_wire_name(t.status))
		uv_b(b, `,"waiting":`, t.waiting)
		uv_b(b, `,"question":`, t.question)
		uv_b(b, `,"unseen":`, t.unseen)
		uv_u(b, `,"blockers":`, u64(len(t.blockers)))
		uv_s(b, `,"harness":`, enum_wire_name(tab_harness(t)))
		uv_s(b, `,"model":`, uv_tab_model(t))
		rank := t.waiting ? 1 : t.agent == .Error ? 2 : t.question || tab_open_action_items_count(t) > 0 ? 3 : t.unseen ? 4 : 9
		uv_u(b, `,"fleet_rank":`, u64(rank))
		if t.prog.msg != "" do uv_s(b, `,"last_message":`, uv_red(t.prog.msg, paths))
		uv_agent_side(b, &t, paths)
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
	if !scope.hub do uv_access(b, cp, paths) // this machine's grants: never another machine's view (grant_list)
	strings.write_byte(b, '}')
}

@(private)
uv_view_jobs :: proc(b: ^strings.Builder, s: ^State, cp: ^Ui_Control_Plane, paths: bool) {
	uv_u(b, `{"unread":`, u64(max(s.jobs_unread, 0)))
	uv_b(b, `,"limit_reached":`, s.jobs_limit_reached)
	uv_u(b, `,"other_machines":`, u64(len(s.machine_jobs)))
	strings.write_string(b, `,"items":[`)
	for &j, i in s.jobs {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, j.id)
		uv_s(b, `,"name":`, j.name)
		uv_s(b, `,"schedule":`, j.schedule)
		uv_b(b, `,"enabled":`, j.enabled)
		uv_b(b, `,"paused":`, j.paused)
		uv_b(b, `,"running":`, j.running)
		uv_b(b, `,"queued":`, j.queued)
		uv_b(b, `,"broken":`, j.err != "")
		uv_u(b, `,"unread":`, u64(max(j.unread, 0)))
		uv_s(b, `,"last_status":`, j.last_status)
		uv_s(b, `,"last_headline":`, j.last_headline)
		uv_u(b, `,"last_at":`, u64(max(j.last_at, 0)))
		uv_u(b, `,"next_due":`, u64(max(j.next_due, 0)))
		uv_s(b, `,"progress":`, j.progress)
		uv_s(b, `,"owner":`, uv_label(j.owner_name, paths)) // a project's shown name: its label (a path) when two share a name
		uv_job(b, s, &j, cp, paths)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"remote":[`)
	// Mirrored jobs are read-only. IDs are local to a machine; never join
	// one to a local job's note, runs or commands by its bare ID.
	for &j, i in s.machine_jobs {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, j.id)
		uv_u(b, `,"machine":`, j.machine)
		uv_s(b, `,"name":`, j.name)
		uv_s(b, `,"owner_kind":`, enum_wire_name(j.owner))
		uv_s(b, `,"owner":`, j.owner_name)
		uv_s(b, `,"schedule":`, j.schedule)
		uv_b(b, `,"enabled":`, j.enabled)
		uv_b(b, `,"paused":`, j.paused)
		uv_b(b, `,"running":`, j.running)
		uv_s(b, `,"last_status":`, j.last_status)
		uv_s(b, `,"last_headline":`, j.last_headline)
		uv_b(b, `,"needs_you_handled":`, j.needs_you_handled)
		strings.write_string(b, `,"needs_you":[`)
		for why, k in j.needs_you {
			if k > 0 do strings.write_byte(b, ',')
			json_quote(b, why)
		}
		strings.write_string(b, `]}`)
	}
	strings.write_byte(b, ']')
	uv_jobs(b, s, cp, paths)
	strings.write_byte(b, '}')
}

@(private)
uv_view_services :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, paths: bool) {
	// The Services page (ui/deckhand/components/services.lua; docs/plans/mods-and-services.md
	// §4.9): this Mac's services as State.services holds them (services_run.odin), what the
	// caller may do with them (the command table's who and caller_may: save and delete at this
	// Mac only), and whether they can run (Keep sessions running). Never another machine's
	// core's: a hub's scope lists none (§4.11). A browser's notes name no path.
	caller := Caller{kind = .UI, web = scope.web, hub = scope.hub}
	uv_b(b, `{"keep_sessions":`, s.settings.keep_sessions)
	uv_u(b, `,"max":`, SERVICES_MAX)
	uv_b(b, `,"may_run":`, caller_may(caller, Service_Start_Cmd{}))
	uv_b(b, `,"may_save":`, caller_may(caller, Service_Save{}))
	uv_b(b, `,"may_delete":`, caller_may(caller, Service_Delete{}))
	strings.write_string(b, `,"items":[`)
	if !scope.hub do for &r, i in s.services {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, r.id)
		uv_s(b, `,"name":`, r.name)
		uv_s(b, `,"description":`, uv_text(r.description, paths))
		uv_s(b, `,"owner":`, r.owner)
		uv_s(b, `,"status":`, enum_wire_name(r.status))
		uv_s(b, `,"health":`, r.health)
		strings.write_string(b, `,"ports":[`)
		for p, j in r.ports {
			if j > 0 do strings.write_byte(b, ',')
			strings.write_int(b, p)
		}
		strings.write_byte(b, ']')
		uv_s(b, `,"open":`, r.open)
		uv_u(b, `,"pid":`, u64(max(r.pid, 0)))
		if r.started_at > 0 {
			// a local clock time, not an age: a view never ticks with the clock
			MONTHS := [12]string{"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"}
			c, _ := unix_to_local(r.started_at)
			uv_s(b, `,"since":`, fmt.tprintf("%s %d, %02d:%02d", MONTHS[clamp(c.month, 1, 12) - 1], c.day, c.hour, c.minute))
		}
		uv_u(b, `,"restarts":`, u64(r.restarts))
		uv_b(b, `,"last_exit":{"known":`, r.last_exit.known)
		fmt.sbprintf(b, `,"code":%d,"signal":%d}}`, r.last_exit.code, r.last_exit.signal)
		uv_b(b, `,"changed":`, r.changed)
		uv_b(b, `,"stopped_by_user":`, r.stopped_by_user)
		uv_s(b, `,"start":`, enum_wire_name(r.start))
		uv_s(b, `,"restart":`, enum_wire_name(r.restart))
		uv_b(b, `,"wildcard":`, r.wildcard)
		uv_s(b, `,"note":`, uv_text(r.note, paths))
		strings.write_byte(b, '}')
	}
	strings.write_string(b, "]}")
}

@(private)
uv_view_notifications :: proc(b: ^strings.Builder, s: ^State) {
	unread := 0
	for &n in s.notices.items do if !n.read do unread += 1
	uv_u(b, `{"unread":`, u64(unread))
	strings.write_string(b, `,"items":[`)
	for i := len(s.notices.items) - 1; i >= 0; i -= 1 { // newest first
		n := &s.notices.items[i]
		if i < len(s.notices.items) - 1 do strings.write_byte(b, ',')
		uv_u(b, `{"id":`, n.id)
		uv_s(b, `,"kind":`, enum_wire_name(n.kind))
		uv_s(b, `,"title":`, n.title)
		uv_s(b, `,"place":`, n.place)
		if n.code != "" {
			uv_s(b, `,"code":`, n.code)
			uv_u(b, `,"project_id":`, n.project_id)
			uv_s(b, `,"harness":`, n.harness)
		}
		uv_b(b, `,"read":`, n.read)
		uv_u(b, `,"session":`, n.session)
		uv_u(b, `,"tab":`, n.tab_id)
		uv_s(b, `,"job":`, n.job_id)
		uv_u(b, `,"machine":`, n.machine)
		uv_u(b, `,"at":`, u64(max(time.to_unix_seconds(n.at), 0)))
		strings.write_byte(b, '}')
	}
	// web access and explicit handoff (W09 D05): which paired browser holds the view, by name
	w := &s.live.web
	viewer := ""
	for &d in w.devices do if d.linked do viewer = d.name
	uv_b(b, `],"web":{"listening":`, w.listening)
	uv_u(b, `,"devices":`, u64(len(w.devices)))
	uv_s(b, `,"viewer":`, viewer)
	strings.write_string(b, `,"push":"per_browser"}}`)
}

@(private)
uv_view_attention :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, paths: bool) {
	// a confirmation's id, summary and class: never its token, command or key
	strings.write_string(b, `{"confirmations":[`)
	first := true
	for &p in s.pending_confirmations {
		if scope.web && confirmation_mac_only(p.command) do continue
		if !first do strings.write_byte(b, ',')
		first = false
		uv_u(b, `{"id":`, p.id)
		// A browser can take the view after a prompt was parked on the Mac.
		summary := scope.hub ? hub_confirmation_summary(s, p.command, p.summary) : p.summary
		uv_s(b, `,"summary":`, scope.web ? uv_red(summary, false) : summary)
		uv_s(b, `,"class":`, enum_wire_name(p.class))
		strings.write_byte(b, '}')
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
	uv_u(b, `],"waiting":`, u64(waiting))
	uv_u(b, `,"unseen":`, u64(unseen))
	uv_u(b, `,"questions":`, u64(questions))
	uv_u(b, `,"errors":`, u64(errors))
	// The Bridge needs the count, not Atlas's full inbox, history and audit log.
	proposals := max(0, cp.atlas.proposals.count)
	pending := proposals + cp.atlas.managed_pending
	for &m in cp.atlas.mods.mods {
		if !m.archived && m.hold != "disabled" && m.hash != "" && m.hash != m.approved_hash do pending += 1
	}
	uv_u(b, `,"pending_proposals":`, u64(proposals))
	uv_u(b, `,"inbox_pending":`, u64(pending))
	uv_u(b, `,"needing_you":`, u64(len(needing_you(hub = scope.hub, questions = true, snapshot = s))))
	if s == &state && !scope.hub && scope.profile != "compact" {
		strings.write_string(b, `,"session_keys":[`)
		for id, i in sidebar_session_keys() {
			if id == 0 do break
			if i > 0 do strings.write_byte(b, ',')
			strings.write_u64(b, id)
		}
		strings.write_byte(b, ']')
	}
	uv_b(b, `,"comments_ask":`, s.comments_ask != {})
	uv_b(b, `,"holder_ask":`, s.holder_ask.pid != 0)
	strings.write_byte(b, '}')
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
	uv_b(b, `],"needs_you_handled":`, j.needs_you_handled)
	strings.write_string(b, `,"history":[`)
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

// Private to the bundled answer component. Never put a user's draft in
// the agents selector shared with user overrides and mods.
ui_queued_answers :: proc(b: ^strings.Builder, s: ^State, paths: bool) {
	strings.write_byte(b, '{')
	has_reply := false
	for &session in s.open_sessions do if session.id == s.current_session && session.machine == 0 {
		for &tab in session.tabs do if tab.machine == 0 {
			for &q in tab.action_items do if q.status == .Answered_Pending {
				if has_reply do strings.write_byte(b, ',')
				has_reply = true
				json_quote(b, fmt.tprintf("%d:%s:%d", tab.id, q.id, q.rev))
				strings.write_string(b, `:{"text":`)
				text := paths ? q.answer_text : uv_red(q.answer_text, false)
				json_quote(b, text)
				if text != q.answer_text do uv_b(b, `,"redacted":`, true)
				strings.write_string(b, `,"selected":[`)
				for idx, j in q.answer_selected {
					if j > 0 do strings.write_byte(b, ',')
					fmt.sbprintf(b, "%d", idx)
				}
				strings.write_string(b, "]}")
			}
		}
	}
	strings.write_byte(b, '}')
}
