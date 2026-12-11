package core

// Command transcripts (docs/TESTING.md, "Transcripts"). tests/cmd/NAME.cmd is a script of
// fixtures, callers and commands (the wire's JSON); cmdlog plays it on a new State and writes what
// an observer outside the core sees: each reply, the state stream's fields that changed, what the
// stubs were sent and the files written. That text must equal tests/cmd/NAME.golden; a difference
// is a behaviour change. Every line runs, whatever differs before it. After each line a replica
// applies the stream's delta and must write the changed sections back the same, so every script
// also checks the window's side of the wire. The window's UI transcripts (src/ui_transcript_test.odin)
// run the same lines beside their own.
//
//   # text                  copied to the transcript (so is every script line)
//   fixture NAME ARGS       state set up without a command (TR_FIXTURES); its changes are not written
//   as CALLER               ui | ui:web | ui:hub | control | script | internal | panel:TAB[:claude] | mod:ID | app:TAB
//   > JSON                  run as the caller; $rep(N,TEXT) is TEXT N times, comma-joined (%d = 1..N)
//   each C1 C2 .. > JSON    the same command as each caller in turn
//   set NAME ARGS           a named poke (TR_SETS), else `set PATH VALUE`: a State field by path
//                           (layout.left_width, tab:101.status, session:5.title); enums by name
//   show NAME ARGS          a read-only view (TR_SHOWS)
//   check NAME ARGS         a relation a golden cannot state (TR_CHECKS); fails the test itself
//   never TEXT              from here on TEXT must not be written, nor be in a file written or in
//                           what the command log keeps (command_json, redacted); fails the test itself
//
// What is written, under a line:
//   [CALLER] {reply}        the command's result (`parse: ERROR` when the parser refused it)
//   ~ SECTION.path = value  a stream field that changed; `~ path gone`, `~ SECTION gone`. A field
//                           that first appears with its zero value is left out; clocks are <time>
//   ! STUB ...              what left the core through a stub (the pi bridge, an OS notification)
//   @ FILE path = value     a file under the fixture home changed (JSON files field by field)
//   REPLICA ...             the replica refused the delta, or wrote a section back differently
//
// The run's text is in build/cmd/NAME.out. DECKHAND_GOLDEN_UPDATE=1 writes it over the golden:
// read the diff, and say in the pull request why each golden changed.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:reflect"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:testing"
import "core:time"

Tr :: struct {
	t:         ^testing.T,
	out:       strings.Builder,
	who:       string, // the caller, as `as` named it
	sent:      State_Sent,
	flat:      map[string]map[string]string, // section -> path -> value, as last written
	replica:   State,
	req:       u64,
	nevers:    [dynamic]string,
	home:      string, // the fixture home ("" until `fixture home`)
	files:     map[string]string, // under home: path -> content, as last seen
	bridge_up: bool,
	mirrors:   [dynamic]^Tr_Mirror,
	mark:      int, // where the current line's output starts (never)
	failures:  int, // FAILED lines: the test fails at the end, golden or not
	settle:    bool, // fixtures since the stream was last read: read quietly before the next line
}

// Another machine's replica and mirror (fixture machine).
Tr_Mirror :: struct {
	no: u64,
	r:  State,
	m:  Machine_Mirror,
}

// A named verb: args are the line's words after the name (quotes taken off), kv its k=v words.
Tr_Verb :: struct {
	name: string,
	run:  proc(tr: ^Tr, args: []string, kv: map[string]string),
}

// The window's verbs beside the core's (looked up first).
Tr_Tables :: struct {
	fixtures, sets, shows, checks: []Tr_Verb,
}

@(private = "file")
tr_cur: ^Tr

// ---- fixtures: state built in memory (a temp folder only for `fixture home`) ----

TR_FIXTURES := [?]Tr_Verb {
	// project id=1 label=web cwd=/tmp/p: a project, selected
	{"project", proc(tr: ^Tr, _: []string, kv: map[string]string) {
		p := Project{id = tr_u64(kv["id"]), group = .Projects, cwd = strings.clone(kv["cwd"] or_else "/tmp/proj"), label = strings.clone(kv["label"] or_else "proj")}
		append(&state.projects, p)
		state.selected_project = p.id
	}},
	// session id=5 title=T [project=1] [cwd=/x] tabs=SPEC,SPEC: an open session (tr_tab: SPEC)
	{"session", proc(tr: ^Tr, _: []string, kv: map[string]string) {
		pid := tr_u64(kv["project"]) if "project" in kv else state.selected_project
		tr_session(tr_u64(kv["id"]), kv["title"] or_else "", ..strings.split(kv["tabs"], ",", context.temp_allocator), project = pid, cwd = kv["cwd"] or_else "")
	}},
	// history id=zz title=T: a closed session of the selected project's
	{"history", proc(tr: ^Tr, _: []string, kv: map[string]string) {
		append(&state.sessions, Session{id = strings.clone(kv["id"]), path = fmt.aprintf("/tmp/proj/%s.jsonl", kv["id"]), title = strings.clone(kv["title"])})
	}},
	// machine no=3 name=nuc status=online [session=9 title=T tabs=SPEC,..]: another machine, and a
	// session of its as its link mirrors it (mirror_merge)
	{"machine", proc(tr: ^Tr, _: []string, kv: map[string]string) {
		state.settings.remote_machines = true
		no := tr_u64(kv["no"])
		ms := make([]Machine_View, len(state.machines) + 1)
		copy(ms, state.machines)
		delete(state.machines)
		state.machines = ms
		ms[len(ms) - 1] = {no = no, name = strings.clone(kv["name"])}
		tr_enum(&ms[len(ms) - 1].status, kv["status"] or_else "online")
		if "session" not_in kv do return
		x := new(Tr_Mirror)
		x.no = no
		s := Open_Session{id = tr_u64(kv["session"]), project_id = 5, pi_session_id = strings.clone("abc"), cwd = strings.clone("/home/me/api"), title = strings.clone(kv["title"])}
		for spec in strings.split(kv["tabs"], ",", context.temp_allocator) do append(&s.tabs, tr_tab(spec))
		s.active_tab = s.tabs[0].id
		append(&x.r.open_sessions, s)
		mirror_merge(no, &x.r, &x.m)
		append(&tr.mirrors, x)
	}},
	// home: a temp folder as home_root; the files under it are watched (`@` lines)
	{"home", proc(tr: ^Tr, _: []string, _: map[string]string) {
		if tr.home != "" do return
		tr.home = tk_dir(tr.t, "tr")
		tk_home(tr.t, tr.home)
	}},
	// file PATH TEXT: a file under the home
	{"file", proc(tr: ^Tr, args: []string, _: map[string]string) {
		if tr.home == "" do tr_fail(tr, "file: no fixture home")
		else if len(args) > 1 do tk_write(fmt.tprintf("%s/%s", tr.home, args[0]), args[1])
	}},
	// workspace: the workspace is saved in the home, after each line that changed it (persist.odin)
	{"workspace", proc(tr: ^Tr, _: []string, _: map[string]string) {
		if tr.home == "" do tr_fail(tr, "workspace: no fixture home")
		else do persist_init(tr.home)
	}},
	// clear sessions | machines
	{"clear", proc(tr: ^Tr, args: []string, _: map[string]string) {
		switch args[0] if len(args) > 0 else "" {
		case "sessions":
			for i := len(state.open_sessions) - 1; i >= 0; i -= 1 do if state.open_sessions[i].machine == 0 {
				for j := len(state.sessions) - 1; j >= 0; j -= 1 do if state.sessions[j].id == state.open_sessions[i].pi_session_id do ordered_remove(&state.sessions, j)
				wire_free(&state.open_sessions[i], type_info_of(Open_Session), runtime.heap_allocator())
				ordered_remove(&state.open_sessions, i)
			}
			if state.current_session != 0 && find_session(state.current_session) == nil do state.current_session = 0
		case "machines":
			tr_mirrors_free(tr)
			delete(state.machines)
			state.machines = nil
		case:
			tr_fail(tr, "clear: sessions or machines")
		}
	}},
}

// An open session of the project's (in its folder, else cwd or /tmp/proj), listed in its history
// too; tabs as tr_tab's.
tr_session :: proc(id: u64, title: string, tabs: ..string, project := u64(0), cwd := "") -> ^Open_Session {
	dir := cwd
	if p := find_project(project); p != nil && dir == "" do dir = p.cwd
	s := Open_Session{id = id, project_id = project, pi_session_id = fmt.aprintf("s%d", id), cwd = strings.clone(dir != "" ? dir : "/tmp/proj"), title = strings.clone(title), shown_at = i64(id)}
	for spec in tabs do append(&s.tabs, tr_tab(spec))
	if _, pi := s.tabs[0].kind.(Pi_Tab); pi do s.agent = .Pi
	s.active_tab = s.tabs[0].id
	session_panes_init(&s)
	append(&state.open_sessions, s)
	append(&state.sessions, Session{id = strings.clone(s.pi_session_id), path = fmt.aprintf("%s/%d.jsonl", s.cwd, id), title = strings.clone(s.title)})
	return &state.open_sessions[len(state.open_sessions) - 1]
}

// A tab: ID[:STATE[:AGO[:MSG]]]. STATE: idle, waiting, error, unseen, working (a shell tab, as its
// program reports it over OSC 7501), question (a pi tab whose last answer asked), pi.AGENT (a pi
// tab: pi.idle, pi.working); AGO: since when its mark shows (30s, 3m, 2h; none: not known).
tr_tab :: proc(spec: string) -> Tab {
	f := strings.split_n(spec, ":", 4, context.temp_allocator)
	t := Tab{id = tr_u64(f[0]), kind = Shell_Tab{}, title = fmt.aprintf("tab %s", f[0]), status = .Running}
	t.prog.progress = -1
	switch need := len(f) > 1 ? f[1] : "idle"; need {
	case "idle":
	case "waiting": t.prog.state, t.prog.kind = .Blocked, .Permission
	case "error":   t.prog.state = .Error
	case "unseen":  t.unseen = true
	case "working": t.prog.state = .Working
	case "question": t.kind, t.agent, t.question = Pi_Tab{}, .Idle, true
	case:
		t.kind = Pi_Tab{}
		tr_enum(&t.agent, strings.trim_prefix(need, "pi."))
	}
	if len(f) > 3 do t.prog.msg = strings.clone(f[3])
	t.status_key = status_key(tab_status_view(t))
	if len(f) > 2 && f[2] != "" {
		n, _ := strconv.parse_int(f[2][:len(f[2]) - 1])
		unit := time.Second
		switch f[2][len(f[2]) - 1] {
		case 'm': unit = time.Minute
		case 'h': unit = time.Hour
		}
		t.status_since = time.time_add(time.now(), -time.Duration(n) * unit)
	}
	return t
}

// ---- pokes, views and checks ----

TR_SETS := [?]Tr_Verb {
	// bridge up | down: whether the pi bridge stub takes what is sent
	{"bridge", proc(tr: ^Tr, args: []string, _: map[string]string) {tr.bridge_up = len(args) > 0 && args[0] == "up"}},
	// restore: the workspace as the home's workspace.json holds it now (workspace_restore)
	{"restore", proc(tr: ^Tr, _: []string, _: map[string]string) {
		text, _ := os.read_entire_file(persist.path, context.temp_allocator)
		if err := workspace_restore(string(text)); err != "" do fmt.sbprintf(&tr.out, "  restore: %s\n", err)
	}},
}

TR_SHOWS := [?]Tr_Verb {
	// status TAB: its row's mark, its need, whether pi waits, its tooltip
	{"status", proc(tr: ^Tr, args: []string, _: map[string]string) {
		_, tab, _ := find_tab(tr_u64(args[0]))
		if tab == nil do fmt.sbprintf(&tr.out, "  no tab\n")
		else do fmt.sbprintf(&tr.out, "  dot=%v need=%d waiting=%v explain=%q\n", tab_status_view(tab^).dot, tab_need(tab^), tab.waiting, status_explain(tab^))
	}},
	// attention: the Attention view's rows (session, group), ⌥⌘A's list and where it goes next
	{"attention", proc(tr: ^Tr, _: []string, _: map[string]string) {tr_show_attention(tr)}},
	// fleet: the counts the title bar's pill shows
	{"fleet", proc(tr: ^Tr, _: []string, _: map[string]string) {
		f := fleet_tally()
		fmt.sbprintf(&tr.out, "  need=%d unseen=%d working=%d\n", fleet_need(f), f.unseen, f.working)
	}},
}

tr_show_attention :: proc(tr: ^Tr) {
	for r in attention_rows() do fmt.sbprintf(&tr.out, "  %d %v\n", r.session.id, r.group)
	fmt.sbprintf(&tr.out, "  needing:")
	for x in needing_you() do fmt.sbprintf(&tr.out, " %d", x.session.id)
	s, tab := next_needing_target()
	fmt.sbprintf(&tr.out, "\n")
	fmt.sbprintf(&tr.out, "  next=%d/%d\n", s != nil ? s.id : 0, tab != nil ? tab.id : 0)
}

TR_CHECKS := [?]Tr_Verb {
	// attention_counts: each group's rows are the fleet's count of it (no filter)
	{"attention_counts", proc(tr: ^Tr, _: []string, _: map[string]string) {
		counts: [Attention_Group]int
		for r in attention_rows() do counts[r.group] += 1
		f := fleet_tally()
		if counts[.Needs_You] != fleet_need(f) || counts[.Finished] != f.unseen || counts[.Working] != f.working {
			tr_fail(tr, fmt.tprintf("rows %v, fleet need=%d unseen=%d working=%d", counts, fleet_need(f), f.unseen, f.working))
		}
	}},
}

// A failure the golden cannot carry (check, never, a line misused): written, and the test fails
// at its end (tr_end) whatever the golden says; the script runs on.
tr_fail :: proc(tr: ^Tr, msg: string) {
	fmt.sbprintf(&tr.out, "  FAILED: %s\n", msg)
	tr.failures += 1
}

// ---- stubs: what leaves the core is written ----

@(private = "file")
tr_bridge :: proc(tab_id, request_id: u64, body: string) -> bool {
	fmt.sbprintf(&tr_cur.out, "  ! bridge tab=%d req=%d up=%v {{%s}}\n", tab_id, request_id, tr_cur.bridge_up, body)
	return tr_cur.bridge_up
}

@(private = "file")
tr_notify :: proc(title, body: string) {
	fmt.sbprintf(&tr_cur.out, "  ! notify %q %q\n", title, body)
}

// ---- the runner ----

tr_u64 :: proc(s: string) -> u64 {
	n, _ := strconv.parse_u64(s)
	return n
}

// An enum field set by its value's name, any case; false if there is none.
tr_enum :: proc(p: ^$E, name: string) -> bool {
	return tr_assign(p, type_info_of(E), name) == ""
}

@(private = "file")
tr_caller :: proc(s: string) -> Caller {
	p := strings.split(s, ":", context.temp_allocator)
	c: Caller
	switch p[0] {
	case "ui":       c.kind = .UI
	case "control":  c.kind = .Control
	case "script":   c.kind = .Script
	case "internal": c.kind = .Internal
	case "panel":    c = {kind = .Panel, tab_id = tr_u64(p[1]), claude = len(p) > 2 && p[2] == "claude"}
	case "app":      c = {kind = .App, tab_id = tr_u64(p[1])}
	case "mod":      c = {kind = .Mod, mod_id = p[1], mod_caps = {.Display}}
	}
	if c.kind == .UI && len(p) > 1 {
		c.web = p[1] == "web"
		c.hub = p[1] == "hub"
	}
	return c
}

// $rep(N,TEXT): TEXT N times, comma-joined, %d = 1..N.
@(private = "file")
tr_expand :: proc(s: string) -> string {
	i := strings.index(s, "$rep(")
	if i < 0 do return s
	comma := i + strings.index(s[i:], ",")
	end := strings.last_index(s, ")")
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, s[:i])
	for k in 1 ..= int(tr_u64(s[i + 5:comma])) {
		if k > 1 do strings.write_byte(&b, ',')
		part, _ := strings.replace_all(s[comma + 1:end], "%d", fmt.tprint(k), context.temp_allocator)
		strings.write_string(&b, part)
	}
	strings.write_string(&b, s[end + 1:])
	return strings.to_string(b)
}

// A line's words: "quoted" (Odin escapes) or k="quoted" as one word, quotes taken off.
tr_words :: proc(s: string) -> (args: []string, kv: map[string]string) {
	out := make([dynamic]string, context.temp_allocator)
	kv = make(map[string]string, context.temp_allocator)
	i := 0
	for i < len(s) {
		for i < len(s) && s[i] == ' ' do i += 1
		if i >= len(s) do break
		start, quoted := i, false
		for i < len(s) && (quoted || s[i] != ' ') {
			if s[i] == '\\' && quoted do i += 1
			else if s[i] == '"' do quoted = !quoted
			i += 1
		}
		w := s[start:min(i, len(s))]
		k, eq, v := strings.partition(w, "=")
		if eq == "" || strings.has_prefix(w, `"`) do k, v = "", w
		if strings.has_prefix(v, `"`) {
			if u, _, ok := strconv.unquote_string(v, context.temp_allocator); ok do v = u
		}
		if k != "" do kv[k] = v
		append(&out, k != "" ? w : v)
	}
	return out[:], kv
}

@(private = "file")
tr_zero :: proc(v: string) -> bool {return v == "0" || v == `""` || v == "false" || v == "null"}

// v flattened into path -> value; a clock's value is whether it is set (<time>).
@(private = "file")
tr_flatten :: proc(path: string, v: json.Value, into: ^map[string]string) {
	key :: proc(path, k: string) -> string {return path == "" ? k : fmt.tprintf("%s.%s", path, k)}
	#partial switch x in v {
	case json.Object:
		for k, e in x do tr_flatten(key(path, k), e, into)
	case json.Array:
		into[key(path, "#")] = fmt.tprint(len(x))
		for e, i in x do tr_flatten(fmt.tprintf("%s[%d]", path, i), e, into)
	case json.String:
		b := strings.builder_make(context.temp_allocator)
		json_quote(&b, string(x))
		into[path] = strings.to_string(b)
	case json.Integer:
		timed := strings.has_suffix(path, "_since") || strings.has_suffix(path, "_at") || x >= 100_000_000_000_000_000
		into[path] = timed && x != 0 ? "<time>" : fmt.tprint(x)
	case json.Null:
		into[path] = "null"
	case:
		into[path] = fmt.tprint(x)
	}
}

// One section's (or file's) fields now against before: the lines that say what changed. A field
// that first appears with its zero value is left out.
@(private = "file")
tr_diff :: proc(lines: ^[dynamic]string, prefix: string, old: map[string]string, now: map[string]string) {
	for k, v in now do if was, had := old[k]; had ? was != v : !tr_zero(v) do append(lines, fmt.tprintf("%s%s = %s", prefix, k, v))
	for k in old do if k not_in now do append(lines, fmt.tprintf("%s%s gone", prefix, k))
}

@(private = "file")
tr_keep :: proc(m: ^map[string]string, now: map[string]string) {
	for k, v in m {
		delete(k)
		delete(v)
	}
	clear(m)
	for k, v in now do m[strings.clone(k)] = strings.clone(v)
}

// What the line changed: the stream's sections (written unless quiet), the replica's check on the
// changed sections only, the workspace saved, the files under the home.
tr_changes :: proc(tr: ^Tr, quiet := false) {
	lines := make([dynamic]string, context.temp_allocator)
	if delta, changed := state_delta_json(&state, &tr.sent); changed {
		v, _ := json.parse_string(delta, .JSON, true, context.temp_allocator)
		secs := v.(json.Object)["sections"].(json.Object)
		names := make([dynamic]string, context.temp_allocator)
		gone := make(map[string]bool, context.temp_allocator)
		for name, sec in secs {
			append(&names, name)
			old := &tr.flat[name]
			if old == nil {
				tr.flat[strings.clone(name)] = {}
				old = &tr.flat[name]
			}
			if _, null := sec.(json.Null); null {
				gone[name] = true
				append(&lines, fmt.tprintf("~ %s gone", name))
				tr_keep(old, {})
				continue
			}
			now := make(map[string]string, context.temp_allocator)
			tr_flatten(name, sec, &now)
			tr_diff(&lines, "~ ", old^, now)
			tr_keep(old, now)
		}
		if err := replica_apply(&tr.replica, delta); err != "" do fmt.sbprintf(&tr.out, "  REPLICA REFUSED: %s\n", err)
		else {
			// only the changed sections, each as state_sections writes it (all of them, once, for
			// one that went or one this does not write itself)
			all: map[string]string
			slice.sort(names[:])
			for name in names {
				back, ok := tr_replica_section(&tr.replica, name)
				if !ok || gone[name] {
					if all == nil {
						all = make(map[string]string, context.temp_allocator)
						for x in state_sections(&tr.replica) do all[x[0]] = x[1]
					}
					back = all[name]
				}
				if back != tr.sent.sections[name] do fmt.sbprintf(&tr.out, "  REPLICA DIFFERS: %s\n", name)
			}
		}
	}
	if persist.path != "" && persist_dirty() do persist_save()
	if tr.home != "" do tr_files(tr, &lines)
	slice.sort(lines[:])
	if !quiet do for l in lines do fmt.sbprintf(&tr.out, "  %s\n", l)
}

// Section name of the replica r, written as state_sections writes it; false: a section this does
// not write (claude's own split, a session or tab r does not have).
@(private = "file")
tr_replica_section :: proc(r: ^State, name: string) -> (string, bool) {
	b := strings.builder_make(context.temp_allocator)
	for sec in STATE_SECTIONS do if sec.name == name {
		if name == "claude" do return "", false
		wire_write_fields(&b, r, type_info_of(State), sec.fields)
		return strings.to_string(b), true
	}
	i := strings.index_byte(name, ':')
	if i < 0 do return "", false
	id := tr_u64(name[i + 1:])
	for &os in r.open_sessions {
		switch name[:i + 1] {
		case SECTION_TABS:
			if os.id != id do continue
			wire_write(&b, &os.tabs, type_info_of(type_of(os.tabs)))
			return strings.to_string(b), true
		case SECTION_PANES:
			if os.id != id do continue
			wire_write_fields(&b, &os, type_info_of(Open_Session), SESSION_PANE_FIELDS[:])
			return strings.to_string(b), true
		case SECTION_PANELS, SECTION_ACTION_ITEMS:
			for &t in os.tabs do if t.id == id {
				if name[:i + 1] == SECTION_PANELS do wire_write(&b, &t.panels, type_info_of(type_of(t.panels)))
				else do wire_write(&b, &t.action_items, type_info_of(type_of(t.action_items)))
				return strings.to_string(b), true
			}
		}
	}
	return "", false
}

// The files under the home that changed since the last line: JSON ones field by field.
@(private = "file")
tr_files :: proc(tr: ^Tr, lines: ^[dynamic]string) {
	now := make(map[string]string, context.temp_allocator)
	walk :: proc(dir, rel: string, into: ^map[string]string) {
		list, _ := os.read_all_directory_by_path(dir, context.temp_allocator)
		for f in list {
			r := rel == "" ? f.name : fmt.tprintf("%s/%s", rel, f.name)
			if f.type == .Directory do walk(f.fullpath, r, into)
			else {
				data, _ := os.read_entire_file(f.fullpath, context.temp_allocator)
				into[r] = string(data)
			}
		}
	}
	walk(tr.home, "", &now)
	for name, text in now {
		was, had := tr.files[name]
		if had && was == text do continue
		for s in tr.nevers do if strings.contains(text, s) do tr_fail(tr, fmt.tprintf("never %q: in %s", s, name))
		if strings.has_suffix(name, ".json") {
			a, b := make(map[string]string, context.temp_allocator), make(map[string]string, context.temp_allocator)
			if v, err := json.parse_string(was, .JSON, true, context.temp_allocator); had && err == nil do tr_flatten("", v, &a)
			v, err := json.parse_string(text, .JSON, true, context.temp_allocator)
			if err == nil {
				tr_flatten("", v, &b)
				tr_diff(lines, fmt.tprintf("@ %s ", name), a, b)
				continue
			}
		}
		q := strings.builder_make(context.temp_allocator)
		json_quote(&q, cut_utf8(text, 200))
		append(lines, fmt.tprintf("@ %s = %s (%d bytes)", name, strings.to_string(q), len(text)))
	}
	for name in tr.files do if name not_in now do append(lines, fmt.tprintf("@ %s gone", name))
	tr_keep(&tr.files, now)
}

@(private = "file")
tr_command :: proc(tr: ^Tr, who: string, text: string) {
	cmd, err := parse_command(tr_expand(text), context.temp_allocator)
	if err != "" {
		fmt.sbprintf(&tr.out, "  [%s] parse: %s\n", who, err)
		return
	}
	log := command_json(cmd, redact = true)
	for s in tr.nevers do if strings.contains(log, s) do tr_fail(tr, fmt.tprintf("never %q: in the command log", s))
	tr.req += 1
	r := run_command(cmd, tr_caller(who), tr.req)
	inbox_drain()
	fmt.sbprintf(&tr.out, "  [%s] %s\n", who, result_json(r))
	tr_changes(tr)
}

@(private = "file")
tr_find :: proc(name: string, tables: ..[]Tr_Verb) -> ^Tr_Verb {
	for table in tables do for &v in table do if v.name == name do return &v
	return nil
}

// A State field by path: layout.left_width, tab:ID.field, session:ID.field.
@(private = "file")
tr_set_path :: proc(path, value: string) -> string {
	p: rawptr = &state
	ti := type_info_of(State)
	rest := path
	head, _, tail := strings.partition(path, ".")
	if strings.has_prefix(head, "tab:") {
		_, tab, _ := find_tab(tr_u64(head[4:]))
		if tab == nil do return "no such tab"
		p, ti, rest = tab, type_info_of(Tab), tail
	} else if strings.has_prefix(head, "session:") {
		s := find_session(tr_u64(head[8:]))
		if s == nil do return "no such session"
		p, ti, rest = s, type_info_of(Open_Session), tail
	}
	for name in strings.split(rest, ".", context.temp_allocator) {
		f := reflect.struct_field_by_name(ti.id, name)
		if f.type == nil do return fmt.tprintf("no field %s", name)
		p, ti = rawptr(uintptr(p) + f.offset), f.type
	}
	return tr_assign(p, ti, value)
}

@(private = "file")
tr_put_int :: proc(p: rawptr, size: int, v: i64) {
	switch size {
	case 1: (^u8)(p)^ = u8(v)
	case 2: (^u16)(p)^ = u16(v)
	case 4: (^u32)(p)^ = u32(v)
	case 8: (^i64)(p)^ = v
	}
}

@(private = "file")
tr_assign :: proc(p: rawptr, ti: ^runtime.Type_Info, v: string) -> string {
	base := runtime.type_info_base(ti)
	#partial switch x in base.variant {
	case runtime.Type_Info_Enum:
		for name, i in x.names do if strings.equal_fold(name, v) {
			tr_put_int(p, base.size, i64(x.values[i]))
			return ""
		}
		return fmt.tprintf("no value %s", v)
	case runtime.Type_Info_Boolean:
		(^bool)(p)^ = v == "true"
	case runtime.Type_Info_Integer:
		n, ok := strconv.parse_i64(v)
		if !ok do return fmt.tprintf("not a number: %s", v)
		tr_put_int(p, base.size, n)
	case runtime.Type_Info_Float:
		f, _ := strconv.parse_f64(v)
		if base.size == 4 do (^f32)(p)^ = f32(f)
		else do (^f64)(p)^ = f
	case runtime.Type_Info_String:
		(^string)(p)^ = strings.clone(v)
	case:
		return "a field set cannot take"
	}
	return ""
}

// The script's setup: a new State (tk_state) with the settings' defaults, the stubs, the replica
// from state.full.
tr_begin :: proc(tr: ^Tr, t: ^testing.T) -> runtime.Allocator {
	a := tk_state(t)
	context.allocator = a
	tr^ = {t = t, who = "ui", bridge_up = true}
	tr_cur = tr
	settings_defaults() // as a core starts
	action_item_bridge_send = tr_bridge
	platform.notify = tr_notify
	full := state_full_json(&state, &tr.sent)
	if err := replica_apply(&tr.replica, full); err != "" do fmt.sbprintf(&tr.out, "REPLICA REFUSED state.full: %s\n", err)
	for name, text in tr.sent.sections {
		v, _ := json.parse_string(text, .JSON, true, context.temp_allocator)
		now := make(map[string]string, context.temp_allocator)
		tr_flatten(name, v, &now)
		tr.flat[strings.clone(name)] = {}
		tr_keep(&tr.flat[name], now)
	}
	return a
}

@(private = "file")
tr_mirrors_free :: proc(tr: ^Tr) {
	for x in tr.mirrors {
		mirror_unmerge(x.no)
		mirror_free(&x.m)
		replica_free(&x.r, runtime.heap_allocator())
		free(x)
	}
	clear(&tr.mirrors)
}

// One line of a script. false: not a line the core knows (the window's harness takes it).
tr_line :: proc(tr: ^Tr, line: string, extra := Tr_Tables{}) -> bool {
	verb, _, rest := strings.partition(line, " ")
	tr.mark = len(tr.out.buf)
	if verb != "fixture" do tr_settle(tr)
	switch verb {
	case "", "#":
		return true
	case "as":
		tr.who = rest
		return true
	case ">":
		tr_command(tr, tr.who, rest)
	case "each":
		callers, _, text := strings.partition(rest, " > ")
		for w in strings.fields(callers, context.temp_allocator) do tr_command(tr, w, text)
	case "never":
		append(&tr.nevers, strings.clone(rest))
		return true
	case "fixture", "set", "show", "check":
		args, kv := tr_words(rest)
		if len(args) == 0 {
			tr_fail(tr, fmt.tprintf("%s: no name", verb))
			return true
		}
		v: ^Tr_Verb
		switch verb {
		case "fixture": v = tr_find(args[0], extra.fixtures, TR_FIXTURES[:])
		case "set":     v = tr_find(args[0], extra.sets, TR_SETS[:])
		case "show":    v = tr_find(args[0], extra.shows, TR_SHOWS[:])
		case "check":   v = tr_find(args[0], extra.checks, TR_CHECKS[:])
		}
		if v != nil do v.run(tr, args[1:], kv)
		else if verb == "set" && len(args) == 2 {
			if err := tr_set_path(args[0], args[1]); err != "" do tr_fail(tr, fmt.tprintf("set %s: %s", args[0], err))
		} else do tr_fail(tr, fmt.tprintf("no %s %s", verb, args[0]))
		if verb == "fixture" do tr.settle = true
		else if verb == "set" do tr_changes(tr)
	case:
		return false
	}
	tr_never(tr)
	return true
}

// What the fixtures since the last line changed, read quietly (one read for a run of them).
tr_settle :: proc(tr: ^Tr) {
	if !tr.settle do return
	tr.settle = false
	tr_changes(tr, quiet = true)
}

// The never texts against what the line wrote.
tr_never :: proc(tr: ^Tr) {
	written := string(tr.out.buf[tr.mark:])
	for s in tr.nevers do if strings.contains(written, s) do tr_fail(tr, fmt.tprintf("never %q: written", s))
}

tr_root :: proc() -> string {
	return strings.trim_suffix(strings.trim_right(#directory, "/"), "/src/core")
}

// The lines of tests/KIND/NAME.EXT (kind: cmd or ui).
tr_script :: proc(tr: ^Tr, kind, name, ext: string) -> []string {
	data, err := os.read_entire_file(fmt.tprintf("%s/tests/%s/%s.%s", tr_root(), kind, name, ext), context.temp_allocator)
	if err != nil {
		tr_fail(tr, fmt.tprintf("tests/%s/%s.%s: %v", kind, name, ext, err))
		return nil
	}
	return strings.split_lines(strings.trim_suffix(string(data), "\n"), context.temp_allocator)
}

// The stubs back, another machine's mirrors gone, the replica freed.
tr_stop :: proc(tr: ^Tr) {
	tr_mirrors_free(tr)
	state_sent_free(&tr.sent)
	replica_free(&tr.replica, runtime.heap_allocator())
	action_item_bridge_send = socket_bridge_send_raw
	platform.notify = nil
	tr_cur = nil
}

// The end of a script: tr_stop, the run's text in build/KIND/NAME.out and against the golden.
tr_end :: proc(tr: ^Tr, kind, name: string) {
	tr_stop(tr)
	testing.expectf(tr.t, tr.failures == 0, "tests/%s/%s: %d FAILED lines (build/%s/%s.out)", kind, name, tr.failures, kind, name)
	got := strings.to_string(tr.out)
	if tr.home != "" do got, _ = strings.replace_all(got, tr.home, "$HOME", context.temp_allocator)
	root := tr_root()
	os.make_directory_all(fmt.tprintf("%s/build/%s", root, kind))
	_ = os.write_entire_file(fmt.tprintf("%s/build/%s/%s.out", root, kind, name), transmute([]u8)got)
	golden := fmt.tprintf("%s/tests/%s/%s.golden", root, kind, name)
	if os.get_env("DECKHAND_GOLDEN_UPDATE", context.temp_allocator) == "1" {
		_ = os.write_entire_file(golden, transmute([]u8)got)
		return
	}
	want, _ := os.read_entire_file(golden, context.temp_allocator)
	if got == string(want) do return
	// one hunk: from the first line that differs to the last
	a := strings.split_lines(string(want), context.temp_allocator)
	b := strings.split_lines(got, context.temp_allocator)
	i := 0
	for i < len(a) && i < len(b) && a[i] == b[i] do i += 1
	ea, eb := len(a), len(b)
	for ea > i && eb > i && a[ea - 1] == b[eb - 1] do ea, eb = ea - 1, eb - 1
	d := strings.builder_make(context.temp_allocator)
	for l in a[i:min(ea, i + 20)] do fmt.sbprintf(&d, "\n  - %s", l)
	for l in b[i:min(eb, i + 20)] do fmt.sbprintf(&d, "\n  + %s", l)
	testing.expectf(tr.t, false, "tests/%s/%s.golden differs from this run (build/%s/%s.out) from line %d; DECKHAND_GOLDEN_UPDATE=1 takes a change you meant:%s", kind, name, kind, name, i + 1, strings.to_string(d))
}

// Runs tests/cmd/NAME.cmd against tests/cmd/NAME.golden.
cmdlog :: proc(t: ^testing.T, name: string) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	for line in tr_script(&tr, "cmd", name, "cmd") {
		runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD() // what a line allocates goes with it
		fmt.sbprintf(&tr.out, "%s\n", line)
		if !tr_line(&tr, line) do tr_fail(&tr, fmt.tprintf("unknown line: %s", line))
	}
	tr_end(&tr, "cmd", name)
}

// The harness itself: a never text written and an unknown fixture are failures, and the lines
// after them still run.
@(test)
cmd_harness_reports :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	for line in ([]string{"fixture session id=10 tabs=101:pi.working", "never Pick", "as panel:101", `> {"type":"action_items.set","tab_id":101,"items":[{"id":"ai-1","title":"Pick","mode":"open"}]}`, "fixture nonsense", "check attention_counts", "show status 101"}) {
		testing.expect(t, tr_line(&tr, line), line)
	}
	out := strings.to_string(tr.out)
	testing.expectf(t, tr.failures == 2 && strings.count(out, "FAILED") == 2 && strings.contains(out, "dot=Running"), "%d failures:\n%s", tr.failures, out)
}

// One test per script, so each runs alone (--only cmd_NAME) and a script cannot be left out.
@(test)
cmd_scripts_have_tests :: proc(t: ^testing.T) {
	list, _ := os.read_all_directory_by_path(fmt.tprintf("%s/tests/cmd", tr_root()), context.temp_allocator)
	src, _ := os.read_entire_file(#file, context.temp_allocator)
	for f in list do if strings.has_suffix(f.name, ".cmd") {
		testing.expectf(t, strings.contains(string(src), fmt.tprintf("cmdlog(t, %q)", f.name[:len(f.name) - 4])), "tests/cmd/%s has no @(test) in %s", f.name, #file)
	}
}

@(test)
cmd_action_items :: proc(t: ^testing.T) {cmdlog(t, "action_items")}

@(test)
cmd_attention :: proc(t: ^testing.T) {cmdlog(t, "attention")}
