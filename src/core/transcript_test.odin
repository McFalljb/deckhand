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
//   fixture NAME ARGS       state set up without a command (TR_FIXTURES); its changes are not written.
//                           Each verb (fixture, set, show, check) takes its own k= keys and up to
//                           its count of words (Tr_Verb); any other is the script's mistake
//   as CALLER               ui | ui:web | ui:hub | control | control:hub | control:TAB (bound to a tab
//                           there is, as Atlas's control token) | script | internal | panel:TAB[:claude] |
//                           app:TAB | mod:ID[:CAP,CAP..] (Mod_Cap names, all: every one; default display) |
//                           mod:ID:token (the mod's own socket token, its host's: revoked, refused)
//   > JSON                  run as the caller; $rep(N,TEXT) is TEXT N times, comma-joined (%d = 1..N;
//                           TEXT ends at the first `)` and must be whole: no `)` inside it; in a
//                           fixture, set, show or check line too); $last(PATH) the field at PATH of
//                           the last reply that had data or a created_id (as `created_id`), as JSON;
//                           $sent(STUB) what a stub was last sent: bridge, prompt (`! bridge`,
//                           `! prompt`: the request id, for its bridge_done), attach (the last
//                           pi.attach's attachment_id); $keep(NAME) what `keep` kept; $pane(TAB) the
//                           id of the pane that holds tab TAB, $split(TAB) of the split right above
//                           it. Ids from the shared counter are named this way, never written.
//                           $last(token) the confirmation token a reply gave last, written under
//                           the line as <token#N> (N: its order seen; a token sent again shows its
//                           number again); none parked yet, or the last parked one the user's
//                           only: the line fails. Nothing may follow the JSON object
//   keep NAME TEXT          TEXT ($last, $sent, ... expanded) as $keep(NAME) from here on
//   $HOME                   in any line: the fixture home
//   each C1 C2 .. > JSON    the same command as each caller in turn
//   set NAME ARGS           a named poke (TR_SETS), else `set PATH VALUE`: a State field by path
//                           (layout.left_width, tab:101.status, session:5.title, project:3.missing);
//                           enums by name.
//                           When it changed State, after_change runs (commands.odin), as after a
//                           command that changed it
//   show NAME ARGS          a read-only view (TR_SHOWS)
//   check NAME ARGS         a relation a golden cannot state (TR_CHECKS)
//   never TEXT              from here on TEXT must not be written, nor be in a reply (all of it, as
//                           reply picks what is written), a file written or what the command log
//                           keeps (command_json, redacted)
//   raw PATH                from here on the field at PATH (as a `~` or `@` line writes it; * is any
//                           text) is written as its number, not as a clock; one that is never
//                           written fails the script
//
// What is written, under a line:
//   [CALLER] {reply}        the command's result (`parse: ERROR` when the parser refused it)
//   ~ SECTION.path = value  a stream field that changed (zero values too); `~ path gone`,
//                           `~ SECTION gone`. A list's new element is one line of all its fields
//                           (`~ x.items[3] = {a = 0, b = ""}`), one that went `~ x.items[3] gone`
//                           (a reply's `=` lines and a file's `@` lines too). A clock (tr_render) is written relative to the
//                           script's start: <now>, <now-3m>, <now:s>; `(changed)` after it when it
//                           moved but reads the same
//   ! STUB ...              what left the core through a stub (the pi bridge, an OS notification)
//   @ FILE path = value     a file under the fixture home changed (JSON files field by field;
//                           a symlink: `@ FILE -> TARGET`, never followed)
//   FAILED: ...             a mistake in the script (an unknown verb, caller, fixture, number...),
//                           a check or a never, the replica refusing or writing a section back
//                           differently, a layout audit's problem. The test fails whatever the golden
//                           says (also while DECKHAND_GOLDEN_UPDATE=1 writes it); the script runs on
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
import "core:sys/posix"
import "core:testing"
import "core:text/regex"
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
	areas:     [dynamic]Tr_Area, // TR_AREAS', begun
	bridge_up: bool,
	queue_full: bool, // the bridge is up but takes no pi.prompt (set bridge full)
	stubbed:   [Tr_Stub]u64, // what each stub was last sent ($sent(STUB)): a request id, an attachment id
	kept:      map[string]string, // keep NAME TEXT ($keep(NAME))
	mirrors:   [dynamic]^Tr_Mirror,
	mark:      int, // where the current line's output starts (never)
	failures:  int, // FAILED lines: the test fails at the end, golden or not
	settle:    bool, // fixtures since the stream was last read: read quietly before the next line
	root:      string, // where tests/ and build/ are (tr_root; the harness's own test: a temp folder)
	now:       time.Time, // the script's start: fixtures' ages count back from it, clocks are written from it
	raws:      [dynamic]Tr_Raw, // raw PATH: fields written as numbers
	poked:     bool, // the set line being run changed State
	picks:     [dynamic]string, // reply GLOB..: the reply's data fields written (-GLOB: not those)
	masks:     [dynamic]Tr_Mask, // mask NAME REGEX: what is random (a backup's name) written as <NAME>
	last:      map[string]string, // the data of the last reply that had some, flattened ($last(PATH))
	tokens:    [dynamic]string, // every confirmation token seen (a reply's, State's), in order: written <token#N>, N its place
	parked:    bool, // a reply parked a confirmation ($last(token) has one to give)
	last_token: string, // the last parked reply's token (one of tokens); "": it gave none (only the user confirms)
	files_shown: [dynamic]string, // files GLOB..: the files under the home `@` lines write (-GLOB: not those)
	mod_tokens: map[string]u64, // mod:ID:token: the token the mods' host minted for that mod, at its first use
}

// The stubs $sent names: the action-items bridge's request, Send now's prompt's request, the last
// pi.attach's attachment.
Tr_Stub :: enum {Bridge, Prompt, Attach}

Tr_Mask :: struct {
	name: string,
	re:   regex.Regular_Expression,
}

Tr_Raw :: struct {
	path: string, // * is any text
	hits: int,
}

// Another machine's replica and mirror (fixture machine).
Tr_Mirror :: struct {
	no: u64,
	r:  State,
	m:  Machine_Mirror,
}

// A named verb: args are the line's words after the name that are not k=v (quotes taken off), kv
// its k=v words. keys: the k= it takes (space-separated); words: how many args it takes at most.
// tr_line fails a line with any other key or more words, and does not run it.
Tr_Verb :: struct {
	name:  string,
	keys:  string,
	words: int,
	run:   proc(tr: ^Tr, args: []string, kv: map[string]string),
}

// The window's verbs beside the core's (looked up first).
Tr_Tables :: struct {
	fixtures, sets, shows, checks: []Tr_Verb,
}

// An area's own verbs, stubs and setup (src/core/transcript_AREA_test.odin): its tables are looked
// up after the core's; begin runs at the end of tr_begin (its stubs in), stop at the start of
// tr_stop (its stubs back).
Tr_Area :: struct {
	tables:      Tr_Tables,
	begin, stop: proc(tr: ^Tr),
}

// The areas, one line each.
TR_AREAS := [?]proc() -> Tr_Area {
	tr_area_window,
	tr_area_notify,
	tr_area_comments,
	tr_area_mods,
	tr_area_archive,
	tr_area_tabhost,
}

// The script running (an area's stubs write under its line).
tr_cur: ^Tr

// ---- fixtures: state built in memory (a temp folder only for `fixture home`) ----

TR_FIXTURES := [?]Tr_Verb {
	// project id=1 label=web cwd=/tmp/p: a project, selected
	{"project", "id label cwd", 0, proc(tr: ^Tr, _: []string, kv: map[string]string) {
		p := Project{id = tr_u64(tr_need(kv, "id")), group = .Projects, cwd = strings.clone(kv["cwd"] or_else "/tmp/proj"), label = strings.clone(kv["label"] or_else "proj")}
		append(&state.projects, p)
		state.selected_project = p.id
	}},
	// session id=5 title=T [project=1] [cwd=/x] tabs=SPEC,SPEC [panes=101,102*|103*,104] [home=1]:
	// an open session (tr_tab: SPEC); panes: its tabs' panes left to right (tabs not named stay in
	// the first), * the tab a pane shows; the last pane has the keyboard. home=1: it is Home, with
	// its pinned view tabs (home_ensure_pinned_tabs) in its first pane
	{"session", "id title project cwd tabs panes home", 0, proc(tr: ^Tr, _: []string, kv: map[string]string) {
		if "tabs" not_in kv {
			tr_fail(tr, "session: no tabs=")
			return
		}
		for spec in strings.split(tr_need(kv, "tabs"), ",", context.temp_allocator) {
			id, _, _ := strings.partition(spec, ":")
			if _, tab, _ := find_tab(tr_u64(id)); tab != nil do tr_fail(tr, fmt.tprintf("tab %s: an id in use", id))
		}
		pid := tr_u64(kv["project"]) if "project" in kv else state.selected_project
		s := tr_session(tr_u64(tr_need(kv, "id")), kv["title"] or_else "", ..strings.split(tr_need(kv, "tabs"), ",", context.temp_allocator), project = pid, cwd = kv["cwd"] or_else "")
		if h, ok := kv["home"]; ok {
			if h != "1" do tr_fail(tr, "session: home=1")
			s.home = true
			for x in state.open_sessions { 	// the pinned views' ids: none a fixture's
				state.next_id = max(state.next_id, x.id)
				for tab in x.tabs do state.next_id = max(state.next_id, tab.id)
			}
			home_ensure_pinned_tabs(s)
			for &tab in s.tabs do if _, view := tab.kind.(Atlas_View_Tab); view do tab.title = strings.clone(tab.title) // literals: clear frees them
			state.home = s.id
		}
		if spec, ok := kv["panes"]; ok do tr_panes(tr, s, spec)
	}},
	// history id=zz title=T: a closed session of the selected project's
	{"history", "id title", 0, proc(tr: ^Tr, _: []string, kv: map[string]string) {
		id := tr_need(kv, "id")
		append(&state.sessions, Session{id = strings.clone(id), path = fmt.aprintf("/tmp/proj/%s.jsonl", id), title = strings.clone(kv["title"])})
	}},
	// machine no=3 name=nuc status=online [session=9 title=T tabs=SPEC,..]: another machine, and a
	// session of its as its link mirrors it (mirror_merge)
	{"machine", "no name status session title tabs", 0, proc(tr: ^Tr, _: []string, kv: map[string]string) {
		state.settings.remote_machines = true
		no := tr_u64(tr_need(kv, "no"))
		ms := make([]Machine_View, len(state.machines) + 1)
		copy(ms, state.machines)
		delete(state.machines)
		state.machines = ms
		ms[len(ms) - 1] = {no = no, name = strings.clone(tr_need(kv, "name"))}
		if !tr_enum(&ms[len(ms) - 1].status, kv["status"] or_else "online") do tr_bad(fmt.tprintf("machine: no status %s", kv["status"]))
		if "session" not_in kv do return
		x := new(Tr_Mirror)
		x.no = no
		s := Open_Session{id = tr_u64(tr_need(kv, "session")), project_id = 5, pi_session_id = strings.clone("abc"), cwd = strings.clone("/home/me/api"), title = strings.clone(kv["title"])}
		for spec in strings.split(tr_need(kv, "tabs"), ",", context.temp_allocator) do append(&s.tabs, tr_tab(spec))
		s.active_tab = s.tabs[0].id
		append(&x.r.open_sessions, s)
		mirror_merge(no, &x.r, &x.m)
		append(&tr.mirrors, x)
	}},
	// home: a temp folder as home_root; the files under it are watched (`@` lines)
	{"home", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		if tr.home != "" do return
		tr.home = tk_dir(tr.t, "tr")
		tk_home(tr.t, tr.home)
	}},
	// file PATH TEXT [n=N]: a file under the home; n=N: N of them, PATH's %02d = 0..N-1
	{"file", "n", 2, proc(tr: ^Tr, args: []string, kv: map[string]string) {
		if tr.home == "" do tr_fail(tr, "file: no fixture home")
		else if len(args) != 2 do tr_fail(tr, "file: PATH TEXT")
		else if "n" not_in kv do tk_write(fmt.tprintf("%s/%s", tr.home, args[0]), args[1])
		else if p := fmt.tprintf(args[0], 0); p == args[0] || strings.contains(p, "%!") do tr_fail(tr, "file PATH TEXT n=N: PATH with a %d (%02d..) for 0..N-1")
		else do for i in 0 ..< tr_u64(kv["n"]) do tk_write(fmt.tprintf("%s/%s", tr.home, fmt.tprintf(args[0], i)), args[1])
		tr_disk()
	}},
	// workspace: the workspace is saved in the home, after each line that changed it (persist.odin)
	{"workspace", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		if tr.home == "" do tr_fail(tr, "workspace: no fixture home")
		else do persist_init(tr.home)
	}},
	// notes: the main folder $HOME/notes (the notes root), Deckhand's data dir $HOME/data (the
	// ledger's) and a user's home $HOME/user (~/.claude, ~/.pi.. as customization reads them)
	{"notes", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		if tr.home == "" {
			tr_fail(tr, "notes: no fixture home")
			return
		}
		for d in ([]string{"notes", "data", "user"}) do os.make_directory_all(fmt.tprintf("%s/%s", tr.home, d))
		data := fmt.aprintf("%s/data", tr.home)
		state.settings.home_dir = fmt.aprintf("%s/notes", tr.home)
		home_root = data
		tk_env(tr.t, "DECKHAND_DATA_DIR", data)
		ledger_reset(data)
		customization_home_override = fmt.aprintf("%s/user", tr.home)
		memory_sync_shutdown() // no index built on a thread behind the script
		testing.cleanup(tr.t, proc(_: rawptr) {
			ledger_reset()
			memory_sync_reset()
			customization_home_override = ""
		}, nil)
	}},
	// dir PATH: a folder under the home
	{"dir", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if tr.home == "" || len(args) != 1 do tr_fail(tr, "dir PATH: under a fixture home")
		else do os.make_directory_all(fmt.tprintf("%s/%s", tr.home, args[0]))
		tr_disk()
	}},
	// rm PATH: a file, link or folder under the home gone (a folder with all in it; a link itself,
	// never what it points at)
	{"rm", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if tr.home == "" || len(args) != 1 || !tr_under_home(args[0]) {
			tr_fail(tr, "rm PATH: under a fixture home")
			return
		}
		path := fmt.tprintf("%s/%s", tr.home, args[0])
		st: posix.stat_t
		if posix.lstat(fmt.ctprintf("%s", path), &st) != .OK do tr_fail(tr, fmt.tprintf("rm %s: not there", args[0]))
		else if posix.S_ISDIR(st.st_mode) && os.remove_all(path) != nil do tr_fail(tr, fmt.tprintf("rm %s: %v", args[0], posix.errno()))
		else if !posix.S_ISDIR(st.st_mode) && posix.unlink(fmt.ctprintf("%s", path)) != .OK do tr_fail(tr, fmt.tprintf("rm %s: %v", args[0], posix.errno()))
		tr_disk()
	}},
	// link PATH TARGET: a symlink under the home to TARGET
	{"link", "", 2, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if tr.home == "" || len(args) != 2 {
			tr_fail(tr, "link PATH TARGET: under a fixture home")
			return
		}
		path := fmt.tprintf("%s/%s", tr.home, args[0])
		if i := strings.last_index_byte(path, '/'); i > 0 do os.make_directory_all(path[:i])
		if posix.symlink(fmt.ctprintf("%s", args[1]), fmt.ctprintf("%s", path)) != .OK do tr_fail(tr, fmt.tprintf("link %s: %v", args[0], posix.errno()))
		tr_disk()
	}},
	// clear sessions | machines
	{"clear", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		switch args[0] if len(args) > 0 else "" {
		case "sessions":
			for i := len(state.open_sessions) - 1; i >= 0; i -= 1 do if state.open_sessions[i].machine == 0 {
				for j := len(state.sessions) - 1; j >= 0; j -= 1 do if state.sessions[j].id == state.open_sessions[i].pi_session_id do ordered_remove(&state.sessions, j)
				wire_free(&state.open_sessions[i], type_info_of(Open_Session), runtime.heap_allocator())
				ordered_remove(&state.open_sessions, i)
			}
			if state.current_session != 0 && find_session(state.current_session) == nil do state.current_session = 0
			if state.home != 0 && find_session(state.home) == nil do state.home = 0
		case "machines":
			tr_mirrors_free(tr)
			delete(state.machines)
			state.machines = nil
		case:
			tr_fail(tr, "clear: sessions or machines")
		}
	}},
}

// Files a fixture wrote: the skills' snapshot is read again, as after the watcher's event.
tr_disk :: proc() {skills_snapshot_reset_for_test()}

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

// A session's panes as `fixture session panes=` gives them.
@(private = "file")
tr_panes :: proc(tr: ^Tr, s: ^Open_Session, spec: string) {
	pane := s.panes[0].id
	shown := make([dynamic]u64, context.temp_allocator)
	for group, g in strings.split(spec, "|", context.temp_allocator) {
		if g > 0 do pane = pane_split(s, pane, .Right)
		if pane == 0 {
			tr_fail(tr, fmt.tprintf("panes=%s: no room for pane %d", spec, g + 1))
			return
		}
		for w in strings.split(group, ",", context.temp_allocator) {
			id := tr_u64(strings.trim_suffix(w, "*"))
			ts, tab, _ := find_tab(id)
			if tab == nil || ts != s || (g > 0 && !pane_move_tab(s, id, pane)) {
				tr_fail(tr, fmt.tprintf("panes=%s: no tab %s of the session's", spec, w))
				return
			}
			if strings.has_suffix(w, "*") do append(&shown, id)
		}
	}
	for id, i in shown do session_show_tab(s, id, focus = i == len(shown) - 1)
}

// A tab: ID[:STATE[:AGO[:MSG]]]. STATE: idle, waiting, error, unseen, working (a shell tab, as its
// program reports it over OSC 7501), question (a pi tab whose last answer asked), pi.AGENT (a pi
// tab: pi.idle, pi.working), browser, app, claude, editor (such a tab, with no page, program,
// process or buffer);
// AGO: since when its mark shows (30s, 3m, 2h; none: not known).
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
	case "browser":  t.kind = Browser_Tab{url = strings.clone("file:///x.html")}
	case "app":      t.kind = App_Tab{exit_code = -1}
	case "claude":   t.kind = Claude_Tab{harness = .Claude}
	case "editor":   t.kind = Editor_Tab{path = fmt.aprintf("/tmp/proj/%s.txt", f[0])}
	case:
		t.kind = Pi_Tab{}
		if !strings.has_prefix(need, "pi.") || !tr_enum(&t.agent, need[3:]) do tr_bad(fmt.tprintf("tab %s: no state %s", spec, need))
	}
	if len(f) > 3 do t.prog.msg = strings.clone(f[3])
	t.status_key = status_key(tab_status_view(t))
	if len(f) > 2 && f[2] != "" {
		age := f[2]
		unit := time.Duration(0)
		switch age[len(age) - 1] {
		case 's': unit = time.Second
		case 'm': unit = time.Minute
		case 'h': unit = time.Hour
		}
		n, ok := strconv.parse_int(age[:len(age) - 1], 10)
		if unit == 0 || !ok || n < 0 do tr_bad(fmt.tprintf("tab %s: an age is N and s, m or h: %s", spec, age))
		else do t.status_since = time.time_add(tr_now(), -time.Duration(n) * unit)
	}
	return t
}

// A fixture home's relative path that stays in it (no /.., no leading /).
tr_under_home :: proc(p: string) -> bool {
	if p == "" || p[0] == '/' do return false
	for part in strings.split(p, "/", context.temp_allocator) do if part == ".." do return false
	return true
}

// The script's start (Tr.now), else (a hand-written test) the time.
tr_now :: proc() -> time.Time {
	return tr_cur != nil ? tr_cur.now : time.now()
}

// ---- pokes, views and checks ----

TR_SETS := [?]Tr_Verb {
	// bridge up | down | full: whether the pi bridge stubs take what is sent (full: connected, but
	// its queue takes no pi.prompt: the comments area's stub)
	{"bridge", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if len(args) != 1 || (args[0] != "up" && args[0] != "down" && args[0] != "full") do tr_fail(tr, "set bridge up|down|full")
		else do tr.bridge_up, tr.queue_full = args[0] != "down", args[0] == "full"
	}},
	// exited TAB: the tab's process exited (tab_exited, as the core tells itself; its exit field has
	// no reader, so no script line can carry it)
	{"exited", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if len(args) != 1 || !tr_digits(args[0]) {
			tr_fail(tr, "set exited TAB")
			return
		}
		if _, tab, _ := find_tab(tr_u64(args[0])); tab == nil {
			tr_fail(tr, fmt.tprintf("set exited: no tab %s", args[0]))
			return
		}
		tr.req += 1
		r := run_command(Tab_Exited{tab_id = tr_u64(args[0])}, {kind = .Internal}, tr.req)
		inbox_drain()
		fmt.sbprintf(&tr.out, "  [internal] %s\n", result_json(r))
	}},
	// centre W H SCALE: the centre's size the window sent (pane_centre_set: framebuffer px, its
	// scale); 0 0 0: not laid out
	{"centre", "", 3, proc(tr: ^Tr, args: []string, _: map[string]string) {
		v: [3]f32
		ok := len(args) == 3
		for a, i in args do if ok do v[i], ok = strconv.parse_f32(a)
		if ok do pane_centre_set(v[0], v[1], v[2])
		else do tr_fail(tr, "set centre W H SCALE")
	}},
	// ledger fail | ok: whether the ledger's next writes fail (ledger_write_fail_hook)
	{"ledger", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if len(args) != 1 || (args[0] != "fail" && args[0] != "ok") do tr_fail(tr, "set ledger fail|ok")
		else do ledger_write_fail_hook = args[0] == "fail" ? proc() -> bool {return true} : nil
	}},
	// restore: the workspace as the home's workspace.json holds it now (workspace_restore)
	{"restore", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		text, _ := os.read_entire_file(persist.path, context.temp_allocator)
		if err := workspace_restore(string(text)); err != "" do tr_write(tr, fmt.tprintf("restore: %s", err))
		else do tr.poked = true
	}},
}

TR_SHOWS := [?]Tr_Verb {
	// status TAB: its row's mark, its need, whether pi waits, its tooltip
	{"status", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		_, tab, _ := find_tab(tr_u64(args[0] if len(args) > 0 else ""))
		if tab == nil do fmt.sbprintf(&tr.out, "  no tab\n")
		else do fmt.sbprintf(&tr.out, "  dot=%v need=%d waiting=%v explain=%q\n", tab_status_view(tab^).dot, tab_need(tab^), tab.waiting, status_explain(tab^))
	}},
	// snapshot PATH..: those paths of the snapshot agents and the web read (state_json; json_path:
	// open_sessions.0.comments_wait); one it lacks fails
	{"snapshot", "", 16, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if len(args) == 0 do tr_fail(tr, "show snapshot PATH..")
		js := state_json()
		for p in args {
			v := json_path(js, p)
			if v == "<missing>" || v == "<invalid json>" do tr_fail(tr, fmt.tprintf("show snapshot: no %s (%s)", p, v))
			else do fmt.sbprintf(&tr.out, "  %s = %s\n", p, tr_render(tr.now, v))
		}
	}},
	// attention: the Attention view's rows (session, group), ⌥⌘A's list and where it goes next
	{"attention", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {tr_show_attention(tr)}},
	// file PATH: a file under the home, every line (`@` lines cut a long one)
	{"file", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if tr.home == "" || len(args) != 1 || !tr_under_home(args[0]) {
			tr_fail(tr, "show file PATH: under a fixture home")
			return
		}
		data, err := os.read_entire_file(fmt.tprintf("%s/%s", tr.home, args[0]), context.temp_allocator)
		if err != nil do fmt.sbprintf(&tr.out, "  (no file)\n")
		else do for l in strings.split_lines(strings.trim_suffix(string(data), "\n"), context.temp_allocator) do fmt.sbprintf(&tr.out, "  | %s\n", tr_masked(tr, l))
	}},
	// claude_agent ROLE: the agent file a Claude tab's plugin gets for a built-in role
	{"claude_agent", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		m, ok := subagent_role_meta(args[0] if len(args) > 0 else "")
		if !ok do tr_fail(tr, "show claude_agent ROLE: a built-in role")
		else do for l in strings.split_lines(strings.trim_suffix(subagent_render_claude_agent_md(m), "\n"), context.temp_allocator) do fmt.sbprintf(&tr.out, "  | %s\n", tr_masked(tr, l))
	}},
	// fleet: the counts the title bar's pill shows
	{"fleet", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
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
	// panes: every open session's panes are whole (session_check), and no tab id is two tabs'.
	{"panes", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		for &s in state.open_sessions do if why := session_check(&s); why != "" do tr_fail(tr, fmt.tprintf("panes of session %d: %s", s.id, why))
		seen := make(map[u64]bool, context.temp_allocator) // and no id twice (find_tab finds one)
		for s in state.open_sessions do for tab in s.tabs {
			if tab.id in seen do tr_fail(tr, fmt.tprintf("tab %d twice", tab.id))
			seen[tab.id] = true
		}
	}},
	// attention_counts: each group's rows are the fleet's count of it (no filter)
	{"attention_counts", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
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

// A script's mistake found by a helper hand-written tests share (tr_tab, tr_u64): the script's
// failure while one runs, else the test's panic.
tr_bad :: proc(msg: string) {
	if tr_cur != nil do tr_fail(tr_cur, msg)
	else do panic(msg)
}

// kv[k], which the line must have.
tr_need :: proc(kv: map[string]string, k: string) -> string {
	v, ok := kv[k]
	if !ok do tr_bad(fmt.tprintf("no %s=", k))
	return v
}

// ---- stubs: what leaves the core is written ----

@(private = "file")
tr_bridge :: proc(tab_id, request_id: u64, body: string) -> bool {
	tr_write(tr_cur, fmt.tprintf("! bridge tab=%d req=%d up=%v {{%s}}", tab_id, request_id, tr_cur.bridge_up, body))
	tr_cur.stubbed[.Bridge] = request_id
	return tr_cur.bridge_up
}


@(private = "file")
tr_notify :: proc(title, body: string) {
	tr_write(tr_cur, fmt.tprintf("! notify %q %q", title, body))
}

// ---- the runner ----

// A number in a script (tr_bad when it is not one).
tr_u64 :: proc(s: string) -> u64 {
	n, ok := strconv.parse_u64(s, 10)
	if !ok do tr_bad(fmt.tprintf("not a number: %q", s))
	return n
}

// An enum field set by its value's name, any case; false if there is none.
tr_enum :: proc(p: ^$E, name: string) -> bool {
	return tr_assign(p, type_info_of(E), name) == ""
}

// A caller as `as` names it; false (and the script fails): not one.
@(private = "file")
tr_caller :: proc(tr: ^Tr, s: string) -> (c: Caller, ok: bool) {
	p := strings.split(s, ":", context.temp_allocator)
	n := len(p)
	switch p[0] {
	case "ui":
		c.kind = .UI
		ok = n == 1 || (n == 2 && (p[1] == "web" || p[1] == "hub"))
		if n == 2 do c.web, c.hub = p[1] == "web", p[1] == "hub"
	case "control":
		c.kind, c.hub = .Control, n == 2 && p[1] == "hub"
		ok = n == 1 || c.hub
		if n == 2 && !c.hub && tr_digits(p[1]) {
			_, tab, _ := find_tab(tr_u64(p[1]))
			c.tab_id, ok = tr_u64(p[1]), tab != nil // bound to a tab (Atlas's control token): a tab there is
		}
	case "script":   c.kind, ok = .Script, n == 1
	case "internal": c.kind, ok = .Internal, n == 1
	case "panel":
		ok = (n == 2 || (n == 3 && p[2] == "claude")) && tr_digits(p[1])
		if ok do c = {kind = .Panel, tab_id = tr_u64(p[1]), claude = n == 3}
	case "app":
		ok = n == 2 && tr_digits(p[1])
		if ok do c = {kind = .App, tab_id = tr_u64(p[1])}
	case "mod":
		ok = (n == 2 || n == 3) && p[1] != ""
		c = {kind = .Mod, mod_id = p[1], mod_caps = {.Display}}
		if ok && n == 3 && p[2] == "token" {
			// the mod's own socket token (its host's, its manifest's caps): revoked, it stays so
			id, had := tr.mod_tokens[p[1]]
			if !had {
				id, ok = socket_mod_token_id_for_test(p[1])
				if ok do tr.mod_tokens[strings.clone(p[1])] = id
			}
			c.mod_caps, c.mod_token_id = MOD_CAPS_ALL, id
		} else if ok && n == 3 {
			c.mod_caps = {}
			for name in strings.split(p[2], ",", context.temp_allocator) {
				if name == "all" {
					c.mod_caps = MOD_CAPS_ALL
					continue
				}
				cap, found := mod_cap_from_name(name)
				if found do c.mod_caps += {cap}
				ok &&= found
			}
		}
	}
	if !ok do tr_fail(tr, fmt.tprintf("no caller %q: ui[:web|:hub] control[:hub|:TAB] script internal panel:TAB[:claude] app:TAB mod:ID[:CAP,..|:token]", s))
	return
}

@(private = "file")
tr_digits :: proc(s: string) -> bool {
	_, ok := strconv.parse_u64(s, 10)
	return ok
}

// Each $rep(N,TEXT): TEXT N times, comma-joined, %d = 1..N. TEXT ends at the first `)`, so it
// must be whole there (its quotes, braces and brackets closed); false (the script fails) if not.
// $sent(STUB): Tr.stubbed. $keep(NAME): Tr.kept. $pane(TAB), $split(TAB): tr_pane_ref.
@(private = "file")
tr_expand :: proc(tr: ^Tr, s: string) -> (string, bool) {
	b := strings.builder_make(context.temp_allocator)
	rest := s
	for {
		i := strings.index(rest, "$rep(")
		if i < 0 do break
		strings.write_string(&b, rest[:i])
		body := rest[i + 5:]
		comma := strings.index_byte(body, ',')
		end := strings.index_byte(body, ')')
		n, nok := strconv.parse_int(body[:max(comma, 0)], 10)
		if comma < 0 || end < comma || !nok || n < 1 || !tr_whole(body[comma + 1:end]) {
			tr_fail(tr, "$rep(N,TEXT): N a number, TEXT whole with no `)` inside it")
			return "", false
		}
		for k in 1 ..= n {
			if k > 1 do strings.write_byte(&b, ',')
			part, _ := strings.replace_all(body[comma + 1:end], "%d", fmt.tprint(k), context.temp_allocator)
			strings.write_string(&b, part)
		}
		rest = body[end + 1:]
	}
	strings.write_string(&b, rest)
	out := strings.to_string(b)
	for name in ([?]string{"$sent(", "$keep("}) {
		for {
			i := strings.index(out, name)
			if i < 0 do break
			end := strings.index_byte(out[i:], ')')
			arg := out[i + len(name):i + end] if end > 0 else ""
			v: string
			if name == "$keep(" {
				ok: bool
				if v, ok = tr.kept[arg]; !ok {
					tr_fail(tr, fmt.tprintf("$keep(%s): not kept (keep NAME TEXT)", arg))
					return "", false
				}
			} else {
				stub: Tr_Stub
				if !tr_enum(&stub, arg) {
					tr_fail(tr, "$sent(STUB): bridge, prompt or attach")
					return "", false
				}
				if tr.stubbed[stub] == 0 {
					tr_fail(tr, fmt.tprintf("$sent(%s): nothing sent yet", arg))
					return "", false
				}
				v = fmt.tprint(tr.stubbed[stub])
			}
			out = fmt.tprintf("%s%s%s", out[:i], v, out[i + end + 1:])
		}
	}
	for name in ([?]string{"$pane(", "$split("}) {
		for {
			i := strings.index(out, name)
			if i < 0 do break
			end := strings.index_byte(out[i:], ')')
			ref: u64
			if end > 0 do if tab, ok := strconv.parse_u64(out[i + len(name):i + end]); ok do ref = tr_pane_ref(tab, name == "$split(")
			if ref == 0 {
				tr_fail(tr, fmt.tprintf("%sTAB): TAB a tab in a pane (a split above it)", name))
				return "", false
			}
			out = fmt.tprintf("%s%d%s", out[:i], ref, out[i + end + 1:])
		}
	}
	return out, true
}

// The id of the pane that holds tab `tab`, or (split) of the split right above that pane; 0: none.
@(private = "file")
tr_pane_ref :: proc(tab: u64, split: bool) -> u64 {
	s, _, _ := find_tab(tab)
	p := pane_of_tab(s, tab)
	if p == nil do return 0
	if !split do return p.id
	for n in s.nodes do if n.leaf && n.pane == p.id && n.parent >= 0 do return s.nodes[n.parent].id
	return 0
}

// Each $last(PATH): the field at PATH of the last reply, as JSON (a string quoted), as `reply` writes
// its path, and written (`$last(PATH) = value`, masked) under the line. One the last reply does not
// have fails the script, and so does any after a reply with no data (no older reply's value).
@(private = "file")
tr_last :: proc(tr: ^Tr, s: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	rest := s
	for {
		i := strings.index(rest, "$last(")
		end := strings.index_byte(rest[max(i, 0):], ')')
		if i < 0 || end < 0 do break
		path := rest[i + 6:i + end]
		v, ok := tr.last[path]
		if path == "token" {
			v, ok = fmt.tprintf("%q", tr.last_token), tr.last_token != ""
			if !tr.parked do tr_fail(tr, "$last(token): no reply parked a confirmation")
			else if !ok do tr_fail(tr, "$last(token): the last reply that parked one gave no token (only the user confirms it)")
			else do fmt.sbprintf(&tr.out, "  %s\n", tr_masked(tr, fmt.tprintf("$last(%s) = %s", path, v)))
		} else if len(tr.last) == 0 do tr_fail(tr, fmt.tprintf("$last(%s): the last reply had no data", path))
		else if !ok do tr_fail(tr, fmt.tprintf("$last(%s): no such field in the last reply", path))
		else do fmt.sbprintf(&tr.out, "  %s\n", tr_masked(tr, fmt.tprintf("$last(%s) = %s", path, v)))
		strings.write_string(&b, rest[:i])
		strings.write_string(&b, v)
		rest = rest[i + end + 1:]
	}
	strings.write_string(&b, rest)
	return strings.to_string(b)
}

// Where the object or array s starts with ends (0: s is not one that closes; the parser says why).
@(private = "file")
tr_json_end :: proc(s: string) -> int {
	t := strings.trim_left_space(s)
	off := len(s) - len(t)
	if t == "" || (t[0] != '{' && t[0] != '[') do return 0
	depth, quoted := 0, false
	for i := 0; i < len(t); i += 1 {
		switch {
		case quoted && t[i] == '\\': i += 1
		case t[i] == '"':             quoted = !quoted
		case quoted:
		case t[i] == '{' || t[i] == '[': depth += 1
		case t[i] == '}' || t[i] == ']':
			depth -= 1
			if depth == 0 do return off + i + 1
		}
	}
	return 0
}

// JSON text whose strings, objects and arrays all close.
@(private = "file")
tr_whole :: proc(s: string) -> bool {
	depth, quoted := 0, false
	for i := 0; i < len(s); i += 1 {
		switch {
		case quoted && s[i] == '\\': i += 1
		case s[i] == '"':             quoted = !quoted
		case quoted:
		case s[i] == '{' || s[i] == '[': depth += 1
		case s[i] == '}' || s[i] == ']': depth -= 1
		}
		if depth < 0 do return false
	}
	return depth == 0 && !quoted
}

// A line's words: "quoted" (Odin escapes) or k="quoted" as one word, quotes taken off; args the
// ones that are not k=v. A quote left open, a quoted word that is not whole, a key given twice:
// the script's mistake (tr_bad).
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
		if quoted {
			tr_bad(fmt.tprintf("a quote left open: %s", w))
			break
		}
		k, eq, v := strings.partition(w, "=")
		if eq == "" || strings.has_prefix(w, `"`) do k, v = "", w
		if strings.has_prefix(v, `"`) {
			u, _, ok := strconv.unquote_string(v, context.temp_allocator)
			if !ok || len(u) == 0 && v != `""` {
				tr_bad(fmt.tprintf("not one quoted text: %s", v))
				continue
			}
			v = u
		}
		if k == "" do append(&out, v)
		else if k in kv do tr_bad(fmt.tprintf("%s= twice", k))
		else do kv[k] = v
	}
	return out[:], kv
}

// v flattened into path -> value as written (tr_render writes a clock relative to now).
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
	case json.Null:
		into[path] = "null"
	case:
		into[path] = fmt.tprint(x)
	}
}

// A clock is an integer that reads as a time within TR_CLOCK_WINDOW of the script's start (Tr.now):
// nanoseconds (time.Time on the wire, i64 stamps such as shown_at), milliseconds or seconds since
// the epoch (`:ms`, `:s` after it). It is written relative to that start, so a golden does not
// hold the day it ran: a fixture's age exactly (<now-9m>, however long the script took to get
// there); one from the script's start to TR_CLOCK_RUN after it (what the product stamped while
// the script ran) as <now>; any other to the second (<now+2h>, <now-90s:s>). Nothing is hidden:
// the value moves, the text moves (tr_diff writes `(changed)` after one that moved within the
// same text). A number in the window that is not a clock (a hash): `raw PATH`.
TR_CLOCK_WINDOW :: 400 * 24 * time.Hour
TR_CLOCK_RUN :: 10 * time.Minute

tr_render :: proc(now: time.Time, v: string) -> string {
	n, ok := strconv.parse_i64(v, 10)
	if !ok do return v
	Unit :: struct {
		ns:  i64,
		tag: string,
	}
	for u in ([]Unit{{1, ""}, {1_000_000, ":ms"}, {1_000_000_000, ":s"}}) {
		at, lim := now._nsec / u.ns, i64(TR_CLOCK_WINDOW) / u.ns
		if n < at - lim || n > at + lim do continue
		d := (n - at) * u.ns // from the start as this unit writes it (the product's seconds: cut down)
		if d >= 0 && d < i64(TR_CLOCK_RUN) do return fmt.tprintf("<now%s>", u.tag)
		sec := (d + (d < 0 ? -500_000_000 : 500_000_000)) / 1_000_000_000
		if sec == 0 do return fmt.tprintf("<now%s>", u.tag)
		sign := sec < 0 ? "-" : "+"
		sec = abs(sec)
		if sec % 3600 == 0 do return fmt.tprintf("<now%s%dh%s>", sign, sec / 3600, u.tag)
		if sec % 60 == 0 do return fmt.tprintf("<now%s%dm%s>", sign, sec / 60, u.tag)
		return fmt.tprintf("<now%s%ds%s>", sign, sec, u.tag)
	}
	return v
}

// * in p is any text.
@(private = "file")
tr_glob :: proc(p, s: string) -> bool {
	if p == "" do return s == ""
	if p[0] == '*' {
		for i in 0 ..= len(s) do if tr_glob(p[1:], s[i:]) do return true
		return false
	}
	return s != "" && p[0] == s[0] && tr_glob(p[1:], s[1:])
}

// One section's (or file's) fields now against before: the lines that say what changed, every
// field that is new included (zero ones too: "" and null differ, as an item's [0] = 0 does). A
// list's element that is new is one line of all its fields (`x[3] = {a = 0, b = ""}`), one that
// went one `x[3] gone`. prefix: "~ " or "@ FILE ".
@(private = "file")
tr_diff :: proc(tr: ^Tr, lines: ^[dynamic]string, prefix: string, old: map[string]string, cur: map[string]string) {
	// the elements (each path up to a ]) the fields of m are in
	elems :: proc(m: map[string]string) -> map[string]bool {
		set := make(map[string]bool, context.temp_allocator)
		for k in m do for i in 0 ..< len(k) do if k[i] == ']' do set[k[:i + 1]] = true
		return set
	}
	// the outermost element of k's path that set does not hold, else ""
	outside :: proc(k: string, set: map[string]bool) -> string {
		for i in 0 ..< len(k) do if k[i] == ']' && !set[k[:i + 1]] do return k[:i + 1]
		return ""
	}
	was_in, now_in := elems(old), elems(cur)
	new_elems := make(map[string][dynamic]string, context.temp_allocator)
	for k, v in cur {
		was, had := old[k]
		if had && was == v do continue
		path := fmt.tprintf("%s%s", prefix[2:], k)
		raw := false
		for &x in tr.raws do if tr_glob(x.path, path) {
			x.hits += 1
			raw = true
		}
		r := v
		if !raw {
			r = tr_render(tr.now, v)
			if had && tr_render(tr.now, was) == r do r = fmt.tprintf("%s (changed)", r)
		}
		if e := outside(k, was_in); e != "" && e != k {
			fs := new_elems[e] or_else make([dynamic]string, context.temp_allocator)
			append(&fs, fmt.tprintf("%s = %s", strings.trim_prefix(k[len(e):], "."), r))
			new_elems[e] = fs
		} else do append(lines, fmt.tprintf("%s%s = %s", prefix, k, r))
	}
	for e, fs in new_elems {
		slice.sort(fs[:])
		append(lines, fmt.tprintf("%s%s = {{%s}}", prefix, e, strings.join(fs[:], ", ", context.temp_allocator)))
	}
	gone := make(map[string]bool, context.temp_allocator)
	for k in old do if k not_in cur {
		g := outside(k, now_in)
		if g == "" do g = k
		if !gone[g] do append(lines, fmt.tprintf("%s%s gone", prefix, g))
		gone[g] = true
	}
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
			if tr_browser_only(name) do continue // a paired browser's views: not the window's (below)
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
			tr_diff(tr, &lines, "~ ", old^, now)
			tr_keep(old, now)
		}
		tr_replica_check(tr, delta, names[:], gone)
	}
	if persist.path != "" && persist_dirty() do persist_save()
	if tr.home != "" do tr_files(tr, &lines)
	for &l in lines do l = tr_masked(tr, l)
	slice.sort(lines[:])
	if !quiet do for l in lines do fmt.sbprintf(&tr.out, "  %s\n", l)
}

// The replica applies delta and must write each of names (the sections it carries) back as
// they were sent: only those (tr_replica_all at the end checks all of them).
@(private = "file")
tr_replica_check :: proc(tr: ^Tr, delta: string, names: []string, gone: map[string]bool) {
	if err := replica_apply(&tr.replica, delta); err != "" {
		tr_fail(tr, fmt.tprintf("REPLICA REFUSED: %s", err))
		return
	}
	// each as state_sections writes it (all of them, once, for one that went or one this does not
	// write itself)
	all: map[string]string
	slice.sort(names)
	for name in names {
		back, ok := tr_replica_section(&tr.replica, name)
		if !ok || gone[name] {
			if all == nil {
				all = make(map[string]string, context.temp_allocator)
				for x in state_sections(&tr.replica) do all[x[0]] = x[1]
			}
			back = all[name]
		}
		if !tr_browser_only(name) && back != (tr.sent.sections[name] or_else "") do tr_fail(tr, fmt.tprintf("REPLICA DIFFERS: %s", name))
	}
}

// A section the core makes for a paired browser only (web_view.odin: its views, and the projects as
// the page reads them while the link is a browser's): the browser's client reads it (web/tests),
// not a window's replica, so it is neither written nor checked against the replica (it holds this
// Mac's name, too).
@(private = "file")
tr_browser_only :: proc(name: string) -> bool {
	return strings.has_prefix(name, "web") || (name == "projects" && window_link_web())
}

// Every section of the replica against what was sent (a delta that damaged a section it did not
// carry shows here).
@(private = "file")
tr_replica_all :: proc(tr: ^Tr) {
	back := make(map[string]string, context.temp_allocator)
	for x in state_sections(&tr.replica) do back[x[0]] = x[1]
	names := make([dynamic]string, context.temp_allocator)
	for name in tr.sent.sections do append(&names, name)
	for name in back do if name not_in tr.sent.sections do append(&names, name)
	slice.sort(names[:])
	for name in names do if !tr_browser_only(name) && back[name] != (tr.sent.sections[name] or_else "") do tr_fail(tr, fmt.tprintf("REPLICA DIFFERS at the end: %s", name))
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
	id, _ := strconv.parse_u64(name[i + 1:], 10)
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

// The files under the home that changed since the last line: JSON ones field by field, a symlink
// as where it points (never followed).
TR_LINK :: "\x00link:"

// Where a symlink points, read whole; false when it cannot be read or fills the buffer (cut).
tr_link_target :: proc(path: string) -> (string, bool) {
	buf: [4096]u8
	n := posix.readlink(fmt.ctprintf("%s", path), raw_data(buf[:]), len(buf))
	if n < 0 || n >= len(buf) do return "", false
	return strings.clone(string(buf[:n]), context.temp_allocator), true
}

@(private = "file")
tr_files :: proc(tr: ^Tr, lines: ^[dynamic]string) {
	now := make(map[string]string, context.temp_allocator)
	walk :: proc(dir, rel: string, into: ^map[string]string) {
		list, _ := os.read_all_directory_by_path(dir, context.temp_allocator)
		for f in list {
			r := rel == "" ? f.name : fmt.tprintf("%s/%s", rel, f.name)
			st: posix.stat_t
			if posix.lstat(fmt.ctprintf("%s", f.fullpath), &st) == .OK && posix.S_ISLNK(st.st_mode) {
				to, ok := tr_link_target(f.fullpath)
				into[r] = fmt.tprintf("%s%s", TR_LINK, ok ? to : "\x00unreadable")
			} else if f.type == .Directory do walk(f.fullpath, r, into)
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
		if len(tr.files_shown) > 0 && !tr_picked(tr.files_shown[:], name) do continue
		if strings.has_prefix(text, TR_LINK) {
			if text[len(TR_LINK):] == "\x00unreadable" do tr_fail(tr, fmt.tprintf("%s: a link whose target cannot be read whole", name))
			else do append(lines, fmt.tprintf("@ %s -> %s", name, text[len(TR_LINK):]))
			continue
		}
		if strings.has_suffix(name, ".json") {
			a, b := make(map[string]string, context.temp_allocator), make(map[string]string, context.temp_allocator)
			if v, err := json.parse_string(was, .JSON, true, context.temp_allocator); had && err == nil do tr_flatten("", v, &a)
			v, err := json.parse_string(text, .JSON, true, context.temp_allocator)
			if err == nil {
				tr_flatten("", v, &b)
				tr_diff(tr, lines, fmt.tprintf("@ %s ", name), a, b)
				continue
			}
		}
		q := strings.builder_make(context.temp_allocator)
		json_quote(&q, cut_utf8(text, 200))
		append(lines, fmt.tprintf("@ %s = %s (%d bytes)", name, strings.to_string(q), len(text)))
	}
	for name in tr.files do if name not_in now && (len(tr.files_shown) == 0 || tr_picked(tr.files_shown[:], name)) do append(lines, fmt.tprintf("@ %s gone", name))
	tr_keep(&tr.files, now)
}

@(private = "file")
tr_command :: proc(tr: ^Tr, who: string, text: string) {
	caller, cok := tr_caller(tr, who)
	expanded, eok := tr_expand(tr, tr_last(tr, text))
	if !cok || !eok do return
	if end := tr_json_end(expanded); end > 0 && strings.trim_space(expanded[end:]) != "" {
		tr_fail(tr, fmt.tprintf("> JSON: something after the JSON: %s", strings.trim_space(expanded[end:])))
		return
	}
	cmd, err := tr_parse(expanded, caller.kind == .Internal)
	if err != "" {
		tr_write(tr, fmt.tprintf("[%s] parse: %s", who, err))
		return
	}
	log := command_json(cmd, redact = true)
	for s in tr.nevers do if strings.contains(log, s) do tr_fail(tr, fmt.tprintf("never %q: in the command log", s))
	tr.req += 1
	r := run_command(cmd, caller, tr.req)
	inbox_drain()
	data := r.data
	if len(tr.picks) > 0 do for s in tr.nevers do if strings.contains(data, s) do tr_fail(tr, fmt.tprintf("never %q: in the reply", s)) // all of it, as reply writes only some
	now := make(map[string]string, context.temp_allocator) // none: $last has nothing fresh
	if v, err := json.parse_string(data, .JSON, true, context.temp_allocator); data != "" && err == nil do tr_flatten("", v, &now)
	if r.created_id != 0 do now["created_id"] = fmt.tprint(r.created_id) // $last(created_id): what the command made
	tr_keep(&tr.last, now)
	if len(tr.picks) > 0 do r.data = ""
	tr_reply(tr, who, r)
	if len(tr.picks) > 0 && data != "" do tr_reply_fields(tr, data)
	tr_changes(tr)
}

// The reply's data as `= path = value` lines, the fields reply's globs pick (clocks as tr_render).
@(private = "file")
tr_reply_fields :: proc(tr: ^Tr, data: string) {
	v, err := json.parse_string(data, .JSON, true, context.temp_allocator)
	if err != nil {
		tr_write(tr, fmt.tprintf("= %s", data))
		return
	}
	all := make(map[string]string, context.temp_allocator)
	tr_flatten("", v, &all)
	picked := make(map[string]string, context.temp_allocator)
	for k, x in all do if tr_picked(tr.picks[:], k) do picked[k] = x
	lines := make([dynamic]string, context.temp_allocator)
	tr_diff(tr, &lines, "= ", {}, picked)
	for &l in lines do l = tr_masked(tr, l)
	slice.sort(lines[:])
	for l in lines do fmt.sbprintf(&tr.out, "  %s\n", l)
}

// Whether globs pick s: the last glob that matches it decides (-GLOB: not picked); none: picked
// only when the first is a -GLOB.
tr_picked :: proc(globs: []string, s: string) -> bool {
	keep := globs[0][0] == '-'
	for g in globs do if g[0] == '-' {
		if tr_glob(g[1:], s) do keep = false
	} else if tr_glob(g, s) do keep = true
	return keep
}

// A reply the script caused (a command's, a poke's): a confirmation it parked noted ($last(token),
// its token numbered), never's texts looked for in its data, written masked as `[WHO] {...}`.
tr_reply :: proc(tr: ^Tr, who: string, r: Result) {
	for s in tr.nevers do if strings.contains(r.data, s) do tr_fail(tr, fmt.tprintf("never %q: in the reply", s))
	tr_parked(tr, r)
	fmt.sbprintf(&tr.out, "  [%s] %s\n", who, tr_masked(tr, result_json(r)))
}

// A reply that parked a confirmation: the last one $last(token) gives (none: only the user
// confirms it).
tr_parked :: proc(tr: ^Tr, r: Result) {
	if r.confirm_summary == "" do return
	tr.parked = true
	tr.last_token = tr_token_seen(tr, r.confirm_token)
}

// A confirmation token the script saw, numbered from 1 in the order seen (tokens owns it); "": none.
@(private = "file")
tr_token_seen :: proc(tr: ^Tr, tok: string) -> string {
	if tok == "" do return ""
	for x in tr.tokens do if x == tok do return x
	append(&tr.tokens, strings.clone(tok))
	return tr.tokens[len(tr.tokens) - 1]
}

// A line of what left the core (a stub's, the fake window's): masked as every line is, so a token
// in it is <token#N> and a never a mask would hide fails.
tr_write :: proc(tr: ^Tr, line: string) {
	fmt.sbprintf(&tr.out, "  %s\n", tr_masked(tr, line))
}

// s with each mask's matches written as <NAME>; a never text a mask would hide fails the script
// (what is written is checked after the mask, tr_never).
tr_masked :: proc(tr: ^Tr, s: string) -> string {
	out := s
	// a confirmation token: one a reply gave, or one State holds (another caller's, the user's),
	// numbered in the order the script saw them
	for p in state.pending_confirmations do tr_token_seen(tr, p.token)
	for tok, i in tr.tokens do out, _ = strings.replace_all(out, tok, fmt.tprintf("<token#%d>", i + 1), context.temp_allocator)
	for m in tr.masks {
		b := strings.builder_make(context.temp_allocator)
		rest := out
		for rest != "" {
			cap, ok := regex.match_and_allocate_capture(m.re, rest, context.temp_allocator)
			if !ok || cap.pos[0][1] == 0 do break
			strings.write_string(&b, rest[:cap.pos[0][0]])
			fmt.sbprintf(&b, "<%s>", m.name)
			rest = rest[cap.pos[0][1]:]
		}
		strings.write_string(&b, rest)
		out = strings.to_string(b)
	}
	for n in tr.nevers do if strings.contains(s, n) && !strings.contains(out, n) do tr_fail(tr, fmt.tprintf("never %q: hidden by a mask", n))
	return out
}

// The fixture, set, show and check names defined more than once across the window's tables
// (extra), the core's and the areas' (" set ping, show x"); "" when each is once. A line runs the
// first one found, so a name twice would hide the other: tr_begin and ui_run fail on any.
tr_verbs_twice :: proc(tr: ^Tr, extra := Tr_Tables{}, extra_lines: []string = nil) -> string {
	pick :: proc(t: Tr_Tables, verb: string) -> []Tr_Verb {
		switch verb {
		case "fixture": return t.fixtures
		case "set":     return t.sets
		case "show":    return t.shows
		}
		return t.checks
	}
	b := strings.builder_make(context.temp_allocator)
	for verb in ([]string{"fixture", "set", "show", "check"}) {
		tables := make([dynamic]Tr_Tables, context.temp_allocator)
		append(&tables, extra, Tr_Tables{TR_FIXTURES[:], TR_SETS[:], TR_SHOWS[:], TR_CHECKS[:]})
		for a in tr.areas do append(&tables, a.tables)
		seen := make(map[string]bool, context.temp_allocator)
		for t in tables do for v in pick(t, verb) {
			if seen[v.name] do fmt.sbprintf(&b, "%s %s %s", strings.builder_len(b) > 0 ? "," : "", verb, v.name)
			seen[v.name] = true
		}
	}
	// a line's first word: the window's own (extra_lines, run before tr_line) against the core's
	seen := make(map[string]bool, context.temp_allocator)
	for l in TR_LINE_VERBS do seen[l] = true
	for l in extra_lines {
		if seen[l] do fmt.sbprintf(&b, "%s line %s", strings.builder_len(b) > 0 ? "," : "", l)
		seen[l] = true
	}
	return strings.to_string(b)
}

// What the core sends itself (COMMAND_SPECS who = .Internal: tab_exited, bridge_done,
// comment_add) is read by the same reader, but only for `as internal`: for any other caller it
// stays an unknown command, as on the wire.
@(private = "file")
tr_parse :: proc(text: string, internal: bool) -> (Command, string) {
	if !internal do return parse_command(text, context.temp_allocator)
	added := make([dynamic]string, context.temp_allocator)
	for info, i in command_infos do if !info.parsed && info.name not_in command_by_name {
		command_by_name[info.name] = i
		append(&added, info.name)
	}
	defer for name in added do delete_key(&command_by_name, name)
	return parse_command(text, context.temp_allocator)
}

// The first words of the lines tr_line runs (cmd_harness_line_verbs holds it to tr_line's switch).
TR_LINE_VERBS :: [?]string{"as", ">", "each", "never", "mask", "reply", "files", "raw", "keep", "fixture", "set", "show", "check"}

@(private = "file")
tr_find :: proc(name: string, tables: ..[]Tr_Verb) -> ^Tr_Verb {
	for table in tables do for &v in table do if v.name == name do return &v
	return nil
}

// A State field by path: layout.left_width, tab:ID.field, session:ID.field, project:ID.field;
// changed: it holds
// another value now.
@(private = "file")
tr_set_path :: proc(path, value: string) -> (err: string, changed: bool) {
	p: rawptr = &state
	ti := type_info_of(State)
	rest := path
	head, _, tail := strings.partition(path, ".")
	if strings.has_prefix(head, "tab:") {
		_, tab, _ := find_tab(tr_u64(head[4:]))
		if tab == nil do return "no such tab", false
		p, ti, rest = tab, type_info_of(Tab), tail
	} else if strings.has_prefix(head, "project:") {
		pr := find_project(tr_u64(head[8:]))
		if pr == nil do return "no such project", false
		p, ti, rest = pr, type_info_of(Project), tail
	} else if strings.has_prefix(head, "mod:") {
		m := mod_host.mods[head[4:]]
		if m == nil do return "no such mod", false
		p, ti, rest = m, type_info_of(Mod_Record), tail
	} else if strings.has_prefix(head, "session:") {
		s := find_session(tr_u64(head[8:]))
		if s == nil do return "no such session", false
		p, ti, rest = s, type_info_of(Open_Session), tail
	}
	for name in strings.split(rest, ".", context.temp_allocator) {
		f := reflect.struct_field_by_name(ti.id, name)
		if f.type == nil do return fmt.tprintf("no field %s", name), false
		p, ti = rawptr(uintptr(p) + f.offset), f.type
	}
	before := fmt.tprint(any{p, ti.id})
	err = tr_assign(p, ti, value)
	return err, err == "" && fmt.tprint(any{p, ti.id}) != before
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
		if base.size != 1 do return "a field set cannot take (a bool wider than a byte)"
		if v != "true" && v != "false" do return fmt.tprintf("not true or false: %s", v)
		(^bool)(p)^ = v == "true"
	case runtime.Type_Info_Integer:
		if base.size > 8 do return "a field set cannot take (an integer wider than 64 bits)"
		n, ok := strconv.parse_i64(v, 10)
		if !ok do return fmt.tprintf("not a number: %s", v)
		tr_put_int(p, base.size, n)
	case runtime.Type_Info_Float:
		f, ok := strconv.parse_f64(v)
		if !ok do return fmt.tprintf("not a number: %s", v)
		if base.size == 4 do (^f32)(p)^ = f32(f)
		else if base.size == 8 do (^f64)(p)^ = f
		else do return "a field set cannot take (a 16-bit float)"
	case runtime.Type_Info_String:
		if x.is_cstring do return "a field set cannot take (a cstring)"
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
	tr^ = {t = t, who = "ui", bridge_up = true, root = tr_root(), now = time.now()}
	tr_cur = tr
	settings_defaults() // as a core starts
	action_item_bridge_send = tr_bridge
	platform.notify = tr_notify
	for area in TR_AREAS do append(&tr.areas, area())
	if twice := tr_verbs_twice(tr); twice != "" do tr_fail(tr, fmt.tprintf("defined twice (the core's, TR_AREAS'):%s", twice))
	for a in tr.areas do if a.begin != nil do a.begin(tr)
	full := state_full_json(&state, &tr.sent)
	if err := replica_apply(&tr.replica, full); err != "" do tr_fail(tr, fmt.tprintf("REPLICA REFUSED state.full: %s", err))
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
tr_line :: proc(tr: ^Tr, line_in: string, extra := Tr_Tables{}) -> bool {
	line := line_in
	if strings.contains(line, "$HOME") {
		if tr.home == "" do tr_fail(tr, "$HOME before fixture home")
		else do line, _ = strings.replace_all(line, "$HOME", tr.home, context.temp_allocator)
	}
	verb, _, rest := strings.partition(line, " ")
	tr.mark = len(tr.out.buf)
	if verb != "fixture" do tr_settle(tr)
	switch {
	case strings.trim_space(line) == "", strings.has_prefix(line, "#"):
		return true
	case line[0] == ' ' || line[0] == '\t':
		tr_fail(tr, "an indented line (output copied from a golden?)")
		return true
	}
	switch verb {
	case "as":
		if _, ok := tr_caller(tr, rest); ok do tr.who = rest
		return true
	case ">":
		tr_command(tr, tr.who, rest)
	case "each":
		callers, sep, text := strings.partition(rest, " > ")
		who := strings.fields(callers, context.temp_allocator)
		if sep == "" || len(who) == 0 do tr_fail(tr, "each C1 C2 .. > JSON")
		else {
			text = tr_last(tr, text) // once, from the reply before the line
			for w in who do tr_command(tr, w, text)
		}
	case "never":
		if rest == "" do tr_fail(tr, "never TEXT")
		else do append(&tr.nevers, strings.clone(rest))
		return true
	case "mask":
		name, _, pat := strings.partition(rest, " ")
		re, err := regex.create(pat)
		if name == "" || pat == "" || err != nil do tr_fail(tr, fmt.tprintf("mask NAME REGEX: %v", err))
		else do append(&tr.masks, Tr_Mask{strings.clone(name), re})
		return true
	case "reply", "files":
		globs := verb == "reply" ? &tr.picks : &tr.files_shown
		for g in globs do delete(g)
		clear(globs)
		for g in strings.fields(rest, context.temp_allocator) do append(globs, strings.clone(g))
		return true
	case "keep":
		name, _, text := strings.partition(rest, " ")
		v, ok := tr_expand(tr, tr_last(tr, text))
		if name == "" || strings.trim_space(text) == "" do tr_fail(tr, "keep NAME TEXT")
		else if ok {
			if old, had := tr.kept[name]; had {
				delete(old)
				tr.kept[name] = strings.clone(v)
			} else do tr.kept[strings.clone(name)] = strings.clone(v)
		}
		return true
	case "raw":
		if rest == "" do tr_fail(tr, "raw PATH")
		else do append(&tr.raws, Tr_Raw{path = strings.clone(rest)})
		return true
	case "fixture", "set", "show", "check":
		words, wok := tr_expand(tr, rest)
		if !wok do return true
		args, kv := tr_words(words)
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
		for &a in tr.areas do if v == nil {
			switch verb {
			case "fixture": v = tr_find(args[0], a.tables.fixtures)
			case "set":     v = tr_find(args[0], a.tables.sets)
			case "show":    v = tr_find(args[0], a.tables.shows)
			case "check":   v = tr_find(args[0], a.tables.checks)
			}
		}
		tr.poked = false
		if v != nil {
			if bad := tr_misuse(v, args[1:], kv); bad != "" do tr_fail(tr, fmt.tprintf("%s %s: %s", verb, args[0], bad))
			else do v.run(tr, args[1:], kv)
		} else if verb == "set" && len(args) == 2 && len(kv) == 0 {
			err: string
			err, tr.poked = tr_set_path(args[0], args[1])
			if err != "" do tr_fail(tr, fmt.tprintf("set %s: %s", args[0], err))
		} else do tr_fail(tr, fmt.tprintf("no %s %s", verb, args[0]))
		if verb == "fixture" {
			tr.settle = true
		} else if verb == "set" {
			if tr.poked do after_change(nil) // as run_command after a command that changed State
			tr_changes(tr)
		}
	case:
		return false
	}
	tr_never(tr)
	return true
}

// What is wrong with a verb's line: a key it does not take, more words than it takes ("": none).
tr_misuse :: proc(v: ^Tr_Verb, args: []string, kv: map[string]string) -> string {
	keys := strings.fields(v.keys, context.temp_allocator)
	for k in kv do if !slice.contains(keys, k) do return fmt.tprintf("no key %s= (it takes: %s)", k, v.keys != "" ? v.keys : "none")
	if len(args) > v.words do return fmt.tprintf("%d words, it takes %d: %s", len(args), v.words, strings.join(args, " ", context.temp_allocator))
	return ""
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
	data, err := os.read_entire_file(fmt.tprintf("%s/tests/%s/%s.%s", tr.root, kind, name, ext), context.temp_allocator)
	if err != nil {
		tr_fail(tr, fmt.tprintf("tests/%s/%s.%s: %v", kind, name, ext, err))
		return nil
	}
	return strings.split_lines(strings.trim_suffix(string(data), "\n"), context.temp_allocator)
}

// The stubs back, another machine's mirrors gone, the replica freed.
tr_stop :: proc(tr: ^Tr) {
	#reverse for a in tr.areas do if a.stop != nil do a.stop(tr)
	delete(tr.areas)
	tr_mirrors_free(tr)
	state_sent_free(&tr.sent)
	replica_free(&tr.replica, runtime.heap_allocator())
	for g in tr.picks do delete(g)
	delete(tr.picks)
	for g in tr.files_shown do delete(g)
	delete(tr.files_shown)
	tr_keep(&tr.last, {})
	delete(tr.last)
	tr_keep(&tr.kept, {})
	delete(tr.kept)
	for x in tr.tokens do delete(x)
	delete(tr.tokens)
	for m in tr.masks {
		delete(m.name)
		regex.destroy(m.re)
	}
	delete(tr.masks)
	for id, _ in tr.mod_tokens do delete(id)
	delete(tr.mod_tokens)
	ledger_write_fail_hook = nil // set ledger fail
	action_item_bridge_send = socket_bridge_send_raw
	platform.notify = nil
	tr_cur = nil
}

// The end of a script: the whole replica checked, tr_stop, the run's text in build/KIND/NAME.out,
// then the verdict: false when a line FAILED (also while DECKHAND_GOLDEN_UPDATE=1 writes the
// golden) or the golden differs; msg says how.
tr_finish :: proc(tr: ^Tr, kind, name: string) -> (ok: bool, msg: string) {
	tr_settle(tr)
	tr_replica_all(tr)
	for x in tr.raws do if x.hits == 0 do tr_fail(tr, fmt.tprintf("raw %s: no field written there", x.path))
	tr_stop(tr)
	got := strings.to_string(tr.out)
	if tr.home != "" do got, _ = strings.replace_all(got, tr.home, "$HOME", context.temp_allocator)
	os.make_directory_all(fmt.tprintf("%s/build/%s", tr.root, kind))
	_ = os.write_entire_file(fmt.tprintf("%s/build/%s/%s.out", tr.root, kind, name), transmute([]u8)got)
	failed := ""
	if tr.failures > 0 {
		b := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&b, "tests/%s/%s: %d FAILED lines (build/%s/%s.out):", kind, name, tr.failures, kind, name)
		for l in strings.split_lines(got, context.temp_allocator) do if strings.has_prefix(l, "  FAILED: ") do fmt.sbprintf(&b, "\n%s", l)
		failed = strings.to_string(b)
	}
	golden := fmt.tprintf("%s/tests/%s/%s.golden", tr.root, kind, name)
	if os.get_env("DECKHAND_GOLDEN_UPDATE", context.temp_allocator) == "1" {
		_ = os.write_entire_file(golden, transmute([]u8)got)
		return failed == "", failed
	}
	if failed != "" do return false, failed
	want, _ := os.read_entire_file(golden, context.temp_allocator)
	if got == string(want) do return true, ""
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
	return false, fmt.tprintf("tests/%s/%s.golden differs from this run (build/%s/%s.out) from line %d; DECKHAND_GOLDEN_UPDATE=1 takes a change you meant:%s", kind, name, kind, name, i + 1, strings.to_string(d))
}

tr_end :: proc(tr: ^Tr, kind, name: string) {
	ok, msg := tr_finish(tr, kind, name)
	testing.expect(tr.t, ok, msg)
}

// Each line echoed, then run (its temp memory goes with it).
tr_run :: proc(tr: ^Tr, lines: []string) {
	for line in lines {
		runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
		fmt.sbprintf(&tr.out, "%s\n", line)
		if !tr_line(tr, line) do tr_fail(tr, fmt.tprintf("unknown line: %s", line))
	}
}

// Runs tests/cmd/NAME.cmd against tests/cmd/NAME.golden.
cmdlog :: proc(t: ^testing.T, name: string) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	tr_run(&tr, tr_script(&tr, "cmd", name, "cmd"))
	tr_end(&tr, "cmd", name)
}

// The harness reports each of its failure modes: the script fails, also while
// DECKHAND_GOLDEN_UPDATE=1 writes the golden (here into a temp folder), and the lines after a
// failure still run. A clean script passes the same way.
@(test)
cmd_harness_reports :: proc(t: ^testing.T) {
	root := tk_dir(t, "trh")
	os.make_directory_all(fmt.tprintf("%s/tests/cmd", root))
	tk_env(t, "DECKHAND_GOLDEN_UPDATE", "1")
	S :: "fixture session id=10 tabs=101:pi.working"
	SET :: `> {"type":"action_items.set","tab_id":101,"items":[{"id":"ai-1","title":"Pick","mode":"open"}]}`
	Case :: struct {
		name:  string,
		want:  string, // in the FAILED lines
		lines: []string,
		hook:  proc(tr: ^Tr), // after the lines: what a script cannot do (the replica damaged)
	}
	cases := []Case {
		{"clean", "", {S, "as panel:101", SET, "show status 101"}, nil},
		{"unknown caller", "no caller \"contrl\"", {S, "as contrl"}, nil},
		{"caller without its tab", "no caller \"panel\"", {S, "as panel"}, nil},
		{"caller with a bad tab", "no caller \"app:x\"", {S, "each app:x > {}"}, nil},
		{"mod with an unknown cap", "no caller \"mod:m:display,dsplay\"", {S, "as mod:m:display,dsplay"}, nil},
		{"never written", "never \"Pick\": written", {S, "never Pick", "as panel:101", SET}, nil},
		{"never in a file", "in workspace.json", {"fixture home", "fixture workspace", `never "attention"`, `> {"type":"set_sidebar_view","view":"attention"}`}, nil},
		{"unknown fixture", "no fixture nonsense", {"fixture nonsense"}, nil},
		{"unknown check", "no check nonsense", {"check nonsense"}, nil},
		{"unknown show", "no show nonsense", {"show nonsense"}, nil},
		{"unknown set", "no set nonsense", {"set nonsense"}, nil},
		{"set an unknown field", "no field nonsense", {"set layout.nonsense 1"}, nil},
		{"set a bool to yes", "not true or false", {"set layout.left_open yes"}, nil},
		{"set a float to a word", "not a number: wide", {"set layout.left_width wide"}, nil},
		{"set an integer to a word", "not a number: x", {"set current_session x"}, nil},
		{"set bridge sideways", "set bridge up|down|full", {"set bridge sideways"}, nil},
		{"indented line", "an indented line", {S, `  > {"type":"set_sidebar_view","view":"attention"}`}, nil},
		{"unknown verb", "unknown line: frobnicate", {"frobnicate"}, nil},
		{"each without >", "each C1 C2", {"each ui control {}"}, nil},
		{"bad number", "not a number: \"abc\"", {"fixture session id=abc tabs=1"}, nil},
		{"age without a unit", "an age is N", {"fixture session id=5 tabs=1:waiting:30"}, nil},
		{"unknown tab state", "no state wating", {"fixture session id=5 tabs=1:wating"}, nil},
		{"no tabs=", "session: no tabs=", {"fixture session id=5"}, nil},
		{"set centre short", "set centre W H SCALE", {"set centre 100 2"}, nil},
		{"set centre not a number", "set centre W H SCALE", {"set centre 100 x 1"}, nil},
		{"home not 1", "session: home=1", {"fixture session id=10 tabs=101:pi.idle home=yes"}, nil},
		{"$pane of no tab", "$pane(TAB)", {S, `> {"type":"focus_pane","pane":$pane(999)}`}, nil},
		{"$split of a lone pane", "$split(TAB)", {S, `> {"type":"set_split","split":$split(101),"ratio":0.5}`}, nil},
		{"set exited with no tab", "set exited TAB", {"set exited"}, nil},
		{"show snapshot with no path", "show snapshot PATH..", {"show snapshot"}, nil},
		{"set exited of no tab", "set exited: no tab 999", {S, "set exited 999"}, nil},
		{"control bound to no tab", "no caller \"control:999\"", {S, "as control:999"}, nil},
		{"control bound to a word", "no caller \"control:x\"", {S, "as control:x"}, nil},
		{"show snapshot of a missing path", "show snapshot: no open_sessions.0.nonsense (<missing>)", {S, "show snapshot open_sessions.0.title open_sessions.0.nonsense"}, nil},
		{"$sent before anything was sent", "$sent(prompt): nothing sent yet", {S, "as internal", `> {"type":"bridge_done","request_id":$sent(prompt),"ok":true}`}, nil},
		{"$sent of no stub", "$sent(STUB)", {S, "as internal", `> {"type":"bridge_done","request_id":$sent(nope),"ok":true}`}, nil},
		{"$keep of a name not kept", "$keep(nope): not kept", {S, `> {"type":"focus_pane","pane":$keep(nope)}`}, nil},
		{"keep with no text", "keep NAME TEXT", {"keep x"}, nil},
		{"panes= with another session's tab first", "no tab 101 of the session's", {S, "fixture session id=5 tabs=51,52 panes=101|52"}, nil},
		{"a fixture tab id in use", "tab 101: an id in use", {S, "fixture session id=5 tabs=101"}, nil},
		{"two tabs with one id", "tab 101 twice", {S, "fixture session id=5 tabs=51"}, proc(tr: ^Tr) {
			s := find_session(5)
			s.tabs[0].id = 101 // what no fixture makes: the check finds it
			tr_run(tr, {"check panes"})
			s.tabs[0].id = 51
		}},
		{"panes= with a tab not there", "no tab 7 of the session's", {"fixture session id=5 tabs=51,52 panes=51|7"}, nil},
		{"panes broken", "panes of session 10", {S}, proc(tr: ^Tr) {
			state.open_sessions[0].focused_pane = 999
			tr_run(tr, {"check panes"})
			state.open_sessions[0].focused_pane = state.open_sessions[0].panes[0].id
		}},
		{"$rep without a number", "$rep(N,TEXT)", {`> {"type":"action_items.set","tab_id":101,"items":[$rep(x,{"id":"a"})]}`}, nil},
		{"$rep with ) inside", "$rep(N,TEXT)", {S, "as panel:101", `> {"type":"action_items.set","tab_id":101,"items":[$rep(2,{"id":"ai-%d","title":"(a)","mode":"open"})]}`}, nil},
		{"fixture with a key it does not take", "no key titel=", {"fixture session id=5 titel=Hello tabs=51:pi.working"}, nil},
		{"machine with a key it does not take", "no key staus=", {"fixture machine no=3 name=nuc staus=offline"}, nil},
		{"fixture with an extra word", "1 words, it takes 0", {"fixture session id=5 tabs=51:pi.working extra"}, nil},
		{"check with an extra word", "2 words, it takes 0", {"check attention_counts junk more"}, nil},
		{"show with an extra word", "2 words, it takes 1", {S, "show status 101 102"}, nil},
		{"a key twice", "id= twice", {"fixture session id=5 id=6 tabs=51"}, nil},
		{"a quote left open", "a quote left open", {S, `set session:10.title "unterminated`}, nil},
		{"a quoted word that is not one", "not one quoted text", {S, `set session:10.title "a"b`}, nil},
		{"set PATH with a k=", "no set layout.left_width", {"set layout.left_width w=1"}, nil},
		{"something after the JSON", "something after the JSON: trailing", {`> {"type":"set_sidebar_view","view":"projects"} trailing`}, nil},
		{"raw never written", "raw nothing.here: no field written there", {"raw nothing.here"}, nil},
		{"raw with no path", "raw PATH", {"raw"}, nil},
		{"$HOME before a fixture home", "$HOME before fixture home", {"fixture project id=1 cwd=$HOME/p"}, nil},
		{"$last of a field the reply lacks", "$last(nothing): no such field", {`> {"type":"get_state"}`, `> {"type":"set_sidebar_view","view":$last(nothing)}`}, nil},
		{"mask with no regex", "mask NAME REGEX", {"mask bak"}, nil},
		{"never in a reply reply does not write", "never \"attention\": in the reply", {`> {"type":"set_sidebar_view","view":"attention"}`, "reply nothing", "never attention", `> {"type":"get_state"}`}, nil},
		{"a home fixture without a home", "dir PATH: under a fixture home", {"fixture dir x"}, nil},
		{"link without a target", "link PATH TARGET", {"fixture home", "fixture link x"}, nil},
		{"set ledger sideways", "set ledger fail|ok", {"set ledger sideways"}, nil},
		{"show claude_agent of no role", "a built-in role", {"show claude_agent nobody"}, nil},
		{"never hidden by a mask in a stream line", "never \"Secret-1\": hidden by a mask", {S, "mask n Secret-[0-9]", "never Secret-1", "set session:10.title Secret-1"}, nil},
		{"never hidden by a mask in show file", "never \"Secret-1\": hidden by a mask", {"fixture home", "fixture file a.txt Secret-1", "mask n Secret-[0-9]", "never Secret-1", "show file a.txt"}, nil},
		{"$last after a reply with no data", "$last(version): the last reply had no data", {`> {"type":"get_state"}`, `> {"type":"set_sidebar_view","view":"projects"}`, `> {"type":"set_sidebar_view","view":$last(version)}`}, nil},
		{"set ledger fail, then a mistake", "set ledger fail|ok", {"set ledger fail", "set ledger sideways"}, nil},
		{"file n=N without a placeholder", "PATH with a %d", {"fixture home", "fixture file a.md x n=3"}, nil},
		{"rm outside the home", "rm PATH: under a fixture home", {"fixture home", "fixture rm ../x"}, nil},
		{"rm what is not there", "rm nothing: not there", {"fixture home", "fixture rm nothing"}, nil},
		{"rm an absolute path", "rm PATH: under a fixture home", {"fixture home", "fixture rm /tmp/x"}, nil},
		{"show file outside the home", "show file PATH: under a fixture home", {"fixture home", "show file a/../../x"}, nil},
		{"set a field of no mod", "no such mod", {"fixture home", "fixture notes", "fixture mods", "set mod:nope.use_count 1"}, nil},
		{"set a field of no project", "no such project", {"set project:9.missing true"}, nil},
		{"a mod's token when it has none", "no caller \"mod:ghost:token\"", {"as mod:ghost:token"}, nil},
		{"replica refuses a delta", "REPLICA REFUSED", {S}, proc(tr: ^Tr) {tr_replica_check(tr, "not json", {}, {})}},
		{"replica writes a section back differently", "REPLICA DIFFERS: view", {S}, proc(tr: ^Tr) {
			names := []string{"view"}
			delta := strings.concatenate({`{"v":1,"type":"state.delta","version":`, fmt.tprint(state.version), `,"sections":{"view":{"focus_widget":"zzz"}}}`}, context.temp_allocator)
			tr_replica_check(tr, delta, names, {})
		}},
		{"replica damaged where no delta went", "REPLICA DIFFERS at the end: view", {S}, proc(tr: ^Tr) {tr.replica.sidebar.view = .Attention}},
	}
	for c in cases {
		tr: Tr
		context.allocator = tr_begin(&tr, t)
		tr.root = root
		tr_run(&tr, c.lines)
		if c.hook != nil do c.hook(&tr)
		tr_run(&tr, {"show fleet"}) // a line after the failure still runs
		ok, msg := tr_finish(&tr, "cmd", "self")
		testing.expectf(t, ledger_write_fail_hook == nil, "%s: the ledger writes again after the script", c.name)
		out := strings.to_string(tr.out)
		golden, _ := os.read_entire_file(fmt.tprintf("%s/tests/cmd/self.golden", root), context.temp_allocator)
		run, _ := os.read_entire_file(fmt.tprintf("%s/build/cmd/self.out", root), context.temp_allocator)
		testing.expectf(t, len(golden) > 0 && string(golden) == string(run), "%s: the update wrote the golden", c.name)
		os.remove(fmt.tprintf("%s/tests/cmd/self.golden", root))
		testing.expectf(t, strings.contains(out, "need="), "%s: the lines after it ran:\n%s", c.name, out)
		if c.name == "clean" do testing.expectf(t, ok && tr.failures == 0, "clean: %s", msg)
		else do testing.expectf(t, !ok && tr.failures > 0 && strings.contains(msg, c.want), "%s: not reported as %q:\n%s", c.name, c.want, out)
	}
	// what a field set cannot write is refused, not written wrong
	cs: cstring
	wide: i128
	testing.expect(t, tr_assign(&cs, type_info_of(cstring), "x") != "" && cs == nil, "a cstring")
	testing.expect(t, tr_assign(&wide, type_info_of(i128), "1") != "" && wide == 0, "an i128")
}

// fixture rm removes a file, a link (never what it points at) and a folder with all in it.
@(test)
cmd_harness_rm :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	tr_run(&tr, {"fixture home", "fixture file a.txt x", "fixture file d/in.txt y", "fixture file keep/k.txt z", "fixture link l $HOME/keep"})
	tr_run(&tr, {"fixture rm a.txt", "fixture rm l", "fixture rm d"})
	there :: proc(p: string) -> bool {
		st: posix.stat_t
		return posix.lstat(fmt.ctprintf("%s", p), &st) == .OK
	}
	testing.expect(t, !there(fmt.tprintf("%s/a.txt", tr.home)) && !there(fmt.tprintf("%s/l", tr.home)) && !there(fmt.tprintf("%s/d", tr.home)), "a file, a link and a folder removed")
	testing.expect(t, os.is_file(fmt.tprintf("%s/keep/k.txt", tr.home)), "what the link pointed at stays")
	testing.expect_value(t, tr.failures, 0)
}

// What the core's harness grew for the mods' and archive's scripts does what it says, checked where
// a golden update cannot take a mistake: the mod: and project: paths, the fixtures' tr_disk, a
// symlink's @ line and the mod:ID:token caller (the areas' own rows: cmd_harness_mods,
// cmd_harness_archive).
@(test)
cmd_harness_core_rows :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	PROPOSE :: `> {"type":"mod_propose","id":"m1","manifest_toml":"id = \"m1\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n","init_lua":"return 1"}`
	tr_run(&tr, {"fixture home", "fixture notes", "fixture mods", "fixture project id=3 label=p cwd=$HOME/p", "fixture project id=7 label=q cwd=$HOME/q", "as control", PROPOSE})
	testing.expectf(t, tr.failures == 0 && mod_host.mods["m1"] != nil, "%s", strings.to_string(tr.out))

	tr_run(&tr, {"set mod:m1.use_count 7", "set project:7.missing true"})
	testing.expect(t, mod_host.mods["m1"].use_count == 7 && find_project(7).missing && !find_project(3).missing, "mod: and project: paths")

	// a file fixture's edit is seen by the next command at once (the skills' snapshot read again;
	// on its own it looks at a skill's file at most every 2 s)
	tr_run(&tr, {"as ui", "reply skills[*].description", `fixture file notes/skills/s1/SKILL.md "---\nname: s1\ndescription: first\nstatus: active\nversion: 1\n---\nbody\n"`, `> {"type":"skill_list"}`})
	tr_run(&tr, {`fixture file notes/skills/s1/SKILL.md "---\nname: s1\ndescription: second\nstatus: active\nversion: 1\n---\nbody\n"`})
	mark := len(tr.out.buf)
	tr_run(&tr, {`> {"type":"skill_list"}`})
	testing.expectf(t, strings.contains(string(tr.out.buf[mark:]), `"second"`), "%s", string(tr.out.buf[mark:]))

	// a symlink's line: where it points, whole (macOS's longest, 1023 bytes), never followed
	long := strings.repeat("a/", 511, context.temp_allocator)
	long = fmt.tprintf("%sb", long)
	posix.symlink(fmt.ctprintf("%s", long), fmt.ctprintf("%s/l1", tr.home))
	lines: [dynamic]string
	tr_files(&tr, &lines)
	testing.expectf(t, len(lines) == 1 && lines[0] == fmt.tprintf("@ l1 -> %s", long), "%v", lines)
	_, ok := tr_link_target(fmt.tprintf("%s/data/mod-state.json", tr.home))
	testing.expect(t, !ok, "a file that is not a link: no target")

	// mod:ID:token: the token the mods' host minted for the mod; revoked, still that one
	host_tok, has_tok := socket_mod_token_id_for_test("m1")
	c, cok := tr_caller(&tr, "mod:m1:token")
	testing.expect(t, has_tok && cok && c.mod_token_id == host_tok && c.mod_caps == MOD_CAPS_ALL, "the host's token")
	socket_revoke_mod_token("m1")
	c, cok = tr_caller(&tr, "mod:m1:token")
	_, alive := socket_mod_token_live(c.mod_token_id)
	testing.expect(t, cok && c.mod_token_id == host_tok && !alive, "revoked: the same token, refused")
	testing.expect_value(t, tr.failures, 0)
}

// A clock reads relative to the script's start: a fixture's age exactly however slow the run, what
// the product stamped as <now>; seconds and milliseconds too, in the window only; raw PATH exempts
// a field; one that moved within the same text says so.
@(test)
cmd_harness_clocks :: proc(t: ^testing.T) {
	now := time.now()
	n := now._nsec
	ns :: proc(x: i64) -> string {return fmt.tprint(x)}
	DAY :: i64(24 * time.Hour)
	testing.expect_value(t, tr_render(now, ns(n)), "<now>")
	testing.expect_value(t, tr_render(now, ns(n + i64(9 * time.Minute))), "<now>") // stamped while the script ran
	testing.expect_value(t, tr_render(now, ns(n + i64(11 * time.Minute))), "<now+11m>")
	testing.expect_value(t, tr_render(now, ns(n - i64(3 * time.Minute))), "<now-3m>")
	testing.expect_value(t, tr_render(now, ns(n - 1)), "<now>")
	testing.expect_value(t, tr_render(now, ns(n + i64(2 * time.Hour))), "<now+2h>")
	testing.expect_value(t, tr_render(now, ns(n - i64(90 * time.Second))), "<now-90s>")
	testing.expect_value(t, tr_render(now, ns(n - 399 * DAY)), "<now-9576h>")
	testing.expect_value(t, tr_render(now, ns(n - 401 * DAY)), ns(n - 401 * DAY))
	s, ms := n / 1_000_000_000, n / 1_000_000 // what the product writes in seconds, in ms
	testing.expect_value(t, tr_render(now, ns(s)), "<now:s>")
	testing.expect_value(t, tr_render(now, ns(s - 3600)), "<now-1h:s>")
	testing.expect_value(t, tr_render(now, ns(s + 399 * 86400)), "<now+9576h:s>")
	testing.expect_value(t, tr_render(now, ns(s - 401 * 86400)), ns(s - 401 * 86400))
	testing.expect_value(t, tr_render(now, ns(ms)), "<now:ms>")
	testing.expect_value(t, tr_render(now, ns(ms - 90_000)), "<now-90s:ms>")
	testing.expect_value(t, tr_render(now, ns(ms + 401 * 86_400_000)), ns(ms + 401 * 86_400_000))
	testing.expect_value(t, tr_render(now, "800"), "800")
	testing.expect_value(t, tr_render(now, `"x"`), `"x"`)

	tr := Tr{now = now}
	append(&tr.raws, Tr_Raw{path = "x.h*"})
	defer delete(tr.raws)
	lines: [dynamic]string
	defer delete(lines)
	old, cur := make(map[string]string, context.temp_allocator), make(map[string]string, context.temp_allocator)
	old["x.a"], old["x.b"] = ns(n - 1000), "800"
	// a second's and a ms's stamp rewritten a moment later, and one in seconds going back: written
	old["x.s"], old["x.ms"], old["x.back"] = ns(s), ns(ms), ns(s)
	cur["x.a"], cur["x.b"], cur["x.c"], cur["x.hash"], cur["x.s"], cur["x.ms"], cur["x.back"] = ns(n), ns(n), "0", ns(s), ns(s + 1), ns(ms + 1), ns(s - 1)
	tr_diff(&tr, &lines, "~ ", old, cur)
	slice.sort(lines[:])
	testing.expectf(t, slice.equal(lines[:], []string{"~ x.a = <now> (changed)", "~ x.b = <now>", "~ x.back = <now-1s:s>", "~ x.c = 0", fmt.tprintf("~ x.hash = %d", s), "~ x.ms = <now:ms> (changed)", "~ x.s = <now:s> (changed)"}), "%v", lines)
	testing.expect_value(t, tr.raws[0].hits, 1)
}

// A fixture's age reads the same however long the script took to reach the line that writes it:
// here the script started 0.6 s before its first line (as after a stall), which the wall clock
// would write as <now-541s>.
@(test)
cmd_harness_slow_run :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	tr.now = time.time_add(tr.now, -600 * time.Millisecond)
	tr_run(&tr, {"fixture session id=10 tabs=101,102,103:waiting:9m"})
	_, tab, _ := find_tab(103)
	testing.expect_value(t, tr_render(time.now(), fmt.tprint(tab.status_since._nsec)), "<now-541s>")
	// tab 103's fields move to [1]: its since is written
	tr_run(&tr, {`> {"type":"close_tab","tab_id":102}`, "set tab:103.prog.state working"})
	out := strings.to_string(tr.out)
	testing.expectf(t, tr.failures == 0 && strings.contains(out, "~ tabs:10[1].status_since = <now-9m>\n") && strings.contains(out, "~ tabs:10[1].status_since = <now>\n"), "%s", out)
}

// A set derives (after_change) only when it changed State, as run_command after a command.
@(test)
cmd_harness_set_derives :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	tr_run(&tr, {"fixture session id=10 tabs=101:pi.working", "set tab:101.status running"})
	v := state.version
	tr_run(&tr, {"set tab:101.status running", "set tab:101.status nonsense", "set bridge down"})
	testing.expectf(t, state.version == v && tr.failures == 1, "no change, no derivation: version %d -> %d", v, state.version)
	tr_run(&tr, {"set tab:101.agent idle"})
	out := strings.to_string(tr.out)
	testing.expectf(t, state.version == v + 1 && strings.contains(out, "set tab:101.agent idle\n  ~ tabs:10[0].agent = \"idle\"\n  ~ tabs:10[0].status_key = 0\n  ~ tabs:10[0].status_since = <now>\n"), "%s", out)
}

// reply writes the reply's fields it picks (-GLOB: not those; the first a -GLOB: all others);
// files the files; mask writes a random name as <NAME>; $last reuses a reply's field; $HOME is the
// fixture home.
@(test)
cmd_harness_reply_files_mask :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	tr_run(&tr, {
		"fixture home",
		"fixture workspace",
		"fixture file b/x.txt \"r123 and r45\"",
		"mask n r[0-9]+",
		"files -workspace.json",
		`> {"type":"set_sidebar_view","view":"attention"}`,
		"files workspace.json",
		`> {"type":"set_sidebar_view","view":"projects"}`,
		"reply sidebar* -sidebar.view",
		`> {"type":"get_state"}`,
		`> {"type":"set_sidebar_view","view":$last(sidebar.view)}`,
		"show file b/none.txt",
		"show file b/x.txt",
	})
	out := strings.to_string(tr.out)
	before, _, _ := strings.partition(out, "files workspace.json")
	testing.expectf(t, tr.failures == 0 && strings.contains(out, "@ workspace.json") && !strings.contains(before, "@ workspace.json"), "files: %s", out)
	testing.expectf(t, strings.contains(out, "  | <n> and <n>\n") && strings.contains(out, "  (no file)\n"), "mask, show file: %s", out)
	testing.expectf(t, strings.contains(out, "[ui] {\"ok\":true}\n  = sidebar.") && !strings.contains(out, "= sidebar.view "), "reply: %s", out)
	testing.expectf(t, strings.contains(out, "view\":$last(sidebar.view)}\n  $last(sidebar.view) = \"projects\"\n  [ui] {\"ok\":true}\n"), "$last: %s", out)
	testing.expect(t, tr_picked({"-x*"}, "y") && !tr_picked({"-x*"}, "xy") && !tr_picked({"x*"}, "y") && tr_picked({"*", "-x*", "xy"}, "xy"), "picks")
}

// $last(token) is the token the last reply that parked a confirmation gave, whatever replies came
// since (a used one can be sent again, and is refused); none parked yet, or the last parked only
// for the user (no token), fails the script. Every token is written <token#N>, N the order the
// script saw it (a reply's, the one $last uses, one only State holds), so with two parked the
// golden says which was sent.
@(test)
cmd_harness_last_token :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	tr_run(&tr, {
		"fixture session id=5 title=a tabs=51:pi.idle,52,53,54",
		"as ui",
		`> {"type":"close_tab","tab_id":51,"confirm":$last(token)}`,
		`> {"type":"set_close_confirm","tab_kind":"shell","rule":"always"}`,
		`> {"type":"close_tab","tab_id":52}`,
		`> {"type":"close_tab","tab_id":53}`,
		`> {"type":"close_tab","tab_id":53,"confirm":$last(token)}`,
		`> {"type":"close_tab","tab_id":53,"confirm":$last(token)}`,
		"as control",
		`> {"type":"close_tab","tab_id":54}`,
		`> {"type":"close_tab","tab_id":54,"confirm":$last(token)}`,
	})
	out := strings.to_string(tr.out)
	re, _ := regex.create("[0-9a-f]{8}-[0-9a-f]{4}")
	defer regex.destroy(re)
	_, raw := regex.match_and_allocate_capture(re, out, context.temp_allocator)
	testing.expectf(t, !raw, "no token written: %s", out)
	testing.expectf(t, tr.failures == 2 && strings.contains(out, "FAILED: $last(token): no reply parked a confirmation") && strings.contains(out, "FAILED: $last(token): the last reply that parked one gave no token"), "fails: %s", out)
	// 52 parked <token#1>, 53 <token#2>; the second is the one sent, twice; the first stays parked
	testing.expectf(t, strings.contains(out, `"needs_confirmation":{"token":"<token#1>"`) && strings.contains(out, `"needs_confirmation":{"token":"<token#2>"`) && strings.count(out, "  $last(token) = \"<token#2>\"\n") == 2, "numbered: %s", out)
	testing.expectf(t, strings.contains(out, "tabs:5.# = 3") && strings.contains(out, `"by":"user"`), "53 closed once, 54 parked for the user: %s", out)
	testing.expect(t, len(state.pending_confirmations) == 2 && len(tr.tokens) == 3, "52's and 54's parked; three tokens seen (54's from State)")
}

// An area's verbs (fixture, set, show, check) are looked up after the core's (one of its own
// fails as the core's do, a key it does not take too), its stub writes under the line that reached
// it, and its stop runs at the end. A name the core, an area or the window defines twice fails.
@(test)
cmd_harness_areas :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	testing.expect_value(t, tr.failures, 0) // the core's and TR_AREAS' names are each defined once
	@(static) stopped: bool
	stopped = false
	say :: proc(tr: ^Tr, args: []string, _: map[string]string) {
		if len(args) != 1 do tr_fail(tr, "ping WORD")
		else do fmt.sbprintf(&tr.out, "  ! pong %s\n", args[0])
	}
	area := Tr_Area {
		tables = {
			fixtures = []Tr_Verb{{"ping", "loud", 1, say}},
			sets = []Tr_Verb{{"ping", "", 1, say}},
			shows = []Tr_Verb{{"ping", "", 1, say}},
			checks = []Tr_Verb{{"ping", "", 1, say}},
		},
		stop = proc(_: ^Tr) {stopped = true},
	}
	append(&tr.areas, area)
	testing.expect_value(t, tr_verbs_twice(&tr), "")
	tr_run(&tr, {"fixture ping f", "set ping a", "show ping s", "check ping c", "set ping", "fixture ping", "fixture ping x quiet=1", "set nonsense"})
	out := strings.clone(strings.to_string(tr.out), context.temp_allocator)
	failures := tr.failures
	// another area, the core and the window naming one of them again
	append(&tr.areas, Tr_Area{tables = {sets = []Tr_Verb{{"ping", "", 0, say}}, fixtures = []Tr_Verb{{"session", "", 0, say}}}})
	twice := tr_verbs_twice(&tr, {checks = []Tr_Verb{{"ping", "", 0, say}}})
	tr_stop(&tr)
	for l in ([]string{"fixture ping f\n  ! pong f\n", "set ping a\n  ! pong a\n", "show ping s\n  ! pong s\n", "check ping c\n  ! pong c\n", "set ping\n  FAILED: ping WORD\n", "fixture ping\n  FAILED: ping WORD\n", "FAILED: fixture ping: no key quiet= (it takes: loud)", "FAILED: no set nonsense"}) {
		testing.expectf(t, strings.contains(out, l), "%q in\n%s", l, out)
	}
	testing.expect_value(t, failures, 4)
	testing.expect_value(t, twice, " fixture session, set ping, check ping")
	testing.expect(t, stopped, "the area's stop ran")
}

// A list's new element is one line of every field it has (zero ones too: 0, "" and null stay
// apart; a list inside it too), a removed one one gone line; a changed field of an element that
// was there is its own line, as before.
@(test)
cmd_harness_elements :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	fields :: proc(kv: ..string) -> map[string]string {
		m := make(map[string]string, context.temp_allocator)
		for i := 0; i + 1 < len(kv); i += 2 do m[kv[i]] = kv[i + 1]
		return m
	}
	old := fields("s.xs.#", "1", "s.xs[0].a", "1", "s.xs[0].b", `""`, "s.ys.#", "1", "s.ys[0]", `"k"`, "s.zs.#", "1", "s.zs[0].n", "0", "s.zs[0].m", `"q"`)
	cur := fields("s.xs.#", "2", "s.xs[0].a", "2", "s.xs[0].b", `""`, "s.xs[1].a", "0", "s.xs[1].b", `""`, "s.xs[1].c", "null", "s.xs[1].d.#", "1", "s.xs[1].d[0].e", "1", "s.ys.#", "2", "s.ys[0]", `"k"`, "s.ys[1]", `"m"`, "s.zs.#", "0")
	lines := make([dynamic]string, context.temp_allocator)
	tr_diff(&tr, &lines, "~ ", old, cur)
	slice.sort(lines[:])
	want := []string{`~ s.xs.# = 2`, `~ s.xs[0].a = 2`, `~ s.xs[1] = {a = 0, b = "", c = null, d.# = 1, d[0].e = 1}`, `~ s.ys.# = 2`, `~ s.ys[1] = "m"`, `~ s.zs.# = 0`, `~ s.zs[0] gone`}
	testing.expectf(t, slice.equal(lines[:], want), "%#v", lines)
}

// An internal command (bridge_done) parses for `as internal` only; the stubs write what reaches
// the bridge: a pushed comment, Send now's prompt (refused while the queue is full); $sent(prompt)
// answers it and $sent(attach) reports the last attachment; keep and $keep hold a created id;
// a control caller bound to a tab may not send its own session's comments; `set exited` is
// tab_exited; `show snapshot` reads get_state's fields.
@(test)
cmd_harness_internal_and_stubs :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	tr_run(&tr, {"fixture comments_bridge", "fixture session id=10 title=alpha tabs=101:pi.idle,102:browser", "fixture session id=20 tabs=201:pi.idle", "as ui", `> {"type":"bridge_done","request_id":1,"ok":true}`, "as internal",
		`> {"type":"comment_add","source":"browser","tab_id":102,"what":"x","text":"hi $sentence"}`, "set bridge full", "as ui", `> {"type":"comments_send_now","session":10}`,
		"show snapshot open_sessions.0.comments_wait open_sessions.0.id", "set bridge up",
		"as control:101", `> {"type":"comments_send_now","session":10}`,
		"as control:201", `> {"type":"comments_send_now","session":10}`, "as internal", `> {"type":"bridge_done","request_id":$sent(prompt),"ok":true}`,
		`> {"type":"comment_add","source":"browser","tab_id":102,"what":"x","text":"again"}`, "keep again $last(created_id)",
		"as script", `> {"type":"comment_edit","comment_id":$keep(again),"text":"edited"}`,
		"as panel:101", `> {"type":"pi.attached","tab_id":101,"attachment_id":$sent(attach)}`,
		"as internal", `> {"type":"comment_add","source":"browser","tab_id":102,"what":"x","text":"still here"}`, "set exited 101", "show snapshot open_sessions.0.comments_wait"})
	out := strings.to_string(tr.out)
	testing.expectf(t, tr.failures == 0, "%s", out)
	testing.expectf(t, strings.contains(out, "[ui] parse: unknown command bridge_done"), "ui may not send it:\n%s", out)
	testing.expectf(t, strings.contains(out, "[internal] {\"ok\":true") && strings.contains(out, "! push tab=101 up=true {\"pi.attach\"") && strings.contains(out, `hi $sentence`), "internal added a comment, pushed to the bridge, $sentence kept:\n%s", out)
	testing.expectf(t, strings.contains(out, "! prompt tab=101 req=2 up=true full=true images=0  \"") && strings.contains(out, "busy, try again"), "a full queue:\n%s", out)
	testing.expectf(t, strings.contains(out, "open_sessions.0.comments_wait = \n  open_sessions.0.id = 10\n"), "show snapshot, two paths:\n%s", out)
	testing.expectf(t, strings.contains(out, "[control:101] {\"ok\":false,\"error\":\"a caller cannot act on its own tab\"}\nas control:201\n") && strings.contains(out, "[control:201] {\"ok\":true,\"pending\":true}"), "a bound control caller: not its own session's:\n%s", out)
	testing.expectf(t, strings.contains(out, `> {"type":"bridge_done","request_id":$sent(prompt),"ok":true}`+"\n  [internal] {\"ok\":true}\n  ~ sessions.open_sessions[0].attach.sending = 0"), "$sent(prompt) answered the prompt:\n%s", out)
	testing.expectf(t, strings.contains(out, "keep again $last(created_id)\n  $last(created_id) = ") && strings.contains(out, "\"text\":\"edited\"}\n  ! push") && strings.contains(out, "attachment_id\":$sent(attach)}\n  [panel:101] {\"ok\":true}\n"), "keep, $keep, $sent(attach):\n%s", out)
	testing.expectf(t, strings.contains(out, "set exited 101\n  [internal] {\"ok\":true}\n") && strings.contains(out, "~ tabs:10[0].status = \"exited\"") && strings.contains(out, "comments_wait = pi is not running in this session\n"), "pi exited: they wait:\n%s", out)
}

// `fixture session home=1` is Home, with its pinned views; `set centre` is the size split_pane's room
// check reads, and 0 0 0 none (a new script starts with none); $pane and $split name a tab's pane
// and the split above it.
@(test)
cmd_harness_home_and_centre :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	tr_run(&tr, {"fixture session id=1 tabs=1:pi.idle,2,3 home=1", "check panes"}) // the pinned views take no fixture id
	if h := find_session(1); h != nil do for a, i in h.tabs do for b in h.tabs[i + 1:] do testing.expectf(t, a.id != b.id, "tab %d twice", a.id)
	tr_run(&tr, {"fixture clear sessions", "fixture session id=10 tabs=101:pi.idle,102 home=1"})
	s := find_session(10)
	testing.expect(t, s != nil && s.home && state.home == 10 && len(s.tabs) > 2 && s.tabs[1].pinned, "Home, its views pinned")
	split := `> {"type":"split_pane","pane":$pane(101),"direction":"right","tab_id":102}`
	tr_run(&tr, {"set centre 480 1000 1", split, "set centre 0 0 0", split, `> {"type":"set_split","split":$split(102),"ratio":0.7}`})
	out := strings.to_string(tr.out)
	testing.expectf(t, tr.failures == 0, "%s", out)
	testing.expectf(t, strings.contains(out, "[ui] {\"ok\":false,\"error\":\"not enough room\"}\nset centre 0 0 0\n") && strings.contains(out, "[ui] {\"ok\":true,\"created_id\""), "the room check reads it:\n%s", out)
	testing.expectf(t, s.panes[0].id != s.panes[1].id && s.nodes[s.root].ratio == 0.7, "$pane and $split name them:\n%s", out)
}

// tr_begin fails every script while an area defines a name the core does (here `set bridge`), and
// a line's first word the window takes itself must not be one tr_line runs.
@(test)
cmd_harness_names_twice :: proc(t: ^testing.T) {
	saved := TR_AREAS[0]
	TR_AREAS[0] = proc() -> Tr_Area {return {tables = {sets = TR_TWICE_SETS[:]}}}
	defer TR_AREAS[0] = saved
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	lines := tr_verbs_twice(&tr, {}, {"size", "raw", "snap"})
	out := strings.clone(strings.to_string(tr.out), context.temp_allocator)
	tr_stop(&tr)
	testing.expectf(t, tr.failures == 1 && strings.contains(out, "FAILED: defined twice (the core's, TR_AREAS'): set bridge"), "%s", out)
	testing.expect_value(t, lines, " set bridge, line raw")
}

@(private = "file")
TR_TWICE_SETS := [?]Tr_Verb{{"bridge", "", 0, proc(_: ^Tr, _: []string, _: map[string]string) {}}}

// TR_LINE_VERBS is what tr_line runs: each of them it takes, another word it leaves to the window.
@(test)
cmd_harness_line_verbs :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	for v in TR_LINE_VERBS do testing.expectf(t, tr_line(&tr, fmt.tprintf("%s x", v)), "%s: tr_line's", v)
	testing.expect(t, !tr_line(&tr, "snap x") && !tr_line(&tr, "bogus x"), "the window's, or nobody's")
}

// One test per script (here or in an area's transcript_AREA_test.odin), so each runs alone
// (--only cmd_NAME) and a script cannot be left out.
@(test)
cmd_scripts_have_tests :: proc(t: ^testing.T) {
	list, _ := os.read_all_directory_by_path(fmt.tprintf("%s/tests/cmd", tr_root()), context.temp_allocator)
	srcs, _ := os.read_all_directory_by_path(#directory, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	for f in srcs do if strings.has_prefix(f.name, "transcript") && strings.has_suffix(f.name, "_test.odin") {
		text, _ := os.read_entire_file(f.fullpath, context.temp_allocator)
		strings.write_string(&b, string(text))
	}
	src := strings.to_string(b)
	for f in list do if strings.has_suffix(f.name, ".cmd") {
		testing.expectf(t, strings.contains(src, fmt.tprintf("cmdlog(t, %q)", f.name[:len(f.name) - 4])), "tests/cmd/%s has no @(test) in src/core/transcript*_test.odin", f.name)
	}
}

@(test)
cmd_action_items :: proc(t: ^testing.T) {cmdlog(t, "action_items")}

@(test)
cmd_attention :: proc(t: ^testing.T) {cmdlog(t, "attention")}

@(test)
cmd_subagent_profiles :: proc(t: ^testing.T) {cmdlog(t, "subagent_profiles")}

@(test)
cmd_subagent_crud :: proc(t: ^testing.T) {cmdlog(t, "subagent_crud")}

@(test)
cmd_subagent_adopt :: proc(t: ^testing.T) {cmdlog(t, "subagent_adopt")}

@(test)
cmd_subagent_lint :: proc(t: ^testing.T) {cmdlog(t, "subagent_lint")}

@(test)
cmd_comments :: proc(t: ^testing.T) {cmdlog(t, "comments")}

@(test)
cmd_panes :: proc(t: ^testing.T) {cmdlog(t, "panes")}

@(test)
cmd_panes_room :: proc(t: ^testing.T) {cmdlog(t, "panes_room")}
