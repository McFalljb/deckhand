package main

// Claude Code accounts and Claude sessions found on disk (claude_accounts.odin, claude_disk.odin;
// docs/CLAUDE-TABS.md §1b, §4c). Isolated fake HOME with purely synthetic fixtures, never real claude.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"

// The whole test binary runs in a fake HOME (made here, empty): no test may list or read the
// real ~/.claude*, whose projects/ the scans of Claude transcripts would otherwise look at.
@(init)
ca_fake_home_init :: proc "contextless" () {
	when ODIN_TEST {
		core.test_tmpdir_ensure() // in the process's own temp folder (tmpdir_test.odin)
		context = runtime.default_context()
		d := fmt.aprintf("%s/deckhand-test-home-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec)
		os.make_directory_all(d)
		buf: [posix.PATH_MAX]u8
		if r := posix.realpath(strings.clone_to_cstring(d, context.temp_allocator), raw_data(buf[:])); r != nil do d = strings.clone(string(r))
		os.set_env("HOME", d)
		os.unset_env("CLAUDE_CONFIG_DIR")
		os.unset_env("CLAUDE_CODE_PROJECT_DIR_NAME")
	}
}

@(private = "file")
CA_UI :: core.Caller{kind = .UI}
@(private = "file")
CA_SCRIPT :: core.Caller{kind = .Script}
@(private = "file")
CA_CONTROL :: core.Caller{kind = .Control}
@(private = "file")
CA_INTERNAL :: core.Caller{kind = .Internal}

@(private = "file")
Ca_Env :: struct {
	root, home, data, out, envf, argf: string,
}

@(private = "file")
ca_pure_begin :: proc(t: ^testing.T) {
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
}

@(private = "file")
ca_mkdir :: proc(root, rel: string) -> string {
	d := fmt.tprintf("%s/%s", root, rel)
	os.make_directory_all(d)
	return d
}

@(private = "file")
ca_write :: proc(path, text: string) {
	os.make_directory_all(filepath.dir(path))
	_ = os.write_entire_file(path, transmute([]u8)text)
}

@(private = "file")
ca_config :: proc(dir: string, marked := true) {
	os.make_directory_all(dir)
	ca_write(fmt.tprintf("%s/settings.json", dir), "{}\n")
	if marked do ca_write(fmt.tprintf("%s/.claude.json", dir), `{"synthetic":"never read"}`)
}

@(private = "file")
ca_drain_scan :: proc() {
	for _ in 0 ..< 500 {
		core.inbox_drain()
		if core.scan_thread == nil && !core.claude_rescan_again do break
		if core.scan_thread == nil && core.claude_rescan_again {
			core.claude_rescan_again = false
			break
		}
		time.sleep(10 * time.Millisecond)
	}
}

@(private = "file")
ca_rescan :: proc() {
	core.run_command(core.Rescan{}, CA_UI)
	for _ in 0 ..< 300 {
		core.inbox_drain()
		if core.scan_thread == nil do break
		time.sleep(10 * time.Millisecond)
	}
}

// Isolated LIFO cleanup fixture for Claude accounts & disk discovery tests.
@(private = "file")
ca_begin :: proc(t: ^testing.T) -> (env: Ca_Env, alloc: runtime.Allocator) {
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
	root := core.tk_dir(t, "dh-ca")
	env = {
		root = root,
		home = ca_mkdir(root, "home"),
		data = ca_mkdir(root, "data"),
		out  = ca_mkdir(root, "out"),
		envf = fmt.tprintf("%s/out/env", root),
		argf = fmt.tprintf("%s/out/argv", root),
	}
	empty_home := ca_mkdir(root, "empty-home")
	wd, _ := os.get_working_directory(context.temp_allocator)
	core.tk_env(t, "HOME", env.home)
	core.tk_env(t, "DECKHAND_DATA_DIR", env.data)
	core.tk_env_unset(t, "CLAUDE_CONFIG_DIR")
	core.tk_env_unset(t, "CLAUDE_CODE_PROJECT_DIR_NAME")
	core.tk_env_unset(t, "XDG_CONFIG_HOME")
	core.tk_env(t, "CODEX_HOME", ca_mkdir(root, "no-codex"))
	core.tk_env(t, "PI_CODING_AGENT_DIR", ca_mkdir(root, "no-pi"))
	core.tk_env(t, "COPILOT_HOME", ca_mkdir(root, "no-copilot"))
	core.tk_env(t, "SHELL", "/bin/sh")
	core.tk_env(t, "DECKHAND_CMD", "sleep 30")
	core.tk_env(t, "DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	core.tk_env(t, "DECKHAND_CLAUDE_CMD", fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; mv '%s.tmp' '%s'; env > '%s.tmp'; mv '%s.tmp' '%s'; exec sleep 30`, env.argf, env.argf, env.argf, env.envf, env.envf, env.envf))

	Saved :: struct {home_root, empty_home: string, cache_max: int, inline_budget: i64}
	heap := runtime.heap_allocator()
	saved := new_clone(Saved{core.home_root, strings.clone(empty_home, heap), core.claude_disk_cache_max, core.claude_disk_inline_budget}, heap)
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		s := (^Saved)(p)
		menu_close()
		ca_drain_scan()
		core.claude_disk_wait()
		when core.TEST_HOOKS do core.claude_scan_stat_fail = {}
		core.claude_disk_launching = false
		core.claude_disk_cache_max = s.cache_max
		core.claude_disk_inline_budget = s.inline_budget
		core.claude_cli_override = ""
		core.harness_installed_probe[.Claude] = nil
		core.harness_installed_probe[.Pi] = nil
		core.harness_installed_probe[.Codex] = nil
		os.unset_env("CLAUDE_CONFIG_DIR")
		os.unset_env("XDG_CONFIG_HOME")
		os.unset_env("CLAUDE_CODE_PROJECT_DIR_NAME")
		os.set_env("HOME", s.empty_home)
		core.claude_accounts_refresh()
		state.settings.claude_accounts = {}
		state.settings.codex_accounts = {}
		state.settings.claude_account_default = ""
		state.settings.claude_account_last = ""
		state.settings.home_dir = ""
		core.home_root = s.home_root
		_ = tk_window_reset()
		delete(s.empty_home, runtime.heap_allocator())
		free(s, runtime.heap_allocator())
	}, saved)

	ca_drain_scan()
	context.allocator = tk_window_reset()
	core.login_env.children = nil
	core.harness_found[.Claude] = .Yes
	core.home_root = env.data
	core.claude_disk_wait()
	core.claude_accounts_refresh()
	core.rescan_now()
	core.claude_disk_reset_publish()
	return env, runtime.heap_allocator()
}

@(private = "file")
ca_check :: proc(t: ^testing.T, loc := #caller_location) {
	when ODIN_TEST {
		accts := core.claude_accounts(.Claude)
		testing.expect_value(t, core.claude_accounts_check(accts, .Claude), "", loc)
		testing.expect_value(t, core.claude_accounts_cache_check(.Claude), "", loc)
		testing.expect_value(t, core.codex_runtime_check(), "", loc)
	}
}

@(private = "file")
ca_wait_file :: proc(path: string) -> string {
	for _ in 0 ..< 500 {
		if data, err := os.read_entire_file(path, context.temp_allocator); err == nil && len(data) > 0 do return string(data)
		time.sleep(10 * time.Millisecond)
	}
	return ""
}

@(private = "file")
ca_close :: proc(t: ^testing.T, sess: u64) {
	if s := core.find_session(sess); s != nil do for tab in s.tabs do core.run_command(core.Claude_Turn_Report{tab_id = tab.id, state = "idle"}, CA_SCRIPT)
	r := core.run_command(core.Close_Session{session = sess}, CA_UI)
	testing.expect(t, r.ok, r.error)
}

@(private = "file")
ca_labels :: proc() -> string {
	b := strings.builder_make(context.temp_allocator)
	for a, i in core.claude_accounts(.Claude) {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, a.label)
		if a.default do strings.write_byte(&b, '*')
	}
	return strings.to_string(b)
}

@(private = "file")
ca_user :: proc(cwd, text: string, meta := false, sidechain := false) -> string {
	return fmt.tprintf(`{{"parentUuid":null,"isSidechain":%v,"userType":"external","cwd":%q,"sessionId":"x","version":"2.1.317","type":"user",%s"message":{{"role":"user","content":%q}},"uuid":"u1","timestamp":"2026-11-01T10:00:00.000Z"}}`, sidechain, cwd, meta ? `"isMeta":true,` : "", text)
}

@(private = "file")
ca_assistant :: proc(cwd: string, n: int) -> string {
	return fmt.tprintf(`{{"parentUuid":"u1","isSidechain":false,"userType":"external","cwd":%q,"sessionId":"x","version":"2.1.317","type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":%q}}]}},"uuid":"a1","timestamp":"2026-11-01T10:00:00.000Z"}}`, cwd, strings.repeat("w", n, context.temp_allocator))
}

@(private = "file")
ca_transcripts :: proc(cfg, cwd: string) -> string {
	d := fmt.tprintf("%s/projects/%s", cfg, core.claude_project_slug(cwd))
	os.make_directory_all(d)
	return d
}

@(private = "file")
ca_row_text :: proc(section: core.Sort_Section = .Sessions) -> string {
	b := strings.builder_make(context.temp_allocator)
	for r, i in core.sidebar_sessions(section) {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, core.session_label(r.session^, section == .Chats))
		if r.session.claude do strings.write_string(&b, "(c)")
		if l := core.session_account_tag(r.session^); l != "" do fmt.sbprintf(&b, "[%s]", l)
	}
	return strings.to_string(b)
}

@(private = "file")
ca_touch :: proc(path: string, secs_ago: int) {
	t := time.time_add(time.now(), -time.Duration(secs_ago) * time.Second)
	os.change_times(path, t, t)
}

// ---- 1. Pure slug & row harness rules ----

@(test)
claude_slug_and_harness_properties :: proc(t: ^testing.T) {
	ca_pure_begin(t)
	Hit :: enum {Short, Long_Hashed, Bad_Utf8, Harness}
	hits: bit_set[Hit]

	long := strings.concatenate({"/a/", strings.repeat("long-dir_name.", 20, context.temp_allocator), "/end"}, context.temp_allocator)
	acc := strings.concatenate({"/x/", strings.repeat("é", 210, context.temp_allocator)}, context.temp_allocator)
	want_acc := strings.concatenate({"-x-", strings.repeat("-", 197, context.temp_allocator), "-9r1e0q"}, context.temp_allocator)
	for v in ([]struct {p, w: string, h: Hit}{
		{"/Users/me/my proj.v2", "-Users-me-my-proj-v2", .Short},
		{"/tmp/café 日本/\U0001F642x", "-tmp-caf-------x", .Short},
		{long, "-a-long-dir-name-long-dir-name-long-dir-name-long-dir-name-long-dir-name-long-dir-name-long-dir-name-long-dir-name-long-dir-name-long-dir-name-long-dir-name-long-dir-name-long-dir-name-long-dir-name-l-vtd9ux", .Long_Hashed},
		{acc, want_acc, .Long_Hashed},
		{"/a/\xff/b", "-a---b", .Bad_Utf8},
	}) {
		got := core.claude_project_slug(v.p)
		testing.expect_value(t, got, v.w)
		for ch in transmute([]u8)got do testing.expect(t, (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z') || (ch >= '0' && ch <= '9') || ch == '-')
		hits += {v.h}
	}
	testing.expect(t, core.session_harness(core.Session{claude = true}) == .Claude && core.session_harness(core.Session{}) == .Pi)
	hits += {.Harness}
	testing.expect_value(t, hits, bit_set[Hit]{.Short, .Long_Hashed, .Bad_Utf8, .Harness})
}

// ---- 2. Small-scope stateful account model + reference twin + containment/guard matrix ----

// A successful edit, even a reset to the existing label, completes the field.
@(test)
settings_account_result :: proc(t: ^testing.T) {
	b: UI_Host_Bridge
	b.pending = make([dynamic]UI_Bridge_Event)
	defer delete(b.pending)
	defer delete(b.result_json)
	for tc in ([][2]string{{"rename_claude_account", `{"account":"Work","label":"Team"}`}, {"rename_antigravity_account", `{"account":"work","label":"Team"}`},
	                       {"add_claude_account", `{"dir":"/test"}`}, {"add_antigravity_account", `{"name":"work"}`}}) {
		id := tc[0]
		event := UI_Bridge_Event{route = .Command, trust = .Bundled, kind = .Core, action_id = id, args = tc[1]}
		b.cfg.run = proc(cmd: core.Command) -> core.Result {return core.fail("another account has that name")}
		ui_bridge_dispatch(&b, event)
		testing.expect_value(t, core.json_path(b.result_json, "error"), "another account has that name")
		b.cfg.run = proc(cmd: core.Command) -> core.Result {return {ok = true}}
		ui_bridge_dispatch(&b, event)
		testing.expect_value(t, core.json_path(b.result_json, "command"), id)
		testing.expect_value(t, core.json_path(b.result_json, "ok"), "true")
	}
}

// Reveal takes the same harness and account as the Settings row, never a caller's path.
@(test)
settings_account_reveal :: proc(t: ^testing.T) {
	env, alloc := ca_begin(t)
	context.allocator = alloc
	old, reveal, focus := ui_bridge_live, win_os.reveal, state.focus_widget
	defer ui_bridge_live, win_os.reveal, state.focus_widget = old, reveal, focus
	@(static) shown: string
	win_os.reveal = proc(path: string) {shown = strings.clone(path, context.temp_allocator)}
	b: UI_Host_Bridge
	ui_bridge_live, state.focus_widget = &b, "settings"
	args := make(json.Object, context.temp_allocator)
	args["path"] = json.String(env.home)
	for h in ([]core.Harness{.Claude, .Codex, .Agy}) {
		id := core.enum_wire_name(h)
		dir := ca_mkdir(env.home, id)
		cmd: core.Command = core.Add_Claude_Account{harness = h, dir = dir, label = "team"}
		if h == .Agy do cmd = core.Add_Antigravity_Account{dir = dir, name = "team", label = "Personal"}
		r := core.run_command(cmd, CA_UI)
		if !testing.expect(t, r.ok, r.error) do return
		args["harness"] = json.String(id)
		args["account"] = json.String("team")
		b.cfg.platform, shown = "macos", ""
		testing.expect_value(t, ui_bridge_native(&b, "account_reveal", args), "")
		testing.expect_value(t, shown, dir)
		b.cfg.platform, shown = "web", ""
		testing.expect(t, ui_bridge_native(&b, "account_reveal", args) != "")
		b.cfg.platform = "macos"
		for unknown in ([]string{"", "missing", env.home}) {
			args["account"] = json.String(unknown)
			testing.expect(t, ui_bridge_native(&b, "account_reveal", args) != "")
		}
		testing.expect_value(t, shown, "")
	}
}

// Filtering uses the account identity, not a text search: Work and Workshop
// have overlapping names. Neither a bogus group nor a path broadens the list.
@(test)
settings_harness_files :: proc(t: ^testing.T) {
	env, alloc := ca_begin(t)
	context.allocator = alloc
	b: UI_Host_Bridge
	b.cfg.platform = "macos"
	b.pending = make([dynamic]UI_Bridge_Event)
	defer delete(b.pending)
	defer delete(b.result_json)
	old, focus, clip := ui_bridge_live, state.focus_widget, win_os.set_clipboard
	defer ui_bridge_live, state.focus_widget, win_os.set_clipboard = old, focus, clip
	ui_bridge_live, state.focus_widget = &b, "settings"
	for name in ([]string{"Work", "Workshop"}) {
		dir := ca_mkdir(env.home, name)
		ca_config(dir, false)
		r := core.run_command(core.Add_Claude_Account{harness = .Claude, dir = dir, label = name}, CA_UI)
		if !testing.expect(t, r.ok, r.error) do return
	}
	args := make(json.Object, context.temp_allocator)
	args["group"] = json.String("claude")
	testing.expect_value(t, ui_bridge_native(&b, "settings_files", args), "")
	list := b.result_json
	testing.expect(t, strings.contains(list, "/Work/") && strings.contains(list, "/Workshop/"), "both accounts")
	testing.expect(t, !strings.contains(list, "Codex") && !strings.contains(list, "pi (global)"), "no unrelated groups")
	args["account"] = json.String("Work")
	testing.expect_value(t, ui_bridge_native(&b, "settings_files", args), "")
	one := b.result_json
	testing.expect(t, strings.contains(one, "/Work/") && !strings.contains(one, "/Workshop/"), "one exact account")
	for invalid in ([]string{"unknown", env.home}) {
		args["account"] = json.String(invalid)
		ui_bridge_native(&b, "settings_files", args)
		testing.expect_value(t, core.json_path(b.result_json, "ok"), "false")
	}
	delete_key(&args, "account")
	args["group"] = json.String("other")
	ui_bridge_native(&b, "settings_files", args)
	testing.expect_value(t, core.json_path(b.result_json, "ok"), "false")
	delete_key(&args, "group")
	@(static) copied: string
	win_os.set_clipboard = proc(s: string) {copied = strings.clone(s, context.temp_allocator)}
	args["account"] = json.String("default")
	testing.expect_value(t, ui_bridge_native(&b, "agy_login_copy", args), "")
	testing.expect_value(t, copied, "/antigravity login default")
	args["account"] = json.String("not-a-profile")
	testing.expect(t, ui_bridge_native(&b, "agy_login_copy", args) != "")
	b.cfg.platform = "web"
	args["account"] = json.String("default")
	testing.expect(t, ui_bridge_native(&b, "agy_login_copy", args) != "")
	testing.expect(t, ui_bridge_native(&b, "settings_files", args) != "")
}

// ---- 3. Start env, stickiness, resume immutability, removed refusal & legacy unstamped ----

@(test)
claude_accounts_routing_and_legacy :: proc(t: ^testing.T) {
	env, alloc := ca_begin(t)
	context.allocator = alloc
	Hit :: enum {Env_And_Sticky, Resume_Immutable, Removed_Refused, Legacy_Unstamped}
	hits: bit_set[Hit]

	home_cfg, work := fmt.tprintf("%s/.claude", env.home), fmt.tprintf("%s/.claude-work", env.home)
	ca_config(home_cfg, marked = false)
	ca_config(work)
	ca_write(fmt.tprintf("%s/.profile", env.home), "CLAUDE_CONFIG_DIR=/wrong; export CLAUDE_CONFIG_DIR\n")
	core.claude_accounts_refresh()
	proj := ca_mkdir(env.root, "proj")
	pid := core.run_command(core.Add_Project{cwd = proj}, CA_UI).created_id

	// Start under Work overrides .profile & strips marker; next default sticky; explicit Claude keeps /wrong; agent rules
	r := core.run_command(core.New_Claude_Session{project_id = pid, account = "Work", harness = .Claude}, CA_UI)
	e := ca_wait_file(env.envf)
	testing.expect(t, r.ok && strings.contains(e, fmt.tprintf("CLAUDE_CONFIG_DIR=%s\n", work)) && !strings.contains(e, "DECKHAND_CLAUDE_ACCOUNT"))
	sid := "ca000000-0000-4000-8000-000000000001"
	core.run_command(core.Claude_Session_Report{tab_id = core.find_session(r.created_id).tabs[0].id, session_id = sid, source = "startup"}, CA_SCRIPT)
	os.remove(env.envf)
	r2 := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Claude}, CA_UI)
	testing.expect(t, r2.ok && strings.contains(ca_wait_file(env.envf), fmt.tprintf("CLAUDE_CONFIG_DIR=%s\n", work)))
	os.remove(env.envf)
	r3 := core.run_command(core.New_Claude_Session{project_id = pid, account = "Claude", harness = .Claude}, CA_UI)
	testing.expect(t, r3.ok && strings.contains(ca_wait_file(env.envf), "CLAUDE_CONFIG_DIR=/wrong\n"))
	sid_home := "5e5e5e5e-0000-4000-8000-000000000001"
	core.run_command(core.Claude_Session_Report{tab_id = core.find_session(r3.created_id).tabs[0].id, session_id = sid_home, source = "startup"}, CA_SCRIPT)
	testing.expect(t, !core.run_command(core.New_Claude_Session{project_id = pid, account = "/tmp", harness = .Claude}, CA_CONTROL).ok && !core.run_command(core.New_Claude_Session{project_id = pid, account = "nope", harness = .Claude}, CA_CONTROL).ok && core.run_command(core.New_Claude_Tab{project_id = pid, account = "work", harness = .Claude}, CA_CONTROL).ok)
	_ = ca_wait_file(env.envf)
	// A chosen default beats the latest conversation here (the shell account).
	testing.expect(t, core.run_command(core.Set_Claude_Account_Default{account = "Work", harness = .Claude}, CA_UI).ok)
	os.remove(env.envf)
	chosen := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Claude}, CA_UI)
	testing.expect(t, chosen.ok && strings.contains(ca_wait_file(env.envf), fmt.tprintf("CLAUDE_CONFIG_DIR=%s\n", work)))
	ca_close(t, chosen.created_id)
	ca_close(t, r.created_id)
	os.remove(env.envf)
	rr := core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = sid}, CA_UI)
	testing.expect(t, rr.ok && strings.contains(ca_wait_file(env.envf), fmt.tprintf("CLAUDE_CONFIG_DIR=%s\n", work)) && strings.contains(core.workspace_json(), fmt.tprintf(`"account":%q`, work)))
	ca_close(t, rr.created_id)
	hits += {.Env_And_Sticky}

	// Resume never moves a record to another account; cross-account report keeps original
	ca_close(t, r3.created_id)
	rw := core.run_command(core.New_Claude_Tab{project_id = pid, resume = sid_home, account = "Work", harness = .Claude}, CA_CONTROL)
	testing.expect(t, !rw.ok && strings.contains(rw.error, "account"))
	r4 := core.run_command(core.New_Claude_Session{project_id = pid, account = "Work", harness = .Claude}, CA_UI)
	_ = ca_wait_file(env.envf)
	core.run_command(core.Claude_Session_Report{tab_id = core.find_session(r4.created_id).tabs[0].id, session_id = sid_home, source = "resume"}, CA_SCRIPT)
	rec, _ := core.claude_record(sid_home)
	testing.expect(t, rec != nil && rec.account == home_cfg)
	ca_close(t, r4.created_id)
	hits += {.Resume_Immutable}

	// Removed account refuses both Open_Session_Cmd and New_Claude_Tab{resume}
	testing.expect(t, core.run_command(core.Remove_Claude_Account{account = "Work", harness = .Claude}, CA_UI).ok)
	r_open := core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = sid}, CA_UI)
	r_tab := core.run_command(core.New_Claude_Tab{project_id = pid, resume = sid, harness = .Claude}, CA_UI)
	testing.expect(t, !r_open.ok && strings.contains(r_open.error, "account") && !r_tab.ok && strings.contains(r_tab.error, "account"))
	ca_check(t)
	hits += {.Removed_Refused}

	// Legacy unstamped record under CLAUDE_CONFIG_DIR stays "", omitted from JSON, resumes under default
	x := fmt.tprintf("%s/Some Config", ca_mkdir(env.root, "x"))
	ca_config(x)
	os.set_env("CLAUDE_CONFIG_DIR", x)
	core.claude_accounts_refresh()
	lsid := "d0d0d0d0-0000-4000-8000-000000000001"
	lproj := ca_mkdir(env.root, "lproj")
	lpid := core.run_command(core.Add_Project{cwd = lproj}, CA_UI).created_id
	testing.expect(t, core.run_command(core.Claude_Restore_History{records = {{id = lsid, cwd = lproj, project = lproj, title = "old one", used = 1_700_000_000, harness = .Claude}}}, CA_INTERNAL).ok)
	lrec, _ := core.claude_record(lsid)
	testing.expect(t, lrec != nil && lrec.account == "")
	wjs := core.workspace_json()
	if i := strings.index(wjs, lsid); testing.expect(t, i >= 0) {
		entry := wjs[i:]
		if e_idx := strings.index_byte(entry, '}'); e_idx >= 0 do entry = entry[:e_idx]
		testing.expect(t, !strings.contains(entry, `"account"`), entry)
	}
	core.run_command(core.Select_Project{project_id = lpid}, CA_UI)
	testing.expect_value(t, ca_row_text(), "old one(c)[Claude]")
	lr := core.run_command(core.Claude_Resume{claude_session_id = lsid}, CA_UI)
	_, ltab, _ := core.find_tab(lr.created_id)
	testing.expect(t, lr.ok && ltab != nil && core.claude_account_dir(ltab.kind.(core.Claude_Tab).account, .Claude) == x)
	ca_check(t)
	hits += {.Legacy_Unstamped}
	testing.expect_value(t, hits, bit_set[Hit]{.Env_And_Sticky, .Resume_Immutable, .Removed_Refused, .Legacy_Unstamped})
}

// ---- 4. Pickers, native/web parity, Settings controls, reload scope & Setup sheet ----

// ---- 5. Claude disk listing, resume, chats, symlink, dir override & gone/created ----

@(test)
claude_disk_rows_resume_chats_and_gone :: proc(t: ^testing.T) {
	env, alloc := ca_begin(t)
	context.allocator = alloc
	Hit :: enum {Nothing_Safe, Rows_Resume, Chats_Symlink_Override, Gone_And_Subfolder}
	hits: bit_set[Hit]

	// 1. Harness missing + ~/.claude as regular file -> safe empty
	core.harness_found[.Claude] = .No
	pid0 := core.run_command(core.Add_Project{cwd = ca_mkdir(env.root, "p0")}, CA_UI).created_id
	ca_write(fmt.tprintf("%s/.claude", env.home), "not a folder")
	core.claude_accounts_refresh()
	core.run_command(core.Select_Project{project_id = pid0}, CA_UI)
	core.claude_disk_wait()
	testing.expect_value(t, ca_row_text(), "")
	os.remove(fmt.tprintf("%s/.claude", env.home))
	core.harness_found[.Claude] = .Yes
	hits += {.Nothing_Safe}

	// 2. Multi-account unicode project: title rules, mtime order, redaction, dedup & resume
	home_cfg, work := fmt.tprintf("%s/.claude", env.home), fmt.tprintf("%s/.claude-work", env.home)
	ca_config(home_cfg, marked = false)
	ca_config(work)
	core.claude_accounts_refresh()
	proj := fmt.tprintf("%s/My Proj été", ca_mkdir(env.root, "proj"))
	os.make_directory_all(proj)
	pid := core.run_command(core.Add_Project{cwd = proj}, CA_UI).created_id
	d, w := ca_transcripts(home_cfg, proj), ca_transcripts(work, proj)
	id_a, id_b, id_c := "aaaaaaaa-0000-4000-8000-000000000001", "bbbbbbbb-0000-4000-8000-000000000002", "cccccccc-0000-4000-8000-000000000003"
	id_s, id_n := "dddddddd-0000-4000-8000-000000000004", "eeeeeeee-0000-4000-8000-000000000005"
	ca_write(fmt.tprintf("%s/%s.jsonl", d, id_a), strings.join({`{"type":"summary","summary":"Old summary","leafUuid":"x"}`, ca_user(proj, "<command-name>/clear</command-name>"), ca_user(proj, "Caveat", meta = true), ca_user(proj, "fix the login bug\nsecond line"), ""}, "\n", context.temp_allocator))
	ca_write(fmt.tprintf("%s/%s.jsonl", d, id_b), strings.join({ca_user(proj, "first prompt"), `{"type":"custom-title","customTitle":"Named by me","sessionId":"b"}`, ""}, "\n", context.temp_allocator))
	ca_write(fmt.tprintf("%s/%s.jsonl", w, id_c), strings.join({ca_user(proj, "work thing"), ""}, "\n", context.temp_allocator))
	ca_write(fmt.tprintf("%s/%s.jsonl", d, id_s), strings.join({ca_user(proj, "sidechain", sidechain = true), ""}, "\n", context.temp_allocator))
	ca_write(fmt.tprintf("%s/agent-1234abcd.jsonl", d), ca_user(proj, "subagent"))
	ca_write(fmt.tprintf("%s/%s/subagents/agent-1.jsonl", d, id_a), ca_user(proj, "subagent2"))
	ca_write(fmt.tprintf("%s/%s.jsonl", d, id_n), strings.join({ca_user(proj, "meta only", meta = true), ""}, "\n", context.temp_allocator))
	ca_touch(fmt.tprintf("%s/%s.jsonl", d, id_a), 300)
	ca_touch(fmt.tprintf("%s/%s.jsonl", d, id_b), 200)
	ca_touch(fmt.tprintf("%s/%s.jsonl", w, id_c), 100)
	ca_touch(fmt.tprintf("%s/%s.jsonl", d, id_n), 400)
	core.run_command(core.Select_Project{project_id = pid}, CA_UI)
	core.claude_disk_wait()
	testing.expect_value(t, ca_row_text(), "work thing(c)[Work],Named by me(c)[Claude],fix the login bug(c)[Claude],Untitled Claude session(c)[Claude]")
	snap := core.state_json()
	testing.expect(t, strings.contains(snap, `"found":true`) && !strings.contains(snap, ".jsonl"))
	r := core.run_command(core.New_Claude_Session{project_id = pid, account = "Claude", harness = .Claude}, CA_UI)
	_ = ca_wait_file(env.envf) // drain async shell write before removing envf below
	core.run_command(core.Claude_Session_Report{tab_id = core.find_session(r.created_id).tabs[0].id, session_id = id_b, source = "resume"}, CA_SCRIPT)
	core.run_command(core.Select_Project{project_id = pid}, CA_UI)
	core.claude_disk_wait()
	testing.expect_value(t, strings.count(ca_row_text(), "(c)"), 4)
	ca_close(t, r.created_id)
	os.remove(env.argf)
	os.remove(env.envf)
	rr := core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = id_c}, CA_UI)
	testing.expect(t, rr.ok && strings.contains(ca_wait_file(env.argf), fmt.tprintf("--resume\n%s/projects/%s/%s.jsonl\n", work, core.claude_project_slug(proj), id_c)) && strings.contains(ca_wait_file(env.envf), fmt.tprintf("CLAUDE_CONFIG_DIR=%s\n", work)))
	rec, _ := core.claude_record(id_c)
	testing.expect(t, rec != nil && rec.account == work && rec.project == proj && rec.title == "work thing")
	testing.expect(t, !core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = "../../x"}, CA_CONTROL).ok && !core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = "00000000-0000-4000-8000-00000000dead"}, CA_CONTROL).ok)
	ca_close(t, rr.created_id)
	hits += {.Rows_Resume}

	// 3. Chats resume without --permission-mode, symlinked project, and CLAUDE_CODE_PROJECT_DIR_NAME
	cli := fmt.tprintf("%s/deckhand-cli", ca_mkdir(env.root, "cli"))
	ca_write(cli, "#!/bin/sh\nexit 0\n")
	core.claude_cli_override = cli
	chats := core.chats_project()
	if testing.expect(t, chats != nil) {
		os.make_directory_all(chats.cwd)
		cid := "12121212-0000-4000-8000-000000000007"
		ca_write(fmt.tprintf("%s/%s.jsonl", ca_transcripts(home_cfg, chats.cwd), cid), strings.join({ca_user(chats.cwd, "shell chat"), ""}, "\n", context.temp_allocator))
		core.rescan_now()
		core.claude_disk_wait()
		testing.expect_value(t, ca_row_text(.Chats), "shell chat(c)[Claude]")
		os.remove(env.argf)
		rc := core.run_command(core.Open_Session_Cmd{project_id = core.chats_project().id, pi_session_id = cid}, CA_UI)
		argv := ca_wait_file(env.argf)
		testing.expect(t, rc.ok && strings.contains(argv, cid) && !strings.contains(argv, "--permission-mode"))
		ca_close(t, rc.created_id)
	}
	real := ca_mkdir(env.root, "real")
	link := fmt.tprintf("%s/link to it", ca_mkdir(env.root, "links"))
	posix.symlink(strings.clone_to_cstring(real, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator))
	lpid := core.run_command(core.Add_Project{cwd = link}, CA_UI).created_id
	ca_write(fmt.tprintf("%s/56565656-0000-4000-8000-000000000009.jsonl", ca_transcripts(home_cfg, real)), strings.join({ca_user(real, "via real"), ""}, "\n", context.temp_allocator))
	core.run_command(core.Select_Project{project_id = lpid}, CA_UI)
	core.claude_disk_wait()
	testing.expect_value(t, ca_row_text(), "via real(c)[Claude]")
	os.set_env("CLAUDE_CODE_PROJECT_DIR_NAME", "jobs")
	core.claude_accounts_refresh()
	op := ca_mkdir(env.root, "ovr-proj")
	opid := core.run_command(core.Add_Project{cwd = op}, CA_UI).created_id
	shared := fmt.tprintf("%s/projects/jobs", work)
	ca_write(fmt.tprintf("%s/abababab-0000-4000-8000-00000000000d.jsonl", shared), strings.join({ca_user(op, "mine"), ""}, "\n", context.temp_allocator))
	ca_write(fmt.tprintf("%s/cdcdcdcd-0000-4000-8000-00000000000e.jsonl", shared), strings.join({ca_user("/other/project", "theirs"), ""}, "\n", context.temp_allocator))
	core.run_command(core.Select_Project{project_id = opid}, CA_UI)
	core.claude_disk_wait()
	testing.expect_value(t, ca_row_text(), "mine(c)[Work]")
	os.set_env("CLAUDE_CODE_PROJECT_DIR_NAME", "../x")
	testing.expect_value(t, core.claude_project_dir_override(work), "")
	os.unset_env("CLAUDE_CODE_PROJECT_DIR_NAME")
	hits += {.Chats_Symlink_Override}

	// 4. Gone & created birth time + subfolder cwd without reported transcript_path stays !gone
	gp := ca_mkdir(env.root, "gonep")
	gsub := fmt.tprintf("%s/sub", gp)
	os.make_directory_all(gsub)
	gpid := core.run_command(core.Add_Project{cwd = gp}, CA_UI).created_id
	gsid, gsid2 := "9a9a9a9a-0000-4000-8000-00000000000c", "50b50b50-0000-4000-8000-000000000001"
	rg1 := core.run_command(core.New_Claude_Session{project_id = gpid, account = "Claude", harness = .Claude}, CA_UI)
	tp := fmt.tprintf("%s/%s.jsonl", ca_transcripts(home_cfg, gp), gsid)
	ca_write(tp, strings.join({ca_user(gp, "kept"), ""}, "\n", context.temp_allocator))
	core.run_command(core.Claude_Session_Report{tab_id = core.find_session(rg1.created_id).tabs[0].id, session_id = gsid, source = "startup", transcript_path = tp}, CA_SCRIPT)
	core.run_command(core.Claude_Turn_Report{tab_id = core.find_session(rg1.created_id).tabs[0].id, state = "submitted", title = "kept"}, CA_SCRIPT)
	ca_close(t, rg1.created_id)
	core.run_command(core.Select_Project{project_id = gpid}, CA_UI)
	core.claude_disk_wait()
	rows := core.sidebar_sessions(.Sessions)
	fi, _ := os.stat(tp, context.temp_allocator)
	testing.expect(t, len(rows) == 1 && !rows[0].session.gone && rows[0].session.when_ == core.utc_minute(fi.creation_time))
	os.remove(tp)
	ca_rescan()
	core.claude_disk_wait()
	rows = core.sidebar_sessions(.Sessions)
	testing.expect(t, len(rows) == 1 && rows[0].session.gone && strings.contains(core.state_json(), `"gone":true`))
	rg2 := core.run_command(core.New_Claude_Session{project_id = gpid, cwd = gsub, account = "Claude", harness = .Claude}, CA_UI)
	core.run_command(core.Claude_Session_Report{tab_id = core.find_session(rg2.created_id).tabs[0].id, session_id = gsid2, source = "startup"}, CA_SCRIPT)
	core.run_command(core.Claude_Turn_Report{tab_id = core.find_session(rg2.created_id).tabs[0].id, state = "submitted", title = "in sub"}, CA_SCRIPT)
	ca_close(t, rg2.created_id)
	ca_write(fmt.tprintf("%s/%s.jsonl", ca_transcripts(home_cfg, gsub), gsid2), strings.join({ca_user(gsub, "in sub"), ""}, "\n", context.temp_allocator))
	core.run_command(core.Select_Project{project_id = gpid}, CA_UI)
	core.claude_disk_wait()
	fsub := core.claude_disk_of(gsid2)
	testing.expect(t, fsub == nil || !fsub.gone)
	ca_check(t)
	hits += {.Gone_And_Subfolder}
	testing.expect_value(t, hits, bit_set[Hit]{.Nothing_Safe, .Rows_Resume, .Chats_Symlink_Override, .Gone_And_Subfolder})
}

// ---- 6. Claude-only project discovery, never-home, fail-closed, restore & concurrent rescan ----

@(test)
claude_disk_projects_restore_and_concurrency :: proc(t: ^testing.T) {
	env, alloc := ca_begin(t)
	context.allocator = alloc
	Hit :: enum {Startup_Zero, Fail_Closed, Discovered_Never_Home, Restore_And_Drop, Rescan_During}
	hits: bit_set[Hit]

	work := fmt.tprintf("%s/.claude-work", env.home)
	ca_config(work)
	core.claude_accounts_refresh()
	base := ca_mkdir(env.root, "base")
	mine, only := fmt.tprintf("%s/mine", base), fmt.tprintf("%s/mine/claude only é", base)
	os.make_directory_all(only)
	ca_write(fmt.tprintf("%s/78787878-0000-4000-8000-00000000000a.jsonl", ca_transcripts(work, only)), strings.join({ca_user(only, "hello"), ""}, "\n", context.temp_allocator))
	ca_write(fmt.tprintf("%s/78787878-0000-4000-8000-0000000000a1.jsonl", ca_transcripts(work, env.home)), strings.join({ca_user(env.home, "in home"), ""}, "\n", context.temp_allocator))
	ca_write(fmt.tprintf("%s/projects/-not-a-real-place/89898989-0000-4000-8000-00000000000b.jsonl", work), strings.join({ca_user("/somewhere/else", "x"), ""}, "\n", context.temp_allocator))

	before := core.claude_disk_bytes_read
	core.rescan_now(claude = false)
	testing.expect(t, core.claude_disk_bytes_read == before && core.project_by_cwd(only) == nil && core.claude_startup_rescan_due())
	hits += {.Startup_Zero}

	testing.expect(t, core.run_command(core.Add_Project{cwd = mine}, CA_UI).ok)
	when core.TEST_HOOKS {
		for fail in ([2][2]bool{{true, false}, {false, true}}) {
			core.claude_scan_stat_fail = {candidate = fail[0], home = fail[1]}
			core.rescan_now()
			testing.expect(t, core.project_by_cwd(only) == nil && core.project_by_cwd(mine) != nil)
		}
		core.claude_scan_stat_fail = {}
		hits += {.Fail_Closed}
	}

	core.rescan_now()
	p := core.project_by_cwd(only)
	testing.expect(t, p != nil && core.project_by_cwd("/somewhere/else") == nil && core.project_by_cwd("/not/a/real/place") == nil && core.project_by_cwd(env.home) == nil)
	if p != nil {
		core.run_command(core.Select_Project{project_id = p.id}, CA_UI)
		core.claude_disk_wait()
		testing.expect_value(t, ca_row_text(), "hello(c)[Work]")
	}
	testing.expect(t, core.run_command(core.Add_Project{cwd = env.home}, CA_UI).ok)
	core.rescan_now()
	testing.expect(t, core.project_by_cwd(env.home) != nil && !core.project_by_cwd(env.home).claude)
	hits += {.Discovered_Never_Home}

	core.run_command(core.Select_Project{project_id = core.project_by_cwd(mine).id}, CA_UI)
	text := core.workspace_json()
	state.projects, state.selected_project = {}, 0
	core.rescan_now(claude = false)
	core.claude_disk_launching = true
	before = core.claude_disk_bytes_read
	testing.expect_value(t, core.workspace_restore(text), "")
	core.claude_disk_launching = false
	po := core.project_by_cwd(only)
	testing.expect(t, core.claude_disk_bytes_read == before && po != nil && !po.by_hand && core.find_project(state.selected_project).cwd == mine)
	testing.expect(t, core.run_command(core.Remove_Claude_Account{account = "Work", harness = .Claude}, CA_UI).ok)
	text = core.workspace_json()
	state.projects, state.selected_project = {}, 0
	core.rescan_now(claude = false)
	testing.expect(t, core.workspace_restore(text) == "" && core.claude_startup_rescan_due())
	ca_rescan()
	testing.expect(t, core.project_by_cwd(only) == nil && core.project_by_cwd(mine) != nil)
	hits += {.Restore_And_Drop}

	ca_config(fmt.tprintf("%s/.claude", env.home))
	core.claude_accounts_refresh()
	ca_drain_scan()
	core.claude_rescan_again = false
	testing.expect(t, core.run_command(core.Rescan{}, CA_UI).ok)
	if testing.expect(t, core.scan_thread != nil) {
		n, ptr := len(core.claude_scan_dirs), raw_data(core.claude_scan_dirs)
		core.rescan_now()
		testing.expect(t, core.claude_rescan_again && len(core.claude_scan_dirs) == n && raw_data(core.claude_scan_dirs) == ptr)
		hits += {.Rescan_During}
	}
	ca_drain_scan()
	ca_check(t)
	want_hits := bit_set[Hit]{.Startup_Zero, .Discovered_Never_Home, .Restore_And_Drop, .Rescan_During}
	when core.TEST_HOOKS do want_hits += {.Fail_Closed}
	testing.expect_value(t, hits, want_hits)
}

// ---- 7. Adversarial JSON, read/parse budget, cache eviction, 500-folder scale & rescan bounds ----

@(test)
claude_disk_adversarial_budget_and_bounds :: proc(t: ^testing.T) {
	env, alloc := ca_begin(t)
	context.allocator = alloc
	Hit :: enum {Budget_And_Long, Deep_And_Quote, Few_Parses, Cache_Evicts, Scale_500, Rescans_Bounded}
	hits: bit_set[Hit]

	cfg := fmt.tprintf("%s/.claude", env.home)
	ca_config(cfg)
	core.claude_accounts_refresh()

	// 1. 4 MB transcript (<= 2 * CLAUDE_DISK_CHUNK) & 1 MB single line (<= 4 * CLAUDE_DISK_CHUNK)
	{
		p1 := ca_mkdir(env.root, "budget")
		pid1 := core.run_command(core.Add_Project{cwd = p1}, CA_UI).created_id
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, ca_user(p1, "the long one"))
		strings.write_byte(&b, '\n')
		filler := fmt.tprintf(`{{"type":"assistant","message":{{"content":"%s"}}}}`, strings.repeat("x", 1000, context.temp_allocator))
		for _ in 0 ..< 4000 {
			strings.write_string(&b, filler)
			strings.write_byte(&b, '\n')
		}
		ca_write(fmt.tprintf("%s/34343434-0000-4000-8000-000000000008.jsonl", ca_transcripts(cfg, p1)), strings.to_string(b))
		b0 := core.claude_disk_bytes_read
		core.run_command(core.Select_Project{project_id = pid1}, CA_UI)
		core.claude_disk_wait()
		testing.expect(t, ca_row_text() == "the long one(c)" && core.claude_disk_bytes_read - b0 <= 2 * core.CLAUDE_DISK_CHUNK)

		p2 := ca_mkdir(env.root, "longline")
		pid2 := core.run_command(core.Add_Project{cwd = p2}, CA_UI).created_id
		ca_write(fmt.tprintf("%s/10ad10ad-0000-4000-8000-000000000001.jsonl", ca_transcripts(cfg, p2)), strings.join({ca_user(p2, strings.repeat("x", 1 << 20, context.temp_allocator)), ca_user(p2, "short"), ""}, "\n", context.temp_allocator))
		b0 = core.claude_disk_bytes_read
		core.run_command(core.Select_Project{project_id = pid2}, CA_UI)
		core.claude_disk_wait()
		testing.expect(t, core.claude_disk_bytes_read - b0 <= 4 * core.CLAUDE_DISK_CHUNK && strings.contains(ca_row_text(), "(c)"))
		hits += {.Budget_And_Long}
	}

	// 2. 20k-deep array & single-quoted '"' + 30k-deep brackets rejected safely; following line parsed
	for c in ([]struct {tag, id, kp, after: string, depth: int}{
		{"deep", "dee0dee0-0000-4000-8000-000000000001", `"isSidechain":false,"a":`, "after deep", 20_000},
		{"sq", "a0a0a0a0-0000-4000-8000-000000000001", `'"':`, "after quote", 30_000},
	}) {
		p := ca_mkdir(env.root, c.tag)
		pid := core.run_command(core.Add_Project{cwd = p}, CA_UI).created_id
		b := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&b, `{{"type":"user","cwd":%q,%s`, p, c.kp)
		for _ in 0 ..< c.depth do strings.write_byte(&b, '[')
		for _ in 0 ..< c.depth do strings.write_byte(&b, ']')
		fmt.sbprintf(&b, "}}\n%s\n", ca_user(p, c.after))
		ca_write(fmt.tprintf("%s/%s.jsonl", ca_transcripts(cfg, p), c.id), strings.to_string(b))
		core.run_command(core.Select_Project{project_id = pid}, CA_UI)
		core.claude_disk_wait()
		testing.expect_value(t, ca_row_text(), fmt.tprintf("%s(c)", c.after))
		f, ok := core.claude_disk_lookup(core.find_project(pid), c.id)
		testing.expect(t, !ok || f.title != "")
	}
	core.claude_scan_prepare()
	projs := make([dynamic]core.Project, context.temp_allocator)
	core.claude_scan_projects(&projs)
	// budget + deep + sq discovered (1 MB first line exceeds 8 KB scan head)
	testing.expect_value(t, len(projs), 3)
	hits += {.Deep_And_Quote}

	// 3. Few-parses title precedence (<= 256 KB inline, <= 20 lines parsed)
	{
		p := ca_mkdir(env.root, "fewparse")
		dir := ca_transcripts(cfg, p)
		body := make([dynamic]string, context.temp_allocator)
		for _ in 0 ..< 400 do append(&body, ca_assistant(p, 600))
		meta := ca_user(p, "<command-name>/clear</command-name>")
		ren, ai := `{"type":"custom-title","customTitle":"My rename","sessionId":"x"}`, `{"type":"ai-title","aiTitle":"Claude's own","sessionId":"x"}`
		join :: proc(parts: ..[]string) -> string {
			all := make([dynamic]string, context.temp_allocator)
			for x in parts do append(&all, ..x)
			append(&all, "")
			return strings.join(all[:], "\n", context.temp_allocator)
		}
		ca_write(fmt.tprintf("%s/71717171-0000-4000-8000-000000000001.jsonl", dir), join({meta, ca_user(p, "first")}, body[:], {ai, ren}, body[:20]))
		ca_write(fmt.tprintf("%s/71717171-0000-4000-8000-000000000002.jsonl", dir), join({ca_user(p, "only prompt")}, body[:], {ai}))
		ca_write(fmt.tprintf("%s/71717171-0000-4000-8000-000000000003.jsonl", dir), join({meta, ai}, body[:30]))
		l0, i0 := core.claude_disk_lines_parsed, core.claude_disk_inline_read
		pid := core.run_command(core.Add_Project{cwd = p}, CA_UI).created_id
		core.run_command(core.Select_Project{project_id = pid}, CA_UI)
		core.claude_disk_wait()
		core.claude_disk_wait()
		got := make(map[string]string, context.temp_allocator)
		for f in state.claude_disk do if f.listed do got[f.id] = f.title
		testing.expect(t, got["71717171-0000-4000-8000-000000000001"] == "My rename" && got["71717171-0000-4000-8000-000000000002"] == "only prompt" && got["71717171-0000-4000-8000-000000000003"] == "Claude's own")
		testing.expect(t, core.claude_disk_inline_read - i0 <= 256 * 1024 && core.claude_disk_lines_parsed - l0 <= 20)
		hits += {.Few_Parses}
	}

	// 4. Full title cache eviction without loop
	{
		old_max, old_bud := core.claude_disk_cache_max, core.claude_disk_inline_budget
		core.claude_disk_cache_max, core.claude_disk_inline_budget = 6, 0
		for k in 0 ..< 2 {
			ep := ca_mkdir(env.root, k == 0 ? "ev0" : "ev1")
			epid := core.run_command(core.Add_Project{cwd = ep}, CA_UI).created_id
			cnt := k == 0 ? 6 : 5
			for i in 0 ..< cnt do ca_write(fmt.tprintf("%s/cace%04x-0000-4000-8000-00000000000%d.jsonl", ca_transcripts(cfg, ep), i, k), strings.join({ca_user(ep, fmt.tprintf("t%d", i)), ""}, "\n", context.temp_allocator))
			core.run_command(core.Select_Project{project_id = epid}, CA_UI)
			core.claude_disk_wait()
			core.claude_disk_wait()
			n := 0
			for f in state.claude_disk do if f.listed && f.title != "" do n += 1
			testing.expect_value(t, n, cnt)
		}
		core.claude_disk_cache_max, core.claude_disk_inline_budget = old_max, old_bud
		hits += {.Cache_Evicts}
	}

	// 5. 500-folder discovery scale + 0-byte warm rescan
	{
		os.remove_all(fmt.tprintf("%s/projects", cfg))
		base := ca_mkdir(env.root, "many")
		pad := strings.repeat("p", 100_000, context.temp_allocator)
		for i in 0 ..< 500 {
			cwd := fmt.tprintf("%s/p%d", base, i)
			ca_write(fmt.tprintf("%s/%08x-0000-4000-8000-000000000001.jsonl", ca_transcripts(cfg, cwd), i), strings.join({ca_user(cwd, "hello"), ca_user(cwd, pad), ""}, "\n", context.temp_allocator))
		}
		core.claude_scan_prepare()
		b0, start := core.claude_disk_bytes_read, time.tick_now()
		clear(&projs)
		core.claude_scan_projects(&projs)
		testing.expect(t, len(projs) == 500 && core.claude_disk_bytes_read - b0 <= 500 * 8192 && time.tick_since(start) < 2 * time.Second)
		b0 = core.claude_disk_bytes_read
		clear(&projs)
		core.claude_scan_projects(&projs)
		testing.expect(t, core.claude_disk_bytes_read - b0 == 0 && len(projs) == 500)
		hits += {.Scale_500}
	}

	// 6. Worker publish rescans bounded while draining 120 large transcripts
	{
		core.claude_disk_inline_budget = 0
		p := ca_mkdir(env.root, "rescans")
		dir := ca_transcripts(cfg, p)
		body := make([dynamic]string, context.temp_allocator)
		for _ in 0 ..< 300 do append(&body, ca_assistant(p, 600))
		text := strings.join({ca_user(p, "hello"), strings.join(body[:], "\n", context.temp_allocator), ""}, "\n", context.temp_allocator)
		for i in 0 ..< 120 do ca_write(fmt.tprintf("%s/%08x-0000-4000-8000-000000000009.jsonl", dir, i), text)
		r0, start := core.claude_disk_rescans, time.tick_now()
		pid := core.run_command(core.Add_Project{cwd = p}, CA_UI).created_id
		core.run_command(core.Select_Project{project_id = pid}, CA_UI)
		for _ in 0 ..< 20_000 {
			core.claude_disk_tick()
			if !core.claude_disk_busy() do break
			time.sleep(500 * time.Microsecond)
		}
		core.claude_disk_wait()
		took := max(time.tick_since(start), time.Duration(0))
		rescans := core.claude_disk_rescans - r0
		titled := 0
		for f in state.claude_disk do if f.listed && f.title == "hello" do titled += 1
		max_r := 4 + int((took + core.FOUND_PUBLISH_EVERY - 1) / core.FOUND_PUBLISH_EVERY)
		testing.expect(t, titled == 120 && rescans <= max_r)
		hits += {.Rescans_Bounded}
	}
	ca_check(t)
	testing.expect_value(t, hits, bit_set[Hit]{.Budget_And_Long, .Deep_And_Quote, .Few_Parses, .Cache_Evicts, .Scale_500, .Rescans_Bounded})
}
