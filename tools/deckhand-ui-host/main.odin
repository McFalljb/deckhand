package deckhand_ui_host

// The headless UI host (`deckhand-ui-host`, W01 DR-07 and §4.1): the core's child while a web
// client is subscribed to the UI tree (src/core/ui_supervisor.odin starts it and stops it 60 s
// after the last subscriber went). It runs src/uilua and lua_sandbox.UI_VM over the same bundled
// ui/ package as the window's local VM and speaks uilua's line protocol (headless.odin): JSON
// lines in on stdin (view.full / view.delta from the core's deck.view projections, the clients'
// ui.subscribe / ui.event / ui.ack / ui.unsubscribe), "<client>\t<message>" lines out on stdout
// (ui.full / ui.patch per client profile, desktop or compact). Shipped beside deckhand-mod-host:
// Deckhand Core.app/Contents/MacOS/ and the Linux tarball.
//
//   deckhand-ui-host --config-fd N [--keepalive-fd M]
//       the config (JSON, read once and closed): {"package": {"files": [{path, provider, trust,
//       source}]} (the bundled ui/, the user's <data_dir>/ui files as trust "user" and each
//       approved running mod's approved ui/ bytes as trust "mod"), "winners": {"<component>":
//       "<provider>"} (the user's pins), "user_commands": ["set_focus", ...] (Edit copy),
//       "look": "deckhand.graphite", "light": false,
//       "platform": "web"}; a later
//       config.theme line changes the look and appearance. The host never
//       reads a source from disk in this mode: the core sent the bytes it read (O_NOFOLLOW).
//       Exits when stdin ends or the keepalive fd closes (the core went).
//   deckhand-ui-host --ui-dir DIR [--auto-ack]      (tests and development)
//       the package read from DIR; --auto-ack acks every message it sends (no credit wait).
//   deckhand-ui-host --check DIR                    loads DIR's package, prints the diagnostics,
//       exits 0 when it composes.

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import jg "../../src/jsonguard"
import "../../src/uilua"

CONFIG_MAX_BYTES :: 16 * 1024 * 1024
LINE_MAX_BYTES :: 8 * 1024 * 1024

@(private = "file")
read_fd_all :: proc(fd: posix.FD, max_bytes: int) -> (string, bool) {
	buf := make([dynamic]u8, 0, 4096)
	chunk: [8192]u8
	for {
		n := posix.read(fd, raw_data(chunk[:]), len(chunk))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", false
		}
		if n == 0 do break
		if len(buf) + int(n) > max_bytes do return "", false
		append(&buf, ..chunk[:n])
	}
	return string(buf[:]), true
}

@(private = "file")
write_all :: proc(fd: posix.FD, s: string) -> bool {
	rest := transmute([]u8)s
	for len(rest) > 0 {
		n := posix.write(fd, raw_data(rest), uint(len(rest)))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return false
		}
		rest = rest[n:]
	}
	return true
}

@(private = "file")
flush_out :: proc(hs: ^uilua.Headless, auto_ack: bool) -> bool {
	for {
		if len(hs.out) == 0 do return true
		lines := make([dynamic]string, 0, len(hs.out), context.temp_allocator)
		for l in hs.out do append(&lines, strings.clone(l, context.temp_allocator))
		uilua.headless_out_clear(hs)
		for l in lines {
			if !write_all(1, l) || !write_all(1, "\n") do return false
		}
		if !auto_ack do return true
		for &c in hs.clients do if c.acked < c.sent {
			uilua.headless_handle(hs, fmt.tprintf(`{{"type":"ui.ack","client":"%s","gen":%d}}`, c.id, c.sent))
		}
	}
}

main :: proc() {
	config_fd, keepalive_fd: posix.FD = -1, -1
	ui_dir, check_dir := "", ""
	auto_ack := false
	args := os.args[1:]
	for i := 0; i < len(args); i += 1 {
		switch {
		case args[i] == "--config-fd" && i + 1 < len(args):
			if v, ok := strconv.parse_int(args[i + 1], 10); ok do config_fd = posix.FD(v)
			i += 1
		case args[i] == "--keepalive-fd" && i + 1 < len(args):
			if v, ok := strconv.parse_int(args[i + 1], 10); ok do keepalive_fd = posix.FD(v)
			i += 1
		case args[i] == "--ui-dir" && i + 1 < len(args):
			ui_dir = args[i + 1]
			i += 1
		case args[i] == "--check" && i + 1 < len(args):
			check_dir = args[i + 1]
			i += 1
		case args[i] == "--auto-ack":
			auto_ack = true
		case:
			fmt.eprintln("usage: deckhand-ui-host --config-fd N [--keepalive-fd M] | --ui-dir DIR [--auto-ack] | --check DIR")
			os.exit(2)
		}
	}

	hs: uilua.Headless
	uilua.headless_init(&hs)
	pkg: uilua.Package
	switch {
	case check_dir != "" || ui_dir != "":
		if err := uilua.package_read_bundled(&pkg, check_dir != "" ? check_dir : ui_dir); err != "" {
			fmt.eprintln("deckhand-ui-host:", err)
			os.exit(1)
		}
	case config_fd >= 0:
		raw, ok := read_fd_all(config_fd, CONFIG_MAX_BYTES)
		posix.close(config_fd)
		if !ok {
			fmt.eprintln("deckhand-ui-host: cannot read the config")
			os.exit(2)
		}
		v, jerr := jg.parse_string(raw, .JSON, true)
		cfg, isobj := v.(json.Object)
		if jerr != nil || !isobj {
			fmt.eprintln("deckhand-ui-host: the config is not a JSON object")
			os.exit(2)
		}
		ptext, merr := json.marshal(cfg["package"], {})
		if merr != nil {
			fmt.eprintln("deckhand-ui-host: the config has no package")
			os.exit(2)
		}
		if err := uilua.package_from_json(&pkg, string(ptext)); err != "" {
			fmt.eprintln("deckhand-ui-host:", err)
			os.exit(2)
		}
		if look, lok := cfg["look"].(json.String); lok && look != "" {
			delete(hs.host.look)
			hs.host.look = strings.clone(string(look))
		}
		if light, lok := cfg["light"].(json.Boolean); lok do hs.host.light = bool(light)
		if plat, pok := cfg["platform"].(json.String); pok && plat != "" {
			delete(hs.host.platform)
			hs.host.platform = strings.clone(string(plat))
		}
		if commands, ok := cfg["user_commands"].(json.Array); ok {
			uilua.host_set_user_commands(&hs.host, commands)
		}
		// the user's conflict-chooser pins (the window saves them): resolution by the pin, never load order
		if w, wok := cfg["winners"].(json.Object); wok {
			if wtext, werr := json.marshal(w, {sort_maps_by_key = true}, context.temp_allocator); werr == nil do uilua.host_winners_load(&hs.host, string(wtext))
		}
	case:
		fmt.eprintln("deckhand-ui-host: --config-fd or --ui-dir is required")
		os.exit(2)
	}
	// host_load: a broken user or mod file is left out (with its diagnostic), the rest loads
	loaded := uilua.host_load(&hs.host, &pkg)
	uilua.package_destroy(&pkg)
	if check_dir != "" {
		for d in hs.host.diags do fmt.eprintfln("%s:%d: [%s %s] %s", d.file, d.line, d.provider, d.component, d.text)
		os.exit(loaded ? 0 : 1)
	}
	if !loaded do for d in hs.host.diags do fmt.eprintfln("deckhand-ui-host: %s:%d: %s", d.file, d.line, d.text)

	// the loop: stdin lines in, protocol lines out; ends with stdin or the keepalive fd
	buf := make([dynamic]u8, 0, 65536)
	for {
		free_all(context.temp_allocator)
		pfds: [2]posix.pollfd
		pfds[0] = {fd = 0, events = {.IN}}
		n := 1
		if keepalive_fd >= 0 {
			pfds[1] = {fd = keepalive_fd, events = {.IN}}
			n = 2
		}
		pr := posix.poll(&pfds[0], posix.nfds_t(n), 1000)
		if pr < 0 {
			if posix.errno() == .EINTR do continue
			break
		}
		if n == 2 && pfds[1].revents != {} do break // the core went (its end closed)
		if pr == 0 do continue
		chunk: [65536]u8
		got := posix.read(0, raw_data(chunk[:]), len(chunk))
		if got < 0 {
			if posix.errno() == .EINTR || posix.errno() == .EAGAIN do continue
			break
		}
		eof := got == 0
		append(&buf, ..chunk[:got])
		for {
			nl := strings.index_byte(string(buf[:]), '\n')
			if nl < 0 do break
			line := strings.clone(strings.trim_right(string(buf[:nl]), "\r"), context.temp_allocator)
			remove_range(&buf, 0, nl + 1)
			if line == "" do continue
			if !uilua.headless_handle(&hs, line) do fmt.eprintln("deckhand-ui-host: a line it cannot read")
			if !flush_out(&hs, auto_ack) do os.exit(0)
		}
		if len(buf) > LINE_MAX_BYTES {
			fmt.eprintln("deckhand-ui-host: a line over the limit")
			os.exit(2)
		}
		if eof do break
	}
	uilua.headless_destroy(&hs)
	os.exit(0)
}
