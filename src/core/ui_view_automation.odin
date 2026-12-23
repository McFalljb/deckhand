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
	uv_b(b, `,"no_folder":`, folder_path(s.settings, .Jobs) == "") // no job can be kept (said either way: a core before it says nothing)
	uv_u(b, `,"other_machines":`, u64(len(s.machine_jobs)))
	strings.write_string(b, `,"items":[`)
	for &j, i in s.jobs {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, j.id)
		uv_s(b, `,"name":`, j.name)
		uv_s(b, `,"schedule":`, j.schedule)
		uv_s(b, `,"schedule_text":`, uv_schedule_words(j.schedule))
		if j.next_due > 0 do uv_s(b, `,"next_text":`, uv_local_moment(j.next_due))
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
		uv_s(b, `,"schedule_text":`, uv_schedule_words(j.schedule))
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

// A job's schedule in plain words, read only from what its note says (so a
// client shows it without a parser):
// manual, every N[mhd], at YYYY-MM-DD HH:MM and the cron forms whose fire times the words
// describe exactly (jobs_cron.odin: a step starts at 0 and stops at the field's limit, so */N is
// only "every N" when N divides the hour or the day). Anything else stays as written (trimmed): a
// wrong description is worse than the note's own text. Temp allocator.
@(private)
uv_schedule_words :: proc(schedule: string) -> string {
	MONTHS := [12]string{"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"}
	WEEKDAYS := [7]string{"Sundays", "Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays"}
	// a run of ASCII digits as a number (an over-long one stays huge: it never fits a field)
	digits :: proc(x: string) -> (n: int, ok: bool) {
		if x == "" do return 0, false
		for c in transmute([]u8)x {
			if c < '0' || c > '9' do return 0, false
			n = min(n * 10 + int(c - '0'), 1 << 40)
		}
		return n, true
	}
	s := strings.trim_space(schedule)
	if s == "manual" do return "Manual"
	if strings.has_prefix(s, "every ") && len(s) >= len("every ") + 2 {
		rest := s[len("every "):]
		n, nok := digits(rest[:len(rest) - 1])
		unit := rest[len(rest) - 1]
		if nok && n > 0 && (unit == 'm' || unit == 'h' || unit == 'd') {
			name := unit == 'm' ? "minute" : unit == 'h' ? "hour" : "day"
			return n == 1 ? fmt.tprintf("Every %s", name) : fmt.tprintf("Every %d %ss", n, name)
		}
	}
	// "at YYYY-MM-DD HH:MM"
	if len(s) == 19 && strings.has_prefix(s, "at ") && s[7] == '-' && s[10] == '-' && s[13] == ' ' && s[16] == ':' {
		year, yok := digits(s[3:7])
		month, mok := digits(s[8:10])
		day, dok := digits(s[11:13])
		hh, hok := digits(s[14:16])
		mm, mmok := digits(s[17:19])
		if yok && mok && dok && hok && mmok {
			leap := year % 4 == 0 && year % 100 != 0 || year % 400 == 0
			LAST := [12]int{31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31}
			if month >= 1 && month <= 12 {
				last := LAST[month - 1] + (month == 2 && leap ? 1 : 0)
				if day >= 1 && day <= last && hh < 24 && mm < 60 do return fmt.tprintf("Once, %s %d, %d at %s", MONTHS[month - 1], day, year, s[14:19])
			}
			return s
		}
	}
	f := strings.fields(s, context.temp_allocator)
	if len(f) != 5 || f[3] != "*" do return s
	m, h, dom, dow := f[0], f[1], f[2], f[4]
	minute, has_minute := digits(m)
	has_minute = has_minute && len(m) <= 2 && minute < 60
	hour, has_hour := digits(h)
	has_hour = has_hour && len(h) <= 2 && hour < 24
	if dom == "*" && dow == "*" {
		if m == "*" && h == "*" do return "Every minute"
		if every, eok := digits(strings.trim_prefix(m, "*/")); h == "*" && strings.has_prefix(m, "*/") && eok {
			if every < 1 do return s // */0: the core refuses it; never divide by it
			if every == 1 do return "Every minute"
			return every < 60 && 60 % every == 0 ? fmt.tprintf("Every %d minutes", every) : s
		}
		if h == "*" && has_minute do return minute == 0 ? "Every hour" : fmt.tprintf("Every hour at :%02d", minute)
		if every, eok := digits(strings.trim_prefix(h, "*/")); strings.has_prefix(h, "*/") && eok && has_minute {
			at := minute == 0 ? "" : fmt.tprintf(" at :%02d", minute)
			if every < 1 do return s
			if every == 1 do return fmt.tprintf("Every hour%s", at)
			return every < 24 && 24 % every == 0 ? fmt.tprintf("Every %d hours%s", every, at) : s
		}
	}
	if !has_minute || !has_hour do return s
	clock := fmt.tprintf("%02d:%02d", hour, minute)
	if dom != "*" {
		day, ok := digits(dom)
		return dow == "*" && ok && len(dom) <= 2 && day >= 1 && day <= 31 ? fmt.tprintf("Monthly on day %d at %s", day, clock) : s
	}
	if dow == "*" do return fmt.tprintf("Daily at %s", clock)
	// "a", "a-b" and lists of them, 0..7 (7 is Sunday too); anything else as written
	days: bit_set[0 ..< 8]
	for part in strings.split(dow, ",", context.temp_allocator) {
		a_text, _, b_text := strings.partition(part, "-")
		if !strings.contains(part, "-") do b_text = a_text
		a, aok := digits(a_text)
		z, zok := digits(b_text)
		if !aok || !zok || a > z || z > 7 do return s
		for d in a ..= z do days += {d}
	}
	if 7 in days do days = days - {7} + {0}
	names := make([dynamic]string, context.temp_allocator)
	for d in ([]int{1, 2, 3, 4, 5, 6, 0}) do if d in days do append(&names, WEEKDAYS[d])
	switch {
	case len(names) == 7:
		return fmt.tprintf("Daily at %s", clock)
	case len(names) == 5 && 0 not_in days && 6 not_in days:
		return fmt.tprintf("Weekdays at %s", clock)
	case len(names) == 2 && 0 in days && 6 in days:
		return fmt.tprintf("Weekends at %s", clock)
	case len(names) == 1:
		return fmt.tprintf("%s at %s", names[0], clock)
	}
	return fmt.tprintf("%s and %s at %s", strings.join(names[:len(names) - 1], ", ", context.temp_allocator), names[len(names) - 1], clock)
}

// A moment as the local clock shows it ("Dec 20, 09:00"): a time, never an age, so the view never
// ticks with the clock (a job's next run, as Services' since). Temp allocator.
@(private)
uv_local_moment :: proc(unix: i64) -> string {
	MONTHS := [12]string{"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"}
	c, _ := unix_to_local(unix)
	return fmt.tprintf("%s %d, %02d:%02d", MONTHS[clamp(c.month, 1, 12) - 1], c.day, c.hour, c.minute)
}

@(private)
uv_view_services :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, paths: bool) {
	// The Services page (docs/plans/mods-and-services.md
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
