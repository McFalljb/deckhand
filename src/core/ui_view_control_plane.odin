package core

import "core:fmt"
import "core:slice"
import "core:strings"
import "core:time"

@(private)
uv_view_atlas :: proc(b: ^strings.Builder, s: ^State, cp: ^Ui_Control_Plane, paths: bool) {
	uv_u(b, `{"pending":`, u64(max(s.atlas_pending, 0)))
	uv_b(b, `,"memory_indexing":`, s.memory_indexing)
	uv_u(b, `,"unread":`, u64(max(s.agent.unread, 0)))
	uv_b(b, `,"open":`, s.home_open)
	uv_atlas(b, s, cp, paths)
	strings.write_byte(b, '}')
}

@(private)
uv_view_settings :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, paths: bool) {
	// a whitelist: never harness_flags (they may hold a secret), confirm policies only here
	uv_s(b, `{"theme":`, enum_wire_name(s.settings.theme))
	uv_s(b, `,"appearance":`, enum_wire_name(s.settings.appearance))
	uv_s(b, `,"text_size":`, enum_wire_name(s.settings.text_size))
	uv_u(b, `,"term_text_pt":`, u64(max(s.settings.term_text_pt, 0)))
	uv_b(b, `,"reduce_motion":`, s.settings.reduce_motion)
	uv_b(b, `,"dim_panes_off":`, s.settings.dim_panes_off)
	uv_b(b, `,"can_manage_tools":`, customization_caller_may_mutate({kind = .UI, web = scope.web, hub = scope.hub}))
	uv_settings(b, s, cp, paths)
	uv_preferences(b, &s.settings, cp, paths)
	strings.write_byte(b, '}')
}

@(private)
uv_view_usage :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, paths: bool) {
	// never an account's hash or home folder, nor the error text (it may name a path)
	strings.write_string(b, `{"items":[`)
	totals: [3]Usage_Period
	for &u, i in s.usage {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"label":`, uv_label(u.label, paths))
		uv_s(b, `,"source":`, enum_wire_name(u.source))
		uv_s(b, `,"plan":`, u.plan)
		uv_s(b, `,"status":`, enum_wire_name(u.status))
		uv_b(b, `,"limit_hit":`, u.limit_hit)
		uv_b(b, `,"failed":`, u.error != "")
		uv_s(b, `,"via":`, USAGE_VIA_NAMES[u.via])
		uv_u(b, `,"also_count":`, u64(len(u.also)))
		if u.status == .No_Limits && u.no_limits_why != "" {
			// Other provider names may be arbitrary text; only pass known kinds.
			why := u.no_limits_why
			if why != "Bedrock" && why != "Vertex" && why != "Foundry" && why != "a gateway" do why = "other"
			uv_s(b, `,"no_limits_why":`, why)
		}
		if scope.usage_as_of > 0 && u.read_at > 0 {
			uv_s(b, `,"age":`, usage_age_text(u.read_at, scope.usage_as_of))
			uv_b(b, `,"stale":`, usage_stale(u.read_at, scope.usage_as_of))
		}
		uv_u(b, `,"windows":`, u64(len(u.windows)))
		// the Usage dashboard (W09): each limit window's share, length and reset; credits as said
		uv_s(b, `,"credits":`, u.credits)
		uv_s(b, `,"extra_spend":`, strings.has_prefix(u.credits, "extra usage") ? uv_text(u.credits, paths) : "")
		uv_s(b, `,"provider":`, uv_text(u.provider, paths))
		uv_periods(b, u.today, u.week, u.month)
		usage_period_add(&totals[0], u.today)
		usage_period_add(&totals[1], u.week)
		usage_period_add(&totals[2], u.month)
		strings.write_string(b, `,"models":[`)
		for &m, j in u.models {
			if j > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"model":`, uv_text(m.model, paths))
			uv_periods(b, m.today, m.week, m.month)
			strings.write_byte(b, '}')
		}
		strings.write_byte(b, ']')
		uv_b(b, `,"reading":`, u.reading)
		uv_u(b, `,"read_at":`, u64(max(u.read_at, 0)))
		strings.write_string(b, `,"bars":[`)
		for &w, j in u.windows {
			if j > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"name":`, w.name)
			uv_b(b, `,"known":`, w.used_percent >= 0)
			uv_u(b, `,"used":`, u64(clamp(w.used_percent, 0, 100) + 0.5))
			uv_u(b, `,"window_mins":`, u64(max(w.window_mins, 0)))
			uv_u(b, `,"resets_at":`, u64(max(w.resets_at, 0)))
			uv_s(b, `,"label":`, usage_window_label(w.window_mins))
			if usage_reset_passed(w, u.read_at, scope.usage_as_of) do uv_b(b, `,"passed":`, true)
			strings.write_byte(b, '}')
		}
		strings.write_byte(b, ']')
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
	uv_b(b, `,"folded":`, s.sidebar.folded[.Usage])
	// Already counted in account totals. The breakdown is for the open
	// dashboard only; private role labels never go to a linked client.
	sub := s.usage_subagents
	if s.focus_widget == "usage" && (sub.subagent_month.turns > 0 || len(sub.roles) > 0) {
		strings.write_string(b, `,"breakdown":{"parent":{`)
		uv_periods(b, sub.parent_today, sub.parent_week, sub.parent_month, first = true)
		strings.write_string(b, `},"subagents":{`)
		uv_periods(b, sub.subagent_today, sub.subagent_week, sub.subagent_month, first = true)
		strings.write_string(b, `},"roles":[`)
		for &role, i in sub.roles {
			if i > 0 do strings.write_byte(b, ',')
			uv_s(b, `{"name":`, paths ? role.role : fmt.tprintf("Role %d", i+1))
			uv_u(b, `,"today_runs":`, u64(max(0, role.today_runs)))
			uv_u(b, `,"week_runs":`, u64(max(0, role.week_runs)))
			uv_u(b, `,"month_runs":`, u64(max(0, role.runs)))
			uv_u(b, `,"avg_ms":`, u64(max(0, role.avg_duration_ms)))
			uv_periods(b, role.today, role.week, role.month)
			strings.write_byte(b, '}')
		}
		strings.write_string(b, `]}`)
	}
	strings.write_string(b, `,"totals":{`)
	uv_periods(b, totals[0], totals[1], totals[2], first = true)
	strings.write_string(b, "}}")
}

@(private)
uv_view_tools :: proc(b: ^strings.Builder, s: ^State, scope: Ui_View_Scope, cp: ^Ui_Control_Plane, paths: bool) {
	strings.write_string(b, `{"actions":[`)
	for &a, i in s.mod_actions {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"mod":`, a.mod_id)
		uv_s(b, `,"id":`, a.action_id)
		uv_s(b, `,"title":`, a.title)
		uv_s(b, `,"subtitle":`, a.subtitle)
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
	uv_tools(b, s, cp, paths, scope.web && !scope.hub && s == &state)
	strings.write_byte(b, '}')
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
	case "update_checks":           B(b, !s.live.update.checks_off)
	case "keep_sessions":           B(b, st.keep_sessions)
	case "separate_core":           B(b, st.separate_core)
	case "tidy_projects":           B(b, !st.tidy_off)
	case "main_folder":             if paths do S(b, st.home_dir)
	case "bell_dock":               B(b, !st.bell_dock_off)
	case "agent_notify":            B(b, !st.notify_off)
	case "claude_skip_permissions": B(b, st.claude_skip_permissions)
	case "claude_usage_statusline": B(b, !st.claude_usage_statusline_off)
	case "claude_usage_background": B(b, !st.claude_usage_background_off)
	case "codex_full_access":       B(b, st.codex_full_access)
	case "agent_name":              S(b, st.agent_name != "" ? st.agent_name : AGENT_NAME_DEFAULT)
	case "atlas_model":             S(b, st.agent_model)
	case "atlas_learns":            B(b, st.atlas_learns)
	case "prompt_recall_enabled":   B(b, st.prompt_recall_enabled)
	case "permission_level":        S(b, enum_wire_name(st.permission_level))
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
	// the looks: window/defaults/themes/*.json
	LOOKS :: [?][3]string{{"study06", "Study 06", "look_study06"}, {"graphite", "Graphite", "look_graphite"}, {"warm", "Warm", "look_warm"}, {"ghostty", "Ghostty", "look_ghostty"}, {"standard", "Standard", "look_standard"}, {"deckhand", "Deckhand Signature", "look_deckhand"}}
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
	bases := project_display_bases_of(s, check_hidden = false)
	labels := make(map[u64]string, context.temp_allocator)
	for &p in s.projects do if p.machine == 0 && p.group == .Projects do labels[p.id] = uv_project_label(&p, bases, paths)
	strings.write_string(b, `,"memory_projects":[`)
	if paths && cp.has_project do for p, i in cp.memory_projects {
		if i > 0 do strings.write_byte(b, ',')
		uv_u(b, `{"id":`, p.id)
		uv_s(b, `,"label":`, labels[p.id])
		uv_b(b, `,"linked":`, p.linked)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"harnesses":[`)
	for &h, i in cp.harnesses {
		if i > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, h.id)
		uv_s(b, `,"name":`, h.name)
		uv_b(b, `,"installed":`, h.installed)
		uv_b(b, `,"pending":`, h.pending)
		uv_s(b, `,"state":`, h.state)
		uv_s(b, `,"version":`, h.version)
		uv_b(b, `,"signed_out":`, h.signed_out)
		uv_b(b, `,"update_available":`, h.state == "too_old")
		if paths && h.update_command != "" do uv_s(b, `,"update_command":`, h.update_command) // (it names a file of this Mac's)
		if paths && h.update_note != "" do uv_s(b, `,"update_note":`, h.update_note)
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
	uv_s(b, `,"safety":{"permission_level":`, enum_wire_name(st.permission_level))
	uv_s(b, `,"permission_summary":`, PERMISSION_LEVEL_DESCRIPTIONS[st.permission_level])
	strings.write_string(b, `,"permission_levels":{`)
	uv_s(b, `"strict":`, PERMISSION_LEVEL_DESCRIPTIONS[.Strict])
	uv_s(b, `,"balanced":`, PERMISSION_LEVEL_DESCRIPTIONS[.Balanced])
	uv_s(b, `,"free":`, PERMISSION_LEVEL_DESCRIPTIONS[.Free])
	uv_s(b, `},"trust_root_note":`, PERMISSION_TRUST_ROOT_NOTE)
	uv_s(b, `,"dial_mods":`, enum_wire_name(st.dial_mods))
	uv_s(b, `,"dial_atlas_memory":`, enum_wire_name(st.dial_atlas_memory))
	uv_s(b, `,"dial_atlas_skills":`, enum_wire_name(st.dial_atlas_skills))
	uv_b(b, `,"dials_mixed":`, safety_dials_mixed(st))
	overrides := confirm_overrides_count(st)
	uv_b(b, `,"confirm_overrides_custom":`, overrides > 0)
	uv_u(b, `,"confirm_overrides_count":`, u64(overrides))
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
@(private)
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
		uv_s(b, `,"isolation_support":`, ISOLATION_SUPPORT_NAMES[a.isolation_support])
		uv_s(b, `,"isolation_note":`, a.isolation_note)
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
		bases := project_display_bases_of(s, check_hidden = false)
		for &p in s.projects do if p.id == cp.project do label = uv_project_label(&p, bases, paths)
		uv_u(b, `{"id":`, cp.project)
		uv_s(b, `,"label":`, label)
		uv_s(b, `,"harness":`, cp.harness)
		if paths do uv_s(b, `,"workspace":`, cp.workspace)
		strings.write_byte(b, '}')
	} else do strings.write_string(b, "null")
	uv_s(b, `,"catalog":{"error":`, uv_text(cp.catalog_error, paths))
	uv_b(b, `,"managed_only_default":`, cp.managed_only_default)
	uv_s(b, `,"managed_only_here":`, ACTIVATION_MODE_NAMES[cp.managed_only_here])
	uv_b(b, `,"managed_only_effective":`, cp.managed_only_effective)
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
				ws := &cp.workspaces[p.ws]
				uv_u(b, `{"ws":`, ws.project)
				uv_s(b, `,"label":`, uv_workspace_label(ws, paths))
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
@(private)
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
	uv_s(b, `,"safety":{"permission_level":`, enum_wire_name(st.permission_level))
	uv_s(b, `,"dial_mods":`, enum_wire_name(st.dial_mods))
	uv_s(b, `,"dial_atlas_memory":`, enum_wire_name(st.dial_atlas_memory))
	uv_s(b, `,"dial_atlas_skills":`, enum_wire_name(st.dial_atlas_skills))
	uv_b(b, `,"dials_mixed":`, safety_dials_mixed(st))
	overrides := confirm_overrides_count(st)
	uv_b(b, `,"confirm_overrides_custom":`, overrides > 0)
	uv_u(b, `,"confirm_overrides_count":`, u64(overrides))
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
	uv_u(b, `,"fts_retention_days":`, u64(max(st.memory_fts_retention_days, 0)))
	uv_s(b, `,"error":`, uv_red(a.memory_error, paths))
	uv_u(b, `,"total":`, u64(max(a.memory.total, 0)))
	uv_b(b, `,"has_more":`, a.memory.has_more)
	uv_s(b, `,"next_cursor":`, uv_text(a.memory.next_cursor, paths))
	m := &a.memory.capacities
	uv_u(b, `,"capacities":{"user_used":`, u64(max(m.user_used, 0)))
	uv_u(b, `,"user_cap":`, u64(max(m.user_cap, 0)))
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
		waiting := x.hash != "" && x.hash != x.approved_hash
		uv_b(b, `,"waiting_approval":`, waiting)
		uv_b(b, `,"needs_you":`, waiting || x.status == "pending_approval" || x.status == "out_of_band" || x.status == "disabled_blame" || x.status == "error")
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
			uv_b(b, `,"can_archive":`, x.can_archive)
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
