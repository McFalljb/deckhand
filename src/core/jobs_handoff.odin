#+build darwin, linux
package core

// A job's `## Handoff` step (docs/ATLAS.md §3.8), always its last: after a script step (the
// script's output is the items) or after a pi step (the agent wrote
// $DECKHAND_RUN_DIR/handoff.json), Deckhand opens one pi session per item, with the section's
// fixed prompt, and the run ends while those sessions keep working. No model decides anything
// here: it is core code, deterministic.
//
//   {"items": [{"key", "folder", "clone_url"?, "title"?, "data"?, "file"?}]}
//
// The items are data from a script or an agent, so every field is checked (handoff_item_check):
// key [A-Za-z0-9._-] (not starting with "."), at most 64, unique in the run ignoring case (one
// file each on a case-insensitive disk; dedupe ignores case too); folder absolute or
// ~/…, cleaned; clone_url https://, ssh:// or scp-style user@host:path only; title cut to one
// line; data (text, or any JSON value written as JSON) or file (a regular file, copied), at most
// HANDOFF_ITEM_MAX. A bad item is `failed (invalid: …)`; the others go on. At most
// HANDOFF_ITEMS_MAX items are read per run. An item's text never becomes a prompt: it is written
// to <run dir>/handoff/<key>.md, and the prompt names that file ({item_file}). The prompt
// substitutes only {key}, {folder}, {title} and {item_file}, and the steps' outputs' paths
// ({prev}, {<name>}), in one pass. The script_env values
// (jobs_script.odin) are hidden in what is written, and an item whose key, folder or clone_url
// holds one is invalid.
//
// A phase of the run, like the script's (the run stays running and holds its lock; Stop, quit
// and a core's handover end it; job_finish in jobs.odin drives it):
//   1. main thread (job_handoff_launch, jobs.odin): the keys whose session is still open (state.json
//      handoff_open: key → pi's session id, an entry whose session no longer is open goes);
//   2. worker (job_handoff_thread): read and check the items; per item in order: its session
//      still open → `skipped (still open)`; max_sessions ready already → `skipped (cap)`; else
//      a missing folder is cloned (clone_url; git argv, `--`, https and ssh only, no prompt or
//      askpass, its own process group, HANDOFF_CLONE_TIMEOUT, killed on Stop or quit; into a
//      hidden folder next to it, renamed once complete; at most max_sessions clones tried per
//      run, a later item that needs one → `skipped (cap)`) → `failed (clone)`, or
//      `failed (folder missing)`; then its item file is written, and it is ready (only ready
//      items count toward max_sessions). The worker reads no environment: job_handoff_start
//      takes what it needs on the main thread;
//   3. main thread (job_handoff_open, after job_run_gate passed again): add_project when the
//      folder is not a project (the user's selection kept), a pi session in it (not focused;
//      handoff_model as --model), recorded as the run's (job_run_opened: "from job X");
//   4. the delivery wait: the run stays running until each session it opened took its prompt
//      (sent over its bridge on its first idle status, job_handoff_on_status) → `opened`, its pi
//      exited first → `failed (pi exited)`, it was closed → `failed (session closed)`, or
//      HANDOFF_READY_WAIT passed → `failed (pi not ready)` (the session, with no conversation
//      yet, is closed); Stop, quit and a handover end the wait (`failed (stopped)`, the session
//      stays). The jobs' watch (jobs.odin) ends the
//      run then. Only a delivered key goes into state.json, so dedupe never skips a session that
//      never got its prompt, and nothing of a wait outlives the run.
// Worst case for the phase: max_sessions (≤ 20) clones of HANDOFF_CLONE_TIMEOUT each, then
// HANDOFF_READY_WAIT.
// The run's record (summary.md "## Handoff", meta.json handoff[], the job row's headline and the
// bell) has one line per item. A run in which an item failed (not as invalid: the same items
// would fail the same way) or was capped does not keep the script's output as seen, so the next
// run tries those items again. A run that was not stopped, opened nothing and had such a failure
// counts toward the job's failure streak (§4.5: paused after 3 in a row; job_handoff_stalled),
// so a failure that never clears cannot run the job forever; a run that opened one never counts.

import "base:runtime"
import "core:encoding/json"
import jg "../jsonguard"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"

HANDOFF_SESSIONS_DEFAULT :: 5
HANDOFF_SESSIONS_MAX :: 20
HANDOFF_ITEMS_MAX :: 100
HANDOFF_JSON_MAX :: 8 * 1024 * 1024 // the items' file (script.out's cap)
HANDOFF_ITEM_MAX := 1024 * 1024 // an item's data or file (tests lower it)
HANDOFF_KEY_MAX :: 64
HANDOFF_TITLE_MAX :: 200
HANDOFF_PATH_MAX :: 1024
HANDOFF_CLONE_TIMEOUT := 10 * time.Minute // tests lower it
HANDOFF_READY_WAIT := 120 * time.Second // the sessions a run opened take their prompts within this (tests lower it)
HANDOFF_CLONE_DIR :: ".dh-clone-" // a clone in progress: <folder's parent>/.dh-clone-<pid>-<n>
HANDOFF_FILE :: "handoff.json" // the agent's, in its run folder

// Tests clone local bare repositories (file://), never the network. Read only in test builds
// (`when ODIN_TEST` below): a release build has no way to allow file://.
handoff_test_file_urls: bool

Handoff_Status :: enum u8 {
	Planned, // to open (the worker's checks passed so far)
	Sending, // its session is open, its prompt not taken yet (the delivery wait)
	Opened, // its session took its prompt
	Still_Open,
	Cap,
	Failed,
}

Handoff_Item :: struct {
	key:           string, // "#n" (its place) when its own is not valid
	folder:        string,
	clone_url:     string,
	title:         string, // one line
	status:        Handoff_Status,
	reason:        string, // Failed: "invalid: …", "clone", "folder missing", …
	detail:        string, // Failed: more (git's last line)
	session:       u64, // Sending, Opened: the open session
	pi_session_id: string, // Sending, Opened: its pi session id (the next runs' dedupe)
}

// A run's handoff: what the worker needs (set before it starts) and what it found.
Job_Handoff :: struct {
	launched:   bool,
	from_agent: bool,
	source:     string, // the items' file
	open_keys:  []string, // keys whose session is still open (lower case)
	max:        int,
	env:        []string, // git's environment, taken on the main thread (the worker reads none)
	home:       string, // $HOME, for ~/… folders
	stop:       bool, // atomic: run_stop's (a clone in flight is killed)
	waiting:    bool, // the delivery wait (main thread)
	deadline:   time.Tick, // its end
	// results
	items:      [dynamic]Handoff_Item,
	err:        string, // the items could not be read ("" = fine)
	missing:    bool, // the agent wrote no handoff.json
	extra:      int, // items past HANDOFF_ITEMS_MAX, not read
}

// The run's items' file folder: <run dir>/handoff/<key>.md.
job_handoff_item_path :: proc(r: ^Job_Run, key: string) -> string {return fmt.tprintf("%s/handoff/%s.md", r.dir, key)}

// Starts the handoff's worker for run r (job_finish: the gate passed). source: the items' file;
// open_keys: the keys whose session is still open.
job_handoff_start :: proc(r: ^Job_Run, def: Job_Def, source: string, from_agent: bool, open_keys: []string) {
	h := runtime.heap_allocator()
	hd := &r.handoff
	hd.launched = true
	hd.from_agent = from_agent
	hd.source = strings.clone(source, h)
	hd.max = def.max_sessions > 0 ? def.max_sessions : HANDOFF_SESSIONS_DEFAULT
	hd.open_keys = make([]string, len(open_keys), h)
	for k, i in open_keys do hd.open_keys[i] = strings.to_lower(k, h)
	hd.items = make([dynamic]Handoff_Item, h)
	hd.home = strings.clone(os.get_env("HOME", context.temp_allocator), h) // env-read-ok: HOME
	// git's: the user's environment (their ssh agent, git's credential helpers), never asking
	// anyone: no terminal prompt, no askpass program, only https and ssh (also over the user's
	// own GIT_ALLOW_PROTOCOL)
	env := make([dynamic]string, h)
	for e in child_base_env() {
		switch env_key(e) {
		case "GIT_ALLOW_PROTOCOL", "GIT_TERMINAL_PROMPT", "GIT_DIR", "GIT_WORK_TREE", "GIT_CONFIG_PARAMETERS", "GIT_CONFIG_COUNT", "GCM_INTERACTIVE", "GIT_ASKPASS", "SSH_ASKPASS", "SSH_ASKPASS_REQUIRE":
			continue
		}
		append(&env, strings.clone(e, h))
	}
	allow := "https:ssh"
	when ODIN_TEST {
		if handoff_test_file_urls do allow = "https:ssh:file"
	}
	append(&env, fmt.aprintf("GIT_ALLOW_PROTOCOL=%s", allow, allocator = h), strings.clone("GIT_TERMINAL_PROMPT=0", h), strings.clone("GCM_INTERACTIVE=never", h), strings.clone("SSH_ASKPASS_REQUIRE=never", h))
	hd.env = env[:]
	r.handoff_phase = true
	r.th = thread.create_and_start_with_poly_data(r, job_handoff_thread)
}

job_handoff_free :: proc(hd: ^Job_Handoff, ref: u64) {
	h := runtime.heap_allocator()
	handoff_prompts_drop(ref) // every end path: no prompt of this run outlives it
	for e in hd.env do delete(e, h)
	delete(hd.env, h)
	delete(hd.home, h)
	delete(hd.source, h)
	for k in hd.open_keys do delete(k, h)
	delete(hd.open_keys, h)
	for it in hd.items {
		delete(it.key, h)
		delete(it.folder, h)
		delete(it.clone_url, h)
		delete(it.title, h)
		delete(it.reason, h)
		delete(it.detail, h)
		delete(it.pi_session_id, h)
	}
	delete(hd.items)
	delete(hd.err, h)
	hd^ = {}
}

// The worker: reads and checks the items, writes their files, clones what is missing; posts
// Job_Run_Done.
@(private = "file")
job_handoff_thread :: proc(r: ^Job_Run) {
	hd := &r.handoff
	h := runtime.heap_allocator()
	defer inbox_submit(Job_Run_Done{run = r}, {kind = .Internal})
	data, why := handoff_read(hd.source)
	if why == "missing" && hd.from_agent {
		hd.missing = true
		return
	}
	if why == "missing" do why = "the items' file is missing"
	if why != "" {
		hd.err = strings.clone(why, h)
		return
	}
	v, perr := jg.parse(data, .JSON, false, context.temp_allocator)
	o, is_obj := v.(json.Object)
	list, is_list := o["items"].(json.Array)
	if perr != nil || !is_obj || !is_list {
		hd.err = strings.clone(`the items are not {"items": [...]} JSON`, h)
		return
	}
	secrets := r.script.secrets
	seen := make(map[string]bool, context.temp_allocator)
	open := make(map[string]bool, context.temp_allocator)
	for k in hd.open_keys do open[k] = true
	planned, clones := 0, 0
	for x, n in list {
		if n >= HANDOFF_ITEMS_MAX {
			hd.extra = len(list) - n
			break
		}
		it := Handoff_Item{status = .Failed}
		body := ""
		bad := handoff_item_check(x, n, secrets, hd.home, &it, &body)
		folded := strings.to_lower(it.key, context.temp_allocator) // one file on a case-insensitive disk
		switch {
		case bad != "":
			it.reason = fmt.aprintf("invalid: %s", bad, allocator = h)
		case seen[folded]:
			it.reason = strings.clone("invalid: duplicate key", h)
		case open[folded]:
			seen[folded] = true
			it.status = .Still_Open
		case planned >= hd.max:
			seen[folded] = true
			it.status = .Cap
		case sync.atomic_load(&hd.stop):
			seen[folded] = true
			it.reason = strings.clone("stopped", h)
		case:
			// its folder (there, or cloned: a Stop or quit ends the clone at once) and its file;
			// only an item that will open counts toward max_sessions, and at most max_sessions
			// clones are tried (each may take HANDOFF_CLONE_TIMEOUT)
			seen[folded] = true
			reason, detail := handoff_prepare(r, &it, script_hide(body, secrets), secrets, &clones)
			switch reason {
			case "":
				it.status = .Planned
				planned += 1
			case "cap":
				it.status = .Cap
			case:
				it.reason = strings.clone(reason, h)
				it.detail = strings.clone(detail, h)
			}
		}
		append(&hd.items, it)
	}
}

// An item's folder, there or cloned into, and its item file (the worker's): "" = ready to open,
// "cap" = it needs a clone and max_sessions were tried already, else why not (and more: git's
// last line).
@(private = "file")
handoff_prepare :: proc(r: ^Job_Run, it: ^Handoff_Item, text: string, secrets: []string, clones: ^int) -> (reason, detail: string) {
	switch path_kind(it.folder) {
	case .Dir:
	case .Missing:
		// a dangling symlink is not missing: never cloned over
		st: posix.stat_t
		if posix.lstat(strings.clone_to_cstring(it.folder, context.temp_allocator), &st) == .OK do return "folder is not a directory", ""
		if it.clone_url == "" do return "folder missing", ""
		if clones^ >= r.handoff.max do return "cap", ""
		clones^ += 1
		if reason, detail = handoff_clone(&r.handoff, it.clone_url, it.folder, secrets); reason != "" do return
	case .File, .Other:
		return "folder is not a directory", ""
	}
	dir := fmt.tprintf("%s/handoff", r.dir)
	os.make_directory_all(dir, {.Read_User, .Write_User, .Execute_User})
	if write_atomic(job_handoff_item_path(r, it.key), text) != "" do return "could not write its item file", ""
	return "", ""
}

@(private = "file")
handoff_fail :: proc(it: ^Handoff_Item, reason: string, detail := "") {
	h := runtime.heap_allocator()
	it.status = .Failed
	delete(it.reason, h)
	delete(it.detail, h)
	it.reason = strings.clone(reason, h)
	it.detail = strings.clone(detail, h)
}

// The items' file (temp): "missing" when it is not there, else why it cannot be read.
@(private = "file")
handoff_read :: proc(path: string) -> (data: []u8, why: string) {
	st, serr := os.stat(path, context.temp_allocator)
	if serr != nil do return nil, os.exists(path) ? "the items' file cannot be read" : "missing"
	if st.type != .Regular do return nil, "the items' file is not a regular file"
	if st.size > HANDOFF_JSON_MAX do return nil, fmt.tprintf("the items' file is over %d MiB", HANDOFF_JSON_MAX / (1024 * 1024))
	d, err := os.read_entire_file(path, context.temp_allocator)
	if err != nil do return nil, "the items' file cannot be read"
	return d, ""
}

// Checks item n (0-based) and fills `it` (heap strings) and `body` (its text: data or its
// file's, temp). "" = fine, else what is wrong (no item text in it). Package-wide for the example
// job's test (docs/examples/jobs/).
@(private)
handoff_item_check :: proc(x: json.Value, n: int, secrets: []string, home: string, it: ^Handoff_Item, body: ^string) -> string {
	h := runtime.heap_allocator()
	it.key = fmt.aprintf("#%d", n + 1, allocator = h) // until its own is known good
	o, ok := x.(json.Object)
	if !ok do return "not an object"
	str :: proc(o: json.Object, k: string) -> (s: string, present: bool, is_str: bool) {
		v, has := o[k]
		if _, null := v.(json.Null); !has || null || v == nil do return "", false, true
		x, is := v.(json.String)
		return string(x), true, is
	}
	hidden :: proc(s: string, secrets: []string) -> bool {return script_hide(s, secrets) != s}
	key, has_key, key_str := str(o, "key")
	if !has_key || !key_str || key == "" do return "key: missing"
	if !handoff_key_valid(key) do return fmt.tprintf("key: A-Z, a-z, 0-9, ., _ and - only, not starting with ., at most %d", HANDOFF_KEY_MAX)
	if hidden(key, secrets) do return "key: holds a script_env value"
	delete(it.key, h)
	it.key = strings.clone(key, h)
	folder, has_folder, folder_str := str(o, "folder")
	if !has_folder || !folder_str || folder == "" do return "folder: missing"
	abs := handoff_folder(folder, home)
	if abs == "" do return "folder: an absolute path or ~/…"
	if hidden(folder, secrets) do return "folder: holds a script_env value"
	it.folder = strings.clone(abs, h)
	url, has_url, url_str := str(o, "clone_url")
	if has_url {
		if !url_str || !handoff_url_valid(url) do return "clone_url: https://…, ssh://… or user@host:path only"
		if hidden(url, secrets) do return "clone_url: holds a script_env value"
		it.clone_url = strings.clone(url, h)
	}
	title, has_title, title_str := str(o, "title")
	if has_title && !title_str do return "title: not text"
	it.title = strings.clone(cut_utf8(strings.trim_space(one_line(script_hide(title, secrets), context.temp_allocator)), HANDOFF_TITLE_MAX), h)
	dv, has_data := o["data"]
	if _, null := dv.(json.Null); null || dv == nil do has_data = false
	file, has_file, file_str := str(o, "file")
	if has_data && has_file do return "data and file: give one"
	switch {
	case has_data:
		if s, is := dv.(json.String); is do body^ = string(s)
		else {
			m, merr := json.marshal(dv, {pretty = true}, context.temp_allocator)
			if merr != nil do return "data: not valid JSON"
			body^ = string(m)
		}
		if len(body^) > HANDOFF_ITEM_MAX do return fmt.tprintf("data: over %s", handoff_size(HANDOFF_ITEM_MAX))
	case has_file:
		if !file_str do return "file: not text"
		p := handoff_folder(file, home)
		if p == "" do return "file: an absolute path or ~/…"
		st, serr := os.stat(p, context.temp_allocator)
		if serr != nil || st.type != .Regular do return "file: not a readable regular file"
		if st.size > i64(HANDOFF_ITEM_MAX) do return fmt.tprintf("file: over %s", handoff_size(HANDOFF_ITEM_MAX))
		d, rerr := os.read_entire_file(p, context.temp_allocator)
		if rerr != nil do return "file: not a readable regular file"
		if len(d) > HANDOFF_ITEM_MAX do return fmt.tprintf("file: over %s", handoff_size(HANDOFF_ITEM_MAX))
		body^ = string(d)
	}
	return ""
}

@(private = "file")
handoff_size :: proc(n: int) -> string {
	return n % (1024 * 1024) == 0 ? fmt.tprintf("%d MiB", n / (1024 * 1024)) : fmt.tprintf("%d KiB", n / 1024)
}

// A key: a file name of [A-Za-z0-9._-], not starting with ".", at most HANDOFF_KEY_MAX.
handoff_key_valid :: proc(k: string) -> bool {
	if k == "" || len(k) > HANDOFF_KEY_MAX || k[0] == '.' do return false
	for c in transmute([]u8)k {
		ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-'
		if !ok do return false
	}
	return true
}

// An item's folder (or file) as an absolute, cleaned path (temp): absolute, "~" or "~/…" (home:
// $HOME); "" = not one (relative, a control character, too long).
handoff_folder :: proc(p, home: string) -> string {
	if p == "" || len(p) > HANDOFF_PATH_MAX do return ""
	for c in transmute([]u8)p do if c < 0x20 || c == 0x7f do return ""
	full := p
	switch {
	case p == "~" || strings.has_prefix(p, "~/"):
		if home == "" do return ""
		full = strings.concatenate({home, p[1:]}, context.temp_allocator)
	case !strings.has_prefix(p, "/"):
		return ""
	}
	clean, _ := filepath.clean(full, context.temp_allocator)
	return clean
}

// A clone URL git may fetch: https://host/…, ssh://host/… or scp-style user@host:path. Never a
// local path, file://, ext:: or another transport, never an option (a leading -), no spaces or
// control characters.
handoff_url_valid :: proc(u: string) -> bool {
	if u == "" || len(u) > 2048 || u[0] == '-' do return false
	for c in transmute([]u8)u do if c <= ' ' || c == 0x7f do return false
	when ODIN_TEST {
		if handoff_test_file_urls && strings.has_prefix(u, "file:///") do return true
	}
	host_ok :: proc(h: string) -> bool {
		if h == "" || h[0] == '-' do return false
		for c in transmute([]u8)h {
			ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '.' || c == '-' || c == '_' || c == '[' || c == ']' || c == ':'
			if !ok do return false
		}
		return true
	}
	for scheme in ([]string{"https://", "ssh://"}) {
		if !strings.has_prefix(u, scheme) do continue
		rest := u[len(scheme):]
		slash := strings.index_byte(rest, '/')
		if slash <= 0 || slash == len(rest) - 1 do return false
		auth := rest[:slash]
		if at := strings.last_index_byte(auth, '@'); at >= 0 {
			if at == 0 || auth[0] == '-' do return false // never an option to ssh
			auth = auth[at + 1:] // user@ (https://user:token@… too)
		}
		return host_ok(auth)
	}
	if strings.contains(u, "://") || strings.contains(u, "::") do return false
	// scp-style: user@host:path (git reads it as ssh only with no slash before the colon)
	at := strings.index_byte(u, '@')
	colon := strings.index_byte(u, ':')
	if at <= 0 || colon < at + 2 || colon == len(u) - 1 || u[colon + 1] == '-' do return false // the path never an option
	if strings.index_byte(u[:colon], '/') >= 0 do return false
	for c in transmute([]u8)u[:at] {
		ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-'
		if !ok do return false
	}
	return host_ok(u[at + 1:colon]) && !strings.contains(u[at + 1:colon], ":")
}

// git clone url into folder (blocking; the worker's): "" = cloned, else the reason ("clone",
// "stopped") and git's last line (its secrets hidden). git clones into a hidden folder next to
// folder (HANDOFF_CLONE_DIR, a short name whatever folder's), renamed to folder once it is
// complete, so a clone that did not finish (killed, timed out) leaves nothing where the folder
// should be, and only what it made is ever removed. A core that dies mid-clone leaves its hidden
// folder (docs/ATLAS.md §3.8).
@(private = "file")
handoff_clone :: proc(hd: ^Job_Handoff, url, folder: string, secrets: []string) -> (reason, detail: string) {
	@(static) seq: int
	tmp := fmt.tprintf("%s/%s%d-%d", filepath.dir(folder), HANDOFF_CLONE_DIR, posix.getpid(), sync.atomic_add(&seq, 1))
	argv := make([dynamic]string, context.temp_allocator)
	flags := GIT_FLAGS
	append(&argv, ..flags[:])
	allow := "https:ssh"
	when ODIN_TEST {
		if handoff_test_file_urls do allow = "https:ssh:file"
	}
	append(&argv, "-c", "protocol.allow=never")
	for p in strings.split(allow, ":", context.temp_allocator) do append(&argv, "-c", fmt.tprintf("protocol.%s.allow=always", p))
	append(&argv, "clone", "--quiet", "--", url, tmp)
	// stdin /dev/null; hd.env: job_handoff_start's
	out, code, ran := run_bounded_exit("", argv[:], HANDOFF_CLONE_TIMEOUT, env_vars = hd.env, pgroup = true, stop = &hd.stop, merge_stderr = true)
	if ran && code == 0 {
		if os.rename(tmp, folder) == nil do return "", ""
		os.remove_all(tmp)
		return "clone", "the folder appeared while it was cloned"
	}
	os.remove_all(tmp) // this clone's own, never the folder
	if sync.atomic_load(&hd.stop) do return "stopped", ""
	if !ran do return "clone", fmt.tprintf("git did not finish within %v (or could not start)", HANDOFF_CLONE_TIMEOUT)
	last := ""
	for l in strings.split_lines(out, context.temp_allocator) do if t := strings.trim_space(l); t != "" do last = t
	last, _ = strings.replace_all(last, tmp, folder, context.temp_allocator) // git names where it cloned to
	return "clone", cut_utf8(one_line(redact_secrets(script_hide(fmt.tprintf("git exited with %d: %s", code, last), secrets)), context.temp_allocator), 200)
}

// The main thread's part, after the worker (job_finish; the gate passed when go is true): the
// projects and sessions of the planned items. def: the job as it is now (its prompt template and
// model). A run that may not go on opens nothing (its planned items fail with why).
job_handoff_open :: proc(r: ^Job_Run, def: Job_Def, go: bool, why := "") {
	hd := &r.handoff
	model := strings.trim_space(def.handoff_model)
	for &it in hd.items {
		if it.status != .Planned do continue
		if !go {
			handoff_fail(&it, why != "" ? why : "stopped")
			continue
		}
		// the project: the folder's, else added (the user's selection stays)
		p := project_by_cwd(real_path(it.folder))
		if p == nil {
			prev := state.selected_project
			res := run_command(Add_Project{cwd = it.folder}, Caller{kind = .Internal})
			if prev != 0 && state.selected_project != prev && find_project(prev) != nil do run_command(Select_Project{project_id = prev}, Caller{kind = .Internal})
			if !res.ok {
				handoff_fail(&it, "add_project", res.error)
				continue
			}
			p = find_project(res.created_id)
			if p == nil {
				handoff_fail(&it, "add_project")
				continue
			}
			job_run_opened(r, project = p.id)
		}
		sid := new_uuid()
		extra := make([dynamic]string, context.temp_allocator)
		if model != "" do append(&extra, "--model", model)
		res, _ := open_new_session(p^, sid, "", extra = extra[:], focus = false)
		s := res.ok ? find_session(res.created_id) : nil
		tab := session_pi_tab(s)
		if s == nil || tab == nil {
			handoff_fail(&it, "could not start pi")
			continue
		}
		s.agent_text_delivered = true // a job's text, not the user's (memory's human lessons skip it)
		job_run_opened(r, session = s.id)
		it.status = .Sending
		it.session = s.id
		it.pi_session_id = strings.clone(sid, runtime.heap_allocator())
		// its prompt: sent once its pi is up (job_handoff_on_status); the run waits for it
		h := runtime.heap_allocator()
		if handoff_prompts == nil do handoff_prompts = make(map[u64]Handoff_Pending, h)
		if old, had := handoff_prompts[tab.id]; had do delete(old.prompt, h) // never: a tab id is new
		handoff_prompts[tab.id] = {prompt = strings.clone(job_handoff_render(def.handoff, it, job_handoff_item_path(r, it.key), job_handoff_step_paths(r)), h), run = r.ref, session = s.id}
	}
}

// The steps' outputs a handoff's prompt may name (temp): {prev} (the step before the handoff),
// {<name>} (a named step's; any case). None in a legacy run, as before steps.
job_handoff_step_paths :: proc(r: ^Job_Run) -> [][2]string {
	if r.legacy do return nil
	out := make([dynamic][2]string, context.temp_allocator)
	if n := len(r.steps); n >= 2 do append(&out, [2]string{"{prev}", r.steps[n - 2].out})
	for st in r.steps do if st.name != "" && st.out != "" do append(&out, [2]string{strings.concatenate({"{", st.name, "}"}, context.temp_allocator), st.out})
	return out[:]
}

// The prompt for an item (temp): the template with {key}, {folder}, {title} and {item_file}, and
// the steps' outputs (job_handoff_step_paths), in one pass (a value holding a placeholder stays as
// it is).
job_handoff_render :: proc(template: string, it: Handoff_Item, item_file: string, steps: [][2]string = nil) -> string {
	b := strings.builder_make(context.temp_allocator)
	title := cut_utf8(strings.trim_space(one_line(it.title, context.temp_allocator)), HANDOFF_TITLE_MAX)
	pairs := [4][2]string{{"{key}", it.key}, {"{folder}", it.folder}, {"{title}", title}, {"{item_file}", item_file}}
	for i := 0; i < len(template); {
		hit := false
		if template[i] == '{' do for p in pairs do if strings.has_prefix(template[i:], p[0]) {
			strings.write_string(&b, p[1])
			i += len(p[0])
			hit = true
			break
		}
		if !hit && template[i] == '{' do for p in steps do if len(template) - i >= len(p[0]) && strings.equal_fold(template[i:i + len(p[0])], p[0]) {
			strings.write_string(&b, p[1])
			i += len(p[0])
			hit = true
			break
		}
		if hit do continue
		strings.write_byte(&b, template[i])
		i += 1
	}
	return strings.to_string(b)
}

// ---- the prompts waiting for their session's pi (the delivery wait) ----

@(private = "file")
Handoff_Pending :: struct {
	prompt:  string, // heap
	run:     u64, // the run's ref
	session: u64, // the open session the tab must be in
}

@(private = "file")
handoff_prompts: map[u64]Handoff_Pending // tab id → its prompt

// Overridable in tests (no socket there).
handoff_bridge_notify := socket_bridge_notify
handoff_bridge_connected := socket_bridge_connected

// Main thread only. Worker results aren't readable until the delivery wait.
@(private = "package")
jobs_handoff_check :: proc(r: ^Job_Run) -> string {
	h := &r.handoff
	if !h.launched do return h.waiting ? "waiting without handoff" : ""
	if r.step <= 0 || r.step >= len(r.steps) do return "handoff without source step"
	prev := r.steps[r.step - 1]
	if h.source != prev.out || h.from_agent != (prev.kind != .Script) || (h.from_agent && r.access != .Full) do return "bad handoff source"
	if h.max < 1 || h.max > HANDOFF_SESSIONS_MAX do return "bad session limit"
	if !h.waiting do return ""
	if len(h.items) < 1 || len(h.items) > HANDOFF_ITEMS_MAX || h.err != "" || h.missing do return "waiting on invalid handoff"
	opened := 0
	for it in h.items {
		if it.status == .Planned do return "unprocessed handoff item"
		if it.status != .Sending && it.status != .Opened do continue
		opened += 1
		if it.session == 0 || it.pi_session_id == "" || !handoff_key_valid(it.key) do return "invalid handoff session"
		pending := 0
		for _, p in handoff_prompts do if p.run == r.ref && p.session == it.session do pending += 1
		if pending != int(it.status == .Sending) do return "wrong pending prompt count"
	}
	return opened > h.max ? "session limit exceeded" : ""
}

@(private = "package")
jobs_pending_check :: proc() -> string {
	for tab, p in handoff_prompts do if tab == 0 || handoff_pending_item(p) == nil do return "orphan handoff prompt"
	return ""
}

// The waiting item of a pending prompt (nil: its run ended).
@(private = "file")
handoff_pending_item :: proc(p: Handoff_Pending) -> ^Handoff_Item {
	r, _ := job_run_by_ref(p.run)
	if r == nil || !r.handoff.waiting do return nil
	for &it in r.handoff.items do if it.status == .Sending && it.session == p.session do return &it
	return nil
}

@(private = "file")
handoff_pending_drop :: proc(tab: u64) {
	if p, has := handoff_prompts[tab]; has {
		delete(p.prompt, runtime.heap_allocator())
		delete_key(&handoff_prompts, tab)
	}
}

// A pending prompt that will never go: its item fails with reason, and it goes.
@(private = "file")
handoff_pending_fail :: proc(tab: u64, reason: string) {
	p, has := handoff_prompts[tab]
	if !has do return
	if it := handoff_pending_item(p); it != nil do handoff_fail(it, reason)
	handoff_pending_drop(tab)
}

// A pi tab reported its status (Pi_Status_Update): a handed-off session's prompt goes on its
// first idle status, its bridge connected; its item is opened then. Only into the session it was
// meant for (a tab id is never reused; checked all the same).
job_handoff_on_status :: proc(s: ^Open_Session, tab: ^Tab) {
	if s == nil || tab == nil do return
	p, has := handoff_prompts[tab.id]
	if !has do return
	it := handoff_pending_item(p)
	if it == nil || p.session != s.id {
		handoff_pending_drop(tab.id)
		return
	}
	if tab.agent != .Idle || tab.waiting || !handoff_bridge_connected(tab.id) do return
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `"pi.prompt","text":`)
	json_quote(&b, p.prompt)
	if !handoff_bridge_notify(tab.id, strings.to_string(b)) do return
	it.status = .Opened
	handoff_pending_drop(tab.id)
}

// A pi tab exited (Tab_Exited): a prompt waiting for it never goes.
job_handoff_on_tab_exited :: proc(tab: u64) {handoff_pending_fail(tab, "pi exited")}

// Prompts whose tab is gone (its session closed) or whose run ended go (the jobs' watch, once a
// second).
job_handoff_prompts_tidy :: proc() {
	if len(handoff_prompts) == 0 do return
	gone := make([dynamic]u64, context.temp_allocator)
	for id in handoff_prompts do if _, t, _ := find_tab(id); t == nil do append(&gone, id)
	for id in gone do handoff_pending_fail(id, "session closed")
}

// The prompts of run ref go (the run ends).
@(private = "file")
handoff_prompts_drop :: proc(ref: u64) {
	gone := make([dynamic]u64, context.temp_allocator)
	for id, p in handoff_prompts do if p.run == ref do append(&gone, id)
	for id in gone do handoff_pending_drop(id)
}

// Whether the run's delivery wait is over: every session took its prompt or failed, or the run
// was stopped, or HANDOFF_READY_WAIT passed.
job_handoff_wait_over :: proc(r: ^Job_Run) -> bool {
	sync.lock(&r.mu)
	stopped := r.stop != .None
	sync.unlock(&r.mu)
	if stopped || time.tick_diff(r.handoff.deadline, time.tick_now()) >= 0 do return true
	for it in r.handoff.items do if it.status == .Sending do return false
	return true
}

// The delivery wait starts (job_finish): false = nothing to wait for.
job_handoff_wait :: proc(r: ^Job_Run) -> bool {
	for it in r.handoff.items do if it.status == .Sending {
		r.handoff.waiting = true
		r.handoff.deadline = time.tick_add(time.tick_now(), HANDOFF_READY_WAIT)
		return true
	}
	return false
}

// The handoff's end (job_finish): what did not take its prompt fails, and every prompt of the
// run goes. Stopped (Stop, quit, a handover): its session stays. Not ready in time: its session
// (opened by this run, no conversation in it yet) is closed, so retries never pile up empty
// sessions, unless it is the one the user is looking at.
job_handoff_settle :: proc(r: ^Job_Run) {
	sync.lock(&r.mu)
	stopped := r.stop != .None
	sync.unlock(&r.mu)
	r.handoff.waiting = false
	handoff_prompts_drop(r.ref)
	for &it in r.handoff.items do if it.status == .Sending {
		handoff_fail(&it, stopped ? "stopped" : "pi not ready")
		// (not one the user is looking at: it stays, as a stopped one does)
		if stopped || state.current_session == it.session || find_session(it.session) == nil do continue
		close_session(it.session, Caller{kind = .Internal}, "job_handoff_not_ready")
		for o, i in r.opened do if !o.project && o.id == it.session { 	// not "keeps running" in the report
			delete(o.cwd)
			delete(o.pi_session_id)
			ordered_remove(&r.opened, i)
			break
		}
	}
}

// Tests: the prompt waiting for tab id ("" = none), and forget them all.
job_handoff_pending :: proc(id: u64) -> string {return handoff_prompts[id].prompt if id in handoff_prompts else ""}
job_handoff_prompts_reset :: proc() {
	for _, p in handoff_prompts do delete(p.prompt, runtime.heap_allocator())
	delete(handoff_prompts)
	handoff_prompts = nil
}

// Whether an open session of this machine has pi session id sid (a key's session still open).
job_handoff_session_open :: proc(sid: string) -> bool {
	if sid == "" do return false
	for s in state.open_sessions do if s.machine == 0 && !s.home && s.pi_session_id == sid do return true
	return false
}

// ---- the record ----

// An item's line: opened, skipped (still open), skipped (cap), failed (reason).
handoff_item_status :: proc(it: Handoff_Item) -> string {
	switch it.status {
	case .Opened:     return "opened"
	case .Still_Open: return "skipped (still open)"
	case .Cap:        return "skipped (cap)"
	case .Planned:    return "failed (not opened)"
	case .Sending:    return "failed (not delivered)"
	case .Failed:
	}
	return fmt.tprintf("failed (%s)", it.reason)
}

// The handoff's status and headline for the run (status "" = nothing to add: an agent that
// listed no items keeps its own).
job_handoff_verdict :: proc(r: ^Job_Run) -> (status, headline: string) {
	hd := &r.handoff
	if !hd.launched do return "", ""
	if hd.err != "" do return "failed", fmt.tprintf("Nothing was handed off: %s.", hd.err)
	if len(hd.items) == 0 {
		if hd.from_agent do return "", ""
		return "quiet", "no items to hand off"
	}
	opened, still, capped, failed := 0, 0, 0, 0
	for it in hd.items {
		switch it.status {
		case .Opened:          opened += 1
		case .Still_Open:      still += 1
		case .Cap:             capped += 1
		case .Failed, .Planned, .Sending: failed += 1
		}
	}
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, "opened %d session%s", opened, opened == 1 ? "" : "s")
	if still > 0 do fmt.sbprintf(&b, ", skipped %d (still open)", still)
	if capped > 0 do fmt.sbprintf(&b, ", skipped %d (cap)", capped)
	if failed > 0 do fmt.sbprintf(&b, ", failed %d", failed)
	status = "ok"
	if failed > 0 do status = failed == len(hd.items) ? "failed" : "needs_you"
	return status, strings.to_string(b)
}

// Whether the next run should see this run's script output again: an item was capped, or failed
// for a reason that may pass (not as invalid, and not the items unreadable: the same output gives
// the same result; nor the items past HANDOFF_ITEMS_MAX, never read whatever the next run).
job_handoff_retry :: proc(r: ^Job_Run) -> bool {
	if !r.handoff.launched do return false
	for it in r.handoff.items do if it.status == .Cap do return true
	for it in r.handoff.items do if handoff_retryable(it) do return true
	return false
}

// An item that failed for a reason that may pass (a clone, pi, a missing folder, a stop).
@(private = "file")
handoff_retryable :: proc(it: Handoff_Item) -> bool {
	return (it.status == .Failed && !strings.has_prefix(it.reason, "invalid:")) || it.status == .Planned || it.status == .Sending
}

// Whether the handoff made no progress while items needed it: an item failed for a reason that
// may pass, none opened, and the run was not stopped (Stop, a pause or the gate, quit, a core's
// handover; status: the run's). Such a run counts toward the job's failure streak (jobs.odin),
// so a failure that never clears pauses the job after a few runs in a row; a run that opened a
// session never counts.
job_handoff_stalled :: proc(r: ^Job_Run, status: string) -> bool {
	if !r.handoff.launched || strings.has_prefix(status, "stopped") do return false
	sync.lock(&r.mu)
	stopped := r.stop != .None
	sync.unlock(&r.mu)
	if stopped do return false
	failing := false
	for it in r.handoff.items {
		if it.status == .Opened do return false
		if it.status == .Failed && (it.reason == "stopped" || it.reason == "not opened") do return false
		if handoff_retryable(it) do failing = true
	}
	return failing
}

// The items that failed, for the run's Needs you (temp).
job_handoff_needs :: proc(r: ^Job_Run) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for it in r.handoff.items do if it.status == .Failed || it.status == .Planned || it.status == .Sending {
		append(&out, fmt.tprintf("handoff %s: %s", it.key, handoff_item_status(it)))
	}
	return out[:]
}

// summary.md's "## Handoff": one line per item (nothing when the run handed nothing off).
job_handoff_summary :: proc(b: ^strings.Builder, r: ^Job_Run) {
	hd := &r.handoff
	if !hd.launched do return
	strings.write_string(b, "\n## Handoff\n")
	switch {
	case hd.err != "":     fmt.sbprintf(b, "- the items could not be read: %s\n", hd.err)
	case hd.missing:       fmt.sbprintf(b, "- the run wrote no %s: nothing handed off\n", HANDOFF_FILE)
	case len(hd.items) == 0: strings.write_string(b, "- no items\n")
	}
	for it in hd.items {
		line := fmt.tprintf("- `%s`: %s", it.key, handoff_item_status(it))
		if it.folder != "" do line = fmt.tprintf("%s · %s", line, fs_display(it.folder))
		if it.detail != "" do line = fmt.tprintf("%s — %s", line, one_line(it.detail, context.temp_allocator))
		fmt.sbprintf(b, "%s\n", redact_secrets(line))
	}
	if hd.extra > 0 do fmt.sbprintf(b, "- %d more items not read (at most %d per run)\n", hd.extra, HANDOFF_ITEMS_MAX)
}

// meta.json's `,"handoff":[{key, status, folder, reason?, detail?, session?, pi_session_id?}]`
// (always there, [] = nothing handed off).
job_handoff_meta :: proc(b: ^strings.Builder, r: ^Job_Run) {
	strings.write_string(b, `,"handoff":[`)
	for it, i in r.handoff.items {
		if i > 0 do strings.write_byte(b, ',')
		strings.write_string(b, `{"key":`)
		json_quote(b, it.key)
		strings.write_string(b, `,"status":`)
		json_quote(b, handoff_item_status(it))
		strings.write_string(b, `,"folder":`)
		json_quote(b, it.folder)
		if it.reason != "" {
			strings.write_string(b, `,"reason":`)
			json_quote(b, it.reason)
		}
		if it.detail != "" {
			strings.write_string(b, `,"detail":`)
			json_quote(b, redact_secrets(it.detail))
		}
		if it.status == .Opened {
			fmt.sbprintf(b, `,"session":%d,"pi_session_id":`, it.session)
			json_quote(b, it.pi_session_id)
		}
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
}

// The preamble's lines for the pi step that lists the items, the one before the ## Handoff
// (job_agent_start).
job_handoff_preamble :: proc(r: ^Job_Run, def: Job_Def) -> string {
	return fmt.tprintf(`- This job hands work off to new sessions. After you finish, Deckhand (not you) opens one pi session per item you list, each with the job's fixed prompt; do not open those sessions yourself. To hand off items, write %s/%s as JSON: {{"items": [{{"key": "...", "folder": "...", "clone_url": "...", "title": "...", "data": "..."}}]}}. key: a name of A-Z, a-z, 0-9, ., _ and - (at most %d), unique ignoring case; folder: an absolute path or ~/… where the session works; clone_url (optional): https://…, ssh://… or user@host:path, cloned into folder when it is missing; title (optional): one line; data (optional): the text the session works from (or "file": the absolute path of a file holding it). At most %d sessions open per run. Write no file to hand off nothing.
`, r.dir, HANDOFF_FILE, HANDOFF_KEY_MAX, def.max_sessions > 0 ? def.max_sessions : HANDOFF_SESSIONS_DEFAULT)
}
