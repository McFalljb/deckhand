package core

// Services, P3 (docs/plans/mods-and-services.md §4, §6 P3), at their observable boundaries: the
// spec a user writes (service_spec_parse), its approval hash (§4.2), the commands as callers send
// them (run_command: services_check runs after each, services_check_or_say), services.json across
// a core restart (services_load after services_save), the listener address rule, tokens.json's
// released format and the launch's rule for terminals no tab claims. A running service needs a
// session holder: the scenes (tests/scripts/services-*.sh) run those.

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import jg "../jsonguard"

// The spec: what §4.2 accepts in P3, and each refusal's reason (one row per rule).
@(test)
service_spec_rules :: proc(t: ^testing.T) {
	ok_base :: "name = \"Web\"\nargv = [\"/bin/cat\"]\n"
	Row :: struct {
		toml: string,
		why:  string, // "" = accepted; else a piece of the refusal
	}
	rows := []Row {
		{ok_base, ""},
		{"name = \"Web\"\ncmd = \"npm run dev\"\n", ""},
		{"name = \"Web\"\nargv = [\n  \"/bin/cat\",\n  \"-u\",\n]\nports = [8787]\nopen = \"http://127.0.0.1:8787/\"\nhealth = \"tcp:8787\"\nrestart = \"always\"\nstart = \"manual\"\ncwd = \"~/x\"\npass_env = [\"OPENAI_API_KEY\"]\ndescription = \"d\"\n", ""},
		{"argv = [\"/bin/cat\"]\n", "has no name"},
		{"name = \"Web\"\n", "argv or cmd"},
		{"name = \"Web\"\nargv = [\"/bin/cat\"]\ncmd = \"x\"\n", "argv or cmd"},
		{"name = \"Web\"\nargv = [\"bin/cat\"]\n", "program name or an absolute path"},
		{"name = \"Web\"\nargv = []\n", "argv is empty"},
		{ok_base + "name = \"Again\"\n", "duplicate key"},
		{ok_base + "[section]\n", "sections are not allowed"},
		{ok_base + "colour = \"red\"\n", "unknown key"},
		{ok_base + "env = \"A=1\"\n", "not available in this version"},
		{ok_base + "pin = \"x\"\n", "not available in this version"},
		{ok_base + "start = \"login\"\n", "not available yet"},
		{ok_base + "start = \"boot\"\n", "start must be"},
		{ok_base + "restart = \"sometimes\"\n", "restart must be"},
		{ok_base + "ports = [80]\n", "ports must be"},
		{ok_base + "ports = [8787, 8787]\n", "ports must be"},
		{ok_base + "ports = [1024, 1025, 1026, 1027, 1028, 1029, 1030, 1031, 1032]\n", "ports must be"},
		{ok_base + "health = \"tcp:8787\"\n", "health's port must be in ports"},
		{ok_base + "health = \"http://x\"\n", "health must be"},
		{ok_base + "ports = [8787]\nopen = \"http://127.0.0.1:9000/\"\n", "open's port must be in ports"},
		{ok_base + "ports = [8787]\nopen = \"http://example.com:8787/\"\n", "open must be"},
		{ok_base + "cwd = \"../up\"\n", "must not name .."},
		{ok_base + "pass_env = [\"DECKHAND_TOKEN\"]\n", "Deckhand's own"},
		{ok_base + "pass_env = [\"1BAD\"]\n", "not an environment variable name"},
		{"name = \"a\nb\"\nargv = [\"/bin/cat\"]\n", ""}, // the parser's \n escape: refused below as two lines
		{"", "empty or too large"},
	}
	for r, i in rows {
		_, ok, why := service_spec_parse(r.toml)
		if i == len(rows) - 2 {
			testing.expectf(t, !ok, "row %d: a two-line name must be refused", i)
			continue
		}
		if r.why == "" do testing.expectf(t, ok, "row %d refused: %s\n%s", i, why, r.toml)
		else do testing.expectf(t, !ok && strings.contains(why, r.why), "row %d: want %q, got ok=%v %q", i, r.why, ok, why)
	}
	spec, ok, _ := service_spec_parse(rows[2].toml)
	testing.expect(t, ok && len(spec.argv) == 2 && spec.health_port == 8787 && spec.restart == .Always && spec.start == .Manual && len(spec.pass_env) == 1, "the full spec's values")
	d, _, _ := service_spec_parse(ok_base)
	testing.expect(t, d.restart == .On_Failure && d.start == .Deckhand, "defaults: on-failure, deckhand")
}

// The approval hash (§4.2): a reference value computed apart (Python's hashlib over the formula),
// and the metamorphic laws: any byte of the text, or another argv[0], is another hash.
@(test)
service_spec_hash_rules :: proc(t: ^testing.T) {
	toml := "name = \"x\"\nargv = [\"/bin/cat\"]\n"
	testing.expect_value(t, service_spec_hash(toml, "/bin/cat"), "2c0f4c7a97e1bf3c23718c73bc5aea01c8ceccfa92567bb3d6c1ee94ec2fcb7c")
	h := service_spec_hash(toml, "/bin/cat")
	testing.expect(t, service_spec_hash(toml, "/usr/bin/cat") != h, "argv[0] is in the hash")
	for i in 0 ..< len(toml) {
		b := transmute([]u8)strings.clone(toml, context.temp_allocator)
		b[i] ~= 1
		testing.expectf(t, service_spec_hash(string(b), "/bin/cat") != h, "byte %d changed, the hash did not", i)
	}
	// the length prefix: text and argv0 never trade bytes
	testing.expect(t, service_spec_hash("ab", "c") != service_spec_hash("a", "bc"), "the boundary is in the hash")
	testing.expect_value(t, svc_hash_id(h), u64(0x2c0f4c7a97e1bf3c))
}

// Slugs and ids: whatever the name, the slug is a valid folder name (a sweep over every byte).
@(test)
service_slug_rules :: proc(t: ^testing.T) {
	for c in 0 ..< 256 {
		name := fmt.tprintf("A%cb", rune(c))
		testing.expectf(t, service_slug_ok(service_slug_of(name)), "byte %d: %q", c, service_slug_of(name))
	}
	testing.expect(t, service_slug_ok(service_slug_of(strings.repeat("x", 200, context.temp_allocator))), "long")
	testing.expect_value(t, service_slug_of("  "), "service")
	testing.expect_value(t, service_slug_of("My Web Server"), "my-web-server")
	testing.expect(t, !service_id_ok("u/../x") && !service_id_ok("m/x") && !service_id_ok("u/") && service_id_ok("u/web"), "ids")
}

// A listening socket's address: a reference over every IPv4 first byte and each IPv6 form.
@(test)
listen_addr_class_rules :: proc(t: ^testing.T) {
	for a in 0 ..< 256 {
		v := u32be(u32(a) << 24 | 1)
		want := a == 127 ? Listen_Addr.Loopback : .Other
		testing.expect_value(t, listen_addr_class(false, v, {}), want)
	}
	testing.expect_value(t, listen_addr_class(false, 0, {}), Listen_Addr.Wildcard)
	lo: [16]u8
	lo[15] = 1
	testing.expect_value(t, listen_addr_class(true, 0, lo), Listen_Addr.Loopback)
	testing.expect_value(t, listen_addr_class(true, 0, {}), Listen_Addr.Wildcard)
	m: [16]u8
	m[10], m[11], m[12], m[15] = 0xff, 0xff, 127, 1
	testing.expect_value(t, listen_addr_class(true, 0, m), Listen_Addr.Loopback)
	m[12], m[15] = 0, 0
	testing.expect_value(t, listen_addr_class(true, 0, m), Listen_Addr.Wildcard)
	m[12] = 10
	testing.expect_value(t, listen_addr_class(true, 0, m), Listen_Addr.Other)
	g: [16]u8
	g[0], g[15] = 0x20, 1
	testing.expect_value(t, listen_addr_class(true, 0, g), Listen_Addr.Other)
}

// Our own process listening on loopback: pid_listens finds it on its port, not on another, and
// says it is not a wildcard; listener_owned_by_group finds it in our group. (Loopback only: a
// test never binds every address, which would ask the firewall.)
@(test)
listener_owned_by_group_finds_ours :: proc(t: ^testing.T) {
	when ODIN_OS != .Darwin do return
	fd := posix.socket(.INET, .STREAM, .TCP)
	if !testing.expect(t, fd >= 0) do return
	defer posix.close(fd)
	sa := posix.sockaddr_in{sin_family = .INET, sin_addr = {s_addr = 0x7f000001}}
	when ODIN_OS == .Darwin do sa.sin_len = size_of(sa)
	if !testing.expect(t, posix.bind(fd, (^posix.sockaddr)(&sa), size_of(sa)) == .OK) do return
	if !testing.expect(t, posix.listen(fd, 1) == .OK) do return
	n := posix.socklen_t(size_of(sa))
	posix.getsockname(fd, (^posix.sockaddr)(&sa), &n)
	port := int(sa.sin_port)
	l, w := pid_listens(i32(posix.getpid()), port)
	testing.expectf(t, l && !w, "port %d: listens %v wildcard %v", port, l, w)
	l2, _ := pid_listens(i32(posix.getpid()), port == 65535 ? 65534 : port + 1)
	testing.expect(t, !l2, "another port")
	owner, wild := listener_owned_by_group(i32(posix.getpgrp()), port)
	testing.expect(t, owner == .Ours && !wild, "our group")
	testing.expect(t, svc_tcp_answers(port, 500), "the health check connects")
}

@(private = "file")
Svc_Fx :: struct {
	dir:      string,
	old_home: string,
}

@(private = "file")
svc_fx :: proc(t: ^testing.T) -> Svc_Fx {
	fx := Svc_Fx{dir = tk_dir(t, "dh-svc"), old_home = home_root}
	services_reset()
	home_root = fx.dir
	state.settings.keep_sessions = false
	services_load()
	return fx
}

@(private = "file")
svc_fx_end :: proc(fx: Svc_Fx) {
	services_reset()
	home_root = fx.old_home
}

@(private = "file")
svc_data_of :: proc(r: Result) -> json.Object {
	v, _ := jg.parse_string(r.data, .JSON, true, context.temp_allocator)
	o, _ := v.(json.Object)
	return o
}

// The commands, as the local user and a script send them, with Keep sessions running off: save
// approves and writes the spec, start is refused with the setting's words, stop keeps it
// stopped, list and logs answer, a second spec on a taken port is refused, delete removes the
// folder and the record. services_check runs after every command (run_command).
@(test)
services_commands_keep_off :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	ui := Caller{kind = .UI}
	script := Caller{kind = .Script}
	spec := "name = \"Web Server\"\nargv = [\"/bin/cat\"]\nports = [18787]\nhealth = \"tcp:18787\"\n"
	r := run_command(Service_Save{toml = spec}, ui)
	if !testing.expectf(t, r.ok, "save: %s", r.error) do return
	o := svc_data_of(r)
	id := string(o["id"].(json.String))
	testing.expect_value(t, id, "u/web-server")
	testing.expect_value(t, string(o["note"].(json.String)), SERVICE_KEEP_SESSIONS_TEXT)
	text, _ := os.read_entire_file(fmt.tprintf("%s/services/web-server/service.toml", fx.dir), context.temp_allocator)
	testing.expect_value(t, string(text), spec)
	testing.expect_value(t, len(state.services), 1)
	testing.expect_value(t, state.services[0].status, Service_Status.Stopped)
	// a script may start and stop, never save
	r = run_command(Service_Start_Cmd{id = id}, script)
	testing.expect(t, !r.ok && r.error == SERVICE_KEEP_SESSIONS_TEXT, r.error)
	r = run_command(Service_Restart_Cmd{id = id}, script)
	testing.expect(t, !r.ok && r.error == SERVICE_KEEP_SESSIONS_TEXT, r.error)
	r = run_command(Service_Save{toml = spec}, script)
	testing.expect(t, !r.ok && r.error == "not allowed for this caller", r.error)
	r = run_command(Service_Stop{id = id}, script)
	testing.expect(t, r.ok && state.services[0].stopped_by_user, r.error)
	// two services never declare one port
	r = run_command(Service_Save{toml = "name = \"Other\"\nargv = [\"/bin/cat\"]\nports = [18787]\n"}, ui)
	testing.expect(t, !r.ok && strings.contains(r.error, "port 18787"), r.error)
	// list: every row, keep_sessions; by id: its spec
	r = run_command(Service_List{}, script)
	o = svc_data_of(r)
	testing.expect(t, r.ok && len(o["services"].(json.Array)) == 1 && o["keep_sessions"].(json.Boolean) == false, r.data)
	r = run_command(Service_List{id = id}, script)
	o = svc_data_of(r)
	testing.expect(t, r.ok && string(o["spec"].(json.String)) == spec && string(o["argv0"].(json.String)) == "/bin/cat", r.data)
	// logs: none yet, then what the log holds; the path only for the local user
	log_dir := fmt.tprintf("%s/services/web-server/logs", fx.dir)
	os.make_directory_all(log_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/current.log", log_dir), transmute([]u8)string("hello\nsk-ant-api03-SECRETSECRETSECRETSECRET\n"))
	r = run_command(Service_Logs{id = id}, ui)
	o = svc_data_of(r)
	testing.expect(t, r.ok && strings.has_prefix(string(o["text"].(json.String)), "hello\n") && "path" in o, r.data)
	r = run_command(Service_Logs{id = id, since = 6}, script)
	o = svc_data_of(r)
	testing.expect(t, r.ok && !strings.contains(string(o["text"].(json.String)), "SECRETSECRET") && "path" not_in o, r.data)
	testing.expect_value(t, o["from"].(json.Integer), 6)
	r = run_command(Service_Logs{id = id, since = 1 << 40}, script)
	o = svc_data_of(r)
	testing.expect(t, r.ok && o["reset"].(json.Boolean) == true && o["from"].(json.Integer) == 0, r.data)
	// delete: the user's at this Mac; the folder and the record go
	r = run_command(Service_Delete{id = id}, script)
	testing.expect(t, !r.ok, "a script never deletes")
	r = run_command(Service_Delete{id = id}, ui)
	testing.expect(t, r.ok && len(state.services) == 0, r.error)
	testing.expect(t, !os.exists(fmt.tprintf("%s/services/web-server", fx.dir)), "the folder is gone")
	r = run_command(Service_Start_Cmd{id = id}, script)
	testing.expect(t, !r.ok && strings.has_prefix(r.error, "no service"), r.error)
}

// services.json round-trips (a core restart: services_load after services_save gives the same
// rows), and an entry whose spec no longer matches its hash is left out. The file is 0600.
@(test)
services_json_round_trip :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	ui := Caller{kind = .UI}
	for name, i in ([]string{"Alpha", "Beta"}) {
		r := run_command(Service_Save{toml = fmt.tprintf("name = \"%s\"\nargv = [\"/bin/cat\"]\nports = [%d]\nstart = \"manual\"\n", name, 19000 + i)}, ui)
		if !testing.expectf(t, r.ok, "save %s: %s", name, r.error) do return
	}
	run_command(Service_Stop{id = "u/beta"}, ui)
	before := make([dynamic]string, context.temp_allocator)
	for &r in state.services {
		b := strings.builder_make(context.temp_allocator)
		wire_write(&b, &r, type_info_of(Service_Row))
		append(&before, strings.to_string(b))
	}
	path := fmt.tprintf("%s/services.json", fx.dir)
	st: posix.stat_t
	testing.expect(t, posix.stat(strings.clone_to_cstring(path, context.temp_allocator), &st) == .OK && st.st_mode & (posix.S_IRWXG | posix.S_IRWXO) == {}, "services.json is 0600")
	services_reset()
	services_load()
	services_after()
	testing.expect_value(t, len(state.services), 2)
	for &r, i in state.services {
		b := strings.builder_make(context.temp_allocator)
		wire_write(&b, &r, type_info_of(Service_Row))
		testing.expectf(t, strings.to_string(b) == before[i], "row %d\n  before %s\n  after  %s", i, before[i], strings.to_string(b))
	}
	testing.expect_value(t, services_check(), "")
	// a hand-edited registry: Alpha's text changed, its hash not: left out at the next start
	text, _ := os.read_entire_file(path, context.temp_allocator)
	edited, _ := strings.replace(string(text), `name = \"Alpha\"`, `name = \"Alpha!\"`, 1, context.temp_allocator)
	_ = os.write_entire_file(path, transmute([]u8)edited)
	services_reset()
	services_load()
	services_after()
	testing.expect(t, len(state.services) == 1 && state.services[0].id == "u/beta", "the edited entry is left out")
}

// The spec file edited on disk is "changed: review": a start is refused with words that say so,
// the approved text stays, and saving it at the Mac approves the new one.
@(test)
services_changed_review :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	state.settings.keep_sessions = true // a start would wait for a holder; none is wanted here (no tick)
	ui := Caller{kind = .UI}
	spec := "name = \"Web\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n"
	if r := run_command(Service_Save{toml = spec}, ui); !testing.expect(t, r.ok, r.error) do return
	path := fmt.tprintf("%s/services/web/service.toml", fx.dir)
	edited := "name = \"Web\"\nargv = [\"/bin/cat\", \"-u\"]\nstart = \"manual\"\n"
	_ = os.write_entire_file(path, transmute([]u8)edited)
	s := services_find("u/web")
	s.file_at = {}
	services_event(s, {kind = .File_Changed, matches = false}) // what services_watch says on its next look
	services_after()
	testing.expect(t, state.services[0].changed, "changed: review")
	r := run_command(Service_Start_Cmd{id = "u/web"}, Caller{kind = .Control})
	testing.expect(t, !r.ok && strings.contains(r.error, "changed since it was saved"), r.error)
	r = run_command(Service_List{id = "u/web"}, ui)
	testing.expect(t, strings.contains(r.data, `"spec":"name = \"Web\"\nargv = [\"/bin/cat\"]`), r.data)
	r = run_command(Service_Save{id = "u/web", toml = edited}, ui)
	testing.expect(t, r.ok && !state.services[0].changed, r.error)
	r = run_command(Service_Start_Cmd{id = "u/web"}, Caller{kind = .Control})
	testing.expect(t, r.ok && state.services[0].status == .Waiting, r.data) // no holder here: it waits
}

// tokens.json's released format (§4.4: services never write it). A golden file in the released
// format, with each of the six kinds, loads; every kind a writer can emit (HELD_KIND_NAMES, the
// one table tokens_save writes from) is one of them; a file with any other kind is refused whole
// by a released core, which is why a service never appears there.
@(test)
tokens_json_released_format :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	golden, gerr := os.read_entire_file(fmt.tprintf("%s/tests/persist/tokens-released.json", tr_root()), context.temp_allocator)
	if !testing.expect(t, gerr == nil, "tests/persist/tokens-released.json") do return
	released := []string{"shell", "pi", "claude", "codex", "agy", "copilot"}
	for k in released do testing.expectf(t, strings.contains(string(golden), fmt.tprintf(`"kind":"%s"`, k)), "the golden lacks kind %s", k)
	for name, k in HELD_KIND_NAMES {
		if k == .Unknown do continue
		found := false
		for r in released do found ||= r == name
		testing.expectf(t, found, "a writer emits kind %q, which a released core refuses", name)
	}
	dir := tk_dir(t, "dh-tokrel")
	path := fmt.tprintf("%s/tokens.json", dir)
	key: [32]u8
	for i in 0 ..< 32 do key[i] = u8(i + 7)
	socket_tokens_disable(false)
	defer socket_tokens_disable(false)
	ok, why := macfile_write(path, TOKENS_KIND, string(golden), key[:])
	if !testing.expect(t, ok, why) do return
	loaded, lwhy := socket_tokens_enable(path, key[:])
	testing.expectf(t, loaded, "the released format loads: %s", lwhy)
	for term in 1 ..= 6 {
		_, has := socket_tokens_start_of(u32(term))
		testing.expectf(t, has, "term %d loaded", term)
	}
	socket_tokens_disable(false)
	service, _ := strings.replace(string(golden), `"kind":"shell"`, `"kind":"service"`, 1, context.temp_allocator)
	ok, why = macfile_write(path, TOKENS_KIND, service, key[:])
	loaded, lwhy = socket_tokens_enable(path, key[:])
	testing.expect(t, !loaded, "a file with kind service must be refused whole")
}

// The launch's rule for a holder terminal no tab claims (held_release_unclaimed), swept over all
// its inputs against the rule written apart: hang up only when nothing can be lost. A running
// terminal the saved workspace does not list (a service's, whose record was lost) is kept.
@(test)
held_release_unclaimed_keeps_unlisted :: proc(t: ^testing.T) {
	for bits in 0 ..< 16 {
		ended, clean, same, listed := bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0
		want := ended || (clean && same && listed)
		testing.expectf(t, held_release_unclaimed(ended, clean, same, listed) == want, "ended %v clean %v same %v listed %v", ended, clean, same, listed)
	}
	testing.expect(t, !held_release_unclaimed(false, true, true, false), "a running unlisted terminal is kept")
}

// Copy-truncate rotation (§4.4): past 10 MiB, current.log's bytes move to .1 (.1's to .2) and
// current.log starts again empty, the same file (a program's O_APPEND writes go on at its new
// end); at or under the limit nothing moves. Three files at most.
@(test)
service_log_rotation :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	dir := fmt.tprintf("%s/services/web/logs", fx.dir)
	os.make_directory_all(dir)
	cur := fmt.tprintf("%s/current.log", dir)
	write :: proc(path: string, n: int, b: u8) {
		buf := make([]u8, n, context.temp_allocator)
		for &x in buf do x = b
		_ = os.write_entire_file(path, buf)
	}
	size :: proc(path: string) -> i64 {
		st: posix.stat_t
		if posix.stat(strings.clone_to_cstring(path, context.temp_allocator), &st) != .OK do return -1
		return i64(st.st_size)
	}
	ino :: proc(path: string) -> u64 {
		st: posix.stat_t
		posix.stat(strings.clone_to_cstring(path, context.temp_allocator), &st)
		return u64(st.st_ino)
	}
	write(cur, SERVICE_LOG_MAX, 'a')
	service_log_rotate("web")
	testing.expect(t, size(cur) == SERVICE_LOG_MAX && !os.exists(fmt.tprintf("%s.1", cur)), "at the limit nothing moves")
	before := ino(cur)
	write(cur, SERVICE_LOG_MAX + 1, 'b')
	service_log_rotate("web")
	testing.expect_value(t, size(cur), 0)
	testing.expect_value(t, size(fmt.tprintf("%s.1", cur)), SERVICE_LOG_MAX + 1)
	testing.expect_value(t, ino(cur), before) // the same file: truncated, never replaced
	write(cur, SERVICE_LOG_MAX + 2, 'c')
	service_log_rotate("web")
	testing.expect_value(t, size(fmt.tprintf("%s.2", cur)), SERVICE_LOG_MAX + 1)
	testing.expect_value(t, size(fmt.tprintf("%s.1", cur)), SERVICE_LOG_MAX + 2)
	write(cur, SERVICE_LOG_MAX + 3, 'd')
	service_log_rotate("web")
	testing.expect_value(t, size(fmt.tprintf("%s.2", cur)), SERVICE_LOG_MAX + 2) // the oldest went
	testing.expect(t, !os.exists(fmt.tprintf("%s.3", cur)), "three files at most")
}
