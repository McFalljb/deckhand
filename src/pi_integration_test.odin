package main

// Deckhand's pi integration (pi_integration.odin, integrations/pi): which `-e` paths a pi start
// gets, the DECKHAND_* environment of pi tabs and Atlas, and the minimum pi.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
pin_dir :: proc(t: ^testing.T) -> string {
	dir := fmt.aprintf("%s/pd-pi-int-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(dir)
	manifest := `{"about": "x", "extensions": [
		{"name": "bridge", "required": true, "does": "a"},
		{"name": "desk", "required": true},
		{"name": "extra", "required": false, "does": "an optional one"},
		{"name": "../escape", "required": true},
		{"name": "gone", "required": true},
		{"name": "guard", "required": false, "default": true, "does": "on by default"}
	]}`
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/extensions.json", dir), transmute([]u8)manifest) == nil)
	os.make_directory_all(fmt.tprintf("%s/lib", dir))
	for n in ([]string{"bridge", "desk", "extra", "guard"}) {
		os.make_directory_all(fmt.tprintf("%s/extensions/%s", dir, n))
		_ = os.write_entire_file(fmt.tprintf("%s/extensions/%s/index.ts", dir, n), transmute([]u8)string("export default function () {}\n"))
	}
	os.make_directory_all(fmt.tprintf("%s/skills/deckhand-desk", dir))
	_ = os.write_entire_file(fmt.tprintf("%s/skills/deckhand-desk/SKILL.md", dir), transmute([]u8)string("---\nname: deckhand-desk\ndescription: x\n---\n"))
	return dir
}

// Other tests: a minimal integration folder as the override (a pi start loads it, so a pi tab
// gets the DECKHAND_* environment). Undo with pi_integration_test_done.
pi_integration_for_test :: proc(t: ^testing.T) -> string {
	dir := pin_dir(t)
	core.pi_integration_override = dir
	core.pi_integration_forget()
	return dir
}

pi_integration_test_done :: proc(dir: string) {
	core.pi_integration_override = ""
	core.pi_integration_forget()
	os.remove_all(dir)
	delete(dir)
}

@(test)
pi_integration_args_follow_the_manifest :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := pin_dir(t)
	defer os.remove_all(dir)
	core.pi_integration_override = dir
	defer core.pi_integration_override = ""
	old := state.reload.pi_version
	defer state.reload.pi_version = old
	state.reload.pi_version = ""
	core.pi_integration_forget()
	defer core.pi_integration_forget()
	// required ones in the manifest's order, one -e each; an optional one by its default (extra:
	// off, guard: on) unless turned on or off; a name that is not a plain folder name, or whose
	// folder is missing, is skipped
	args := core.pi_integration_args()
	testing.expect_value(t, strings.join(args, " ", context.temp_allocator), fmt.tprintf("-e %s/extensions/bridge -e %s/extensions/desk -e %s/extensions/guard", dir, dir, dir))
	core.pi_integration_optional_on = proc(name: string) -> bool {return name == "extra"}
	defer core.pi_integration_optional_on = nil
	args = core.pi_integration_args()
	testing.expect_value(t, strings.join(args, " ", context.temp_allocator), fmt.tprintf("-e %s/extensions/bridge -e %s/extensions/desk -e %s/extensions/extra", dir, dir, dir))
	// a known pi older than PI_MIN_VERSION: none (the tab's bar says why); unknown or new enough: all
	state.reload.pi_version = "1.3.9"
	testing.expect_value(t, len(core.pi_integration_args()), 0)
	testing.expect(t, core.pi_too_old())
	state.reload.pi_version = "1.4.0"
	testing.expect_value(t, len(core.pi_integration_args()), 6) // bridge, desk, extra
	testing.expect(t, !core.pi_too_old())
	state.reload.pi_version = "1.10.2"
	testing.expect(t, !core.pi_too_old())
	// no integration in this build: none
	core.pi_integration_override = "/nonexistent/deckhand-pi"
	core.pi_integration_forget()
	testing.expect_value(t, len(core.pi_integration_args()), 0)
	testing.expect_value(t, core.pi_integration_dir(), "")
}

// A pi tab's and Atlas's environment: DECKHAND_SOCKET, DECKHAND_TOKEN (Atlas: also
// DECKHAND_CONTROL_TOKEN) and DECKHAND_SHOTS_DIR; never the old PI_DESK_SOCKET, PI_DESK_TOKEN
// or PI_DESK_CONTROL_TOKEN. App tabs get
// DECKHAND_SOCKET and DECKHAND_TOKEN, and their PI_DESK_ twins (env_names.odin; the app tab's own
// environment adds those: env_names_test.odin). Inherited ones are dropped.
@(test)
pi_tab_env_is_deckhands_own :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fmt.aprintf("%s/pd-pi-env-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	core.tk_env(t, "DECKHAND_RUNTIME_DIR", dir)
	rdir, ok := core.sock_runtime_dir(context.temp_allocator)
	testing.expect(t, ok)
	testing.expect(t, core.socket_start(rdir))
	defer core.socket_stop(proc() {core.inbox_drain()})
	defer core.socket_forget_tab(4343)
	names :: proc(env: []string) -> string {
		out := make([dynamic]string, context.temp_allocator)
		for e in env {
			k, _, _ := strings.partition(e, "=")
			if core.env_desk_set(k) do append(&out, k) // the bridge's, either name (the test run's own DECKHAND_CMD and the rest are inherited)
		}
		return strings.join(out[:], " ", context.temp_allocator)
	}
	pin := pi_integration_for_test(t)
	defer pi_integration_test_done(pin)
	old_v := state.reload.pi_version
	defer state.reload.pi_version = old_v
	state.reload.pi_version = ""
	for k in ([]string{"DECKHAND_SOCKET", "DECKHAND_TOKEN", "DECKHAND_CONTROL_TOKEN", "DECKHAND_SHOTS_DIR", "PI_DESK_SOCKET", "PI_DESK_TOKEN"}) do os.set_env(k, "/inherited")
	defer for k in ([]string{"DECKHAND_SOCKET", "DECKHAND_TOKEN", "DECKHAND_CONTROL_TOKEN", "DECKHAND_SHOTS_DIR", "PI_DESK_SOCKET", "PI_DESK_TOKEN"}) do os.unset_env(k)
	testing.expect_value(t, names(core.child_env(core.socket_pi_env({kind = .Panel, tab_id = 4343}))), "DECKHAND_SOCKET DECKHAND_TOKEN DECKHAND_SHOTS_DIR")
	testing.expect_value(t, names(core.child_env(core.agent_env(4343))), "DECKHAND_SOCKET DECKHAND_TOKEN DECKHAND_CONTROL_TOKEN DECKHAND_SHOTS_DIR")
	testing.expect_value(t, names(core.socket_child_env({kind = .App, tab_id = 4343})), "DECKHAND_SOCKET DECKHAND_TOKEN")
	testing.expect_value(t, names(core.env_with_legacy(core.socket_child_env({kind = .App, tab_id = 4343}))), "DECKHAND_SOCKET PI_DESK_SOCKET DECKHAND_TOKEN PI_DESK_TOKEN")
	testing.expect_value(t, names(core.child_env()), "") // a shell tab inherits none of them
	for e in core.agent_env(4343) do if strings.has_prefix(e, "DECKHAND_CONTROL_TOKEN=") do testing.expect_value(t, len(e), len("DECKHAND_CONTROL_TOKEN=") + 64)
	// a pi that will not load the integration (too old, or none in this build) gets no token at
	// all: its bash and ! commands would inherit one nothing uses (Atlas's: a control token)
	state.reload.pi_version = "1.3.0"
	testing.expect_value(t, names(core.child_env(core.socket_pi_env({kind = .Panel, tab_id = 4343}))), "")
	testing.expect_value(t, names(core.child_env(core.agent_env(4343))), "")
	state.reload.pi_version = ""
	core.pi_integration_override = "/nonexistent/deckhand-pi"
	core.pi_integration_forget()
	testing.expect_value(t, names(core.child_env(core.socket_pi_env({kind = .Panel, tab_id = 4343}))), "")
	testing.expect_value(t, names(core.child_env(core.agent_env(4343))), "")
}

// DECKHAND_PI_INTEGRATION (another integration folder) counts only in test mode: a release
// build never loads extensions from a folder an environment variable names.
@(test)
pi_integration_env_only_in_test_mode :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := pin_dir(t)
	defer os.remove_all(dir)
	core.tk_env(t, "DECKHAND_PI_INTEGRATION", dir)
	testing.expect_value(t, core.pi_integration_from_env(test = false), "")
	testing.expect_value(t, core.pi_integration_from_env(test = true), dir)
	os.set_env("DECKHAND_PI_INTEGRATION", "relative/pi")
	testing.expect_value(t, core.pi_integration_from_env(test = true), "")
}

// The integration's folder is watched like pi's own extensions: a change there shows the bar
// over pi tabs (pi's /reload runs the -e extensions again).
@(test)
pi_integration_is_watched :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	pin := pi_integration_for_test(t)
	defer pi_integration_test_done(pin)
	os.set_env("PI_CODING_AGENT_DIR", fmt.tprintf("%s/agent", pin)) // never the user's
	defer os.unset_env("PI_CODING_AGENT_DIR")
	defer core.reload_build({})
	core.reload_build({pin})
	src := core.reload_sources_for_test()
	real := core.fs_real(pin, context.temp_allocator)
	for want in ([]string{fmt.tprintf("%s/extensions/", real), fmt.tprintf("%s/lib/", real)}) {
		scope, ok := src[want]
		testing.expectf(t, ok && scope == "", "watched for every pi tab: %s", want)
	}
	scope, ok := src[fmt.tprintf("%s/extensions.json", pin)]
	testing.expect(t, ok && scope == "", "its manifest")
}

// The integration's folders come after every project's: under RELOAD_DIRS_MAX a project's .pi
// keeps its watch, and the integration (which changes with Deckhand) is what is left out.
@(test)
pi_integration_watch_never_crowds_out_a_project :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	pin := pi_integration_for_test(t)
	defer pi_integration_test_done(pin)
	os.set_env("PI_CODING_AGENT_DIR", fmt.tprintf("%s/agent", pin)) // never the user's
	defer os.unset_env("PI_CODING_AGENT_DIR")
	defer core.reload_build({})
	// the agent dir's 4 folders + 15 projects x 4 = RELOAD_DIRS_MAX
	dirs := []string{"extensions", "skills", "prompts", "themes"} // reload.odin's RESOURCE_DIRS
	n := (core.RELOAD_DIRS_MAX - len(dirs)) / len(dirs)
	cwds := make([dynamic]string, context.temp_allocator)
	base := core.fs_real(pin, context.temp_allocator) // the watched paths are real ones
	for i in 0 ..< n do append(&cwds, fmt.tprintf("%s/proj-%d", base, i))
	core.reload_build(cwds[:])
	src := core.reload_sources_for_test()
	for c in cwds do for d in dirs {
		_, ok := src[fmt.tprintf("%s/.pi/%s/", c, d)]
		testing.expectf(t, ok, "a project's folder keeps its watch: %s/.pi/%s", c, d)
	}
}

// Below PI_MIN_VERSION a pi tab's bar says what is off and how to update; the setup sheet too.
@(test)
pi_too_old_says_so :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old := state.reload.pi_version
	defer state.reload.pi_version = old
	tab := core.Tab{id = 5151, kind = core.Pi_Tab{}, status = .Running}
	tab.reload.version = "1.3.2"
	msg := core.pi_status_message(&tab)
	testing.expect(t, strings.contains(msg, "pi 1.3.2 is older than 1.4.0"), msg)
	testing.expect(t, strings.contains(msg, "pi update"), msg)
	core.pi_status_dismiss(&tab)
	testing.expect_value(t, core.pi_status_message(&tab), "")
	core.pi_status_reset()
	tab.reload.version = "1.4.0"
	testing.expect_value(t, core.pi_status_message(&tab), "")
	tab.reload.version = ""
	testing.expect_value(t, core.pi_status_message(&tab), "") // unknown: no bar
	tab.reload.version = "1.0.0"
	tab.status = .Exited
	testing.expect_value(t, core.pi_status_message(&tab), "")
	// the setup sheet's harness line
	defer core.harness_installed_probe[.Claude] = nil
	defer core.harness_installed_probe[.Pi] = nil
	core.harness_installed_probe[.Pi] = proc() -> bool {return true}
	core.harness_installed_probe[.Claude] = proc() -> bool {return false}
	state.reload.pi_version = "1.3.2"
	line := core.setup_claude_line()
	testing.expect(t, strings.contains(line, "pi 1.3.2 is older than 1.4.0"), line)
	state.reload.pi_version = "1.5.0"
	testing.expect(t, !strings.contains(core.setup_claude_line(), "older than"), core.setup_claude_line())
}

// Every pi start passes the integration first: a new chat, a restart of its tab (the same path
// restores and dead-tab restarts take), and Home (home_test checks its own arguments).
@(test)
pi_starts_with_the_integration :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := pin_dir(t)
	defer os.remove_all(dir)
	core.pi_integration_override = dir
	defer core.pi_integration_override = ""
	core.pi_integration_forget()
	defer core.pi_integration_forget()
	context.allocator = tk_window_reset()
	os.set_env("SHELL", "/bin/sh")
	keep_v := state.reload.pi_version
	defer state.reload.pi_version = keep_v
	state.reload.pi_version = "" // unknown (DECKHAND_CMD replaces pi): the flag, on every machine
	argfile := fmt.tprintf("%s/args", dir)
	os.set_env("DECKHAND_CMD", fmt.tprintf(`printf '%%s\n' "$@" > %s.tmp; mv %s.tmp %s; exec sleep 30`, argfile, argfile, argfile))
	defer os.set_env("DECKHAND_CMD", "sleep 30")
	read_args :: proc(t: ^testing.T, path: string) -> string {
		for _ in 0 ..< 200 {
			if data, err := os.read_entire_file(path, context.temp_allocator); err == nil && len(data) > 0 {
				os.remove(path)
				return string(data)
			}
			time.sleep(20 * time.Millisecond)
		}
		testing.fail_now(t, "the fake pi wrote no arguments")
	}
	want := fmt.tprintf("-e\n%s/extensions/bridge\n-e\n%s/extensions/desk\n-e\n%s/extensions/guard\n--session-id\n", dir, dir, dir)
	core.run_command(core.Add_Project{cwd = "/tmp"}, {kind = .UI})
	sess := core.run_command(core.New_Chat{project_id = state.selected_project}, {kind = .UI}).created_id
	testing.expect(t, sess != 0)
	args := read_args(t, argfile)
	testing.expect(t, strings.has_prefix(args, want), args)
	testing.expect(t, !strings.contains(args, "--skill"), "the desk skill is Atlas's only")
	testing.expect(t, strings.has_suffix(args, "\n--tui-mode\nregular\n") && strings.count(args, "--tui-mode") == 1, args) // in the terminal's scrollback (pi_inline), once
	// its tab again (Restart, a restore, a dead tab's restart: start_restored_tabs)
	s := core.find_session(sess)
	tab := &s.tabs[0]
	if x := core.term_of(tab.id); x != nil {
		core.term_free(x)
		free(x)
		delete_key(&core.terms, tab.id)
	}
	testing.expect(t, core.start_pi_tab_again(s, tab))
	args = read_args(t, argfile)
	testing.expect(t, strings.has_prefix(args, fmt.tprintf("-e\n%s/extensions/bridge\n-e\n%s/extensions/desk\n", dir, dir)), args)
	testing.expect(t, strings.has_suffix(args, "\n--tui-mode\nregular\n"), args)
	// Inline mode off (Settings › Harnesses › pi): the same command line without the flag
	keep := state.settings.pi_inline_off
	defer state.settings.pi_inline_off = keep
	testing.expect(t, core.run_command(core.Set_Pi_Inline{on = false}, {kind = .UI}).ok)
	if x := core.term_of(tab.id); x != nil {
		core.term_free(x)
		free(x)
		delete_key(&core.terms, tab.id)
	}
	testing.expect(t, core.start_pi_tab_again(s, tab))
	off := read_args(t, argfile)
	testing.expectf(t, off == strings.trim_suffix(args, "--tui-mode\nregular\n"), "off: %q, on: %q", off, args)
	// on again, with default pi flags that choose a mode: a restart (which does not pass the
	// defaults, as a restore, a resume or an agent's tab) still adds nothing against them
	testing.expect(t, core.run_command(core.Set_Pi_Inline{on = true}, {kind = .UI}).ok)
	keep_flags := state.settings.harness_flags[.Pi]
	defer state.settings.harness_flags[.Pi] = keep_flags
	state.settings.harness_flags[.Pi] = "--tui-mode fullscreen"
	if x := core.term_of(tab.id); x != nil {
		core.term_free(x)
		free(x)
		delete_key(&core.terms, tab.id)
	}
	testing.expect(t, core.start_pi_tab_again(s, tab))
	chosen := read_args(t, argfile)
	testing.expectf(t, chosen == off, "default flags chose a mode: %q, want %q", chosen, off)
	for _, x in core.terms {
		core.term_free(x)
		free(x)
	}
	clear(&core.terms)
}

// The optional extensions are the user's: Set_Pi_Extension from the UI (or a saved choice coming
// back) turns one on or off; agents, scripts and pi tabs may not; a name the manifest does not list
// as optional is refused. Settings shows each with its line and default, and get_state the choices.
@(test)
pi_extensions_are_the_users :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	pin := pi_integration_for_test(t)
	defer pi_integration_test_done(pin)
	old := state.settings.pi_extensions
	defer state.settings.pi_extensions = old
	state.settings.pi_extensions = {}
	old_v := state.reload.pi_version
	defer state.reload.pi_version = old_v
	state.reload.pi_version = ""
	testing.expect(t, core.pi_extension_on("guard") && !core.pi_extension_on("extra"), "the manifest's defaults")
	testing.expect(t, core.pi_extension_on("guard"))
	testing.expect(t, !core.run_command(core.Set_Pi_Extension{name = "bridge", on = false}, {kind = .UI}).ok, "a required one")
	testing.expect(t, !core.run_command(core.Set_Pi_Extension{name = "nope", on = true}, {kind = .UI}).ok)
	testing.expect(t, !core.run_command(core.Set_Pi_Extension{name = "../x", on = true}, {kind = .UI}).ok)
	r := core.run_command(core.Set_Pi_Extension{name = "guard", on = false}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, !core.pi_extension_on("guard"))
	testing.expect(t, core.run_command(core.Set_Pi_Extension{name = "extra", on = true}, {kind = .UI}).ok)
	testing.expect_value(t, strings.join(core.pi_integration_args(), " ", context.temp_allocator), fmt.tprintf("-e %s/extensions/bridge -e %s/extensions/desk -e %s/extensions/extra", pin, pin, pin))
	// the Settings tab's rows (pi installed only) and get_state
	defer core.harness_installed_probe[.Pi] = nil
	core.harness_installed_probe[.Pi] = proc() -> bool {return true}
	rows := make([dynamic]string, context.temp_allocator)
	for x in core.settings_file_rows() do if x.group == "pi-ext" do append(&rows, fmt.tprintf("%s|%s|%s", x.label, x.detail, x.button))
	testing.expect_value(t, strings.join(rows[:], "\n", context.temp_allocator), "extra|ON · an optional one (default off; pi tabs, not jobs)|Turn off\nguard|off · on by default (default on; pi tabs, not jobs)|Turn on")
	// jobs never load them (pi --mode json gets no -e)
	for a in core.job_argv("/bin/pi", "/s", "uuid", "", "", "/pre.md", "x", .Full) do testing.expect(t, a != "-e", "a job loads no pi extensions")
	testing.expect_value(t, core.settings_group_label("pi-ext", ""), "pi extensions (Deckhand's)")
	core.harness_installed_probe[.Pi] = proc() -> bool {return false}
	for x in core.settings_file_rows() do testing.expect(t, x.group != "pi-ext", "no pi: no pi extensions group")
	st := core.state_json()
	testing.expect_value(t, core.json_path(st, "settings.pi_extensions.guard"), "false")
	testing.expect_value(t, core.json_path(st, "settings.pi_extensions.extra"), "true")
}

// A saved choice comes back on the next start (persist), also for an extension this build lacks.
@(test)
pi_extension_choices_are_saved :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old := state.settings.pi_extensions
	defer state.settings.pi_extensions = old
	state.settings.pi_extensions = {}
	testing.expect(t, core.run_command(core.Set_Pi_Extension{name = "notes", on = true}, {kind = .Internal}).ok)
	testing.expect(t, core.run_command(core.Set_Pi_Extension{name = "guardrails", on = false}, {kind = .Internal}).ok)
	text := core.workspace_json()
	testing.expect(t, strings.contains(text, `"pi_extensions":{"notes":true,"guardrails":false}`), text)
	state.settings.pi_extensions = {}
	testing.expect_value(t, core.workspace_restore(fmt.tprintf(`{{"v":%d,"settings":{{"pi_extensions":{{"notes":true,"guardrails":false}}}}}}`, core.WORKSPACE_VERSION)), "")
	testing.expect_value(t, len(state.settings.pi_extensions), 2)
	testing.expect(t, core.pi_extension_on("notes") && !core.pi_extension_on("guardrails"))
}

// Blockers name a shell's or timer's command and a subagent's task: the command log and events get
// only what kind and which id (as panel rows get only their count); the state keeps the text.
@(test)
pi_status_blockers_redacted_in_events :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	cmd := core.Pi_Status_Update{tab_id = 3, agent = .Idle, blockers = {"shell sh1: curl -H 'Authorization: Bearer abc' x", "timer wk2: check the deploy of secret-app", "subagent kit.worker", "+2 more · /shells"}}
	b := strings.builder_make(context.temp_allocator)
	core.write_command(&b, cmd, redact = true)
	got := strings.to_string(b)
	testing.expect(t, strings.contains(got, `"blockers":["shell sh1","timer wk2","subagent","<redacted>"]`), got)
	for leak in ([]string{"curl", "Bearer", "secret-app", "kit.worker", "more"}) do testing.expectf(t, !strings.contains(got, leak), "%s leaks: %s", leak, got)
	b2 := strings.builder_make(context.temp_allocator)
	core.write_command(&b2, cmd)
	testing.expect(t, strings.contains(strings.to_string(b2), "shell sh1: curl"), "unredacted for the state and the requester")
	// events (the command log and socket subscribers both write Command_Event through event_json)
	ev := core.event_json(core.Command_Event{request_id = 1, caller = {kind = .Panel, tab_id = 3}, version = 1, command = cmd, result = {ok = true}})
	testing.expect(t, strings.contains(ev, `"blockers":["shell sh1","timer wk2","subagent","<redacted>"]`), ev)
}

// Audit: before a pi tab has run, pi's version is not probed yet (reload.odin): a pi found by
// stat as new tabs find it (harness_version_of, never run) that is too old still gets no -e.
@(test)
pi_too_old_before_the_probe :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old := state.reload.pi_version
	defer state.reload.pi_version = old
	state.reload.pi_version = ""
	home := fmt.aprintf("%s/pd-pi-old-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	defer os.remove_all(home)
	bin := fmt.tprintf("%s/.pi/agent/bin", home)
	os.make_directory_all(bin)
	_ = os.write_entire_file(fmt.tprintf("%s/pi", bin), transmute([]u8)string("#!/bin/sh\nexit 1\n"))
	posix.chmod(strings.clone_to_cstring(fmt.tprintf("%s/pi", bin), context.temp_allocator), transmute(posix.mode_t)u16(0o755))
	pkg := fmt.tprintf("%s/package.json", bin)
	_ = os.write_entire_file(pkg, transmute([]u8)string(`{"name":"@earendil-works/pi-coding-agent","version":"1.3.0"}`))
	// only this HOME's managed pi: no PATH, pi not replaced
	Saved :: struct {
		name, value: string,
		had:         bool,
	}
	saved: [4]Saved
	for n, i in ([]string{"HOME", "PATH", "DECKHAND_CMD", "PI_CODING_AGENT_DIR"}) {
		v, had := os.lookup_env(n, context.allocator)
		saved[i] = {n, v, had}
	}
	defer for s in saved {
		if s.had do os.set_env(s.name, s.value)
		else do os.unset_env(s.name)
	}
	os.set_env("HOME", home)
	os.set_env("PATH", "/nonexistent")
	os.unset_env("DECKHAND_CMD")
	os.unset_env("PI_CODING_AGENT_DIR")
	testing.expect(t, core.pi_too_old(), "pi 1.3.0 by stat, not probed yet")
	dir := pin_dir(t)
	defer os.remove_all(dir)
	core.pi_integration_override = dir
	defer core.pi_integration_override = ""
	core.pi_integration_forget()
	defer core.pi_integration_forget()
	testing.expect_value(t, len(core.pi_integration_args()), 0)
	// new enough by stat: loaded
	_ = os.write_entire_file(pkg, transmute([]u8)string(`{"name":"@earendil-works/pi-coding-agent","version":"1.4.0"}`))
	testing.expect(t, !core.pi_too_old())
	testing.expect(t, len(core.pi_integration_args()) > 0)
	// the probe's answer, once there, is the one
	state.reload.pi_version = "1.3.9"
	testing.expect(t, core.pi_too_old())
}

// Scheduled jobs load only the optional `memory` extension when enabled (no interactive TUI
// extensions), and omit it when turned off in settings.
@(test)
pi_job_memory_extension_loaded_when_enabled :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_s := state^
	defer state^ = old_s
	state^ = core.State{}
	dir := pin_dir(t)
	defer os.remove_all(dir)
	mem_manifest := `{"extensions":[{"name":"bridge","required":true},{"name":"memory","required":false,"default":true,"does":"shared memory"}]}`
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/extensions.json", dir), transmute([]u8)mem_manifest) == nil)
	testing.expect(t, os.make_directory_all(fmt.tprintf("%s/extensions/memory", dir)) == nil)
	core.pi_integration_override = dir
	defer core.pi_integration_override = ""
	core.pi_integration_forget()
	defer core.pi_integration_forget()

	want_path := fmt.tprintf("%s/extensions/memory", dir)
	argv := core.job_argv("/bin/pi", "/s", "uuid", "", "", "/pre.md", "x", .Full)
	found_mem := false
	for i := 0; i < len(argv) - 1; i += 1 {
		if argv[i] == "-e" {
			testing.expect_value(t, argv[i + 1], want_path)
			found_mem = true
		}
	}
	testing.expect(t, found_mem, "job_argv loads -e .../extensions/memory when enabled")

	// Turning memory off removes -e from job_argv
	r := core.run_command(core.Set_Pi_Extension{name = "memory", on = false}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	for a in core.job_argv("/bin/pi", "/s", "uuid", "", "", "/pre.md", "x", .Full) {
		testing.expect(t, a != "-e", "job_argv omits -e when memory is off")
	}
}

// A choice applies at a tab's next start: each pi tab keeps which optional extensions it started
// with, and one that differs from the choices now is offered a restart ("pi extensions changed").
@(test)
pi_extension_change_offers_a_restart :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	pin := pi_integration_for_test(t)
	defer pi_integration_test_done(pin)
	old_s := state^
	defer state^ = old_s
	state^ = core.State{}
	tab := core.Tab{id = 7171, kind = core.Pi_Tab{}, status = .Running, agent = .Idle}
	tab.reload.started = true
	tab.reload.extras = core.pi_integration_extras() // as start_pi records it
	s := core.Open_Session{id = 7170, cwd = "/tmp"}
	append(&s.tabs, tab)
	append(&state.open_sessions, s)
	t0 := &state.open_sessions[0].tabs[0]
	state.focus_widget = "palette"
	old_frame := core.app_frames_called
	defer core.app_frames_called = old_frame
	core.app_frames_called += 1 // one frame: changing settings must invalidate the live mask immediately
	b: UI_Host_Bridge
	defer ui_bridge_destroy(&b)
	if !testing.expect(t, ui_bridge_init(&b, {ui_dir = #directory + "/../ui"})) do return
	// Exercise the actual sync, both in process (nil) and with a retained store
	// snapshot. Neither may need another inventory scan to match the restart bar.
	palette_twin :: proc(t: ^testing.T, b: ^UI_Host_Bridge, cp: ^core.Ui_Control_Plane) {
		ui_bridge_sync_views(b, state, cp)
		web, _ := core.ui_view_json(state, "actions", {web = true}, cp)
		for text, i in ([]string{b.host.views["actions"].json, web}) {
			v, err := json.parse_string(text, allocator = context.temp_allocator)
			if !testing.expect(t, err == nil) do continue
			found := false
			for item in v.(json.Object)["items"].(json.Array) {
				r := item.(json.Object)
				if r["id"].(json.String) != "restart_updated_pi" do continue
				found = true
				enabled := bool(r["enabled"].(json.Boolean))
				allowed := i == 0 || core.ui_palette_allowed("pi_restart_updated")
				testing.expectf(t, enabled == (allowed && core.restart_bar_shows()), "web=%v cp=%v enabled=%v restart=%v", i == 1, cp != nil, enabled, core.restart_bar_shows())
			}
			testing.expect(t, found)
		}
	}
	palette_twin(t, &b, nil)
	cp := core.ui_control_plane_gather(atlas = false, settings = false)
	palette_twin(t, &b, &cp)
	testing.expect(t, !core.reload_outdated(t0) && !core.restart_bar_shows())
	testing.expect(t, core.run_command(core.Set_Pi_Extension{name = "guard", on = false}, {kind = .UI}).ok)
	testing.expect(t, core.reload_outdated(t0), "started with guard, which is off now")
	palette_twin(t, &b, nil)
	palette_twin(t, &b, &cp)
	testing.expect(t, core.restart_bar_shows())
	msg, can := core.reload_message(true)
	testing.expect_value(t, msg, "pi extensions changed — Restart 1 idle tab")
	testing.expect(t, can)
	// Later hides it; another change shows it again
	testing.expect(t, core.run_command(core.Pi_Reload_Later{restart = true}, {kind = .UI}).ok)
	testing.expect(t, !core.restart_bar_shows())
	testing.expect(t, core.run_command(core.Set_Pi_Extension{name = "extra", on = true}, {kind = .UI}).ok)
	testing.expect(t, core.restart_bar_shows())
	// back as it started: nothing to restart
	testing.expect(t, core.run_command(core.Set_Pi_Extension{name = "guard", on = true}, {kind = .UI}).ok)
	testing.expect(t, core.run_command(core.Set_Pi_Extension{name = "extra", on = false}, {kind = .UI}).ok)
	testing.expect(t, !core.reload_outdated(t0) && !core.restart_bar_shows())
}

// The restart bar and palette must never probe the disk, even on their first
// frame after a change. Compare against the list used for an actual launch.
@(test)
pi_reload_extras_caches_across_frames :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := pi_integration_for_test(t)
	defer pi_integration_test_done(dir)
	saved_frames, saved_gen, old := core.app_frames_called, core.settings_gen, state^
	defer {core.app_frames_called, core.settings_gen, state^ = saved_frames, saved_gen, old}
	state^ = {}
	core.app_frames_called = 100
	state.reload.pi_version = "1.5.0"
	frame :: proc(t: ^testing.T, want: u64) {
		before := core.path_stat_calls
		for _ in 0 ..< 10 {
			core.app_frames_called += 1
			testing.expect_value(t, core.pi_reload_extras(), want)
		}
		testing.expect_value(t, core.path_stat_calls, before)
	}
	want := core.pi_integration_extras()
	testing.expect_value(t, want, u64(1 << 5))
	frame(t, want)
	core.settings_gen += 1
	frame(t, want)
	state.reload.pi_version = "1.0.0"
	frame(t, 0)
	state.reload.pi_version = "1.5.0"
	frame(t, want)
	core.pi_integration_forget()
	frame(t, 0)
	state.reload.pi_version = "" // a window replica before the probe answers
	_ = core.pi_integration_optional("1.0.0")
	frame(t, 0)
	_ = core.pi_integration_optional("1.5.0")
	frame(t, want)
	os.remove_all(fmt.tprintf("%s/extensions/guard", dir))
	_ = core.pi_integration_optional()
	frame(t, 0)
	testing.expect_value(t, core.pi_integration_extras(), u64(0))
}

// git_toplevel_fast must reject stray empty .git dirs and non-gitdir .git files (walking
// up to the enclosing real repo), accept nested real repos and valid gitfiles, and fall back
// to git_toplevel when GIT_DIR is set.
@(test)
git_toplevel_fast_edge_cases :: proc(t: ^testing.T) {
	base := fmt.tprintf("/tmp/deckhand-gitfast-%d", os.get_pid())
	os.remove_all(base)
	defer os.remove_all(base)
	outer := fmt.tprintf("%s/outer", base)
	stray_dir := fmt.tprintf("%s/stray_dir", outer)
	stray_file := fmt.tprintf("%s/stray_file", outer)
	nested := fmt.tprintf("%s/nested", outer)
	worktree := fmt.tprintf("%s/wt", outer)
	for d in ([]string{
		base, outer, fmt.tprintf("%s/.git", outer),
		stray_dir, fmt.tprintf("%s/.git", stray_dir),
		stray_file,
		nested, fmt.tprintf("%s/.git", nested),
		worktree,
	}) {
		testing.expect(t, os.make_directory(d) == nil)
	}
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/.git/HEAD", outer), transmute([]u8)string("ref: refs/heads/main\n")) == nil)
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/.git", stray_file), transmute([]u8)string("not a gitdir pointer\n")) == nil)
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/.git/HEAD", nested), transmute([]u8)string("ref: refs/heads/main\n")) == nil)
	testing.expect(t, os.write_entire_file(fmt.tprintf("%s/.git", worktree), transmute([]u8)string("gitdir: /tmp/somewhere\n")) == nil)

	real_outer := core.fs_real(outer)
	real_nested := core.fs_real(nested)
	real_wt := core.fs_real(worktree)
	testing.expect_value(t, core.git_toplevel_fast(stray_dir), real_outer)
	testing.expect_value(t, core.git_toplevel_fast(stray_file), real_outer)
	testing.expect_value(t, core.git_toplevel_fast(nested), real_nested)
	testing.expect_value(t, core.git_toplevel_fast(worktree), real_wt)
}
