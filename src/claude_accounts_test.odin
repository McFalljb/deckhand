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
Ca_Env :: struct {
	root, home, data, out, envf, argf: string,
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
		core.harness_cli_override = ""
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
ca_labels :: proc() -> string {
	b := strings.builder_make(context.temp_allocator)
	for a, i in core.claude_accounts(.Claude) {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, a.label)
		if a.default do strings.write_byte(&b, '*')
	}
	return strings.to_string(b)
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
