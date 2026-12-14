package core

// The headless UI host's supervisor (ui_supervisor.odin) against fake hosts (sh scripts started
// exactly as the real one is): every teardown tells a subscribed browser (ui.reset) and queues
// nothing for a host that is gone; a dead host's pipe is an error, never SIGPIPE; a stop never
// blocks the tick, and a host that ignores SIGTERM is killed and reaped (no zombie); a dropped
// link's client is unsubscribed at the host; the user's look reaches a running host; the
// bundled ui/ folder is never looked for outside the install or a repository build.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
uist_n: int

// A fake deckhand-ui-host: body run by sh (its args: --config-fd N --keepalive-fd M).
@(private = "file")
uist_fake :: proc(body: string) -> string {
	uist_n += 1
	path := fmt.tprintf("/tmp/deckhand-uisup-%d-%d.sh", posix.getpid(), uist_n)
	_ = os.write_entire_file(path, transmute([]u8)fmt.tprintf("#!/bin/sh\n%s\n", body))
	posix.chmod(strings.clone_to_cstring(path, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})
	return path
}

@(private = "file")
uist_start :: proc(t: ^testing.T, bin: string) -> bool {
	ui_sup = Ui_Supervisor{stdin_fd = -1, stdout_fd = -1, keepalive_fd = -1, bin_override = bin, dir_override = #directory + "/../../ui"}
	err := ui_supervisor_start()
	testing.expectf(t, err == "", "starts: %s", err)
	return err == ""
}

// A pid that has not exited (alive: not even a zombie yet).
@(private = "file")
uist_alive :: proc(pid: i32) -> bool {
	si: posix.siginfo_t
	return posix.waitid(.P_PID, posix.id_t(pid), &si, {.EXITED, .NOHANG, .NOWAIT}) == 0 && si.si_pid == 0
}

// Frees what a test's supervisor made (the saved one comes back after).
@(private = "file")
uist_free :: proc() {
	for len(ui_sup.stopping) > 0 do ui_supervisor_reap()
	for k in ui_sup.subscribers do delete(k)
	for k in ui_sup.sent do delete(k)
	delete(ui_sup.subscribers)
	delete(ui_sup.sent)
	delete(ui_sup.rbuf)
	delete(ui_sup.wbuf)
	delete(ui_sup.stopping)
	delete(ui_sup.sent_look)
}

// A pid that is gone and reaped (kill(pid, 0) fails: not even a zombie).
@(private = "file")
uist_gone :: proc(pid: i32) -> bool {
	return posix.kill(posix.pid_t(pid), posix.Signal(0)) != .OK
}

@(test)
ui_supervisor_stop_resets_subscribers :: proc(t: ^testing.T) {
	saved := ui_sup
	defer ui_sup = saved
	defer uist_free()
	bin := uist_fake("exec sleep 30") // never reads its input
	defer os.remove(bin)
	if !uist_start(t, bin) do return
	ui_sup.subscribers[strings.clone("w1")] = true
	line := strings.repeat("x", 1 << 20, context.temp_allocator)
	for i := 0; i < 40 && ui_supervisor_running(); i += 1 do ui_supervisor_write(line)
	testing.expect(t, !ui_supervisor_running(), "a host that does not read is stopped")
	testing.expect_value(t, ui_sup.resets, 1)
	testing.expect_value(t, len(ui_sup.subscribers), 0)
	// nothing is queued for a host that is not running (the next one would run it)
	ui_supervisor_write(`{"type":"ui.event"}`)
	testing.expect_value(t, len(ui_sup.wbuf), 0)
}

@(test)
ui_supervisor_survives_a_dead_host :: proc(t: ^testing.T) {
	saved := ui_sup
	defer ui_sup = saved
	defer uist_free()
	bin := uist_fake("exit 0")
	defer os.remove(bin)
	if !uist_start(t, bin) do return
	ui_sup.subscribers[strings.clone("w1")] = true
	// its stdout closes when it exits
	for i := 0; i < 300; i += 1 {
		pfd := [1]posix.pollfd{{fd = ui_sup.stdout_fd, events = {.IN}}}
		if posix.poll(&pfd[0], 1, 10) > 0 do break
	}
	time.sleep(20 * time.Millisecond)
	ui_supervisor_write(strings.repeat("y", 300_000, context.temp_allocator)) // EPIPE, not SIGPIPE
	testing.expect(t, !ui_supervisor_running(), "a write error stops it")
	testing.expect_value(t, ui_sup.resets, 1)
	testing.expect_value(t, ui_sup.last_reset, "host_restart")
	for i := 0; i < 300 && len(ui_sup.stopping) > 0; i += 1 {
		ui_supervisor_reap()
		time.sleep(10 * time.Millisecond)
	}
	testing.expect_value(t, len(ui_sup.stopping), 0)
}

@(test)
ui_supervisor_stop_never_blocks_and_reaps :: proc(t: ^testing.T) {
	saved := ui_sup
	defer ui_sup = saved
	defer uist_free()
	bin := uist_fake("trap '' TERM\nwhile :; do sleep 1; done")
	defer os.remove(bin)
	if !uist_start(t, bin) do return
	pid := ui_sup.pid
	time.sleep(500 * time.Millisecond) // the trap is set
	testing.expect(t, uist_alive(pid), "it runs")
	t0 := time.tick_now()
	ui_supervisor_stop()
	testing.expectf(t, time.tick_since(t0) < 100 * time.Millisecond, "stop returns at once (%v)", time.tick_since(t0))
	time.sleep(200 * time.Millisecond)
	testing.expect(t, uist_alive(pid), "it ignores SIGTERM")
	for i := 0; i < 400 && !uist_gone(pid); i += 1 {
		ui_supervisor_tick() // reaps (SIGKILL after the grace) even with no host running
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, uist_gone(pid), "killed and reaped: no zombie")
	testing.expect_value(t, len(ui_sup.stopping), 0)
}

// What the host's stdin got (a fake that copies it to a file).
@(private = "file")
uist_input :: proc(out: string, want: string) -> string {
	for i := 0; i < 300; i += 1 {
		data, _ := os.read_entire_file(out, context.temp_allocator)
		if strings.contains(string(data), want) do return string(data)
		time.sleep(10 * time.Millisecond)
	}
	data, _ := os.read_entire_file(out, context.temp_allocator)
	return string(data)
}

@(test)
ui_supervisor_unsubscribes_a_dropped_link :: proc(t: ^testing.T) {
	saved := ui_sup
	defer ui_sup = saved
	defer uist_free()
	out := fmt.tprintf("/tmp/deckhand-uisup-%d-in.txt", posix.getpid())
	defer os.remove(out)
	bin := uist_fake(fmt.tprintf("exec cat > '%s'", out))
	defer os.remove(bin)
	if !uist_start(t, bin) do return
	defer ui_supervisor_stop()
	ui_sup.subscribers[strings.clone("w77")] = true
	ui_supervisor_link_check() // no browser link now: w77 went
	testing.expect_value(t, len(ui_sup.subscribers), 0)
	got := uist_input(out, `"client":"w77"`)
	testing.expectf(t, strings.contains(got, `{"type":"ui.unsubscribe","client":"w77"}`), "the host is told: %q", got)
}

@(test)
ui_supervisor_sends_the_look :: proc(t: ^testing.T) {
	saved := ui_sup
	defer ui_sup = saved
	defer uist_free()
	saved_theme := state.settings.theme
	defer state.settings.theme = saved_theme
	out := fmt.tprintf("/tmp/deckhand-uisup-%d-look.txt", posix.getpid())
	defer os.remove(out)
	bin := uist_fake(fmt.tprintf("exec cat > '%s'", out))
	defer os.remove(bin)
	state.settings.theme = .Graphite
	if !uist_start(t, bin) do return
	defer ui_supervisor_stop()
	testing.expect_value(t, ui_sup.sent_look, "deckhand.graphite")
	ui_supervisor_theme()
	state.settings.theme = .Warm
	ui_supervisor_theme()
	got := uist_input(out, "deckhand.warm")
	testing.expectf(t, strings.contains(got, fmt.tprintf(`{{"type":"config.theme","look":"deckhand.warm","light":%v}}`, theme_is_light())), "the new look: %q", got)
	testing.expect_value(t, strings.count(got, "config.theme"), 1)
}

@(test)
ui_supervisor_ui_dir_stays_in_the_install :: proc(t: ^testing.T) {
	root := fmt.tprintf("/tmp/deckhand-uisup-%d-dir", posix.getpid())
	defer os.remove_all(root)
	for d in ([]string{"", "/bin", "/ui", "/build", "/src", "/src/uilua"}) do os.make_directory(fmt.tprintf("%s%s", root, d))
	_ = os.write_entire_file(fmt.tprintf("%s/ui/api.lua", root), transmute([]u8)string("return {}"))
	testing.expect_value(t, ui_host_ui_dir_in(fmt.tprintf("%s/bin", root)), "") // never <exe>/../ui
	testing.expect_value(t, ui_host_ui_dir_in(fmt.tprintf("%s/build", root)), fmt.tprintf("%s/build/../ui", root)) // a repository build
	os.remove(fmt.tprintf("%s/src/uilua", root))
	testing.expect_value(t, ui_host_ui_dir_in(fmt.tprintf("%s/build", root)), "") // a "build" folder that is no repository
}

// On Linux (no app bundle) a sibling Resources/ui is never looked at: a tarball unpacked next to
// one loads its own ui/.
@(test)
ui_supervisor_ui_dir_ignores_bundle_paths_off_macos :: proc(t: ^testing.T) {
	root := fmt.tprintf("/tmp/deckhand-uisup-%d-res", posix.getpid())
	defer os.remove_all(root)
	for d in ([]string{"", "/tar", "/tar/ui", "/Resources", "/Resources/ui"}) do os.make_directory(fmt.tprintf("%s%s", root, d))
	for d in ([]string{"/tar/ui", "/Resources/ui"}) do _ = os.write_entire_file(fmt.tprintf("%s%s/api.lua", root, d), transmute([]u8)string("return {}"))
	tar := fmt.tprintf("%s/tar", root)
	testing.expect_value(t, ui_host_ui_dir_in(tar, app_bundle = false), fmt.tprintf("%s/ui", tar))
	when ODIN_OS == .Darwin {
		testing.expect_value(t, ui_host_ui_dir_in(tar), fmt.tprintf("%s/../Resources/ui", tar)) // Core.app's MacOS/ -> Resources/ui
	} else {
		testing.expect_value(t, ui_host_ui_dir_in(tar), fmt.tprintf("%s/ui", tar))
	}
}

// Lines are split before the size check: a legal line just under the limit followed by another
// in the same drain is no line over the limit; one unterminated tail over it is.
@(test)
ui_supervisor_line_limit_is_per_line :: proc(t: ^testing.T) {
	saved := ui_sup
	defer ui_sup = saved
	defer uist_free()
	bin := uist_fake("head -c 300000 /dev/zero | tr '\\000' x; echo; exec sleep 30")
	defer os.remove(bin)
	if !uist_start(t, bin) do return
	defer ui_supervisor_stop()
	// a complete line near the limit already read in this drain
	append(&ui_sup.rbuf, ..transmute([]u8)strings.repeat("y", UI_HOST_LINE_MAX - 4096, context.temp_allocator))
	append(&ui_sup.rbuf, '\n')
	for i := 0; i < 500 && ui_supervisor_running() && len(ui_sup.rbuf) != 0; i += 1 {
		pfd := [1]posix.pollfd{{fd = ui_sup.stdout_fd, events = {.IN}}}
		if posix.poll(&pfd[0], 1, 20) > 0 do ui_supervisor_read()
	}
	testing.expect(t, ui_supervisor_running(), "two legal lines in one drain are no line over the limit")
	testing.expect_value(t, len(ui_sup.rbuf), 0)

	// the always half: one line over the limit stops it
	bin2 := uist_fake(fmt.tprintf("head -c %d /dev/zero | tr '\\000' x; exec sleep 30", UI_HOST_LINE_MAX + 1))
	defer os.remove(bin2)
	ui_supervisor_stop()
	ui_sup.bin_override = bin2
	if err := ui_supervisor_start(); err != "" {testing.expectf(t, false, "starts: %s", err); return}
	ui_sup.subscribers[strings.clone("w1")] = true
	for i := 0; i < 1000 && ui_supervisor_running(); i += 1 {
		pfd := [1]posix.pollfd{{fd = ui_sup.stdout_fd, events = {.IN}}}
		if posix.poll(&pfd[0], 1, 20) > 0 do ui_supervisor_read()
	}
	testing.expect(t, !ui_supervisor_running(), "a line over the limit stops it")
	testing.expect_value(t, ui_sup.last_reset, "too_large")
}

// A browser that reconnected (a new link, w5) and subscribed before the tick noticed: the old
// client (w4) is still unsubscribed at the host, the current one kept.
@(test)
ui_supervisor_unsubscribes_a_replaced_link :: proc(t: ^testing.T) {
	when TEST_HOOKS {
	saved := ui_sup
	defer ui_sup = saved
	defer uist_free()
	out := fmt.tprintf("/tmp/deckhand-uisup-%d-relink.txt", posix.getpid())
	defer os.remove(out)
	bin := uist_fake(fmt.tprintf("exec cat > '%s'", out))
	defer os.remove(bin)
	if !uist_start(t, bin) do return
	defer ui_supervisor_stop()
	l := Window_Link{web = true, serial = 5}
	old := window_link_swap_for_test(&l)
	defer window_link_swap_for_test(old)
	ui_sup.subscribers[strings.clone("w4")] = true
	ui_sup.subscribers[strings.clone("w5")] = true
	ui_supervisor_link_check()
	testing.expect(t, "w5" in ui_sup.subscribers && "w4" not_in ui_sup.subscribers, "only the current client stays")
	got := uist_input(out, `"client":"w4"`)
	testing.expectf(t, strings.contains(got, `{"type":"ui.unsubscribe","client":"w4"}`), "the host is told: %q", got)
	testing.expect(t, !strings.contains(got, `"client":"w5"`), "the current one is not unsubscribed")
	ui_supervisor_link_check() // idempotent
	testing.expect_value(t, len(ui_sup.subscribers), 1)
	}
}

// W14: the headless host (web and phone) composes what the window composes: the user's own
// <data>/ui files as trust "user", each approved running mod's approved bytes as trust "mod" (never
// read from its folder here), and the user's pins (winners.json). A user folder holding a link is
// left out whole (the rest loads). A changed override restarts the host on the new package.
@(test)
ui_supervisor_sends_user_mod_files_and_pins :: proc(t: ^testing.T) {
	saved := ui_sup
	defer ui_sup = saved
	defer uist_free()
	data := fmt.tprintf("/tmp/deckhand-uisup-%d-data", posix.getpid())
	defer os.remove_all(data)
	for d in ([]string{"", "/ui", "/ui/overrides", "/ui/components"}) do os.make_directory(fmt.tprintf("%s%s", data, d))
	OVR :: `return ui.component{id = "deckhand.sidebar", render = function() return ui.text{"mine"} end}`
	_ = os.write_entire_file(fmt.tprintf("%s/ui/overrides/deckhand.sidebar.lua", data), transmute([]u8)string(OVR))
	_ = os.write_entire_file(fmt.tprintf("%s/ui/components/x.lua", data), transmute([]u8)string("return ui.component{render = function() return ui.text{\"x\"} end}"))
	posix.symlink("/etc/hosts", strings.clone_to_cstring(fmt.tprintf("%s/ui/components/evil.lua", data), context.temp_allocator))
	_ = os.write_entire_file(fmt.tprintf("%s/ui/winners.json", data), transmute([]u8)string(`{"deckhand.sidebar":"moda"}`))

	pkg, err := ui_host_package_full_json(#directory + "/../../ui", data, {{"moda", {{"side.lua", "return 1"}, {"../up.lua", "x"}}}})
	testing.expect_value(t, err, "")
	testing.expect(t, strings.contains(pkg, `{"path":"user/overrides/deckhand.sidebar.lua","provider":"user","trust":"user"`), "the user's override, as the user's")
	testing.expect(t, !strings.contains(pkg, "user/components/"), "a user folder with a link is left out whole")
	testing.expect(t, strings.contains(pkg, `{"path":"mods/moda/side.lua","provider":"moda","trust":"mod","source":"return 1"}`), "the mod's approved bytes, as the mod's")
	testing.expect(t, !strings.contains(pkg, "up.lua"), "no path out of the mod's ui/")
	testing.expect(t, strings.contains(pkg, `"provider":"deckhand","trust":"bundled"`), "the bundled package")
	testing.expect_value(t, ui_host_winners_json(data), `{"deckhand.sidebar":"moda"}`)
	_ = os.write_entire_file(fmt.tprintf("%s/ui/winners.json", data), transmute([]u8)string(`{"a":1}`))
	testing.expect_value(t, ui_host_winners_json(data), "") // not a map of strings: no pins
	_ = os.write_entire_file(fmt.tprintf("%s/ui/winners.json", data), transmute([]u8)string(`{"deckhand.sidebar":"moda"}`))

	// the host gets it on its config fd
	cfg_out := fmt.tprintf("/tmp/deckhand-uisup-%d-cfg.txt", posix.getpid())
	defer os.remove(cfg_out)
	bin := uist_fake(fmt.tprintf("cat <&3 > '%s'; exec sleep 30", cfg_out))
	defer os.remove(bin)
	ui_sup = Ui_Supervisor{stdin_fd = -1, stdout_fd = -1, keepalive_fd = -1, bin_override = bin, dir_override = #directory + "/../../ui", data_override = data}
	if e := ui_supervisor_start(); e != "" {testing.expectf(t, false, "starts: %s", e); return}
	defer ui_supervisor_stop()
	got := uist_input(cfg_out, `"platform":"web"`)
	testing.expect(t, strings.contains(got, `"trust":"user"`) && strings.contains(got, `"winners":{"deckhand.sidebar":"moda"}`), "the config carries the user's files and pins")

	// nothing moved: the host stays; an override edited: a host on the new package
	far := time.tick_add(time.tick_now(), 10 * time.Second)
	testing.expect(t, !ui_supervisor_package_moved(far), "the same package: no restart")
	_ = os.write_entire_file(fmt.tprintf("%s/ui/overrides/deckhand.sidebar.lua", data), transmute([]u8)string(OVR + "\n-- edited"))
	testing.expect(t, ui_supervisor_package_moved(time.tick_add(far, 10 * time.Second)), "an edited override: a restart")
}
