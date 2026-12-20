package core

// Browser-only state sections sent only to a web link (state_sections):
//
//   web           {new [{machine, projects, chats, claude_tab, codex_tab, copilot_tab, note,
//                 project_rows?}]}: the New session picker's harnesses (web_view_new_choices),
//                 used by InspectUI's "New session in …" target selector.
//   webst:<id>    an open session's status marks (Atlas's too): {from (the tab its row's mark is
//                 from: session_row_status; 0 = none), tabs {<tab id>: [dot, mark, progress
//                 (percent, -1 = none), msg (what it waits for: OSC 7501's message while waiting,
//                 else "")]}}: tab_status_view and status_mark, used by Term.tsx's phone keybar.
//
// Computed only when something it reads changed (web_view_cached: a hash of the other sections and
// the harness choices key). Open sessions' titles and stamps are refreshed periodically by
// web_view_tick (at most once a second per open session) for the Lua desk and browser.

import "base:runtime"
import "core:fmt"
import "core:hash"
import "core:mem"
import "core:strings"

WEB_VIEW_SECTION :: "web"

// A paired browser's key: its device id hashed, never 0 (0: none).
web_device_key :: proc(device: string) -> u64 {
	if device == "" do return 0
	h := hash.fnv64a(transmute([]u8)device)
	return h == 0 ? 1 : h
}

// The last sections and what they were computed from (heap); builds counts computations (tests).
@(private)
web_view_last: struct {
	key:      u64,
	sections: [dynamic][2]string,
	builds:   int,
}

// The sections for these other sections (state_sections' out so far): the last ones when none
// of them nor the installed harnesses / project harness choices changed.
web_view_cached :: proc(sections: [][2]string) -> [][2]string {
	h := hash.fnv64a(transmute([]u8)string("web"))
	for x in sections {
		h = hash.fnv64a(transmute([]u8)x[0], h)
		h = hash.fnv64a(transmute([]u8)x[1], h)
	}
	// Share one project-settings snapshot between the cache key and picker rows.
	choices: Project_Harness_File
	if len(claude_accounts(.Claude)) >= 2 || len(claude_accounts(.Codex)) >= 2 {
		choices, _, _ = project_harness_load()
	}
	nk := web_view_new_key(&choices)
	h = hash.fnv64a(mem.ptr_to_bytes(&nk), h)
	if web_view_last.builds > 0 && h == web_view_last.key do return web_view_last.sections[:]
	heap := runtime.heap_allocator()
	for x in web_view_last.sections {
		delete(x[0], heap)
		delete(x[1], heap)
	}
	clear(&web_view_last.sections)
	if web_view_last.sections == nil do web_view_last.sections = make([dynamic][2]string, heap)
	web_view_build(&web_view_last.sections, &choices)
	web_view_last.key = h
	web_view_last.builds += 1
	return web_view_last.sections[:]
}

// Each open session's file looked at (title, stamp), at most once a second (open_session_refresh):
// the Lua desk's rows read the title from the view, which never reads a file.
web_view_tick :: proc() {
	for &s in state.open_sessions {
		if s.home do continue
		before := s.mtime
		open_session_refresh(&s)
		if s.mtime != before do window_state_changed()
	}
}

@(private = "file")
put :: proc(out: ^[dynamic][2]string, name: string, b: ^strings.Builder) {
	heap := runtime.heap_allocator()
	append(out, [2]string{strings.clone(name, heap), strings.clone(strings.to_string(b^), heap)})
}

@(private = "file")
web_view_build :: proc(out: ^[dynamic][2]string, choices: ^Project_Harness_File) {
	// ---- web: the New session picker's harnesses per machine (InspectUI.tsx) ----
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"new":`)
	web_view_new_choices(&b, choices)
	strings.write_byte(&b, '}')
	put(out, WEB_VIEW_SECTION, &b)

	// ---- webst:<id>: an open session's status marks (each tab's, and which one its row shows) ----
	for &s in state.open_sessions {
		if files_ad_hoc(&s) do continue
		b = strings.builder_make(context.temp_allocator)
		_, from := session_row_status(&s)
		fmt.sbprintf(&b, `{{"from":%d,"tabs":{{`, from != nil ? from.id : 0)
		for t, i in s.tabs {
			v := tab_status_view(t)
			pct := v.progress < 0 ? -1 : int(v.progress * 100 + 0.5)
			fmt.sbprintf(&b, `%s"%d":["%s","%s",%d,`, i > 0 ? "," : "", t.id, ROW_STATUS_NAMES[v.dot], enum_wire_name(status_mark(v)), pct)
			json_quote(&b, v.dot == .Waiting ? v.msg : "") // what it waits for: OSC 7501's (the bridge's dot has none)
			strings.write_byte(&b, ']')
		}
		strings.write_string(&b, "}}")
		put(out, fmt.tprintf("webst:%d", s.id), &b)
	}
}

// The New session picker's harnesses per machine (0 = this one) and kind of project, as the native
// picker offers them (new_session_choices: installed here, or on that machine by its checklist;
// Claude Code and Codex in Chats here, never another machine's): [{machine, projects [{harness,
// label, account}], chats [same], claude_tab [{account, name}], codex_tab [same], note}] in the
// picker's order (the last used first), one row per account while there are several; the tab
// lists are New Claude tab and New Codex tab there ([] = not installed). note: why a list is empty.
// project_rows (this machine's, while there are several accounts): [{project, rows [same]}] for
// each project whose picker differs from its kind's list (its last used account first: the native
// picker's own rows, new_session_choices).
@(private = "file")
web_view_new_choices :: proc(b: ^strings.Builder, choices: ^Project_Harness_File) {
	// the picker's rows: Claude Code and Codex once per account while there are several (the
	// default's first is the core's pick, or p's own), each with its account ("" = the core's pick)
	rows :: proc(b: ^strings.Builder, p: ^Project, choices: ^Project_Harness_File) {
		strings.write_byte(b, '[')
		n := 0
		for it in new_session_choices(p, "", choices) {
			h, ok := harness_of(it.cmd)
			if !ok do continue
			if n > 0 do strings.write_byte(b, ',')
			n += 1
			account := ""
			if c, is := it.cmd.(New_Claude_Session); is do account = c.account
			fmt.sbprintf(b, `{{"harness":"%s","label":`, enum_wire_name(h))
			json_quote(b, it.label)
			strings.write_string(b, `,"account":`)
			json_quote(b, account)
			strings.write_byte(b, '}')
		}
		strings.write_byte(b, ']')
	}
	list :: proc(b: ^strings.Builder, no: u64, group: Sidebar_Group, choices: ^Project_Harness_File) {
		p := Project{id = no << MACHINE_ID_SHIFT, machine = no, group = group}
		rows(b, &p, choices)
	}
	// New Claude tab / New Codex tab there: once per account while there are several (this
	// machine's; claude_account_items), [] while that harness is not there
	tabs :: proc(b: ^strings.Builder, no: u64, harness: Harness) {
		strings.write_byte(b, '[')
		on: bool
		if no == 0 do on = harness_tab_installed(harness)
		else {
			_, claude, cx := machine_harnesses(no)
			switch harness {
			case .Codex:         on = cx
			case .Agy, .Copilot: on = false // not offered on other machines yet
			case .Claude, .Pi:   on = claude
			}
		}
		if on {
			items := make([dynamic]Menu_Item, context.temp_allocator)
			if no == 0 do claude_account_items(&items, "", New_Claude_Tab{harness = harness})
			else do append(&items, Menu_Item{cmd = New_Claude_Tab{harness = harness}})
			for it, i in items {
				c, _ := it.cmd.(New_Claude_Tab)
				name := ""
				if c.account != "" do for a in claude_accounts(harness) do if a.dir == c.account do name = a.label
				if i > 0 do strings.write_byte(b, ',')
				strings.write_string(b, `{"account":`)
				json_quote(b, c.account)
				strings.write_string(b, `,"name":`)
				json_quote(b, name)
				strings.write_byte(b, '}')
			}
		}
		strings.write_byte(b, ']')
	}
	strings.write_byte(b, '[')
	for i in 0 ..= len(state.machines) {
		no := i == 0 ? 0 : state.machines[i - 1].no
		if i > 0 do strings.write_byte(b, ',')
		fmt.sbprintf(b, `{{"machine":%d,"projects":`, no)
		list(b, no, .Projects, choices)
		strings.write_string(b, `,"chats":`)
		list(b, no, .Chats, choices)
		strings.write_string(b, `,"claude_tab":`)
		tabs(b, no, .Claude)
		strings.write_string(b, `,"codex_tab":`)
		tabs(b, no, .Codex)
		strings.write_string(b, `,"copilot_tab":`)
		tabs(b, no, .Copilot)
		strings.write_string(b, `,"note":`)
		json_quote(b, no == 0 ? NO_HARNESS : machine_no_harness_note(no))
		if no == 0 do web_view_new_project_rows(b, rows, choices)
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
}

// This machine's projects whose New session picker is not their kind's list (with several
// accounts, its last used account first: claude_account_pick): ,"project_rows":[{project, rows}].
@(private = "file")
web_view_new_project_rows :: proc(b: ^strings.Builder, rows: proc(b: ^strings.Builder, p: ^Project, choices: ^Project_Harness_File), choices: ^Project_Harness_File) {
	if len(claude_accounts(.Claude)) < 2 && len(claude_accounts(.Codex)) < 2 do return
	strings.write_string(b, `,"project_rows":[`)
	kinds: [Sidebar_Group]string
	for g in Sidebar_Group do if g == .Projects || g == .Chats {
		p := Project{group = g}
		k := strings.builder_make(context.temp_allocator)
		rows(&k, &p, choices)
		kinds[g] = strings.to_string(k)
	}
	n := 0
	for &p in state.projects {
		if p.machine != 0 || (p.group != .Projects && p.group != .Chats) do continue
		r := strings.builder_make(context.temp_allocator)
		rows(&r, &p, choices)
		if strings.to_string(r) == kinds[p.group] do continue
		if n > 0 do strings.write_byte(b, ',')
		n += 1
		fmt.sbprintf(b, `{{"project":%d,"rows":%s}}`, p.id, strings.to_string(r))
	}
	strings.write_byte(b, ']')
}

// What the New session picker reads besides the other sections (web_view_cached's key): which
// harnesses this machine has and the last used one; with several accounts, each project's pick
// (claude_account_pick: its last used account, from the history no section carries).
@(private = "file")
web_view_new_key :: proc(choices: ^Project_Harness_File) -> u64 {
	k := u64(state.settings.last_harness)
	if pi_installed() do k |= 1 << 8
	if claude_installed() do k |= 1 << 9
	if codex_installed() do k |= 1 << 10
	if copilot_installed() do k |= 1 << 11
	if agy_installed() do k |= 1 << 12
	for h in ([2]Harness{.Claude, .Codex}) do if len(claude_accounts(h)) >= 2 {
		for &p in state.projects do if p.machine == 0 {
			k = hash.fnv64a(transmute([]u8)claude_account_pick(&p, h, choices), k)
		}
	}
	return k
}

// The "projects" section as a browser gets it (state_sections, a web link): what the page reads of
// each project (id, machine, group, name, cwd, label; missing, temp, repo and parent when set), not
// the window's whole Project (its session folder, times and tidy fields): 190 KB -> about 45 KB at
// 420 projects, on every load and reconnect. Same section name and shape.
web_projects_json :: proc() -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"projects":[`)
	for &p, i in state.projects {
		if i > 0 do strings.write_byte(&b, ',')
		fmt.sbprintf(&b, `{{"id":%d,"machine":%d,"group":`, p.id, p.machine)
		wire_write(&b, &p.group, type_info_of(Sidebar_Group))
		strings.write_string(&b, `,"name":`)
		json_quote(&b, p.name)
		strings.write_string(&b, `,"cwd":`)
		json_quote(&b, p.cwd)
		strings.write_string(&b, `,"label":`)
		json_quote(&b, p.label)
		if p.missing do strings.write_string(&b, `,"missing":true`)
		if p.temp do strings.write_string(&b, `,"temp":true`)
		if p.repo do strings.write_string(&b, `,"repo":true`)
		if p.parent != 0 do fmt.sbprintf(&b, `,"parent":%d`, p.parent)
		strings.write_byte(&b, '}')
	}
	fmt.sbprintf(&b, `],"selected_project":%d}}`, state.selected_project)
	return strings.to_string(b)
}

// A browser's new session: that harness goes first in the picker next time, as the native picker's
// harness_used does (a browser sends no window.command). Only a browser's own (the user's): never
// an agent's or a hub's.
web_note_harness :: proc(cmd: Command, caller: Caller) {
	if !caller.web || caller.kind != .UI do return
	if h, ok := harness_of(cmd); ok do run_command(Set_Last_Harness{harness = h}, {kind = .Internal})
}
