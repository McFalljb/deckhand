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
