package core

// The headless UI host's supervisor (ui_supervisor.odin) against fake hosts (sh scripts started
// exactly as the real one is): every teardown tells a subscribed browser (ui.reset) and queues
// nothing for a host that is gone; a dead host's pipe is an error, never SIGPIPE; a stop never
// blocks the tick, and a host that ignores SIGTERM is killed and reaped (no zombie); a dropped
// link's client is unsubscribed at the host; the user's look reaches a running host; the
// bundled ui/ folder is never looked for outside the install or a repository build.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import cw "../corewire"
import jg "../jsonguard"
import "../uiir"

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
uist_start :: proc(t: ^testing.T, bin: string, data := "") -> bool {
	ui_sup = Ui_Supervisor{stdin_fd = -1, stdout_fd = -1, keepalive_fd = -1, bin_override = bin, data_override = data, dir_override = #directory + "/../../ui"}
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
	for k in ui_sup.compact_subscribers do delete(k)
	for k in ui_sup.sent do delete(k)
	delete(ui_sup.events)
	delete(ui_sup.subscribers)
	delete(ui_sup.compact_subscribers)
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
	when TEST_HOOKS {
		ui_host_kill_grace = 100 * time.Millisecond // SIGKILL comes only from a reap after it: none before the check below
		defer ui_host_kill_grace = UI_HOST_KILL_GRACE
	}
	set := fmt.tprintf("/tmp/deckhand-uisup-%d-trap", posix.getpid())
	defer os.remove(set)
	bin := uist_fake(fmt.tprintf("trap '' TERM\n: > '%s'\nwhile :; do sleep 1; done", set))
	defer os.remove(bin)
	if !uist_start(t, bin) do return
	pid := ui_sup.pid
	for i := 0; i < 1000 && !os.exists(set); i += 1 do time.sleep(5 * time.Millisecond) // the trap is set
	testing.expect(t, os.exists(set) && uist_alive(pid), "it runs, the trap set")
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
	ui_sup.events[1] = {77, strings.clone("deckhand"), .Bundled, "", 0}
	ui_supervisor_link_check() // no browser link now: w77 went
	testing.expect_value(t, len(ui_sup.subscribers), 0)
	testing.expect_value(t, len(ui_sup.events), 0)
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
	// (NUL bytes: a line's bytes are never looked at here, only its length), then an empty line in the same read
	bin := uist_fake("head -c 300000 /dev/zero; printf '\\n\\n'; exec sleep 30")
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
	// one drain over several reads: a valid framed message longer than several reads (ticket at the
	// tail, so a broken search offset that slices from 0 misses it), followed by a second line in
	// the same write
	{
		sp: [2]posix.FD
		if testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &sp) == .OK) {
			defer {posix.close(sp[0]); posix.close(sp[1])}
			room: i32 = 1 << 20
			posix.setsockopt(sp[1], posix.SOL_SOCKET, .SNDBUF, &room, size_of(room))
			posix.setsockopt(sp[0], posix.SOL_SOCKET, .RCVBUF, &room, size_of(room))
			b := strings.builder_make(context.temp_allocator)
			strings.write_string(&b, "*\t{\"pad\":\"")
			for _ in 0 ..< 3 * 65536 + 100 do strings.write_byte(&b, 'a')
			strings.write_string(&b, "\",\"type\":\"ui.effect\",\"ticket\":77}\n*\t{}\n")
			data := transmute([]u8)strings.to_string(b)
			for fd in sp do posix.fcntl(fd, .SETFL, posix.fcntl(fd, .GETFL) | i32(posix.O_NONBLOCK)) // (a short write fails, never hangs)
			testing.expect_value(t, posix.write(sp[1], raw_data(data), len(data)), len(data))
			ui_sup.events[77] = {provider = strings.clone("deckhand")}
			before_refused := ui_sup.effects_refused
			out := ui_sup.stdout_fd
			ui_sup.stdout_fd = sp[0]
			ui_supervisor_read()
			ui_sup.stdout_fd = out
			testing.expect(t, ui_supervisor_running(), "lines longer than a read are no line over the limit")
			testing.expect_value(t, len(ui_sup.rbuf), 0)
			testing.expect(t, 77 not_in ui_sup.events, "a multi-read framed line is parsed whole, not truncated")
			testing.expect_value(t, ui_sup.effects_refused, before_refused + 2)
		}
	}

	// the always half: one line over the limit stops it — first unterminated, then newline-terminated
	{
		bin2 := uist_fake(fmt.tprintf("head -c %d /dev/zero; exec sleep 30", UI_HOST_LINE_MAX + 1))
		defer os.remove(bin2)
		ui_supervisor_stop()
		ui_sup.last_reset = ""
		ui_sup.bin_override = bin2
		if err := ui_supervisor_start(); err != "" {testing.expectf(t, false, "starts: %s", err); return}
		ui_sup.subscribers[strings.clone("w1")] = true
		for i := 0; i < 1000 && ui_supervisor_running(); i += 1 {
			pfd := [1]posix.pollfd{{fd = ui_sup.stdout_fd, events = {.IN}}}
			if posix.poll(&pfd[0], 1, 20) > 0 do ui_supervisor_read()
		}
		testing.expect(t, !ui_supervisor_running(), "an unterminated line over the limit stops it")
		testing.expect_value(t, ui_sup.last_reset, "too_large")
	}
	// newline-terminated over-limit line: pre-fill rbuf to UI_HOST_LINE_MAX and deliver "x\n" in
	// one atomic write so the (UI_HOST_LINE_MAX + 1)-th byte and '\n' arrive in the same read
	// (hits `if nl > UI_HOST_LINE_MAX do break`, never racing to the unterminated check)
	{
		bin3 := uist_fake("printf 'x\\n'; exec sleep 30")
		defer os.remove(bin3)
		ui_supervisor_stop()
		ui_sup.last_reset = ""
		ui_sup.bin_override = bin3
		if err := ui_supervisor_start(); err != "" {testing.expectf(t, false, "starts: %s", err); return}
		ui_sup.subscribers[strings.clone("w1")] = true
		resize(&ui_sup.rbuf, UI_HOST_LINE_MAX)
		for &c in ui_sup.rbuf do c = 'z'
		for i := 0; i < 500 && ui_supervisor_running(); i += 1 {
			pfd := [1]posix.pollfd{{fd = ui_sup.stdout_fd, events = {.IN}}}
			if posix.poll(&pfd[0], 1, 20) > 0 do ui_supervisor_read()
		}
		testing.expect(t, !ui_supervisor_running(), "a newline-terminated line over the limit stops it")
		testing.expect_value(t, ui_sup.last_reset, "too_large")
	}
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

// Compact-profile web clients track compact_subscribers so Unified Inbox gathers on cold start,
// and clear cleanly on profile switch, unsubscribe, or link replacement.
@(test)
ui_supervisor_tracks_compact_subscribers :: proc(t: ^testing.T) {
	when TEST_HOOKS {
	saved := ui_sup
	defer ui_sup = saved
	defer uist_free()
	out := fmt.tprintf("/tmp/deckhand-uisup-%d-compact.txt", posix.getpid())
	defer os.remove(out)
	bin := uist_fake(fmt.tprintf("exec cat > '%s'", out))
	defer os.remove(bin)
	if !uist_start(t, bin) do return
	defer ui_supervisor_stop()
	l := Window_Link{web = true, serial = 7}
	old := window_link_swap_for_test(&l)
	defer window_link_swap_for_test(old)

	sub_d := make(json.Object)
	defer delete(sub_d)
	sub_d["type"] = json.String("ui.subscribe")
	sub_d["profile"] = json.String("desktop")
	ui_supervisor_client_message(sub_d, "ui.subscribe")
	testing.expect(t, "w7" in ui_sup.subscribers && "w7" not_in ui_sup.compact_subscribers, "desktop subscribe is not compact")
	g_before := ui_sup.gathers

	sub_c := make(json.Object)
	defer delete(sub_c)
	sub_c["type"] = json.String("ui.subscribe")
	sub_c["profile"] = json.String("compact")
	ui_supervisor_client_message(sub_c, "ui.subscribe")
	testing.expect(t, "w7" in ui_sup.subscribers && "w7" in ui_sup.compact_subscribers, "compact subscribe tracked")
	testing.expect(t, ui_sup.gathers > g_before, "compact subscribe forces immediate view gather")

	ui_supervisor_client_message(sub_d, "ui.subscribe")
	testing.expect(t, "w7" in ui_sup.subscribers && "w7" not_in ui_sup.compact_subscribers, "desktop switch clears compact tracking")

	ui_supervisor_client_message(sub_c, "ui.subscribe")
	testing.expect(t, "w7" in ui_sup.compact_subscribers, "re-entering compact re-tracks")

	unsub := make(json.Object)
	defer delete(unsub)
	unsub["type"] = json.String("ui.unsubscribe")
	ui_supervisor_client_message(unsub, "ui.unsubscribe")
	testing.expect(t, "w7" not_in ui_sup.subscribers && "w7" not_in ui_sup.compact_subscribers, "unsubscribe clears compact tracking")

	ui_supervisor_client_message(sub_c, "ui.subscribe")
	l2 := Window_Link{web = true, serial = 8}
	window_link_swap_for_test(&l2)
	ui_supervisor_link_check()
	testing.expect_value(t, len(ui_sup.compact_subscribers), 0)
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
	testing.expect(t, !strings.contains(pkg, "/up.lua") && !strings.contains(pkg, `"source":"x"`), "no path out of the mod's ui/") // (the bundled setup.lua ends in up.lua too)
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

	v, _ := jg.parse_string(got, .JSON, true, context.temp_allocator)
	commands, _ := v.(json.Object)["user_commands"].(json.Array)
	allowed := make(map[string]bool, context.temp_allocator)
	for cmd in commands do allowed[string(cmd.(json.String))] = true
	for spec in COMMAND_SPECS do testing.expect_value(t, allowed[spec.type], ui_bridge_untrusted_may(spec.type))

	// nothing moved: the host stays; an override edited: a host on the new package
	far := time.tick_add(time.tick_now(), 10 * time.Second)
	testing.expect(t, !ui_supervisor_package_moved(far), "the same package: no restart")
	// nothing moved: the check is stat only, the package is never read again (R1: not 8 MiB of
	// disk and hashing on the core's tick every 2 s)
	for i in 1 ..= 3 do testing.expect(t, !ui_supervisor_package_moved(time.tick_add(far, time.Duration(i) * 5 * time.Second)), "still the same package")
	testing.expect_value(t, ui_sup.package_reads, 0)
	_ = os.write_entire_file(fmt.tprintf("%s/ui/overrides/deckhand.sidebar.lua", data), transmute([]u8)string(OVR + "\n-- edited"))
	testing.expect(t, ui_supervisor_package_moved(time.tick_add(far, 30 * time.Second)), "an edited override: a restart")
	testing.expect_value(t, ui_sup.package_reads, 1) // sometimes: the stamp moved, the package was read
}

// R1: winners.json is read as the package's files are: a link to a valid pins file, a FIFO (never
// blocks) and a file over UI_HOST_FILE_MAX are each refused before any byte is read (fstat on the
// opened fd); the same helper reads it for the window's bridge.
@(test)
ui_supervisor_winners_read_hardened :: proc(t: ^testing.T) {
	data := fmt.tprintf("/tmp/deckhand-uisup-%d-win", posix.getpid())
	defer os.remove_all(data)
	for d in ([]string{"", "/ui"}) do os.make_directory(fmt.tprintf("%s%s", data, d))
	real := fmt.tprintf("%s/real.json", data)
	win := fmt.tprintf("%s/ui/winners.json", data)
	_ = os.write_entire_file(real, transmute([]u8)string(`{"deckhand.sidebar":"moda"}`))
	// a link to a valid pins file: refused
	posix.symlink(strings.clone_to_cstring(real, context.temp_allocator), strings.clone_to_cstring(win, context.temp_allocator))
	testing.expect_value(t, ui_host_winners_json(data), "")
	_, lerr := ui_host_read_file(win)
	testing.expectf(t, strings.contains(lerr, "a link (refused)"), "the link is refused at open: %q", lerr)
	os.remove(win)
	// a FIFO: refused (O_NONBLOCK, not a regular file), never blocks
	posix.mkfifo(strings.clone_to_cstring(win, context.temp_allocator), {.IRUSR, .IWUSR})
	testing.expect_value(t, ui_host_winners_json(data), "")
	os.remove(win)
	// over the limit: refused by its fstat size, nothing read
	big := strings.concatenate({`{"deckhand.sidebar":"`, strings.repeat("m", UI_HOST_FILE_MAX, context.temp_allocator), `"}`}, context.temp_allocator)
	_ = os.write_entire_file(win, transmute([]u8)big)
	testing.expect_value(t, ui_host_winners_json(data), "")
	_, serr := ui_host_read_file(win)
	testing.expectf(t, strings.contains(serr, "over the size limit"), "refused by size: %q", serr)
	// a plain file: read
	_ = os.write_entire_file(win, transmute([]u8)string(`{"deckhand.sidebar":"moda"}`))
	testing.expect_value(t, ui_host_winners_json(data), `{"deckhand.sidebar":"moda"}`)
}

// R1: a mod over the size limits is left out (logged) and the rest of the package still builds,
// as the window's bridge leaves out a mod that does not add; never the whole config refused.
@(test)
ui_supervisor_oversized_mod_left_out :: proc(t: ^testing.T) {
	huge := strings.repeat("-", UI_HOST_FILE_MAX + 1, context.temp_allocator)
	pkg, err := ui_host_package_full_json(#directory + "/../../ui", "", {{"big", {{"a.lua", "return 1"}, {"b.lua", huge}}}, {"okmod", {{"c.lua", "return 2"}}}})
	testing.expect_value(t, err, "")
	testing.expect(t, !strings.contains(pkg, "mods/big/"), "the oversized mod is left out whole (its first file too)")
	testing.expect(t, strings.contains(pkg, `"path":"mods/okmod/c.lua"`), "the next mod still loads")
	testing.expect(t, strings.contains(pkg, `"trust":"bundled"`), "the bundled package")
	_, perr := jg.parse_string(pkg, .JSON, true, context.temp_allocator)
	testing.expect(t, perr == nil, "what was undone leaves valid JSON")
}

// R1: the package check fails closed: a package that no longer builds while the host runs stops
// the host (it may hold a mod revoked since), never keeps it on the old package.
@(test)
ui_supervisor_package_error_stops_host :: proc(t: ^testing.T) {
	saved := ui_sup
	defer ui_sup = saved
	defer uist_free()
	bin := uist_fake("exec sleep 30")
	defer os.remove(bin)
	if !uist_start(t, bin) do return
	ui_sup.subscribers[strings.clone("w1")] = true
	far := time.tick_add(time.tick_now(), 10 * time.Second)
	testing.expect(t, !ui_supervisor_package_moved(far), "the same package: no restart")
	ui_sup.dir_override = fmt.tprintf("/tmp/deckhand-uisup-%d-nope", posix.getpid()) // the bundled ui/ gone
	testing.expect(t, ui_supervisor_package_moved(time.tick_add(far, 10 * time.Second)), "a package that does not build is a move")
	testing.expect(t, !ui_supervisor_running(), "the host stopped (fail closed)")
	testing.expect_value(t, ui_sup.last_reset, "ui_changed")
}

// R1: escaped bytes never take the host's config over its limit (deckhand-ui-host exits at start
// over CONFIG_MAX_BYTES): user files of control bytes under the 8 MiB source limit escape to over
// 16 MiB; the config falls back to the bundled package, the host can start. The two limits are one.
@(test)
ui_supervisor_config_under_host_limit :: proc(t: ^testing.T) {
	saved := ui_sup
	defer ui_sup = saved
	host, herr := os.read_entire_file(#directory + "/../../tools/deckhand-ui-host/main.odin", context.temp_allocator)
	testing.expect(t, herr == nil && strings.contains(string(host), "CONFIG_MAX_BYTES :: 16 * 1024 * 1024"), "the host's limit")
	testing.expect_value(t, UI_HOST_CONFIG_MAX, 16 * 1024 * 1024)
	data := fmt.tprintf("/tmp/deckhand-uisup-%d-esc", posix.getpid())
	defer os.remove_all(data)
	for d in ([]string{"", "/ui", "/ui/components"}) do os.make_directory(fmt.tprintf("%s%s", data, d))
	ctl := strings.repeat("\x01", 250_000, context.temp_allocator)
	body := strings.concatenate({"return \"", ctl, "\""}, context.temp_allocator)
	for i in 0 ..< 12 do _ = os.write_entire_file(fmt.tprintf("%s/ui/components/c%02d.lua", data, i), transmute([]u8)body)
	ui_sup = Ui_Supervisor{stdin_fd = -1, stdout_fd = -1, keepalive_fd = -1, dir_override = #directory + "/../../ui", data_override = data}
	pkg, _ := ui_host_package_full_json(ui_sup.dir_override, data, nil)
	testing.expectf(t, len(pkg) > UI_HOST_CONFIG_MAX, "sometimes: the escaped user files are over the limit (%d)", len(pkg))
	cfg, _, err := ui_supervisor_config()
	testing.expect_value(t, err, "")
	testing.expectf(t, len(cfg) <= UI_HOST_CONFIG_MAX, "the config is under the host's limit (%d)", len(cfg))
	testing.expect(t, !strings.contains(cfg, "user/components/") && strings.contains(cfg, `"trust":"bundled"`), "the bundled package alone")
}

// R2: the stamp lists every folder the mod hash reads (mod_ui_walk: MOD_UI_DEPTH_MAX folders
// below ui/): a file rewritten in place (O_TRUNC, the same size: no rename, its folder's own stat
// unchanged) in the deepest folder allowed moves it, so a drifted mod is never served on.
@(test)
ui_supervisor_stamp_sees_the_deepest_mod_folder :: proc(t: ^testing.T) {
	saved_host, saved_sup := mod_host, ui_sup
	saved_on, saved_paused := state.settings.mods_enabled, state.settings.mods_paused
	base := fmt.tprintf("/tmp/deckhand-uisup-%d-deep", posix.getpid())
	mods := make(map[string]^Mod_Record)
	rec := new(Mod_Record)
	defer {
		mod_host, ui_sup = saved_host, saved_sup
		state.settings.mods_enabled, state.settings.mods_paused = saved_on, saved_paused
		free(rec)
		delete(mods)
		os.remove_all(base)
	}
	rec.id, rec.has_approved, rec.approved.hash = "deep", true, "h"
	rec.approved.manifest.enabled = true
	mods["deep"] = rec
	mod_host.init, mod_host.dir_override, mod_host.mods = true, base, mods
	ui_sup.data_override = fmt.tprintf("%s/data", base)
	state.settings.mods_enabled, state.settings.mods_paused = true, false
	testing.expect(t, mod_should_run(rec), "the mod runs")
	dir := fmt.tprintf("%s/mods/deep/%s", base, MOD_UI_DIR)
	for _ in 0 ..< MOD_UI_DEPTH_MAX do dir = fmt.tprintf("%s/d", dir)
	testing.expect(t, os.make_directory_all(dir) == nil, "the deepest folder mod_ui_walk reads")
	file := fmt.tprintf("%s/x.lua", dir)
	_ = os.write_entire_file(file, transmute([]u8)string("return 1"))
	before := ui_supervisor_stamp()
	testing.expect_value(t, ui_supervisor_stamp(), before) // nothing moved
	time.sleep(2 * time.Millisecond)
	fd := posix.open(strings.clone_to_cstring(file, context.temp_allocator), {.WRONLY, .TRUNC})
	if !testing.expect(t, fd >= 0, "open in place") do return
	posix.write(fd, raw_data(string("return 2")), 8)
	posix.close(fd)
	testing.expect(t, ui_supervisor_stamp() != before, "a file rewritten in place in the deepest folder moves the stamp")
}

@(private = "file")
uist_send :: proc(t: ^testing.T, end: cw.Mem_End, msg: string) {
	testing.expect(t, cw.mem_send(end, cw.JSON_CHANNEL, .Data, transmute([]u8)msg) == .None)
	window_link_pump()
}

@(private = "file")
uist_read_full :: proc(t: ^testing.T, end: cw.Mem_End) -> string {
	for i in 0 ..< 100 {
		ui_supervisor_flush()
		pfd := posix.pollfd{fd = ui_sup.stdout_fd, events = {.IN}}
		if posix.poll(&pfd, 1, 30) > 0 do ui_supervisor_read()
		for {
			f, err := cw.mem_recv(end, context.temp_allocator)
			if err != .None do break
			if json_path(string(f.payload), "type") == "ui.full" do return string(f.payload)
		}
	}
	testing.expect(t, false, "the host sent a full")
	return ""
}

@(private = "file")
uist_press :: proc(t: ^testing.T, end: cw.Mem_End, key: string) {
	tree, err := uiir.decode_full(uist_read_full(t, end), context.temp_allocator)
	if !testing.expect(t, err == "", err) do return
	for n in tree.nodes do if uiir.str_get(&tree, n.key) == key {
		uist_send(t, end, fmt.tprintf(`{{"type":"ui.event","client":"w999","provider":"other","trust":"mod","gen":%d,"node":"0x%x","event":"press"}}`, tree.generation, u64(n.id)))
		return
	}
	testing.expectf(t, false, "missing %s (root %s)", key, uiir.str_get(&tree, tree.nodes[tree.root].key))
}

// The actual bundled Bridge, over both pipes: ui.intent("open") dispatches set_focus. A
// second full is a barrier: all of the host's effects for the press have arrived by then.
@(test)
ui_supervisor_browser_intent :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved, old := ui_sup, state
	defer ui_sup, state = saved, old
	state = {}
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	viewport_test_device("first")
	defer uist_free()
	if !uist_start(t, #directory + "/../../build/deckhand-ui-host") do return
	defer ui_supervisor_stop()
	sub := `{"type":"ui.subscribe","root":"deckhand.bridge","profile":"desktop"}`
	phone := `{"type":"ui.subscribe","root":"deckhand.bridge","profile":"compact"}`
	uist_send(t, end, sub)
	// A host which missed the last 256 tickets must not wedge every subsequent press.
	for i in 1 ..= 256 do ui_sup.events[json.Integer(i)] = {window_link_serial(), strings.clone("deckhand"), .Bundled, "", 0}
	ui_sup.ticket = 256
	// Quick switch: the Bridge's Fleet summary shows only while something needs you.
	uist_press(t, end, "search")
	uist_send(t, end, phone)
	uist_press(t, end, "menu")
	testing.expect_value(t, state.focus_widget, "palette")
	uist_send(t, end, phone)
	uist_press(t, end, "open:bell")
	uist_send(t, end, phone)
	uist_read_full(t, end)
	testing.expect_value(t, state.focus_widget, "notifications")
	testing.expect(t, 1 not_in ui_sup.events && 2 not_in ui_sup.events && 3 not_in ui_sup.events)
	testing.expect_value(t, ui_sup.effects_refused, 0)
	// A second click on an old, now missing button is an ordinary race.
	uist_send(t, end, `{"type":"ui.event","gen":1,"event":"press","node":"0xdead"}`)
	for {
		f, err := cw.mem_recv(end, context.temp_allocator)
		if err != .None do break
		testing.expect(t, json_path(string(f.payload), "type") != "toast", "no stale-control toast")
	}
	uist_send(t, end, `{"type":"ui.unsubscribe"}`)
	testing.expect_value(t, len(ui_sup.events), 0)
	// A new link from the same device keeps the host, another device must not.
	starts := ui_sup.starts
	window_link_for_test().serial += 1
	uist_send(t, end, sub)
	uist_read_full(t, end)
	testing.expect_value(t, ui_sup.starts, starts)
	uist_send(t, end, `{"type":"ui.unsubscribe"}`)
	viewport_test_device("second")
	window_link_for_test().serial += 1
	parked := ui_sup.sent_version
	uist_send(t, end, `{"type":"ui.unsubscribe"}`)
	testing.expect(t, ui_sup.sent_version == parked, "unsubscribed device cannot project into a parked host")
	uist_send(t, end, sub)
	uist_read_full(t, end)
	testing.expect_value(t, ui_sup.starts, starts + 1)
	window_link_web_revoked("second")
	testing.expect(t, !ui_supervisor_running(), "revoke drops private drafts")
}

// Press a component from a real user file or approved mod in the host's package.
@(private)
uist_press_component :: proc(t: ^testing.T, data, component, key: string) -> int {
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return -1
	defer core_detach_window()
	window_link_for_test().web = true
	saved := ui_sup
	defer ui_sup = saved
	defer uist_free()
	if !uist_start(t, #directory + "/../../build/deckhand-ui-host", data) do return -1
	defer ui_supervisor_stop()
	sub := fmt.tprintf(`{{"type":"ui.subscribe","root":"%s","profile":"desktop"}}`, component)
	uist_send(t, end, sub)
	uist_press(t, end, key)
	uist_send(t, end, sub)
	uist_read_full(t, end)
	return ui_sup.effects_refused
}

@(test)
ui_supervisor_user_intents :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	dir := tk_dir(t, "user-intents")
	file := fmt.tprintf("%s/ui/components/sample.lua", dir)
	testing.expect(t, tk_write(file, `return ui.component{id="user.sample", render=function() return ui.row{key="sample",
		ui.button{key="allowed", on_press=ui.intent("ok")}, ui.button{key="denied", on_press=ui.intent("no")}} end,
		intents={ok=function() deck.actions.dispatch(deck.act("set_focus", {widget="fleet"})) end,
		no=function() deck.actions.dispatch(deck.act("setup_sheet", {open=true})) end}}`))
	testing.expect_value(t, uist_press_component(t, dir, "user.sample", "allowed"), 0)
	testing.expect_value(t, state.focus_widget, "fleet")
	testing.expect_value(t, uist_press_component(t, dir, "user.sample", "denied"), 1)
	testing.expect_value(t, state.focus_widget, "fleet")
}

// Even a syntactically valid effect must match a live, unused event. The user's file may
// filter its own browser but not request a confirmation, a native action or a user command.
@(test)
ui_supervisor_effect_authority :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	saved := ui_sup
	defer ui_sup = saved
	ui_sup = {}
	defer uist_free()
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	l := window_link_for_test()
	viewport_test_device("phone")
	client := ui_supervisor_client_id()
	ui_sup.subscribers[strings.clone(client)] = true
	tk_shell_session("/tmp")
	defer {for len(state.pending_confirmations) > 0 do pending_confirmation_remove(0)}
	line :: proc(client, provider, trust, data: string) -> string {
		return fmt.tprintf(`{{"v":1,"type":"ui.effect","ticket":1,"client":"%s","provider":"%s","trust":"%s","effects":[{{"kind":"deck.actions.dispatch","data":%s}}]}}`, client, provider, trust, data)
	}
	filter :: `{"action":"set_filter","args":{"text":"mine","type":"setup_sheet"}}`
	close :: `{"action":"close_session","args":{"session":10,"ask":true}}`
	user := line(client, "user", "user", filter)
	ui_supervisor_effect(user) // no event
	testing.expect_value(t, ui_sup.effects_refused, 1)
	ui_sup.events[1] = {l.serial, strings.clone("user"), .User, "", 0}
	ui_supervisor_effect(fmt.tprintf(`{{"type":"ui.effect","ticket":1,"client":"%s","provider":"","trust":"","effects":[]}}`, client))
	_, stale := cw.mem_recv(end, context.temp_allocator)
	testing.expect(t, stale != .None && 1 not_in ui_sup.events, "a stale press is silent")
	ui_sup.events[1] = {l.serial + 1, strings.clone("user"), .User, "", 0}
	ui_supervisor_effect(user)
	testing.expect_value(t, ui_sup.effects_refused, 2)
	for tc in ([]struct{provider: string, trust: uiir.Trust, msg: string}{
		{"user", .User, line(client, "user", "user", close)},
		{"user", .User, line(client, "user", "user", `{"action":"setup_sheet","args":{"open":true}}`)},
		{"user", .User, line(client, "deckhand", "bundled", filter)},
		{"user", .User, line(client, "user", "bundled", filter)},
		{"user", .User, line("w999", "user", "user", filter)},
		{"missing", .Mod, line(client, "missing", "mod", filter)},
		{"deckhand", .Bundled, line(client, "deckhand", "bundled", `{"kind":"native","action":"set_filter","args":{"text":"mine"}}`)},
		{"deckhand", .Bundled, line(client, "deckhand", "bundled", `{"action":"set_notify","args":{"on":true}}`)},
	}) {
		ui_sup.events[1] = {l.serial, strings.clone(tc.provider), tc.trust, "", 0}
		before := ui_sup.effects_refused
		ui_supervisor_effect(tc.msg)
		testing.expect_value(t, ui_sup.effects_refused, before + 1)
		f, err := cw.mem_recv(end, context.temp_allocator)
		testing.expectf(t, err == .None && json_path(string(f.payload), "type") == "toast" && json_path(string(f.payload), "err") == "true", "error toast for %s", tc.msg)
	}
	testing.expect_value(t, len(state.pending_confirmations), 0)
	testing.expect_value(t, state.sidebar.filter, "")
	ui_sup.events[1] = {l.serial, strings.clone("user"), .User, "", 0}
	ui_supervisor_effect(user)
	testing.expect_value(t, state.sidebar.filter, "mine")
	testing.expect_value(t, viewport_mac().filter, "")
	ui_sup.events[1] = {l.serial, strings.clone("deckhand"), .Bundled, "", 0}
	ask := line(client, "deckhand", "bundled", close)
	ui_supervisor_effect(ask)
	if testing.expect_value(t, len(state.pending_confirmations), 1) {
		c := state.pending_confirmations[0].caller
		testing.expect(t, c.kind == .UI && c.web && c.web_device == web_device_key("phone"), "parked for this browser")
	}
	before := ui_sup.effects_refused
	ui_supervisor_effect(ask) // replay
	testing.expect_value(t, ui_sup.effects_refused, before + 1)
}

// Simulate the nested pump stopping the host during a refused command's toast.
@(test)
ui_supervisor_nested_stop :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	saved := ui_sup
	defer ui_sup = saved
	_, attached := core_attach_window(proc() {
		window_link_for_test().on_frames = nil
		ui_supervisor_stop()
	})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	window_link_for_test().web = true
	client := ui_supervisor_client_id()
	bin := uist_fake(strings.concatenate({`printf '*\t{"type":"ui.effect","ticket":1,"client":"`, client, `","provider":"deckhand","trust":"bundled","effects":[{"kind":"deck.actions.dispatch","data":{"action":"set_notify","args":{"on":true}}}]}\n'; exec cat >/dev/null`}, context.temp_allocator))
	defer os.remove(bin)
	defer uist_free()
	if !uist_start(t, bin) do return
	defer ui_supervisor_stop()
	ui_sup.subscribers[strings.clone(client)] = true
	ui_sup.events[1] = {window_link_serial(), strings.clone("deckhand"), .Bundled, "", 0}
	pfd := posix.pollfd{fd = ui_sup.stdout_fd, events = {.IN}}
	if posix.poll(&pfd, 1, 2000) > 0 do ui_supervisor_read()
	testing.expect(t, !ui_supervisor_running() && len(ui_sup.rbuf) == 0)
}

// The caller gets normal command replies. Only a subscribed browser's UI host gets a
// second, redacted result (never the private command payload).
@(test)
ui_supervisor_web_result :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	saved := ui_sup
	defer ui_sup = saved
	bin := uist_fake("exec cat >/dev/null")
	defer os.remove(bin)
	defer uist_free()
	if !uist_start(t, bin) do return
	defer ui_supervisor_stop()
	fd := ui_sup.stdin_fd
	ui_sup.stdin_fd = -1 // inspect the queued lines before they flush
	defer ui_sup.stdin_fd = fd
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	viewport_test_device("again")
	ui_sup.owner = web_device_key("again")
	ui_sup.subscribers[strings.clone(ui_supervisor_client_id())] = true
	// An id-less, unfollowed request has no finished message to clean up its entry.
	l := window_link_for_test()
	sock: cw.Sock_Transport
	l.sock = &sock
	link_web_result("fs_copy", {pending = true}, 31)
	testing.expect_value(t, len(ui_sup.web_results), 0)
	l.following[32] = false
	link_web_result("fs_copy", {pending = true}, 32)
	testing.expect_value(t, ui_sup.web_results[32].name, "fs_copy")
	l.following[33] = false
	link_web_result("job_create", {pending = true}, 33, save_serial = 44)
	l.sock = nil
	msg := `{"type":"command","id":"w","now":true,"command":{"type":"changes_commit","tab_id":999,"message":"not for Lua"}}`
	uist_send(t, end, msg)
	out := string(ui_sup.wbuf[:])
	testing.expect(t, strings.contains(out, `"command":"changes_commit"`) && strings.contains(out, `"ok":false`) && !strings.contains(out, "not for Lua"), out)
	clear(&ui_sup.wbuf)
	for id in ([]string{"rename_claude_account", "rename_antigravity_account", "comment_add"}) {
		link_web_result(id, fail("another account has that name"), 0)
		testing.expect(t, strings.contains(string(ui_sup.wbuf[:]), fmt.tprintf(`"command":"%s","ok":false,"error":"another account has that name"`, id)), id)
		clear(&ui_sup.wbuf)
		link_web_result(id, {ok = true}, 0)
		testing.expect(t, strings.contains(string(ui_sup.wbuf[:]), fmt.tprintf(`"command":"%s","ok":true`, id)), id)
		clear(&ui_sup.wbuf)
	}
	// A parse refusal and a cancelled confirmation must also finish the submitted draft.
	client := ui_supervisor_client_id()
	ui_sup.events[1] = {l.serial, strings.clone("deckhand"), .Bundled, "", 0}
	ui_supervisor_effect(fmt.tprintf(`{{"type":"ui.effect","ticket":1,"client":"%s","provider":"deckhand","trust":"bundled","effects":[{{"kind":"deck.actions.dispatch","data":{{"action":"changes_commit","args":{{"tab_id":"bad"}}}}}}]}}`, client))
	testing.expect(t, strings.contains(string(ui_sup.wbuf[:]), `"command":"changes_commit","ok":false`), "parse refusal")
	clear(&ui_sup.wbuf)
	for provider in ([]string{"deckhand", "wrong"}) {
		ui_sup.events[1] = {l.serial, strings.clone("deckhand"), .Bundled, "changes_commit", 0}
		ui_supervisor_effect(fmt.tprintf(`{{"type":"ui.effect","ticket":1,"client":"%s","provider":"%s","trust":"bundled","overflow":true,"effects":[]}}`, client, provider))
		testing.expectf(t, strings.contains(string(ui_sup.wbuf[:]), `"command":"changes_commit","ok":false`), "failed draft on overflow/refusal: %s", provider)
		clear(&ui_sup.wbuf)
	}
	append(&state.pending_confirmations, Pending_Confirmation{command = Delete_Path{path = "/unused"}, caller = {kind = .UI, web = true, web_device = viewport_live}, token = "fixture"})
	uist_send(t, end, window_msg_command(Cancel_Confirmation{token = "fixture"}, "cancel", now = true))
	testing.expect(t, strings.contains(string(ui_sup.wbuf[:]), `"command":"delete_path","ok":false`) && !strings.contains(string(ui_sup.wbuf[:]), "fixture"), "dismissed")
	clear(&ui_sup.wbuf)
	state.focus_widget = "picker:chats"
	link_web_result("search_chats", {ok = true, data = `{"serial":17,"hits":[{"session_id":"sess_fedcba9876543210","excerpt":"private prose","project":"/private/path"},{"session_id":"/private/other"}]}`}, 0)
	matches := string(ui_sup.wbuf[:])
	testing.expect(t, strings.contains(matches, `"serial":17`) && strings.contains(matches, `"session_id":"sess_fedcba9876543210"`) && !strings.contains(matches, "private"), "only opaque transcript handles")
	clear(&ui_sup.wbuf)
	// Service logs are Mac-only (service_logs is User_Here, §4.6): no log text reaches a browser.
	// A read's answer is never mirrored to it, and its Copy is refused (the window's alone). No
	// ui_supervisor_tick here: with stdin_fd -1 nothing flushes, and a tick queues every view.
	LOG_TEXT :: "svc-log-line-7f3a"
	link_web_result("service_logs", {ok = true, data = `{"id":"u/api","text":"` + LOG_TEXT + `\n","from":0,"next":4,"size":4,"reset":false,"log":"7-42","path":"/private/log"}`}, 0)
	{
		v, _ := jg.parse_string(`{"kind":"deck.actions.dispatch","data":{"kind":"native","action":"service_logs_copy","args":{"id":"u/api"}}}`, .JSON, true, context.temp_allocator)
		testing.expect(t, ui_supervisor_dispatch({window_link_serial(), "deckhand", .Bundled, "", 0}, v, false) != "", "a browser's Copy is refused")
	}
	sent := string(ui_sup.wbuf[:])
	testing.expectf(t, !strings.contains(sent, LOG_TEXT) && !strings.contains(sent, "service_log"), "no log text, no log view to a browser: %s", sent)
	testing.expect(t, ui_supervisor_running(), "the host still runs")
	clear(&ui_sup.wbuf)
	// No project 999 exists. If any read crosses the command boundary it
	// immediately answers with an error visible on this subscribed link.
	term := "deployment"
	for i in 1..=10 {
		ui_sup.events[i64(i)] = {l.serial, strings.clone("deckhand"), .Bundled, "", 0}
		ui_supervisor_effect(fmt.tprintf(`{{"type":"ui.effect","ticket":%d,"client":"%s","provider":"deckhand","trust":"bundled","effects":[{{"kind":"deck.actions.dispatch","data":{{"action":"search_chats","args":{{"project_id":999,"serial":%d,"query":"%s"}}}}}}]}}`, i, client, i, term[:i]))
	}
	testing.expect(t, !strings.contains(string(ui_sup.wbuf[:]), `"command":"search_chats"`), "typing is local until the pause")
	testing.expect_value(t, ui_sup.chat_timer.cmd.query, term)
	ui_sup.chat_timer.at._nsec -= i64(250 * time.Millisecond)
	ui_supervisor_chat_tick()
	ui_supervisor_chat_tick()
	testing.expect_value(t, strings.count(string(ui_sup.wbuf[:]), `"command":"search_chats"`), 1)
	// A late result and a due timer belong to the first device, even if the
	// next viewer has Chats open too. Neither may use the next viewer's focus.
	l.following[34] = false
	link_web_result("search_chats", {pending = true}, 34)
	chat_search_delay(&ui_sup.chat_timer, {project_id = 999, serial = 11, query = term})
	ui_sup.chat_timer.at._nsec -= i64(250 * time.Millisecond)
	viewport_test_device("other")
	state.focus_widget = "picker:chats"
	before := ui_sup.web_result_seq
	window_link_finished(Finished_Event{request_id = 34, result = {ok = true, data = `{"serial":10,"hits":[]}`}})
	testing.expect_value(t, ui_sup.web_result_seq, before)
	ui_supervisor_chat_tick()
	testing.expect_value(t, ui_sup.chat_timer.cmd.query, term)
	viewport_test_device("again")
	// Closing Chats cancels the timer and keeps late replies from replacing
	// the next screen's last_result, even when the query has already started.
	chat_search_delay(&ui_sup.chat_timer, {project_id = 999, serial = 11, query = term})
	ui_sup.chat_timer.at._nsec -= i64(250 * time.Millisecond)
	state.focus_widget = "palette:open_file"
	refused := ui_sup.effects_refused
	ui_supervisor_chat_tick()
	testing.expect(t, ui_sup.chat_timer.cmd.query == "" && ui_sup.effects_refused == refused, "no search after leaving Chats")
	link_web_result("find_files", {ok = true}, 0)
	seq := ui_sup.web_result_seq
	link_web_result("search_chats", {ok = true, data = `{"serial":11,"hits":[]}`}, 0)
	testing.expect_value(t, ui_sup.web_result_seq, seq)
	clear(&ui_sup.wbuf)
	// Only an originating preset, not a field in a browser's command or
	// effect, can acknowledge the waiting Create.
	ui_sup.events[1] = {l.serial, strings.clone("deckhand"), .Bundled, "job_create", 42}
	ui_supervisor_effect(fmt.tprintf(`{{"type":"ui.effect","ticket":1,"client":"%s","provider":"deckhand","trust":"bundled","effects":[{{"kind":"deck.actions.dispatch","data":{{"action":"job_create","args":{{"project_id":"bad","save_serial":88}}}}}}]}}`, client))
	testing.expect(t, strings.contains(string(ui_sup.wbuf[:]), `"save_serial":42`) && !strings.contains(string(ui_sup.wbuf[:]), `"save_serial":88`), "refusal echoes the preset")
	clear(&ui_sup.wbuf)
	link_web_result("job_create", {ok = true}, 0, save_serial = 43)
	testing.expect(t, strings.contains(string(ui_sup.wbuf[:]), `"save_serial":43`))
	clear(&ui_sup.wbuf)
	link_web_result("job_runs", {ok = true, data = `{"job":"review","runs":[{"run":"123","summary_path":"/Users/test/private/file","meta":{"status":"ok","turns":4,"cost":1.25,"headline":"Checked /Users/test/private/path.txt","extra":"do-not-send"}}]}`}, 0)
	history := string(ui_sup.wbuf[:])
	for want in ([]string{`"command":"job_runs"`, `"job":"review"`, `"run":"123"`, `"turns":4`, `"cost":1.25`, "Checked"}) do testing.expectf(t, strings.contains(history, want), "browser job history: %s", want)
	for hidden in ([]string{"summary_path", "private/", "/Users/", "do-not-send"}) do testing.expectf(t, !strings.contains(history, hidden), "redacted history: %s", hidden)
	clear(&ui_sup.wbuf)
	link_web_result("job_run_report", {ok = true, data = `{"job":"review","run":"123","status":"needs_you","headline":"Flagged /Users/test/private/doc.md","turns":2,"cost":0.05,"read":true,"truncated":false,"summary":"## Summary\nRead /Users/test/private/doc.md","needs_you":["Trim /Users/test/private/doc.md"]}`}, 0)
	report := string(ui_sup.wbuf[:])
	for want in ([]string{`"command":"job_run_report"`, `"job":"review"`, `"run":"123"`, `"status":"needs_you"`, "doc.md", "Trim"}) do testing.expectf(t, strings.contains(report, want), "browser job report: %s", want)
	for hidden in ([]string{"private/", "/Users/"}) do testing.expectf(t, !strings.contains(report, hidden), "redacted report: %s", hidden)
	clear(&ui_sup.wbuf)
	link_web_result("memory_list", {ok = true, data = `{"items":[{"id":"note","text":"Read /Users/test/private/notes","file":"memory/recall/facts.md","refs":["do-not-send"],"project":"/Users/test/private/Harbor"}],"has_more":true,"next_cursor":"pos:2"}`}, 0)
	link_web_result("instruction_plan", {ok = true, data = `{"workspace":"","plans":[{"harness":"pi","managed_text":"Preview /Users/test/private/notes","layers":[{"path":"do-not-send"}]}]}`}, 0)
	link_web_result("session_info", {ok = true, data = `{"id":"s1","text":"Session facts /tmp/session.jsonl api_key=fixture-credential","file":"do-not-send"}`}, 0)
	page := string(ui_sup.wbuf[:])
	for want in ([]string{`"id":"note"`, `"next_cursor":"pos:2"`, `"project":"Harbor"`, `"file":"facts.md"`, "Read", "Preview", "Session facts /tmp/session.jsonl"}) do testing.expectf(t, strings.contains(page, want), "browser result: %s", want)
	for hidden in ([]string{"do-not-send", "fixture-credential", "private/", "/Users/", "memory/recall/"}) do testing.expectf(t, !strings.contains(page, hidden), "private result: %s", hidden)
	clear(&ui_sup.wbuf)
	root := tk_dir(t, "restore-web")
	tk_shell_session(root)
	state.layout.left_tab = .Files
	viewer.explorer_hash = ui_view_hash(fs_real(root))
	hits := fmt.tprintf(`{{"root":"%s","paths":["notes.md","../outside","secret.pem",".GIT/config","/absolute"]}}`, fs_real(root))
	link_web_result("find_files", {ok = true, data = hits}, 0, "notes")
	search := string(ui_sup.wbuf[:])
	testing.expect(t, strings.contains(search, `"paths":["notes.md"]`) && !strings.contains(search, root), "only relative, checked matches")
	clear(&ui_sup.wbuf)
	link_web_result("delete_path", {ok = true, data = fmt.tprintf(`{{"trashed":1,"restore":[{{"id":"restore-one","path":"%s/a.txt"}}]}}`, fs_real(root))}, 0)
	restored := string(ui_sup.wbuf[:])
	testing.expect(t, strings.contains(restored, "restore-one") && strings.contains(restored, "/a.txt") && !strings.contains(restored, root), "scoped single-file undo")
	link_web_result("delete_path", {ok = true, data = `{"trashed":3}`}, 0)
	link_web_result("rescan", {ok = true}, 0)
	trash, scan := false, false
	for {
		f, err := cw.mem_recv(end, context.temp_allocator)
		if err != .None do break
		if json_path(string(f.payload), "type") != "toast" || json_path(string(f.payload), "err") != "false" do continue
		text := json_path(string(f.payload), "text")
		trash ||= strings.contains(text, "3") && strings.contains(text, "Trash")
		scan ||= strings.contains(text, "scan")
	}
	testing.expect(t, trash && scan, "trash summary and rescan success")
	clear(&ui_sup.wbuf)
	window_link_for_test().serial += 1
	uist_send(t, end, msg)
	testing.expect_value(t, len(ui_sup.wbuf), 0)
	// The check's confirmation is the Mac's; its outcome follows the originating browser.
	for approved in ([]bool{false, true}) {
		ui_sup.web_results[45] = {"worktree_cleanup", 0}
		window_link_finished(Finished_Event{request_id = 45, result = {error = "needs_confirmation", confirm_id = 77, confirm_summary = "Confirm at your Mac · Studio: Remove worktree demo?"}})
		notice := ""
		for {
			frame, err := cw.mem_recv(end, context.temp_allocator)
			if err != .None do break
			if json_path(string(frame.payload), "type") == "toast" do notice = json_path(string(frame.payload), "text")
		}
		testing.expect_value(t, notice, "Confirm at your Mac · Studio: Remove worktree demo?")
		if approved {
			window_link_finished(Command_Event{request_id = 46, command = Worktree_Cleanup{}, confirmation = 77, result = {pending = true}})
			window_link_finished(Finished_Event{request_id = 46, result = {ok = true}})
		} else {
			append(&state.pending_confirmations, Pending_Confirmation{id = 77, command = Worktree_Cleanup{}, caller = {kind = .UI}})
			testing.expect(t, !run_command(Cancel_Confirmation{id = 77}, {kind = .UI}).ok && 77 in ui_sup.web_cleanup, "a browser cannot decline for the Mac")
			viewport_test_device("")
			testing.expect(t, run_command(Cancel_Confirmation{id = 77}, {kind = .UI}).ok)
			viewport_test_device("again")
		}
		testing.expect(t, strings.contains(string(ui_sup.wbuf[:]), approved ? `"command":"worktree_cleanup","ok":true` : `"command":"worktree_cleanup","ok":false`))
		clear(&ui_sup.wbuf)
	}
	// A completion while the device is away must still release its draft.
	core_detach_window()
	ui_supervisor_link_check()
	window_link_finished(Finished_Event{request_id = 33, result = fail("save failed")})
	testing.expect(t, strings.contains(string(ui_sup.wbuf[:]), `"save_serial":44`), "a parked job draft receives its own save outcome")
	window_link_finished(Finished_Event{request_id = 32, result = fail("copy failed")})
	testing.expect(t, strings.contains(string(ui_sup.wbuf[:]), `"command":"fs_copy","ok":false`), "completion while detached")
	clear(&ui_sup.wbuf)
	_, again := core_attach_window(proc() {})
	assert(again)
	viewport_test_device("again")
	ui_sup.subscribers[strings.clone(ui_supervisor_client_id())] = true
	link_web_result("changes_commit", fail("retry"), 0)
	testing.expect(t, !strings.contains(string(ui_sup.wbuf[:]), `"seq":1,`) && strings.contains(string(ui_sup.wbuf[:]), `"command":"changes_commit"`), "sequence survives reconnect")
}

// The web file tree uses an opaque checkout id, never an absolute path. Even a
// second known project is not a valid destination through the current checkout.
@(test)
ui_supervisor_project_files :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	saved := ui_sup
	defer ui_sup = saved
	ui_sup = {}
	defer uist_free()
	defer files_test_cleanup()
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	window_link_for_test().web = true
	dir := tk_dir(t, "web-files")
	root, other := fmt.tprintf("%s/repo", dir), fmt.tprintf("%s/other", dir)
	testing.expect(t, tk_write(fmt.tprintf("%s/notes.md", root)))
	testing.expect(t, tk_write(fmt.tprintf("%s/other.md", other)))
	testing.expect(t, posix.symlink(strings.clone_to_cstring(other, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/out", root), context.temp_allocator)) == .OK)
	tk_shell_session(root)
	append(&state.projects, Project{id = 2, cwd = strings.clone(other)})
	state.layout.left_tab = .Files
	state.files.hide_ignored = true
	viewer.explorer_hash = ui_view_hash(fs_real(root))
	view, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{explorer = true})
	testing.expect(t, !strings.contains(view, "notes.md"), "cold directory is asynchronous")
	viewport_wait_files(t, root)
	view, _ = ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{explorer = true})
	alias := json_path(view, "root")
	if !testing.expect(t, alias != "" && strings.contains(view, `"rel":"notes.md"`) && !strings.contains(view, dir), view) do return
	testing.expect(t, alias != fmt.tprintf("@%x", ui_view_hash(fs_real(root))) && alias == ui_web_root_id(fs_real(root)), "opaque, stable handle")
	state.focus_widget = "palette"
	missing, _ := ui_view_json(&state, "tools", {web = true}, &Ui_Control_Plane{has_project = true, workspace = root, project = 1})
	other_tools, _ := ui_view_json(&state, "tools", {web = true}, &Ui_Control_Plane{has_project = true, workspace = other, project = 2})
	missing_settings, _ := ui_view_json(&state, "actions", {web = true})
	for name in ([]string{"AGENTS.md", "CLAUDE.md"}) do testing.expect(t, strings.contains(missing, fmt.tprintf(`"handle":"%s/%s","create":true`, alias, name)), "create missing instructions")
	testing.expect(t, strings.contains(other_tools, "Switch Files to the project checkout") && !strings.contains(other_tools, other), "explain sibling root")
	for name in ([]string{".pi/settings.json", ".claude/settings.json"}) do testing.expect(t, strings.contains(missing_settings, fmt.tprintf(`"reason":"Create %s in Files first`, name)), "explain missing settings")
	for name in ([]string{"AGENTS.md", "CLAUDE.md", ".pi/settings.json", ".claude/settings.json"}) do assert(tk_write(fmt.tprintf("%s/%s", root, name), "{}"))
	tools, _ := ui_view_json(&state, "tools", {web = true}, &Ui_Control_Plane{has_project = true, workspace = root, project = 1})
	palette, _ := ui_view_json(&state, "actions", {web = true})
	for name in ([]string{"AGENTS.md", "CLAUDE.md", ".pi/settings.json", ".claude/settings.json"}) {
		payload := strings.has_suffix(name, ".md") ? tools : palette
		testing.expectf(t, strings.contains(payload, fmt.tprintf("%s/%s", alias, name)) && !strings.contains(payload, root), "handle for %s", name)
	}
	state.focus_widget = ""
	client := ui_supervisor_client_id()
	ui_sup.subscribers[strings.clone(client)] = true
	for actor in ([]struct {provider, trust: string, level: uiir.Trust}{
		{"user", "user", .User}, {"demo", "mod", .Mod}, {"user", "bundled", .Bundled},
		{"deckhand", "user", .User}, {"deckhand", "bundled", .Bundled},
	}) {
		gen, refused := fs_model.gen, ui_sup.effects_refused
		viewer.explorer_page = 0
		ui_sup.events[1] = {window_link_serial(), strings.clone(actor.provider), actor.level, "", 0}
		ui_supervisor_effect(fmt.tprintf(`{{"type":"ui.effect","ticket":1,"client":"%s","provider":"%s","trust":"%s","effects":[{{"kind":"deck.actions.dispatch","data":{{"kind":"native","action":"files_refresh"}}}},{{"kind":"deck.actions.dispatch","data":{{"kind":"native","action":"explorer_page","args":{{"page":1}}}}}}]}}`, client, actor.provider, actor.trust))
		allowed := actor.level == .Bundled && actor.provider == "deckhand"
		testing.expect_value(t, fs_model.gen, gen + (allowed ? 1 : 0))
		testing.expect_value(t, viewer.explorer_page, allowed ? 1 : 0)
		testing.expect_value(t, ui_sup.effects_refused, refused + (allowed ? 0 : 2))
	}
	create :: proc(client, path: string) {
		ui_sup.events[1] = {window_link_serial(), strings.clone("deckhand"), .Bundled, "", 0}
		ui_supervisor_effect(fmt.tprintf(`{{"type":"ui.effect","ticket":1,"client":"%s","provider":"deckhand","trust":"bundled","effects":[{{"kind":"deck.actions.dispatch","data":{{"action":"create_file","args":{{"path":"%s"}}}}}}]}}`, client, path))
	}
	testing.expect(t, tk_write(fmt.tprintf("%s/café.pem", root), "fixture"))
	for suffix in ([]string{"", "../other/bad", "/abs", "out/bad", "private.pem", "a//b", ".GIT/hooks/x", "cafe\u0301.PEM"}) {
		before := ui_sup.effects_refused
		create(client, fmt.tprintf("%s/%s", alias, suffix))
		testing.expectf(t, ui_sup.effects_refused == before + 1, "refused %s", suffix)
	}
	create(client, fmt.tprintf("%s/bad", other))
	testing.expect(t, !os.exists(fmt.tprintf("%s/bad", other)))
	// Exclusive create must not open an existing file, even though show_file could.
	create(client, fmt.tprintf("%s/notes.md", alias))
	testing.expect_value(t, len(state.open_sessions[0].tabs), 1)
	create(client, fmt.tprintf("%s/good", alias))
	testing.expect(t, os.is_file(fmt.tprintf("%s/good", root)))
	testing.expect_value(t, len(state.open_sessions[0].tabs), 2)
	for left in ([]Left_Tab{.Files, .Sessions}) {
		state.layout.left_tab = left
		for {
			if _, err := cw.mem_recv(end, context.temp_allocator); err != .None do break
		}
		ui_sup.events[1] = {window_link_serial(), strings.clone("deckhand"), .Bundled, "", 0}
		ui_supervisor_effect(fmt.tprintf(`{{"type":"ui.effect","ticket":1,"client":"%s","provider":"deckhand","trust":"bundled","effects":[{{"kind":"deck.actions.dispatch","data":{{"action":"open_file","args":{{"path":"notes.md"}}}}}}]}}`, client))
		f, err := cw.mem_recv(end, context.temp_allocator)
		testing.expectf(t, err == .None && strings.contains(json_path(string(f.payload), "text"), "checkout"), "plain path must not reach open_file on %v", left)
		before := ui_sup.effects_refused
		ui_sup.events[1] = {window_link_serial(), strings.clone("deckhand"), .Bundled, "", 0}
		ui_supervisor_effect(fmt.tprintf(`{{"type":"ui.effect","ticket":1,"client":"%s","provider":"deckhand","trust":"bundled","effects":[{{"kind":"deck.actions.dispatch","data":{{"action":"open_file","args":{{"path":"%s/notes.md"}}}}}}]}}`, client, alias))
		testing.expect_value(t, ui_sup.effects_refused, before)
		testing.expect_value(t, len(state.open_sessions[0].tabs), 3)
	}
	// Edit here opens the editable source, not a read-only Markdown preview.
	for name in ([]string{"AGENTS.md", "CLAUDE.md"}) {
		state.focus_widget = "settings_instructions"
		v, _ := json.parse_string(fmt.tprintf(`{{"kind":"deck.actions.dispatch","data":{{"action":"show_file","args":{{"path":"%s/%s"}}}}}}`, alias, name), allocator = context.temp_allocator)
		testing.expect_value(t, ui_supervisor_dispatch({window_link_serial(), "deckhand", .Bundled, "", 0}, v, false), "")
		ed, editable := active_tab().kind.(Editor_Tab)
		testing.expectf(t, editable && ed.path == fmt.tprintf("%s/%s", root, name), "%s editable", name)
	}
	state.focus_widget = ""
	state.layout.left_tab = .Files
	changes := Changes_Repo{root = fs_real(root), files = make([dynamic]Change_File, context.temp_allocator)}
	append(&changes.files, Change_File{path = "private.pem", credential = true}, Change_File{path = "notes.md", staged = .All, status = 'M'})
	change := pane_add_tab(cur(), Tab{id = new_id(), kind = Changes_Tab{root = strings.clone(changes.root)}}).id
	session_show_tab(cur(), change)
	changes_view, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{changes = &changes})
	testing.expect(t, strings.contains(changes_view, fmt.tprintf(`"selected":%d`, change)) && strings.contains(changes_view, `"path":"notes.md"`) && !strings.contains(changes_view, root) && !strings.contains(changes_view, "private.pem"), "only relative non-credential changes")
	state.focus_widget = "settings_instructions"
	for name in ([]string{"AGENTS.md", "CLAUDE.md"}) {
		path := fmt.tprintf("%s/%s", root, name)
		assert(os.remove(path) == nil)
		create(client, fmt.tprintf("%s/%s", alias, name))
		editor, opened := active_tab().kind.(Editor_Tab)
		testing.expect(t, opened && editor.path == path && os.is_file(path), "exclusive create opens editable instruction source")
	}
	state.current_session, state.selected_project = 0, 2
	create(client, fmt.tprintf("%s/stale", alias))
	testing.expect(t, !os.exists(fmt.tprintf("%s/stale", other)) && !os.exists(fmt.tprintf("%s/stale", root)))
	testing.expect(t, state.files.hide_ignored, "the browser does not alter the Mac's preference")
}

// Quick Open from Sessions (not Files): a deep hit arrives through web_result.
// The palette closes before show_file; its previously projected handle must still work.
@(test)
ui_supervisor_quick_open :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	saved := ui_sup
	defer ui_sup = saved
	defer files_test_cleanup()
	root := tk_dir(t, "web-quick")
	testing.expect(t, tk_write(fmt.tprintf("%s/src/deep/needle.ts", root)))
	tk_shell_session(root)
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	viewport_test_device("quick")
	state.focus_widget = "palette:open_file"
	defer uist_free()
	if !uist_start(t, #directory + "/../../build/deckhand-ui-host") do return
	defer ui_supervisor_stop()
	sub := `{"type":"ui.subscribe","root":"deckhand.palette","profile":"desktop"}`
	uist_send(t, end, sub)
	full := uist_read_full(t, end)
	testing.expect(t, !strings.contains(full, root), "no absolute checkout path")
	tree, err := uiir.decode_full(full, context.temp_allocator)
	if !testing.expect(t, err == "", err) do return
	for n in tree.nodes do if uiir.str_get(&tree, n.key) == "query" {
		for query in ([]string{"obsoleted", "needle"}) {
			uist_send(t, end, fmt.tprintf(`{{"type":"ui.event","gen":%d,"node":"0x%x","event":"change","args":{{"value":"%s"}}}}`, tree.generation, u64(n.id), query))
		}
	}
	testing.expect_value(t, ui_sup.events[ui_sup.ticket].feedback, "find_files")
	sync := fs_stats.list_runs_sync
	uist_send(t, end, sub)
	uist_read_full(t, end) // the query ran
	testing.expect_value(t, fs_stats.list_runs_sync, sync)
	testing.expect_value(t, ui_sup.web_result_seq, 0)
	ui_find_step(time.tick_add(time.tick_now(), time.Second))
	viewport_wait_files(t, root)
	ui_find_step(time.tick_add(time.tick_now(), time.Second))
	testing.expect_value(t, ui_sup.web_result_seq, 1)
	uist_send(t, end, `{"type":"ui.unsubscribe"}`)
	core_detach_window()
	end, attached = core_attach_window(proc() {})
	assert(attached)
	viewport_test_device("quick")
	uist_send(t, end, sub)
	draft, why := uiir.decode_full(uist_read_full(t, end), context.temp_allocator)
	if !testing.expect(t, why == "", why) do return
	query := ""
	for n in draft.nodes do if uiir.str_get(&draft, n.key) == "query" do query = uiir.str_get(&draft, n.text)
	testing.expect_value(t, query, "needle")
	uist_send(t, end, sub)
	uist_press(t, end, "path:src/deep/needle.ts")
	uist_send(t, end, sub)
	uist_read_full(t, end)
	if !testing.expect_value(t, len(state.open_sessions[0].tabs), 2) do return
	tab, ok := state.open_sessions[0].tabs[1].kind.(Editor_Tab)
	testing.expect(t, ok && tab.path == fmt.tprintf("%s/src/deep/needle.ts", fs_real(root)))
}

// The paired user can change only this viewport's ignored filter. Content search
// must use the same file checks and never project the absolute root or hidden data.
@(test)
viewport_search :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	root := tk_dir(t, "web-search")
	tk_shell_session(root)
	assert(tk_write(fmt.tprintf("%s/src/app.txt", root), "one\nneedle here"))
	assert(tk_write(fmt.tprintf("%s/private.pem", root), "needle private"))
	viewport_test_device("A")
	state.layout.left_tab = .Files
	viewer.explorer_hash = ui_view_hash(root)
	browser := Caller{kind = .UI, web = true, web_device = viewport_live}
	testing.expect(t, run_command(Set_Files_Hide_Ignored{hide = true}, browser).ok && state.files.hide_ignored && !viewport_mac().files.hide_ignored)
	testing.expect(t, run_command(Set_Files_Filter{text = "app"}, browser).ok)
	fs_project_files_cached(root)
	viewport_wait_files(t, root)
	view, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{explorer = true})
	testing.expect(t, strings.contains(view, "src/app.txt") && !strings.contains(view, root))
	for args in ([]string{`{}`, `{"text":"needle"}`}) {
		v, _ := json.parse_string(fmt.tprintf(`{{"kind":"deck.actions.dispatch","data":{{"kind":"native","action":"search_project","args":%s}}}}`, args), allocator = context.temp_allocator)
		testing.expect_value(t, ui_supervisor_dispatch({window_link_serial(), "deckhand", .Bundled, "", 0}, v, false), "")
	}
	testing.expect_value(t, state.focus_widget, "project_search")
	for _ in 0 ..< 4 do ui_search_step(&viewer.search, root, web = true)
	view, _ = ui_view_json(&state, "files", {web = true})
	testing.expect(t, strings.contains(view, "needle here") && !strings.contains(view, "private") && !strings.contains(view, root), view)
	viewport_test_device("B")
	testing.expect(t, state.focus_widget == "" && state.files.filter == "" && !state.files.hide_ignored)
}

// A web selection is made of visible, checked handles. A batch delete still
// confirms, then only the originating device can offer its restore operation.
@(test)
viewport_batch :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	saved, trash := ui_sup, fs_trash_fn
	defer ui_sup, fs_trash_fn = saved, trash
	fs_trash_fn = proc(path: string) -> bool {
		fs_trash_where = fmt.tprintf("%s.in-trash", path)
		return os.rename(path, fs_trash_where) == nil
	}
	bin := uist_fake("exec cat >/dev/null")
	defer os.remove(bin)
	defer uist_free()
	if !uist_start(t, bin) do return
	defer ui_supervisor_stop()
	end, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	defer files_test_cleanup()
	root := tk_dir(t, "batch-view")
	tk_shell_session(root)
	a, b := fmt.tprintf("%s/a", root), fmt.tprintf("%s/b", root)
	assert(tk_write(a) && tk_write(b) && tk_write(fmt.tprintf("%s/to/keep", root)) && tk_write(fmt.tprintf("%s/c", root)))
	viewport_test_device("A")
	ui_sup.owner = viewport_live
	ui_sup.subscribers[strings.clone(ui_supervisor_client_id())] = true
	state.layout.left_tab = .Files
	viewer.explorer_hash = ui_view_hash(root)
	files_rows(root, true)
	viewport_wait_files(t, root)
	h := ui_web_root_id(root)
	batch :: proc(id, args: string) -> string {
		v, _ := jg.parse_string(fmt.tprintf(`{{"kind":"deck.actions.dispatch","data":{{"kind":"native","action":"%s","args":%s}}}}`, id, args), .JSON, true, context.temp_allocator)
		return ui_supervisor_dispatch({window_link_serial(), "deckhand", .Bundled, "", 0}, v, false)
	}
	testing.expect(t, batch("explorer_move", fmt.tprintf(`{{"paths":["%s/a","%s/../b"],"dir":"%s/to"}}`, h, h, h)) != "" && os.exists(a), "refuse before moving any")
	paths := fmt.tprintf(`{{"paths":["%s/a","%s/b"],"dir":"%s/to"}}`, h, h, h)
	// Real browser dispatch into a pipe: never start a shell or send a newline.
	{
		tab := session_work_tab(cur())
		tab.status, tab.has_term = .Running, true
		defer tab.status, tab.has_term = .Exited, false
		term := new(Term)
		assert(term_init(term, 80, 24))
		terms[tab.id] = term
		defer drop_term(tab.id)
		fds: [2]posix.FD
		assert(posix.pipe(&fds) == .OK)
		defer posix.close(fds[0])
		term.pty.fd, term.running = i32(fds[1]), true
		for handle in ([]string{a, "@dead/a", fmt.tprintf("%s/../a", h)}) {
			testing.expect(t, batch("explorer_insert", fmt.tprintf(`{{"tab_id":11,"paths":[%q]}}`, handle)) != "", "no raw or stale path")
		}
		testing.expect_value(t, batch("explorer_insert", fmt.tprintf(`{{"tab_id":11,"paths":["%s/a","%s/b"]}}`, h, h)), "")
		term.pty.fd, term.running = -1, false
		posix.close(fds[1])
		buf: [4096]u8
		n := posix.read(fds[0], &buf[0], len(buf))
		testing.expect_value(t, string(buf[:n]), fmt.tprintf("'%s' '%s' ", a, b))
		testing.expect(t, state.layout.left_tab == .Files, "insert without leaving the IDE")
	}
	one := fmt.tprintf(`{{"paths":["%s/a"],"relative":true}}`, h)
	testing.expect(t, batch("explorer_copy", one) != "", "a single item does not authorize a batch write")
	for args in ([]string{fmt.tprintf(`{{"paths":[%q]}}`, a), `{"paths":["@dead/a"]}`}) {
		testing.expect(t, batch("explorer_copy_paths", args) != "", "no raw or stale path")
		testing.expect_value(t, uist_clipboard(end), "")
	}
	for pair in ([][2]string{{paths, fmt.tprintf("%s\n%s", a, b)}, {fmt.tprintf(`{{"paths":["%s/a"]}}`, h), a},
	                        {one, "a"}, {fmt.tprintf(`{{"paths":["%s/a","%s/b"],"relative":true}}`, h, h), "a\nb"}}) {
		testing.expect_value(t, batch("explorer_copy_paths", pair[0]), "")
		testing.expect_value(t, uist_clipboard(end), pair[1])
	}
	testing.expect_value(t, batch("explorer_copy", fmt.tprintf(`{{"paths":["%s/a","%s/b"]}}`, h, h)), "")
	for _ in 0 ..< 1000 {
		inbox_drain()
		ui_web_copy_step()
		if viewer.copies.root == "" && !fs_copy_in_flight() do break
		time.sleep(5*time.Millisecond)
	}
	testing.expect(t, os.exists(fmt.tprintf("%s/a copy", root)) && os.exists(fmt.tprintf("%s/b copy", root)), "duplicate both, in order")
	files_rows(root, true)
	viewport_wait_files(t, root)
	testing.expect_value(t, batch("explorer_move", paths), "")
	if !testing.expect(t, !os.exists(a) && !os.exists(b), "moved both") do return
	a, b = fmt.tprintf("%s/to/a", root), fmt.tprintf("%s/to/b", root)
	cmd := Delete_Path{paths = {a, b}, undoable = true}
	uist_send(t, end, window_msg_command(cmd, "del", now = true))
	if !testing.expect_value(t, len(state.pending_confirmations), 1) do return
	cmd.confirm = state.pending_confirmations[0].token
	uist_send(t, end, window_msg_command(cmd, "confirm", now = true))
	testing.expect(t, !os.exists(a) && !os.exists(b))
	view, _ := ui_view_json(&state, "files", {web = true})
	serial := json_path(view, "explorer_undo")
	testing.expect_value(t, serial, "1")
	viewport_test_device("B")
	other, _ := ui_view_json(&state, "files", {web = true})
	testing.expect(t, !strings.contains(other, "explorer_undo"))
	viewport_test_device("A")
	testing.expect_value(t, batch("explorer_undo", `{"serial":1}`), "")
	testing.expect(t, os.exists(a) && os.exists(b), "both items restored")
	testing.expect(t, batch("explorer_undo", `{"serial":1}`) != "", "no replay")
	// The second source disappears after planning. A normal command error is
	// not enough: the user also needs the number left in the stopped batch.
	files_rows(root, true)
	viewport_wait_files(t, root)
	x, y := fmt.tprintf("%s/a copy", root), fmt.tprintf("%s/b copy", root)
	assert(os.exists(x) && os.exists(y))
	testing.expect_value(t, batch("explorer_copy", fmt.tprintf(`{{"paths":["%s/a copy","%s/b copy"]}}`, h, h)), "")
	assert(os.remove(y) == nil)
	for _ in 0 ..< 1000 {
		inbox_drain()
		ui_web_copy_step()
		if viewer.copies.root == "" && !fs_copy_in_flight() do break
		time.sleep(5*time.Millisecond)
	}
	reported := false
	for {
		f, err := cw.mem_recv(end, context.temp_allocator)
		if err != .None do break
		if json_path(string(f.payload), "type") == "toast" && strings.contains(json_path(string(f.payload), "text"), "1 remaining") do reported = true
	}
	testing.expect(t, reported, "copy stopped with one item remaining")
	for id in ([]string{"explorer_open_side", "explorer_open_terminal", "drop_open"}) {
		testing.expect(t, batch(id, fmt.tprintf(`{{"path":"%s/../a"}}`, h)) != "", "reject stale or invalid handles")
	}
	files_rows(root, true)
	viewport_wait_files(t, root)
	testing.expect_value(t, batch("drop_open", fmt.tprintf(`{{"path":"%s/a copy"}}`, h)), "")
	testing.expect_value(t, batch("explorer_open_side", fmt.tprintf(`{{"path":"%s/c"}}`, h)), "")
	testing.expect(t, len(cur().ide.panes) == 2 && len(cur().panes) == 1 && cur().panes[0].active == 11, "split the opened tab, not a new shell")
	state.layout.left_tab = .Files
	for path in ([]string{x, "@dead/a copy"}) {
		testing.expect(t, batch("drop_open", fmt.tprintf(`{{"path":%q}}`, path)) != "", "no raw or stale path")
	}
	pane := cur().ide.panes[0].id
	testing.expect_value(t, batch("drop_open", fmt.tprintf(`{{"path":"%s/a copy copy","pane":%d}}`, h, pane)), "")
	testing.expect(t, cur().ide.focused_pane == pane && len(cur().tabs) == 4, "open in the designated pane")
	state.layout.left_tab = .Files
	for files_only in ([]bool{false, true}) {
		if files_only do cur().agent = .Files
		view, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{explorer = true})
		testing.expect(t, (json_path(view, "terminal_here") == "true") == !files_only && !strings.contains(view, root), "session capability without host paths")
	}
	testing.expect(t, batch("explorer_open_terminal", fmt.tprintf(`{{"path":"%s/to"}}`, h)) != "", "report refusal in a Files session")
	testing.expect(t, len(cur().tabs) == 4, "terminal still subject to core refusal")
}

// A phone starting on a shell transitions into Files before the diff exists.
// The compact sheet must stay mounted for exactly this view change.
@(test)
viewport_changes_open :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	root := fs_real(tk_dir(t, "compact-changes"))
	assert(rd_git(root, "init", "-q"))
	tk_shell_session(root)
	viewport_test_device("phone")
	if !testing.expect_value(t, link_web_effect(`{"type":"changes_open","session":10}`, false), "") do return
	testing.expect_value(t, state.current_session, u64(10))
	testing.expect(t, state.layout.left_tab == .Files)
	tab := active_tab()
	if !testing.expect(t, tab != nil && tab_kind_name(tab.kind) == "changes") do return
	files, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{changes = changes_repo(root)})
	testing.expect(t, strings.contains(files, fmt.tprintf(`"selected":%d`, tab.id)))
}

@(test)
viewport_changes :: proc(t: ^testing.T) {check_viewport_changes(t, false)}

@(test)
viewport_changes_sibling :: proc(t: ^testing.T) {check_viewport_changes(t, true)}

@(private = "file")
check_viewport_changes :: proc(t: ^testing.T, sibling: bool) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	base := tk_dir(t, "changes-view")
	project := fmt.tprintf("%s/project", base)
	root := project
	assert(tk_write(fmt.tprintf("%s/a", project)) && rd_git(project, "init", "-q"))
	tk_shell_session(project)
	if sibling {
		root = fmt.tprintf("%s/sibling", base)
		assert(rd_git(project, "add", ".") && rd_git(project, "commit", "-qm", "init"))
		assert(rd_git(project, "worktree", "add", "-q", "-b", "feature", root))
		assert(rd_scan(project))
	}
	assert(tk_write(fmt.tprintf("%s/new.txt", root), strings.concatenate({"new line\n", strings.repeat("a", 20000, context.temp_allocator)}, context.temp_allocator)))
	state.open_sessions[0].tabs[0].kind = Changes_Tab{root = root}
	r := changes_repo(root)
	if !testing.expect(t, r != nil) do return
	append(&r.files, Change_File{path = strings.clone("new.txt"), status = '?', unstaged = true},
	       Change_File{path = strings.clone("private.pem"), status = '?', credential = true},
	       Change_File{path = strings.clone("image"), status = '?', binary = true})
	viewport_test_device("A")
	viewer.explorer_hash = ui_view_hash(project)
	testing.expect_value(t, ui_web_files_root(), project)
	press :: proc(action, path: string) -> string {
		v, _ := jg.parse_string(fmt.tprintf(`{{"kind":"deck.actions.dispatch","data":{{"kind":"native","action":"%s","args":{{"tab_id":11,"scope":"uncommitted","status":"untracked","path":"%s"}}}}}}`, action, path), .JSON, true, context.temp_allocator)
		return ui_supervisor_dispatch({window_link_serial(), "deckhand", .Bundled, "", 0}, v, false)
	}
	testing.expect(t, press("changes_select", "private.pem") != "" && press("changes_select", "image") != "")
	if !testing.expect_value(t, press("changes_select", "new.txt"), "") do return
	view :: proc(r: ^Changes_Repo) -> string {
		s, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{changes = r})
		return s
	}
	viewport_test_device("B")
	for _ in 0 ..< 1000 {
		inbox_drain()
		if !viewports[web_device_key("A")].rt.changes.diff_loading do break
		time.sleep(time.Millisecond)
	}
	testing.expect(t, !strings.contains(view(r), "new line") && !strings.contains(view(r), `"selected":true`))
	viewport_test_device("A")
	s := view(r)
	testing.expect(t, strings.contains(s, "+new line") && strings.contains(s, `"selected":true`) && !strings.contains(s, root) && !strings.contains(s, "private.pem"), s)
	testing.expect(t, len(s) < uiir.MAX_TEXT + 512 && strings.contains(s, "truncated"), "bounded preview")
	testing.expect(t, !strings.contains(s, `"open_at_mac"`))
	comment :: proc(gen: u64, trust: uiir.Trust) -> string {
		v, _ := jg.parse_string(fmt.tprintf(`{{"kind":"deck.actions.dispatch","data":{{"kind":"native","action":"comment_add","args":{{"tab_id":11,"scope":"uncommitted","status":"untracked","path":"new.txt","row":1,"diff_gen":%d,"text":"check"}}}}}}`, gen), .JSON, true, context.temp_allocator)
		return ui_supervisor_dispatch({window_link_serial(), "deckhand", trust, "", 0}, v, false)
	}
	gen := viewer.changes.diff_gen
	testing.expect(t, comment(gen, .User) != "" && comment(gen + 1, .Bundled) != "")
	testing.expect_value(t, len(state.open_sessions[0].comments), 0)
	if !testing.expect_value(t, comment(gen, .Bundled), "") do return
	testing.expect_value(t, len(state.open_sessions[0].comments), 1)
	testing.expect_value(t, state.open_sessions[0].comments[0].file, "new.txt")
	if !testing.expect_value(t, press("changes_open_hunk", "new.txt"), "") do return
	testing.expect_value(t, len(state.open_sessions[0].tabs), 2)
	web := Caller{kind = .UI, web = true, web_device = viewport_live}
	loaded := run_command(Doc_Open{tab_id = active_tab().id, attach = true, interactive = true}, web)
	if !testing.expectf(t, loaded.ok && strings.has_prefix(json_path(loaded.data, "text"), "new line\n"), "opened editor loads its file: %s", loaded.error) do return
	id, ok := strconv.parse_u64(json_path(loaded.data, "doc_id"))
	assert(ok && id != 0)
	rev, _ := strconv.parse_u64(json_path(loaded.data, "rev"))
	edited := run_command(Doc_Edit{doc_id = id, base_rev = rev, ops = []string{`{"at":0,"del":3,"ins":"edited"}`}}, web)
	testing.expect(t, edited.ok, edited.error)
	saved := run_command(Doc_Save{doc_id = id}, web)
	testing.expect(t, saved.ok, saved.error)
	text, _ := os.read_entire_file(fmt.tprintf("%s/new.txt", root), context.temp_allocator)
	testing.expect(t, strings.has_prefix(string(text), "edited line\n"))
	if sibling do testing.expect(t, !run_command(Create_File{path = fmt.tprintf("%s/another.txt", root)}, web).ok)
	testing.expect_value(t, ui_web_files_root(), project)
}

@(test)
web_parity_authority :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	web := Caller{kind = .UI, web = true}
	state.live.machine = "Studio"
	hub, _ := ui_view_json(&state, "status", {hub = true})
	settings, _ := ui_view_json(&state, "settings", {hub = true})
	testing.expect(t, strings.contains(hub, `"host_name":"Studio"`) && strings.contains(settings, `"can_manage_tools":false`), "native hub identifies the Mac that can edit tools")
	for enabled in ([]bool{false, true}) {
		state.settings.atlas_learns = enabled
		status, _ := ui_view_json(&state, "status", {web = true})
		for cmd in ([]string{"memory_write", "skill_write"}) do testing.expect(t, strings.contains(status, fmt.tprintf(`"%s":%v`, cmd, enabled)), cmd)
	}
	state.settings.dial_atlas_skills = .Strict
	status, _ := ui_view_json(&state, "status", {web = true})
	skill := run_command(Skill_Write{op = "add", name = "review"}, web)
	testing.expect_value(t, skill.error, "strict mode requires user approval for skill writes")
	testing.expect(t, strings.contains(status, `"skill_write":false`) && strings.contains(status, `"memory_write":true`), "Strict Skills affects only skill writes")
	for id in ([]string{"reveal_in_finder", "reveal"}) {
		testing.expectf(t, !web_may_run(id, command_spec(id).who), "%s cannot open Finder from a browser", id)
	}
	root := fs_real(tk_dir(t, "dock-web"))
	append(&state.dry_docks, Dry_Dock{id = "beacon", name = "Beacon", root_dir = root})
	append(&state.files.recent_folders, "/only/on/mac")
	for id in ([]string{"missing", ui_web_root_id("/only/on/mac"), "beacon"}) {
		cmd, err := parse_command(fmt.tprintf(`{{"type":"add_project","folder_id":"%s"}}`, id), context.temp_allocator)
		if !testing.expectf(t, err == "", "folder_id parses: %s", err) do continue
		r := run_command(cmd, web)
		testing.expect_value(t, r.ok, id == "beacon")
		testing.expect_value(t, len(state.projects), id == "beacon" ? 1 : 0)
		if r.ok do testing.expect_value(t, find_project(r.created_id).cwd, root)
	}
}

@(private = "file")
uist_clipboard :: proc(end: cw.Mem_End) -> (text: string) {
	for {
		f, err := cw.mem_recv(end, context.temp_allocator)
		if err != .None do return
		if json_path(string(f.payload), "request.op") == "clipboard_set" do text = json_path(string(f.payload), "request.text")
	}
}

// Only a checked row may supply clipboard text. worktree_copy is a native
// effect, not a command: compare its returned text across attachments.
@(test)
web_worktree_clipboard :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	end, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	root := tk_dir(t, "web-worktrees")
	tk_shell_session(root)
	if !rd_git(root, "init", "-q") do return
	assert(rd_git(root, "commit", "--allow-empty", "-qm", "init") && rd_git(root, "branch", "parked"))
	if !testing.expect(t, rd_scan(root)) do return
	args := make(json.Object, context.temp_allocator)
	args["path"] = json.String(root)
	before := ui_worktree_copy_text(root, args, web = false)
	testing.expect_value(t, before, root)
	viewport_test_device("A")
	testing.expect_value(t, ui_worktree_copy_text(root, args, web = false), before)
	viewer.explorer_hash = ui_view_hash(root)
	handle := ui_web_root_id(root)
	for pair in ([][2]string{{fmt.tprintf(`"path":"%s"`, handle), before}, {`"branch":"parked"`, "parked"},
	                        {fmt.tprintf(`"path":"%s","branch":"main"`, handle), "main"}, {fmt.tprintf(`"path":"%s"`, root), ""},
	                        {`"branch":"unknown"`, ""}, {fmt.tprintf(`"path":"%s","branch":"parked"`, handle), ""}}) {
		v, _ := jg.parse_string(fmt.tprintf(`{{"kind":"deck.actions.dispatch","data":{{"kind":"native","action":"worktree_copy","args":{{%s}}}}}}`, pair[0]), .JSON, true, context.temp_allocator)
		testing.expect(t, ui_supervisor_dispatch({window_link_serial(), "user", .User, "", 0}, v, false) != "")
		why := ui_supervisor_dispatch({window_link_serial(), "deckhand", .Bundled, "", 0}, v, false)
		testing.expectf(t, (why == "") == (pair[1] != ""), "%s: %s", pair[0], why)
		testing.expect_value(t, uist_clipboard(end), pair[1])
	}
}

@(test)
web_session_clipboard :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	root := tk_dir(t, "web-clipboard")
	tk_shell_session(root)
	path := fmt.tprintf("%s/session.jsonl", root)
	assert(tk_write(path, fmt.tprintf(`{{"type":"session","id":"s10","cwd":"%s","timestamp":"/Users/test/private/stamp"}}`, root)))
	append(&state.sessions, Session{id = "s10", path = path, title = "Review api_key=fixture-credential"})
	info := Session_Info{project_id = 1, pi_session_id = "s10"}
	plain := run_command(info, {kind = .Control})
	text := json_path(plain.data, "text")
	testing.expect(t, plain.ok && json_path(plain.data, "file") == path && json_path(plain.data, "cwd") == root)
	testing.expect(t, strings.contains(text, path) && strings.contains(text, "/Users/test/private/stamp"))
	testing.expect(t, strings.contains(text, "Review") && !strings.contains(plain.data, "fixture-credential"), "credentials stay out of the session facts")
	info.to = "clipboard"
	cmds := []Command{Copy_Path{project_id = 1}, Copy_Path{project_id = 1, pi_session_id = "s10"}, info}
	want := []string{root, path, text}
	for by in ([]Caller{{kind = .Control}, {kind = .Script}, {kind = .UI, hub = true}}) {
		for cmd, i in cmds {
			viewport_test_device("")
			before := run_command(cmd, by)
			testing.expect(t, before.ok && before.data == (i == 2 ? plain.data : ""))
			testing.expect_value(t, uist_clipboard(end), want[i])
			viewport_test_device("A")
			after := run_command(cmd, by)
			testing.expectf(t, after.ok && after.data == before.data, "%v: unchanged %s", by.kind, command_type(cmd))
			testing.expect_value(t, uist_clipboard(end), want[i])
		}
	}
	browser := Caller{kind = .UI, web = true, web_device = viewport_live}
	for cmd, i in cmds {
		r := run_command(cmd, browser)
		testing.expectf(t, r.ok && r.data == (i == 2 ? plain.data : ""), "browser %s: %s", command_type(cmd), r.error)
		testing.expect_value(t, uist_clipboard(end), want[i])
	}
	// A running Atlas fixture with a pipe for input; never start a process.
	home := Open_Session{id = 20, home = true, active_tab = 21, missing = true}
	append(&home.tabs, Tab{id = 21, kind = Pi_Tab{}, status = .Running, agent = .Idle})
	session_panes_init(&home)
	append(&state.open_sessions, home)
	state.home = home.id
	term := new(Term)
	assert(term_init(term, 80, 24))
	terms[21] = term
	defer drop_term(21)
	fds: [2]posix.FD
	assert(posix.pipe(&fds) == .OK)
	defer posix.close(fds[0])
	term.pty.fd, term.running = i32(fds[1]), true
	term_vt_write(term, transmute([]u8)string("\x1b[?2004h"))
	to_agent := Session_Info{project_id = 1, pi_session_id = "s10", to = "agent"}
	r := run_command(to_agent, browser)
	term.pty.fd, term.running = -1, false
	posix.close(fds[1])
	buf: [4096]u8
	n := posix.read(fds[0], &buf[0], len(buf))
	testing.expect(t, r.ok && r.data == plain.data && n > 0 && strings.contains(string(buf[:n]), path), "Atlas and the caller get the same paths")
	home_tab().waiting = true
	r = run_command(to_agent, browser)
	testing.expect(t, !r.ok && r.data == plain.data, "a failed paste still returns the session facts")
	testing.expect_value(t, uist_clipboard(end), fmt.tprintf("%s\n", text))
	// A pending paste can outlive the Mac link that started it.
	viewport_test_device("")
	home_tab().waiting, home_tab().agent = false, .Unknown
	started := agent_started
	defer agent_started = started
	agent_started = time.tick_now()
	testing.expect(t, run_command(to_agent, {kind = .UI}).ok)
	viewport_test_device("A")
	agent_pending_drop(21)
	testing.expect_value(t, uist_clipboard(end), fmt.tprintf("%s\n", text))
	for device in ([]string{"B", ""}) {
		viewport_test_device(device)
		for cmd in ([]Command{Copy_Path{project_id = 1}, Session_Info{project_id = 1, pi_session_id = "s10", to = "clipboard"}}) {
			testing.expect(t, !run_command(cmd, browser).ok, "a queued copy cannot target another viewer")
		}
	}
}

// The Mac owns cleanup even when the checking worker finishes on a web link.
// Test the protected bar's state.full/state.delta bytes as well as the Lua selectors.
@(test)
web_mac_confirmations :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	viewport_test_device("A")
	web := Caller{kind = .UI, web = true, web_device = viewport_live}
	@(static) finished: Result
	finished = {}
	old := window.test_event
	defer window.test_event = old
	window.test_event = proc(ev: Event) {
		if f, ok := ev.(Finished_Event); ok && f.request_id == 77 do finished = f.result
	}
	path := "/Users/test/only-mac/review"
	checked := Worktree_Cleanup_Done{path = path, branch = "only-mac", request_id = 77}
	worktrees_apply(checked, {kind = .Internal}, 0)
	if !testing.expect(t, len(state.pending_confirmations) == 1) do return
	p := state.pending_confirmations[0]
	testing.expect(t, finished.error == "needs_confirmation" && finished.confirm_token == "")
	testing.expect(t, strings.contains(finished.confirm_summary, fmt.tprintf("Confirm at your Mac · %s", machine_here_name())) && strings.contains(finished.confirm_summary, p.summary), "cleanup still explains the question")
	r, _ := worktrees_apply(Worktree_Cleanup{path = path, confirm = p.token}, web, 0)
	testing.expect_value(t, r.error, "confirm worktree cleanup at your Mac")
	state.settings.harness_flags[.Pi] = "--model FLAG-private --api-key CREDENTIAL-private"
	append(&state.pending_confirmations,
	       Pending_Confirmation{command = Machine_Remove{no = 4}, id = 41, token = "machine-fixture", summary = "only-mac-machine"},
	       Pending_Confirmation{command = Dry_Dock_Remove_Resource{dock_id = "host-only-dock"}, key = strings.clone("host-only-key"), id = 42, token = "dock-fixture", summary = "only-mac-dock"})
	state.focus_widget = "palette"
	for hub in ([]bool{false, true}) {
		l := window_link_for_test()
		if hub do viewport_test_device("")
		l.hub = hub
		// A repeated check must reuse the parked prompt without reusing its last viewer’s answer.
		worktrees_apply(checked, {kind = .Internal}, 0)
		testing.expect_value(t, finished.confirm_token, hub ? p.token : "")
		sent: State_Sent
		defer state_sent_free(&sent)
		full := state_full_json(&state, &sent)
		append(&state.pending_confirmations, Pending_Confirmation{command = Close_Tab{tab_id = 7}, id = 43, token = "ordinary-fixture", summary = "visible-close"})
		state.settings.harness_flags[.Pi] = fmt.tprintf("--model FLAG-private-%v --api-key CREDENTIAL-private", hub)
		state.settings.jobs_paused = !state.settings.jobs_paused
		delta, changed := state_delta_json(&state, &sent)
		testing.expect(t, changed && strings.contains(delta, "visible-close") && strings.contains(delta, "ordinary-fixture"), "ordinary prompts still arrive")
		for wire in ([]string{full, delta}) do for secret in ([]string{"machine-fixture", "dock-fixture", "host-only-dock", "host-only-key", "CREDENTIAL-private", "FLAG-private"}) {
			testing.expectf(t, !strings.contains(wire, secret), "linked frame withheld %s (hub=%v)", secret, hub)
		}
		attention, _ := ui_view_json(&state, "attention", {web = !hub, hub = hub})
		if hub {
			replica: State
			testing.expect_value(t, replica_apply(&replica, full, context.temp_allocator), "")
			if testing.expect_value(t, len(replica.pending_confirmations), 3) {
				for prompt, i in replica.pending_confirmations {
					original := state.pending_confirmations[i]
					testing.expect(t, prompt.token == "" && prompt.command == nil && prompt.key == "", "read-only on the hub")
					for part in ([]string{fmt.tprintf("Confirm at your Mac · %s", machine_here_name()), command_type(original.command)}) do testing.expect(t, strings.contains(prompt.summary, part), "the hub sees what to confirm and where")
					testing.expect_value(t, strings.contains(prompt.summary, original.summary), original.id == 41 || original.id == p.id) // keep the machine & cleanup question, never the dock's source details
				}
			}
			testing.expect(t, strings.contains(attention, "only-mac") && !strings.contains(attention, p.token), "hub Attention sees summaries, never tokens")
			for token in ([]string{p.token, "machine-fixture", "dock-fixture"}) do testing.expect(t, !run_command(Cancel_Confirmation{token = token}, {kind = .UI, hub = true}).ok, "hub cannot cancel a local-only prompt")
		} else {
			testing.expect(t, strings.contains(attention, `"confirmations":[{"id":43,`) && strings.contains(attention, "visible-close"), "Attention starts at the first visible prompt")
			for wire in ([]string{full, delta, attention}) do testing.expect(t, !strings.contains(wire, "only-mac") && !strings.contains(wire, p.token) && !strings.contains(wire, "worktree_cleanup"), "no Mac confirmation on web")
			palette, _ := ui_view_json(&state, "actions", {web = true})
			testing.expect(t, strings.contains(palette, `"type":"cancel_confirmation","id":43`), "cancel targets first visible prompt")
			for c in ([]Cancel_Confirmation{{id = p.id}, {token = p.token}, {id = 41}, {id = 42}}) do testing.expect(t, !run_command(c, web).ok, "Mac prompt cannot be cancelled from web")
		}
		pop(&state.pending_confirmations)
		l.hub = false
	}
	viewport_test_device("")
	local := state_full_json(&state)
	for value in ([]string{p.token, path, "machine-fixture", "dock-fixture", "host-only-dock", "host-only-key", "CREDENTIAL-private", "FLAG-private"}) {
		testing.expect(t, strings.contains(local, value), "the local window still has its confirmations and settings")
	}
	testing.expect(t, !run_command(Cancel_Confirmation{token = p.token}, {kind = .UI, hub = true}).ok, "a hub cannot cancel local .User_Control cleanup")
	testing.expect(t, run_command(Cancel_Confirmation{token = p.token}, {kind = .UI}).ok, "the local user can cancel cleanup by token")
}

// The browser delays typing, but submitting before the pause waits for the
// whole checkout. A worse, shallow hit must never win the race.
@(test)
viewport_explorer_submit :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	saved := ui_sup
	defer ui_sup = saved
	// Drain views without closing stdout: EOF stops the host and cancels Enter.
	bin := uist_fake("while IFS= read -r line; do :; done")
	defer os.remove(bin)
	defer uist_free()
	if !uist_start(t, bin) do return
	defer ui_supervisor_stop()
	_, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	defer files_test_cleanup()
	root := tk_dir(t, "explorer-submit")
	tk_shell_session(root)
	assert(tk_write(fmt.tprintf("%s/domain.txt", root)) && tk_write(fmt.tprintf("%s/src/main", root)))
	viewport_test_device("explorer")
	ui_sup.owner = viewport_live
	ui_sup.subscribers[strings.clone(ui_supervisor_client_id())] = true
	assert(run_command(Set_Left_Tab{tab = .Files}, {kind = .UI, web = true, web_device = viewport_live}).ok)
	viewer.explorer_hash = ui_view_hash(root)
	paths := make([]string, 5000, context.temp_allocator)
	paths[0], paths[len(paths)-1] = "domain.txt", "src/main"
	for &path in paths[1:len(paths)-1] do path = "src/unrelated/other.odin"
	fs_model.files[root] = File_List{list = paths, revision = 1}
	defer delete_key(&fs_model.files, root)
	effect :: proc(text: string, enter := false) -> string {
		kind := enter ? `"kind":"native","action":"explorer_filter_submit"` : `"action":"set_files_filter"`
		v, _ := jg.parse_string(fmt.tprintf(`{{"kind":"deck.actions.dispatch","data":{{%s,"args":{{"text":"%s"}}}}}}`, kind, text), .JSON, true, context.temp_allocator)
		return ui_supervisor_dispatch({window_link_serial(), "deckhand", .Bundled, "", 0}, v, false)
	}
	for query in ([]string{"m", "ma"}) do testing.expect_value(t, effect(query), "")
	testing.expect_value(t, state.files.filter, "")
	ui_sup.filter_timer.at._nsec -= i64(100 * time.Millisecond)
	ui_supervisor_tick()
	testing.expect_value(t, state.files.filter, "ma")
	testing.expect_value(t, effect("main"), "")
	testing.expect_value(t, effect("main", true), "")
	testing.expect_value(t, state.files.filter, "main")
	when TEST_HOOKS do test_files_filter_one_path = true
	ui_supervisor_tick()
	when TEST_HOOKS do test_files_filter_one_path = false
	q := &viewer.files.filter
	when TEST_HOOKS do testing.expect_value(t, q.next, 1)
	if !testing.expect(t, !q.done && len(q.hits) == 1 && q.hits[0].rel == "domain.txt", "first slice has a shallow hit") do return
	for _ in 0 ..< len(paths) {
		if !testing.expect(t, ui_supervisor_running(), "host stays attached during ranking") do return
		view, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{explorer = true})
		if !testing.expect_value(t, json_path(view, "filter_pending"), "true") do return
		testing.expect_value(t, len(cur().tabs), 1)
		ui_supervisor_tick()
		if q.done do break
	}
	ui_supervisor_tick()
	if !testing.expect(t, q.done && len(cur().tabs) == 2, "exactly one open after ranking") do return
	testing.expect_value(t, active_tab().title, "main")
	view, _ := ui_view_json(&state, "files", {web = true}, &Ui_Control_Plane{explorer = true})
	testing.expect(t, json_path(view, "filter_pending") != "true")
}

// serve_loop must wake immediately on deckhand-ui-host stdout (and writable stdin when wbuf is queued)
// instead of waiting for the 50–500 ms core timer; ui_package_dir_stamp must move on file edits.
@(test)
ui_supervisor_poll_fds_and_package_stamp :: proc(t: ^testing.T) {
	saved := ui_sup
	defer ui_sup = saved
	ui_sup = {stdin_fd = -1, stdout_fd = -1, keepalive_fd = -1}
	defer delete(ui_sup.wbuf)
	pfds: [4]posix.pollfd
	testing.expect_value(t, ui_supervisor_poll_fds(pfds[:]), 0)
	ui_sup.pid = 4242
	ui_sup.stdout_fd = 17
	ui_sup.stdin_fd = 18
	testing.expect_value(t, ui_supervisor_poll_fds(pfds[:]), 1)
	testing.expect_value(t, pfds[0].fd, posix.FD(17))
	testing.expect_value(t, pfds[0].events, posix.Poll_Event{.IN})
	append(&ui_sup.wbuf, u8('x'))
	testing.expect_value(t, ui_supervisor_poll_fds(pfds[:]), 2)
	testing.expect_value(t, pfds[1].fd, posix.FD(18))
	testing.expect_value(t, pfds[1].events, posix.Poll_Event{.OUT})

	dir := tk_dir(t, "pkg-stamp")
	f := fmt.tprintf("%s/root.lua", dir)
	testing.expect(t, tk_write(f, "return 1"))
	s1 := ui_package_dir_stamp(dir, "")
	s2 := ui_package_dir_stamp(dir, "")
	testing.expect_value(t, s1, s2)
	testing.expect(t, tk_write(f, "return 123456"))
	s3 := ui_package_dir_stamp(dir, "")
	testing.expect(t, s3 != s1, "stamp moves when a package file changes")

	// Same-size, same-second rewrite (preserving mtime) still moves the stamp via st_ctim.
	f_cs := strings.clone_to_cstring(f, context.temp_allocator)
	st_before: posix.stat_t
	if testing.expect(t, posix.lstat(f_cs, &st_before) == .OK) {
		testing.expect(t, tk_write(f, "return 654321")) // exact same byte length
		times := [2]posix.timespec{st_before.st_atim, st_before.st_mtim}
		// Restore exact mtime (which itself updates st_ctim on POSIX/APFS).
		testing.expect(t, posix.utimensat(posix.AT_FDCWD, f_cs, &times, {}) == .OK)
		s4 := ui_package_dir_stamp(dir, "")
		testing.expect(t, s4 != s3, "same-size, same-mtime rewrite still moves stamp via st_ctim")
	}
}

// ui_supervisor_read must flush updated views to ui_sup.wbuf immediately after a ui.effect
// (no waiting for the next ui_supervisor_tick), and must stop+reap on stdout EOF so poll
// never spins on POLLHUP.
@(test)
ui_supervisor_effect_flushes_delta_and_eof_stops :: proc(t: ^testing.T) {
	saved_sup := ui_sup
	saved_state := state
	defer {
		ui_sup = saved_sup
		state = saved_state
	}
	defer uist_free()

	// Part 1: fake host emits a ui.effect toggling left_tab -> files, then stays open.
	out := fmt.tprintf("/tmp/deckhand-uisup-%d-eff.txt", posix.getpid())
	defer os.remove(out)
	_, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	viewport_test_device("eff-flush")
	defer viewport_test_device("")
	client := ui_supervisor_client_id()
	eff_line := fmt.tprintf(`{{"v":1,"type":"ui.effect","ticket":1,"client":"%s","provider":"deckhand","trust":"bundled","effects":[{{"kind":"deck.actions.dispatch","data":{{"action":"set_left_tab","args":{{"tab":"files"}}}}}}]}}`, client)
	// Keep the stdout pipe open on fd 5 while cat records stdin. Redirecting its only
	// writer would let the same read see EOF and stop the host before flushing views.
	bin := uist_fake(fmt.tprintf("printf '*\\t%%s\\n' '%s'; exec cat 5>&1 > '%s'", eff_line, out))
	defer os.remove(bin)
	if !uist_start(t, bin) do return
	defer ui_supervisor_stop()
	ui_sup.owner = viewport_live
	ui_sup.subscribers[strings.clone(client)] = true
	ui_sup.events[1] = {serial = window_link_serial(), provider = strings.clone("deckhand"), trust = .Bundled}
	state.layout.left_tab = .Sessions
	// Wait until the effect line is readable on stdout, then run ui_supervisor_read() alone.
	pfd := [1]posix.pollfd{{fd = ui_sup.stdout_fd, events = {.IN}}}
	testing.expect(t, posix.poll(&pfd[0], 1, 2000) > 0, "effect line arrived")
	ui_supervisor_read()
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	if !testing.expect(t, ui_supervisor_running(), "host stays open after the effect") do return
	// Views delta must already have been written (to stdin or queued in wbuf) without calling ui_supervisor_tick.
	got := uist_input(out, `"type":"view.`)
	testing.expect(t, strings.contains(got, `"type":"view.`), "ui_supervisor_read flushes view.full/view.delta immediately after ui.effect")

	// Part 2: fake host exits immediately (stdout EOF). ui_supervisor_read must stop it and drop stdout_fd.
	ui_supervisor_stop()
	bin_eof := uist_fake("exit 0")
	defer os.remove(bin_eof)
	ui_sup.bin_override = bin_eof
	if err := ui_supervisor_start(); err != "" {testing.expectf(t, false, "starts: %s", err); return}
	pfd = {{fd = ui_sup.stdout_fd, events = {.IN}}}
	testing.expect(t, posix.poll(&pfd[0], 1, 2000) > 0, "EOF arrived")
	ui_supervisor_read()
	testing.expect(t, !ui_supervisor_running(), "stdout EOF stops the host")
	testing.expect_value(t, ui_sup.stdout_fd, posix.FD(-1))
	testing.expect_value(t, ui_sup.last_reset, "host_restart")
	pfds: [4]posix.pollfd
	testing.expect_value(t, ui_supervisor_poll_fds(pfds[:]), 0)
}

// One browser reads its views both ways: the diff it selected goes whole to its view.subscribe, and
// cut to what a string of a Lua tree holds, saying so, to the UI host.
@(test)
ui_supervisor_diff_fits_a_lua_tree :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	root := fs_real(tk_dir(t, "lua-diff"))
	LINE :: "0123456789 é line\n"
	LAST :: "the last line"
	assert(rd_git(root, "init", "-q"))
	assert(tk_write(fmt.tprintf("%s/new.txt", root), strings.concatenate({strings.repeat(LINE, 30*1024/len(LINE), context.temp_allocator), LAST, "\n"}, context.temp_allocator)))
	tk_shell_session(root)
	state.open_sessions[0].tabs[0].kind = Changes_Tab{root = root}
	append(&changes_repo(root).files, Change_File{path = strings.clone("new.txt"), status = '?', unstaged = true})
	viewport_test_device("phone")
	saved := ui_sup
	defer ui_sup = saved
	defer uist_free()
	out := fmt.tprintf("/tmp/deckhand-uisup-%d-diff.txt", posix.getpid())
	defer os.remove(out)
	bin := uist_fake(fmt.tprintf("exec cat > '%s'", out))
	defer os.remove(bin)
	if !uist_start(t, bin) do return
	defer ui_supervisor_stop()
	uist_send(t, end, `{"type":"view.subscribe"}`)
	uist_send(t, end, `{"type":"ui.subscribe","root":"deckhand.bridge","profile":"desktop"}`)
	uist_send(t, end, `{"type":"command","id":"c","now":true,"command":{"type":"changes_select","tab_id":11,"path":"new.txt","scope":"uncommitted","status":"untracked"}}`)
	for _ in 0 ..< 1000 {
		inbox_drain()
		if !viewer.changes.diff_loading do break
		time.sleep(time.Millisecond)
	}
	window_link_flush()
	ui_supervisor_after_link_io()

	// the last files each was sent that carries a diff
	diff_of :: proc(text: string) -> (diff, notice: string) {
		v, err := jg.parse_string(text, .JSON, true, context.temp_allocator)
		if err != nil do return
		o, _ := v.(json.Object)
		views, _ := o["views"].(json.Object)
		files, _ := views["files"].(json.Object)
		changes, _ := files["changes"].(json.Object)
		list, _ := changes["files"].(json.Array)
		for x in list {
			f, _ := x.(json.Object)
			if d, ok := f["diff"].(json.String); ok do return string(d), string(f["diff_notice"].(json.String) or_else "")
		}
		return
	}
	direct, direct_notice: string
	for {
		f, err := cw.mem_recv(end, context.temp_allocator)
		if err != .None do break
		if d, n := diff_of(string(f.payload)); d != "" do direct, direct_notice = d, n
	}
	testing.expectf(t, len(direct) > 30*1024 && strings.contains(direct, LAST) && direct_notice == "", "whole to the stream: %d bytes, %q", len(direct), direct_notice)
	lua, lua_notice: string
	for i := 0; i < 5000 && len(ui_sup.wbuf) > 0; i += 1 { // the pipe holds less than a full
		time.sleep(time.Millisecond)
		ui_supervisor_flush()
	}
	for line in strings.split_lines(uist_input(out, `"diff_notice":"Diff truncated`), context.temp_allocator) {
		if d, n := diff_of(line); d != "" do lua, lua_notice = d, n
	}
	testing.expectf(t, len(lua) > uiir.MAX_TEXT/2 && len(lua) <= uiir.MAX_TEXT && strings.has_prefix(direct, lua), "a tree's string holds the host's: %d bytes", len(lua))
	testing.expect_value(t, lua_notice, "Diff truncated. Open the file to see more.")
}
