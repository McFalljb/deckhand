package core

// Services, P3 (docs/plans/mods-and-services.md §4, §6 P3), at their observable boundaries: the
// spec a user writes (service_spec_parse), its approval hash (§4.2), the commands as callers send
// them (run_command: services_check runs after each, services_check_or_say), services.json across
// a core restart (services_load after services_save), the listener address rule, tokens.json's
// released format and the launch's rule for terminals no tab claims. A running service needs a
// session holder: the scenes (tests/scripts/services-*.sh) run those.

import "core:c"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core:unicode/utf8"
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
		{ok_base + "pass_env = [\"PI_DESK_TOKEN\"]\n", "Deckhand's own"},
		{ok_base + "pass_env = [\"1BAD\"]\n", "not an environment variable name"},
		{"name = \"a\\nb\"\nargv = [\"/bin/cat\"]\n", "one line"}, // TOML's \n escape: a name of two lines
		{"", "empty or too large"},
	}
	for r, i in rows {
		_, ok, why := service_spec_parse(r.toml)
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
	testing.expect_value(t, size(fmt.tprintf("%s.1", cur)), SERVICE_LOG_MAX) // its last SERVICE_LOG_MAX bytes
	testing.expect_value(t, ino(cur), before) // the same file: truncated, never replaced
	// far past the cap (a burst between two checks): .1 holds the newest SERVICE_LOG_MAX bytes only
	big := make([]u8, 2 * SERVICE_LOG_MAX + 5, context.temp_allocator)
	for &x, i in big do x = i < len(big) - SERVICE_LOG_MAX ? 'c' : 'C'
	_ = os.write_entire_file(cur, big)
	service_log_rotate("web")
	testing.expect_value(t, size(fmt.tprintf("%s.2", cur)), SERVICE_LOG_MAX)
	testing.expect_value(t, size(fmt.tprintf("%s.1", cur)), SERVICE_LOG_MAX)
	one, _ := os.read_entire_file(fmt.tprintf("%s.1", cur), context.temp_allocator)
	testing.expect(t, len(one) == SERVICE_LOG_MAX && one[0] == 'C' && one[len(one) - 1] == 'C', "the newest bytes kept")
	write(cur, SERVICE_LOG_MAX + 3, 'd')
	service_log_rotate("web")
	testing.expect_value(t, size(fmt.tprintf("%s.2", cur)), SERVICE_LOG_MAX) // the oldest went
	testing.expect(t, !os.exists(fmt.tprintf("%s.3", cur)), "three files at most")
}

// ---- round 1: identity (the run lock) and reused groups, the claim, records, logs, callers ----

// A process of another session (setsid: its own group, its pid the group's id), as a reused group
// id holds after its holder and every member of the old group are gone: our child, its pid and
// start time.
@(private = "file")
svc_foreign_start :: proc() -> (pid: i32, start: i64) {
	c := posix.fork()
	if c == 0 {
		posix.setsid()
		argv := []cstring{"/bin/sleep", "30", nil}
		posix.execv("/bin/sleep", raw_data(argv))
		posix._exit(127)
	}
	for _ in 0 ..< 400 { 	// until it runs sleep: setsid is done
		if id, ok := lock_proc_ident(i32(c)); ok && strings.has_suffix(id.exe, "/sleep") do return i32(c), id.start
		time.sleep(5 * time.Millisecond)
	}
	return i32(c), 0
}

// It was never signalled: still running 100 ms on (a kill, which lands a moment later, leaves our
// child a zombie, which waitpid reaps).
@(private = "file")
svc_foreign_alive :: proc(pid: i32) -> bool {
	for _ in 0 ..< 20 {
		st: i32
		if posix.waitpid(posix.pid_t(pid), &st, {.NOHANG}) != 0 do return false
		time.sleep(5 * time.Millisecond)
	}
	return true
}

@(private = "file")
svc_foreign_end :: proc(pid: i32) {
	posix.kill(posix.pid_t(pid), .SIGKILL)
	st: i32
	posix.waitpid(posix.pid_t(pid), &st, {})
}

// services.json with one service whose recorded instance is pid in group pgid, started at start;
// its holder long gone. The keys an older core wrote (boot, seen_at, exit_mark, holder_pid) are
// there too: such a file still loads.
@(private = "file")
svc_seed_instance :: proc(dir: string, pid, pgid: i32, start: i64) {
	toml := "name = \"Web\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n"
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":1,"services":[{{"id":"u/web","owner":"user","created_by":"user","hash":"%s","argv0":"/bin/cat","approved_at":1,"stopped_by_user":false,"restarts":0,`, service_spec_hash(toml, "/bin/cat"))
	fmt.sbprintf(&b, `"instance":{{"holder_instance":"gone","holder_pid":0,"holder_start":0,"terminal":3,"pid":%d,"pgid":%d,"start_time":%d,"hash":"%s","started_at":1,"boot":"an-older-core","seen_at":%d,"exit_mark":0}},"toml":`, pid, pgid, start, service_spec_hash(toml, "/bin/cat"), start)
	json_quote(&b, toml)
	strings.write_string(&b, "}]}\n")
	os.make_directory_all(fmt.tprintf("%s/services/web", dir))
	_ = os.write_entire_file(fmt.tprintf("%s/services.json", dir), transmute([]u8)strings.to_string(b))
}

// §4.4 "Identity": a process in the recorded group id that does not hold the service's run lock
// (another session's, as a reused id holds once every member of the old group is gone, also
// after a reboot: a free lock, a leader that is gone) is never signalled: not by the cleanup a
// dead holder's claim asks for, not by the stop path's signal or Stop All while the record is
// still live. With the lock free the record is forgotten at once.
@(test)
service_reused_group_never_signalled :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	Case :: enum {Dead_Holder, Live_Sites}
	for c in Case {
		fx := svc_fx(t)
		fpid, fstart := svc_foreign_start()
		if !testing.expectf(t, fstart > 1000, "%v: the foreign process started", c) {
			svc_foreign_end(fpid)
			svc_fx_end(fx)
			return
		}
		// the old leader: that pid, another start time (gone); the foreign process leads the id now
		svc_seed_instance(fx.dir, fpid, fpid, fstart - 1000)
		services_reset()
		services_load()
		s := services_find("u/web")
		if !testing.expectf(t, s != nil && s.m.live, "%v: an older core's record loads", c) {
			svc_foreign_end(fpid)
			svc_fx_end(fx)
			return
		}
		switch c {
		case .Dead_Holder:
			services_claim(false) // Boot: its holder is gone: dead, its group cleaned up
			testing.expect(t, !s.m.live && !s.m.prev, "the record is gone (its lock is free)")
		case .Live_Sites:
			ours, leader := svc_group_ours(s, s.inst)
			testing.expect(t, len(ours) == 0 && !leader, "nothing of the group is ours")
			services_signal(s, .SIGTERM)
			services_signal(s, .SIGKILL)
			// Stop All with the record live (its machine away, as a claim would leave it)
			s.m.status = .Away
			t0 := time.tick_now()
			services_stop_all()
			testing.expectf(t, time.tick_since(t0) < 3 * time.Second, "Stop All waited %v for a group that is not ours", time.tick_since(t0))
			testing.expect(t, !s.m.live && !s.m.prev, "Stop All: nothing of ours was left")
		}
		testing.expectf(t, svc_foreign_alive(fpid), "%v: another session's process in the recorded group id was signalled", c)
		svc_foreign_end(fpid)
		svc_fx_end(fx)
	}
}

// Ownership by the run lock (§4.4 "Identity"), with real processes, swept over {leader alive,
// gone} × {member has the lock's fd or not} × {member in the recorded group, or out of it (setsid,
// as daemon(3) leaves it)} × {lock held (flock) or free}, beside a process of another session
// that never has the lock: the group cleanup signals a process only when it is the recorded
// leader (pid and start time equal: the whole group with it) or holds the run lock (in the group
// or out of it); never the other session's process. It ends (Group_Gone) once the lock is free.
// "" or the first violation; the refusals and kills counted.
@(private = "file")
svc_ownership_sweep :: proc(t: ^testing.T, slug: string, refused, killed: ^int) -> string {
	s := services_find(fmt.tprintf("u/%s", slug))
	if s == nil do return "no service"
	path := strings.clone_to_cstring(service_lock_path(slug), context.temp_allocator)
	sleep_argv := []cstring{"/bin/sleep", "30", nil}
	execs :: proc(pid: i32) -> bool {
		for _ in 0 ..< 400 {
			if id, ok := lock_proc_ident(pid); ok && strings.has_suffix(id.exe, "/sleep") do return true
			time.sleep(5 * time.Millisecond)
		}
		return false
	}
	alive :: proc(pid: i32) -> bool {
		for _ in 0 ..< 20 { 	// a signal lands a moment later
			if _, ok := lock_proc_ident(pid); !ok do return false
			time.sleep(5 * time.Millisecond)
		}
		return true
	}
	for k in 0 ..< 16 {
		leader_alive, member_lock, in_group, held := k & 1 != 0, k & 2 != 0, k & 4 != 0, k & 8 != 0
		what := fmt.tprintf("leader alive %v, member has the lock's fd %v, in the group %v, lock held %v", leader_alive, member_lock, in_group, held)
		lk := posix.open(path, {.RDWR, .CREAT}, {.IRUSR, .IWUSR}) // inherited (not close-on-exec), as svc-run's
		if lk < 0 do return "the lock file"
		if held && flock(c.int(lk), LOCK_EX | LOCK_NB) != 0 do return "flock"
		pfd: [2]posix.FD
		posix.pipe(&pfd)
		other := posix.fork() // another session's process, without the lock: never ours
		if other == 0 {
			posix.setsid()
			posix.close(lk)
			posix.execv("/bin/sleep", raw_data(sleep_argv))
			posix._exit(127)
		}
		leader := posix.fork()
		if leader == 0 {
			posix.setsid()
			if in_group {
				m := posix.fork()
				if m == 0 {
					if !member_lock do posix.close(lk)
					me := i32(posix.getpid())
					posix.write(pfd[1], ([^]u8)(&me), size_of(me))
					posix.execv("/bin/sleep", raw_data(sleep_argv))
					posix._exit(127)
				}
			}
			if leader_alive do posix.execv("/bin/sleep", raw_data(sleep_argv)) // keeps the lock's fd, as svc-run's program
			posix._exit(0)
		}
		member: posix.pid_t = -1
		if !in_group {
			member = posix.fork()
			if member == 0 {
				posix.setsid()
				if !member_lock do posix.close(lk)
				posix.execv("/bin/sleep", raw_data(sleep_argv))
				posix._exit(127)
			}
		} else {
			got: i32
			posix.read(pfd[0], ([^]u8)(&got), size_of(got))
			member = posix.pid_t(got)
		}
		posix.close(pfd[0])
		posix.close(pfd[1])
		posix.close(lk)
		start: i64 = 12345 // a leader that is gone: any start time (its pid runs nothing)
		if leader_alive {
			execs(i32(leader))
			id, _ := lock_proc_ident(i32(leader))
			start = id.start
		} else {
			st: i32
			posix.waitpid(leader, &st, {})
		}
		execs(i32(member))
		execs(i32(other))
		s.prev = {pid = i32(leader), pgid = i32(leader), start_time = start}
		s.m.prev = true
		done := services_cleanup(s)
		lock_kept := held && (leader_alive || member_lock) // someone keeps the locked fd
		want_member := (in_group && leader_alive) || (member_lock && lock_kept)
		why := ""
		if leader_alive && alive(i32(leader)) do why = "the recorded leader was not signalled"
		if alive(i32(member)) == want_member do why = fmt.tprintf("the member: signalled %v, want %v", !want_member, want_member)
		if !alive(i32(other)) do why = "another session's process without the lock was signalled"
		if !done do why = "the cleanup did not finish: the lock is still held"
		if want_member do killed^ += 1
		else do refused^ += 1
		refused^ += 1 // the other session's process
		for p in ([]posix.pid_t{leader, member, other}) do if p > 0 do posix.kill(p, .SIGKILL)
		for p in ([]posix.pid_t{leader, member, other}) do if p > 0 {st: i32; posix.waitpid(p, &st, {})}
		if why != "" do return fmt.tprintf("%s: %s", what, why)
	}
	s.m.prev, s.prev = false, {}
	return ""
}

@(test)
service_ownership_by_run_lock :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	if r := run_command(Service_Save{toml = "name = \"Web\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n"}, Caller{kind = .UI}); !testing.expect(t, r.ok, r.error) do return
	refused, killed := 0, 0
	why := svc_ownership_sweep(t, "web", &refused, &killed)
	testing.expectf(t, why == "", "%s", why)
	testing.expectf(t, refused > 0 && killed > 0, "sometimes: %d refused, %d killed", refused, killed)
	// a deliberate fault: a rule that skips the lock check (every member of the group is ours)
	when ODIN_TEST {
		svc_test_member_rule = proc(leader_alive, holds_lock: bool) -> bool {return true}
		defer svc_test_member_rule = nil
		r2, k2 := 0, 0
		testing.expect(t, svc_ownership_sweep(t, "web", &r2, &k2) != "", "a rule without the lock check must fail the sweep")
	}
}

// Stop with a daemonized child (setsid, out of the group): one that kept the run lock's fd is ours
// and is stopped with the leader, and the stop ends (Group_Gone, stopped) once the lock is free;
// one that closed the fd is never signalled.
@(test)
service_stop_reaches_lock_holders :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	os.make_directory_all(fmt.tprintf("%s/services/web", fx.dir))
	lk := posix.open(strings.clone_to_cstring(service_lock_path("web")), {.RDWR, .CREAT}, {.IRUSR, .IWUSR})
	if !testing.expect(t, lk >= 0 && flock(c.int(lk), LOCK_EX | LOCK_NB) == 0, "the run lock") do return
	spawn :: proc(lk: posix.FD, keep: bool) -> (pid: i32, start: i64) {
		c := posix.fork()
		if c == 0 {
			posix.setsid()
			if !keep do posix.close(lk)
			argv := []cstring{"/bin/sleep", "30", nil}
			posix.execv("/bin/sleep", raw_data(argv))
			posix._exit(127)
		}
		for _ in 0 ..< 400 {
			if id, ok := lock_proc_ident(i32(c)); ok && strings.has_suffix(id.exe, "/sleep") do return i32(c), id.start
			time.sleep(5 * time.Millisecond)
		}
		return i32(c), 0
	}
	leader, lstart := spawn(lk, true)
	daemon, _ := spawn(lk, true) // kept the fd
	closer, _ := spawn(lk, false) // closed it
	posix.close(lk)
	defer for p in ([]i32{leader, daemon, closer}) {posix.kill(posix.pid_t(p), .SIGKILL); st: i32; posix.waitpid(posix.pid_t(p), &st, {})}
	svc_seed_instance(fx.dir, leader, leader, lstart)
	services_reset()
	services_load()
	services.booted = true
	s := services_find("u/web")
	if !testing.expect(t, s != nil && s.m.live, "its record") do return
	s.m.status = .Away // live, its holder not answering: no terminal watches it
	ours, _ := svc_group_ours(s, s.inst)
	testing.expect(t, slice.contains(ours, daemon) && slice.contains(ours, leader) && !slice.contains(ours, closer), "the daemon with the lock is ours, the one without is not")
	r := run_command(Service_Stop{id = "u/web"}, Caller{kind = .UI})
	testing.expect(t, r.ok, r.error)
	stopped := false
	for _ in 0 ..< 200 {
		s.away_at = {}
		services_tick()
		if s.m.status == .Stopped && !s.m.live && !s.m.prev {
			stopped = true
			break
		}
		time.sleep(10 * time.Millisecond)
	}
	testing.expectf(t, stopped, "the stop ended: %v", s.m.status)
	gone :: proc(pid: i32) -> bool {st: i32; return posix.waitpid(posix.pid_t(pid), &st, {.NOHANG}) == posix.pid_t(pid)}
	testing.expect(t, gone(leader) && gone(daemon), "the leader and the daemon that kept the lock were stopped")
	testing.expect(t, svc_foreign_alive(closer), "the daemon that closed the fd was never signalled")
}

// After a holder recovery the claim takes back only what the new holder lists: an instance it
// cannot claim, also one that is stopping, no longer watches its old terminal id (the new holder's
// terminal with that id is a tab's), and its holder being gone ends it.
@(test)
services_claim_unclaimed_forgets_terminal :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	fpid, fstart := svc_foreign_start() // a process of ours to stand for its leader (never signalled here: the stop path's grace)
	defer svc_foreign_end(fpid)
	svc_seed_instance(fx.dir, fpid, fpid, fstart)
	services_reset()
	services_load()
	services.booted = true // the launch's claim ran; this is a later one (holder_recover)
	s := services_find("u/web")
	if !testing.expect(t, s != nil && s.m.live) do return
	s.m.status, s.m.intent, s.m.kill_at = .Stopping, .Stop, svc_now() + 10_000
	s.term = 3
	services_claim(true) // a new holder: another instance, the record not claimed
	testing.expect_value(t, s.term, 0)
	testing.expect(t, !s.m.live && s.m.prev, "its holder gone: the leader is not watched as live any more, its group is cleaned up by the stop path")
	testing.expect_value(t, services_check(), "")
}

// A spawned instance is in services.json at once (a core that dies before its tick ends finds and
// claims it rather than starting a second one).
@(test)
service_spawn_recorded_at_once :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	if r := run_command(Service_Save{toml = "name = \"Web\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n"}, Caller{kind = .UI}); !testing.expect(t, r.ok, r.error) do return
	s := services_find("u/web")
	svc_record_spawn(s, 7, 4242, 123456)
	text, _ := os.read_entire_file(fmt.tprintf("%s/services.json", fx.dir), context.temp_allocator)
	v, _ := jg.parse_string(string(text), .JSON, true, context.temp_allocator)
	o, _ := v.(json.Object)
	list, _ := o["services"].(json.Array)
	inst: json.Object
	if len(list) == 1 do inst, _ = list[0].(json.Object)["instance"].(json.Object)
	testing.expectf(t, inst != nil && inst["pid"].(json.Integer) == 4242 && inst["terminal"].(json.Integer) == 7 && inst["start_time"].(json.Integer) == 123456, "the instance in services.json: %s", string(text))
}

// The spec file edited twice: Review… shows (and Save approves) the newest text, read again at each
// look while it differs, and at a list by id.
@(test)
services_changed_review_newest_edit :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	ui := Caller{kind = .UI}
	if r := run_command(Service_Save{toml = "name = \"Web\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n"}, ui); !testing.expect(t, r.ok, r.error) do return
	path := fmt.tprintf("%s/services/web/service.toml", fx.dir)
	s := services_find("u/web")
	changed_spec :: proc() -> string {
		r := run_command(Service_List{id = "u/web"}, Caller{kind = .UI})
		o := svc_data_of(r)
		c, _ := o["changed_spec"].(json.String)
		return string(c)
	}
	for edit in ([]string{"name = \"Web\"\nargv = [\"/bin/cat\", \"-u\"]\n", "name = \"Web\"\nargv = [\"/bin/cat\", \"-n\"]\n"}) {
		_ = os.write_entire_file(path, transmute([]u8)edit)
		s.file_at = {}
		services_tick()
		testing.expect(t, state.services[0].changed, "changed: review")
		testing.expect_value(t, s.file_text, edit)
		testing.expect_value(t, changed_spec(), edit)
	}
	third := "name = \"Web\"\nargv = [\"/bin/cat\", \"-b\"]\n"
	_ = os.write_entire_file(path, transmute([]u8)third)
	testing.expect_value(t, changed_spec(), third) // a list by id reads it again (no look since)
	r := run_command(Service_Save{id = "u/web", toml = changed_spec()}, ui)
	text, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, r.ok && string(text) == third && !state.services[0].changed, "Save approved the newest edit and kept it on disk")
}

// services.json is grow-only for what this core cannot use: entries of another kind or a later
// version (an id it does not know, a key it refuses) and unknown keys, at the top and in an entry,
// are written back as they were at the next save; only an entry whose spec does not match its
// hash is dropped.
@(test)
services_json_keeps_unknown :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	entry :: proc(id, toml: string, hash := "") -> string {
		b := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&b, `{{"id":"%s","owner":"user","hash":"%s","argv0":"/bin/cat","toml":`, id, hash != "" ? hash : service_spec_hash(toml, "/bin/cat"))
		json_quote(&b, toml)
		strings.write_string(&b, `,"future":{"x":[1,2]}}`)
		return strings.to_string(b)
	}
	ok_toml := "name = \"Used\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n"
	mod := entry("m/sample/web", "name = \"Mod\"\nargv = [\"/bin/cat\"]\n")
	login := entry("u/later", "name = \"Later\"\nargv = [\"/bin/cat\"]\nstart = \"login\"\nenv = \"A=1\"\n")
	bad := entry("u/bad", "name = \"Bad\"\nargv = [\"/bin/cat\"]\n", strings.repeat("0", 64, context.temp_allocator))
	text := fmt.tprintf(`{{"v":2,"later_top":"keep me","services":[%s,%s,%s,%s]}}`, entry("u/used", ok_toml), mod, login, bad)
	path := fmt.tprintf("%s/services.json", fx.dir)
	_ = os.write_entire_file(path, transmute([]u8)text)
	services_reset()
	services_load()
	testing.expect(t, len(services.list) == 1 && services.list[0].id == "u/used", "one entry this core runs")
	run_command(Service_Stop{id = "u/used"}, Caller{kind = .UI}) // a change: services.json written again
	out, _ := os.read_entire_file(path, context.temp_allocator)
	v, _ := jg.parse_string(string(out), .JSON, true, context.temp_allocator)
	o, _ := v.(json.Object)
	testing.expect(t, o["v"].(json.Integer) == 2 && string(o["later_top"].(json.String)) == "keep me", "the top-level keys as they were")
	list, _ := o["services"].(json.Array)
	ids := make(map[string]json.Object, 8, context.temp_allocator)
	for e in list do if eo, is := e.(json.Object); is do ids[string(eo["id"].(json.String))] = eo
	testing.expect(t, len(list) == 3 && "u/bad" not_in ids, "the hash mismatch alone is dropped")
	for id in ([]string{"u/used", "m/sample/web", "u/later"}) {
		e, has := ids[id]
		fut, _ := e["future"].(json.Object)
		arr, _ := fut["x"].(json.Array)
		testing.expectf(t, has && len(arr) == 2, "%s and its unknown key written back", id)
	}
	testing.expect(t, ids["u/used"]["stopped_by_user"].(json.Boolean), "the used entry's own state saved")
	// and again: a second load and save keeps them (idempotent)
	services_reset()
	services_load()
	services.dirty = true
	services_save()
	again, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(again), string(out))
}

// ---- service_logs: line-local redaction ----

SVC_LOG_PASS_A :: "CorrectHorse!Battery9" // after a "password:" a pattern matches only its start
SVC_LOG_PASS_B :: "line-one-secret-AAAA\nline-two-secret-BBBB\nline-three-secret-CCCC" // a value of several lines

// A service "Web" whose pass_env holds both values; its log folder. The log's path.
@(private = "file")
svc_logs_fx :: proc(t: ^testing.T, fx: Svc_Fx) -> (path: string, ok: bool) {
	os.set_env("DH_SVC_TEST_PASS_A", SVC_LOG_PASS_A)
	os.set_env("DH_SVC_TEST_PASS_B", SVC_LOG_PASS_B)
	r := run_command(Service_Save{toml = "name = \"Web\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\npass_env = [\"DH_SVC_TEST_PASS_A\", \"DH_SVC_TEST_PASS_B\"]\n"}, Caller{kind = .UI})
	if !testing.expect(t, r.ok, r.error) do return "", false
	dir := fmt.tprintf("%s/services/web/logs", fx.dir)
	os.make_directory_all(dir)
	return fmt.tprintf("%s/current.log", dir), true
}

@(private = "file")
svc_logs_read :: proc(since, max_bytes: int, caller: Caller, log := "") -> (text: string, next: i64, o: json.Object) {
	r := run_command(Service_Logs{id = "u/web", since = i64(since), max_bytes = max_bytes, log = log}, caller)
	o = svc_data_of(r)
	tx, _ := o["text"].(json.String)
	nx, _ := o["next"].(json.Integer)
	return string(tx), nx, o
}

// A private key of about 3 KiB: its BEGIN line, 48 lines of 64 base64 characters (pseudo-random
// from seed), its END line. The lines.
@(private = "file")
svc_test_key :: proc(seed: u32) -> []string {
	b64 := "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
	x := seed
	lines := make([dynamic]string, context.temp_allocator)
	append(&lines, "-----BEGIN RSA PRIVATE KEY-----")
	for _ in 0 ..< 48 {
		b := make([]u8, 64, context.temp_allocator)
		for &c in b {
			x = x * 1664525 + 1013904223
			c = b64[(x >> 24) & 63]
		}
		append(&lines, string(b))
	}
	append(&lines, "-----END RSA PRIVATE KEY-----")
	return lines[:]
}

// (a) Split invariance: for generated logs (lines of plain text, unicode, empty lines, secrets,
// pass_env values and their lines, private key lines) and every set of cuts at line boundaries,
// the windows a script reads between the cuts, concatenated, are the whole log as it reads it,
// which is the log redacted line by line (svc_redact_line, each line alone).
@(test)
service_logs_split_invariance :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	defer {os.unset_env("DH_SVC_TEST_PASS_A"); os.unset_env("DH_SVC_TEST_PASS_B")}
	path, ok := svc_logs_fx(t, fx)
	if !ok do return
	script := Caller{kind = .Script}
	key := svc_test_key(7)
	pool := []string{"héllo wörld ✓", "", "password: " + SVC_LOG_PASS_A, "line-two-secret-BBBB", "key sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef here", key[0], key[1], key[2], key[49], "GET / 200 in 3 ms", "token=abcdefghijklmnopqrstuvwxyz0123", "✓✓✓"}
	s := services_find("u/web")
	_, secrets := svc_env(s)
	x := u32(1)
	cuts_tried := 0
	for g in 0 ..< 6 {
		lines := make([dynamic]string, context.temp_allocator)
		append(&lines, "— started pid 1, spec 000000000000…") // since 0 is the tail: the windows start after it
		for _ in 0 ..< 8 {
			x = x * 1664525 + 1013904223
			append(&lines, pool[(x >> 16) % u32(len(pool))])
		}
		b := strings.builder_make(context.temp_allocator)
		starts := make([dynamic]int, context.temp_allocator)
		twin := strings.builder_make(context.temp_allocator)
		for l, i in lines {
			append(&starts, strings.builder_len(b))
			strings.write_string(&b, l)
			strings.write_byte(&b, '\n')
			if i > 0 {
				strings.write_string(&twin, svc_redact_line(l, secrets))
				strings.write_byte(&twin, '\n')
			}
		}
		log := strings.to_string(b)
		_ = os.write_entire_file(path, transmute([]u8)log)
		h := starts[1]
		whole, _, _ := svc_logs_read(h, len(log), script)
		if !testing.expectf(t, whole == strings.to_string(twin), "log %d: the whole read is the log redacted line by line\n%q\nwant\n%q", g, whole, strings.to_string(twin)) do return
		inner := starts[2:] // the line boundaries a cut may fall on
		for mask in 0 ..< 1 << uint(len(inner)) {
			cuts := make([dynamic]int, context.temp_allocator)
			append(&cuts, h)
			for st, k in inner do if mask & (1 << uint(k)) != 0 do append(&cuts, st)
			append(&cuts, len(log))
			got := strings.builder_make(context.temp_allocator)
			for k in 0 ..< len(cuts) - 1 {
				text, next, _ := svc_logs_read(cuts[k], cuts[k + 1] - cuts[k], script)
				if !testing.expectf(t, int(next) == cuts[k + 1], "log %d cuts %v: window %d ends at %d", g, cuts, k, next) do return
				strings.write_string(&got, text)
			}
			cuts_tried += 1
			if !testing.expectf(t, strings.to_string(got) == whole, "log %d cuts %v:\n%q\nwant\n%q", g, cuts, strings.to_string(got), whole) do return
		}
	}
	testing.expect_value(t, cuts_tried, 6 * 128)
}

// (b) No piece of a secret in any reply a script gets, over a sweep of (since, max_bytes), on logs
// of a few KiB holding a full private key (about 3 KiB), a key split by a rotation (the log starts
// inside it), a key cut at the live end (its last line still being written), a pass_env value
// after a "password:" (a pattern matches only its start) and a pass_env value of several lines.
// Each reply is whole lines (or a long line's placeholder) and moves on.
@(test)
service_logs_never_leak :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	defer {os.unset_env("DH_SVC_TEST_PASS_A"); os.unset_env("DH_SVC_TEST_PASS_B")}
	path, ok := svc_logs_fx(t, fx)
	if !ok do return
	script := Caller{kind = .Script}
	key := svc_test_key(42)
	token := "sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef"
	// what must never show: every 8 bytes of each secret
	secrets := make([dynamic]string, context.temp_allocator)
	append(&secrets, token[3:], SVC_LOG_PASS_A)
	for l in strings.split_lines(SVC_LOG_PASS_B, context.temp_allocator) do append(&secrets, l)
	for l in key[1:len(key) - 1] do append(&secrets, l)
	grams := make(map[string]bool, 4096, context.temp_allocator)
	for sec in secrets do for i := 0; i + 8 <= len(sec); i += 1 do grams[sec[i:i + 8]] = true
	leak :: proc(text: string, grams: map[string]bool) -> string {
		for i := 0; i + 8 <= len(text); i += 1 do if text[i:i + 8] in grams do return text[i:i + 8]
		return ""
	}
	head := fmt.tprintf("héllo wörld ✓\nkey %s here\npassword: %s\nvalue follows:\n%s\nlast of the head ✓\n", token, SVC_LOG_PASS_A, SVC_LOG_PASS_B)
	tail := "GET / 200\nbye ✓✓\n"
	keyed := strings.builder_make(context.temp_allocator)
	for l in key do fmt.sbprintf(&keyed, "%s\n", l)
	rotated := strings.builder_make(context.temp_allocator) // current.log starts inside the key
	for l in key[20:] do fmt.sbprintf(&rotated, "%s\n", l)
	live := strings.builder_make(context.temp_allocator) // the key's last line still being written
	for l in key[:30] do fmt.sbprintf(&live, "%s\n", l)
	strings.write_string(&live, key[30][:32])
	logs := []string{
		strings.concatenate({head, strings.to_string(keyed), tail}, context.temp_allocator),
		strings.concatenate({strings.to_string(rotated), head, tail}, context.temp_allocator),
		strings.concatenate({head, tail, strings.to_string(live)}, context.temp_allocator),
	}
	sizes := []int{1, 8, 40, 64, 65, 100, 333, 1500, 4096}
	replies, placeholders := 0, 0
	for log, v in logs {
		_ = os.write_entire_file(path, transmute([]u8)log)
		sinces := make([dynamic]int, context.temp_allocator)
		for i in 0 ..= len(log) do if i % 13 == 0 || i == len(log) || (i > 0 && log[i - 1] == '\n') do append(&sinces, i)
		for since in sinces do for mb in sizes {
			text, next, _ := svc_logs_read(since, mb, script)
			replies += 1
			if l := leak(text, grams); l != "" {
				testing.expectf(t, false, "log %d since %d max %d: %q shows %q", v, since, mb, text, l)
				return
			}
			if !utf8.valid_string(text) || (text != "" && !strings.has_suffix(text, "\n")) {
				testing.expectf(t, false, "log %d since %d max %d: not whole lines: %q", v, since, mb, text)
				return
			}
			if strings.has_prefix(text, "[a line of ") do placeholders += 1
			testing.expectf(t, since == 0 || int(next) >= since, "log %d since %d: next %d went back", v, since, next)
		}
	}
	testing.expectf(t, placeholders > 0, "sometimes: a line longer than the window (%d replies)", replies)
}

// (c) The user at this Mac reads the bytes as they are (a private key's lines and pass_env values
// too); a rotation since a read starts over (reset).
@(test)
service_logs_local_raw :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	fx := svc_fx(t)
	defer svc_fx_end(fx)
	defer {os.unset_env("DH_SVC_TEST_PASS_A"); os.unset_env("DH_SVC_TEST_PASS_B")}
	path, ok := svc_logs_fx(t, fx)
	if !ok do return
	ui := Caller{kind = .UI}
	script := Caller{kind = .Script}
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, "password: %s\n%s\n", SVC_LOG_PASS_A, SVC_LOG_PASS_B)
	for l in svc_test_key(3) do fmt.sbprintf(&b, "%s\n", l)
	log := strings.to_string(b)
	_ = os.write_entire_file(path, transmute([]u8)log)
	local, _, o := svc_logs_read(0, 0, ui)
	testing.expect_value(t, local, log)
	testing.expect(t, string(o["path"].(json.String)) == path, "the local user gets the path")
	redacted, _, so := svc_logs_read(0, 0, script)
	testing.expect(t, redacted != log && "path" not_in so, "a script gets neither the raw text nor the path")
	// a rotation since: reset, though the log grew past since again
	_, next0, o0 := svc_logs_read(0, 0, script)
	turn := string(o0["log"].(json.String))
	big := make([]u8, SERVICE_LOG_MAX + 1, context.temp_allocator)
	for &x in big do x = '\n'
	_ = os.write_entire_file(path, big)
	service_log_rotate("web")
	_ = os.write_entire_file(path, transmute([]u8)strings.repeat("after rotation\n", 400, context.temp_allocator))
	_, _, o1 := svc_logs_read(int(next0), 0, script, turn)
	testing.expectf(t, o1["reset"].(json.Boolean) && o1["from"].(json.Integer) == 0 && string(o1["log"].(json.String)) != turn, "rotated: reset: %v", o1)
	_, _, o2 := svc_logs_read(15, 0, script, string(o1["log"].(json.String)))
	testing.expect(t, !o2["reset"].(json.Boolean), "the same turn: no reset")
}

// argv[0] by name: found only in the job PATH's absolute folders, never by a relative one (that
// would name a program by the core's working folder).
@(test)
service_argv0_skips_relative_path :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	dir := tk_dir(t, "dh-svc-rel")
	prog := fmt.tprintf("%s/svcprog", dir)
	_ = os.write_entire_file(prog, transmute([]u8)string("#!/bin/sh\n"))
	posix.chmod(strings.clone_to_cstring(prog, context.temp_allocator), posix.S_IRWXU)
	cwd, _ := os.get_working_directory(context.temp_allocator)
	rel := fmt.tprintf("%s%s", strings.repeat("../", strings.count(strings.trim_right(cwd, "/"), "/"), context.temp_allocator), strings.trim_left(dir, "/"))
	old := state.settings.jobs_path
	defer state.settings.jobs_path = old
	spec := Service_Spec{argv = {"svcprog"}}
	state.settings.jobs_path = rel
	testing.expect(t, os.exists(fmt.tprintf("%s/svcprog", rel)), "the relative folder names it from here")
	testing.expect_value(t, service_resolve_argv0(spec), "")
	state.settings.jobs_path = fmt.tprintf("%s::%s", rel, dir)
	testing.expect_value(t, service_resolve_argv0(spec), prog)
}

// service.changed goes to this Mac's subscribers, never to another machine's core (a hub's
// subscription), whatever tab the subscriber is bound to.
@(test)
service_changed_never_to_a_hub :: proc(t: ^testing.T) {
	ev := Service_Changed_Event{id = "u/web"}
	testing.expect(t, !event_visible_to(ev, Caller{kind = .Control, hub = true}), "a hub's subscription")
	testing.expect(t, !event_visible_to(ev, Caller{kind = .Control, hub = true, tab_id = 5}), "a hub's, bound to a tab")
	testing.expect(t, event_visible_to(ev, Caller{kind = .Control}), "this Mac's")
	testing.expect(t, event_visible_to(ev, Caller{kind = .Script, tab_id = 5}), "this Mac's, bound to a tab")
}
