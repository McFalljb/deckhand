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
// or a hub (scope.web / scope.hub) paths are left out too (cwd, folders). Nothing a terminal
// printing changes is in one (output_recent, has_term, bridge_at, status_since, prog, live), so
// terminal output re-renders no component.
//
// Numbers stay within ±(2^53 - 1) (times are Unix seconds): a JS client reads them exactly and
// the hosts canonicalize the JSON (uiir.canonical_json).

import "core:strings"
import "core:time"

Ui_View_Scope :: struct {
	web:      bool, // a browser's view: no paths
	hub:      bool, // another machine's core viewing this one: no paths
	profile:  string, // "desktop" | "compact"
	platform: string, // "macos" | "linux" | "web"
}

UI_VIEW_SELECTORS := [?]string {
	"workspaces", "sessions", "agents", "tabs", "panes", "files", "docs", "jobs", "atlas", "settings", "status",
	"usage", "tools", "mods", "notifications", "attention", "client",
}

// The selector's JSON and its hash (fnv1a64 of the text); "" and 0 for an unknown selector.
// Temp allocator.
ui_view_json :: proc(s: ^State, selector: string, scope: Ui_View_Scope) -> (text: string, hash: u64) {
	b := strings.builder_make(context.temp_allocator)
	paths := !scope.web && !scope.hub
	switch selector {
	case "workspaces":
		uv_u(&b, `{"selected":`, s.selected_project)
		strings.write_string(&b, `,"items":[`)
		for &p, i in s.projects {
			if i > 0 do strings.write_byte(&b, ',')
			uv_u(&b, `{"id":`, p.id)
			uv_s(&b, `,"label":`, p.label)
			uv_s(&b, `,"name":`, p.name)
			uv_u(&b, `,"machine":`, p.machine)
			uv_b(&b, `,"missing":`, p.missing)
			uv_b(&b, `,"repo":`, p.repo)
			if paths do uv_s(&b, `,"cwd":`, p.cwd)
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
				if paths do uv_s(&b, `,"source":`, x.source_path)
				strings.write_byte(&b, '}')
			}
			strings.write_string(&b, "]}")
		}
		strings.write_string(&b, "]}")
	case "sessions":
		uv_u(&b, `{"current":`, s.current_session)
		uv_u(&b, `,"home":`, s.home)
		strings.write_string(&b, `,"open":[`)
		for &os, i in s.open_sessions {
			if i > 0 do strings.write_byte(&b, ',')
			uv_u(&b, `{"id":`, os.id)
			uv_u(&b, `,"project":`, os.project_id)
			uv_s(&b, `,"title":`, os.title)
			uv_b(&b, `,"home":`, os.home)
			uv_b(&b, `,"missing":`, os.missing)
			uv_u(&b, `,"machine":`, os.machine)
			uv_s(&b, `,"agent":`, enum_wire_name(os.agent))
			uv_u(&b, `,"active_tab":`, os.active_tab)
			uv_u(&b, `,"tabs":`, u64(len(os.tabs)))
			if paths do uv_s(&b, `,"cwd":`, os.cwd)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, `],"listed":[`)
		for &x, i in s.sessions {
			if i > 0 do strings.write_byte(&b, ',')
			uv_s(&b, `{"id":`, x.id)
			uv_s(&b, `,"title":`, x.title != "" ? x.title : x.untitled)
			uv_s(&b, `,"when":`, x.when_)
			uv_s(&b, `,"harness":`, enum_wire_name(x.harness))
			uv_b(&b, `,"gone":`, x.gone)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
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
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
	case "tabs":
		strings.write_string(&b, `{"items":[`)
		n := 0
		for &os in s.open_sessions do for &t in os.tabs {
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			uv_u(&b, `{"id":`, t.id)
			uv_u(&b, `,"session":`, os.id)
			uv_s(&b, `,"kind":`, tab_kind_name(t.kind))
			uv_s(&b, `,"title":`, t.title)
			uv_s(&b, `,"status":`, enum_wire_name(t.status))
			uv_b(&b, `,"pinned":`, t.pinned)
			uv_u(&b, `,"pane":`, t.pane)
			uv_b(&b, `,"unseen":`, t.unseen)
			uv_b(&b, `,"waiting":`, t.waiting)
			uv_u(&b, `,"machine":`, t.machine)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
	case "panes":
		strings.write_string(&b, `{"sessions":[`)
		for &os, i in s.open_sessions {
			if i > 0 do strings.write_byte(&b, ',')
			uv_u(&b, `{"session":`, os.id)
			uv_u(&b, `,"focused":`, os.focused_pane)
			uv_u(&b, `,"zoomed":`, os.zoomed_pane)
			strings.write_string(&b, `,"panes":[`)
			for p, j in os.panes {
				if j > 0 do strings.write_byte(&b, ',')
				uv_u(&b, `{"id":`, p.id)
				uv_u(&b, `,"active":`, p.active)
				uv_u(&b, `,"slot":`, u64(max(p.slot, 0)))
				strings.write_byte(&b, '}')
			}
			strings.write_string(&b, "]}")
		}
		strings.write_string(&b, "]}")
	case "files":
		uv_s(&b, `{"filter":`, s.files.filter)
		uv_b(&b, `,"hide_ignored":`, s.files.hide_ignored)
		uv_u(&b, `,"roots":`, u64(len(s.files.expanded)))
		uv_u(&b, `,"checkouts":`, u64(len(s.files.checkouts)))
		strings.write_byte(&b, '}')
	case "docs":
		strings.write_string(&b, `{"items":[`)
		n := 0
		for &os in s.open_sessions do for &t in os.tabs {
			kind := tab_kind_name(t.kind)
			if kind != "editor" && kind != "markdown" && kind != "changes" do continue
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			uv_u(&b, `{"tab":`, t.id)
			uv_u(&b, `,"session":`, os.id)
			uv_s(&b, `,"kind":`, kind)
			uv_s(&b, `,"title":`, t.title)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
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
			uv_s(&b, `,"owner":`, j.owner_name)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
	case "atlas":
		uv_u(&b, `{"pending":`, u64(max(s.atlas_pending, 0)))
		uv_b(&b, `,"memory_indexing":`, s.memory_indexing)
		uv_b(&b, `,"paused":`, s.review_provider_error != "" || s.auth_paused_model != "")
		uv_u(&b, `,"unread":`, u64(max(s.agent.unread, 0)))
		uv_b(&b, `,"open":`, s.home_open)
		strings.write_byte(&b, '}')
	case "settings":
		// a whitelist: never harness_flags (they may hold a secret), never the confirm policies
		uv_s(&b, `{"theme":`, enum_wire_name(s.settings.theme))
		uv_s(&b, `,"appearance":`, enum_wire_name(s.settings.appearance))
		uv_s(&b, `,"text_size":`, enum_wire_name(s.settings.text_size))
		uv_u(&b, `,"term_text_pt":`, u64(max(s.settings.term_text_pt, 0)))
		uv_b(&b, `,"reduce_motion":`, s.settings.reduce_motion)
		uv_b(&b, `,"dim_panes_off":`, s.settings.dim_panes_off)
		strings.write_byte(&b, '}')
	case "status":
		cur: ^Open_Session
		for &os in s.open_sessions do if os.id == s.current_session do cur = &os
		active: u64
		if cur != nil do if t := session_focused_tab(cur); t != nil do active = t.id
		uv_u(&b, `{"current_session":`, s.current_session)
		uv_u(&b, `,"active_tab":`, active)
		uv_s(&b, `,"focus_widget":`, s.focus_widget)
		uv_b(&b, `,"home_open":`, s.home_open)
		uv_b(&b, `,"system_light":`, s.system_light)
		uv_b(&b, `,"left_open":`, s.layout.left_open)
		uv_b(&b, `,"right_open":`, s.layout.right_open)
		uv_u(&b, `,"left_width":`, u64(max(s.layout.left_width, 0)))
		uv_u(&b, `,"right_width":`, u64(max(s.layout.right_width, 0)))
		uv_u(&b, `,"reload_gen":`, s.reload.gen)
		strings.write_byte(&b, '}')
	case "usage":
		// never an account's hash or home folder, nor the error text (it may name a path)
		strings.write_string(&b, `{"items":[`)
		for &u, i in s.usage {
			if i > 0 do strings.write_byte(&b, ',')
			uv_s(&b, `{"label":`, u.label)
			uv_s(&b, `,"source":`, enum_wire_name(u.source))
			uv_s(&b, `,"plan":`, u.plan)
			uv_s(&b, `,"status":`, enum_wire_name(u.status))
			uv_b(&b, `,"limit_hit":`, u.limit_hit)
			uv_b(&b, `,"failed":`, u.error != "")
			uv_u(&b, `,"windows":`, u64(len(u.windows)))
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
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
		strings.write_string(&b, "]}")
	case "mods":
		uv_u(&b, `{"panels":`, u64(len(s.mod_panels)))
		uv_u(&b, `,"bars":`, u64(len(s.mod_bars)))
		uv_u(&b, `,"styles":`, u64(len(s.mod_styles)))
		uv_u(&b, `,"actions":`, u64(len(s.mod_actions)))
		strings.write_byte(&b, '}')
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
			uv_b(&b, `,"read":`, n.read)
			uv_u(&b, `,"session":`, n.session)
			uv_u(&b, `,"tab":`, n.tab_id)
			uv_s(&b, `,"job":`, n.job_id)
			uv_u(&b, `,"machine":`, n.machine)
			uv_u(&b, `,"at":`, u64(max(time.to_unix_seconds(n.at), 0)))
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
	case "attention":
		// a confirmation's id, summary and class: never its token, command or key
		strings.write_string(&b, `{"confirmations":[`)
		for &p, i in s.pending_confirmations {
			if i > 0 do strings.write_byte(&b, ',')
			uv_u(&b, `{"id":`, p.id)
			uv_s(&b, `,"summary":`, p.summary)
			uv_s(&b, `,"class":`, enum_wire_name(p.class))
			strings.write_byte(&b, '}')
		}
		waiting, unseen := 0, 0
		for &os in s.open_sessions do for &t in os.tabs {
			if t.waiting do waiting += 1
			if t.unseen do unseen += 1
		}
		uv_u(&b, `],"waiting":`, u64(waiting))
		uv_u(&b, `,"unseen":`, u64(unseen))
		uv_b(&b, `,"comments_ask":`, s.comments_ask != {})
		uv_b(&b, `,"holder_ask":`, s.holder_ask.pid != 0)
		strings.write_byte(&b, '}')
	case "client":
		uv_s(&b, `{"profile":`, scope.profile != "" ? scope.profile : "desktop")
		uv_s(&b, `,"platform":`, scope.platform != "" ? scope.platform : ODIN_OS == .Darwin ? "macos" : "linux")
		strings.write_string(&b, `,"caps":{"surfaces":true}}`)
	case:
		return "", 0
	}
	text = strings.to_string(b)
	return text, ui_view_hash(text)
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

@(private = "file")
uv_s :: proc(b: ^strings.Builder, key, v: string) {
	strings.write_string(b, key)
	json_quote(b, v)
}

@(private = "file")
uv_b :: proc(b: ^strings.Builder, key: string, v: bool) {
	strings.write_string(b, key)
	strings.write_string(b, v ? "true" : "false")
}
