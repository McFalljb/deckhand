package core

// mod.toml's `icon` and `open` (mod_open.odin; docs/plans/mods-and-services.md §3.4): a manifest is
// accepted iff each value satisfies a small reference predicate written apart from the parser,
// swept over generated values; and the approval hash of a mod that names neither is unchanged.

import "core:encoding/json"
import "core:fmt"
import "core:strconv"
import "core:strings"
import "core:testing"

// The reference: http or https, host exactly 127.0.0.1, localhost or [::1], a decimal port from
// 1024 to 65535 without a sign or a leading zero, no userinfo; then printable ASCII only, without
// a backslash; the whole open value at most 512 bytes.
@(private = "file")
ref_url_ok :: proc(u: string) -> bool {
	sep := strings.index(u, "://")
	if sep < 0 do return false
	if scheme := u[:sep]; scheme != "http" && scheme != "https" do return false
	rest := u[sep + 3:]
	cut := len(rest)
	for i in 0 ..< len(rest) do if rest[i] == '/' || rest[i] == '?' || rest[i] == '#' {cut = i; break}
	auth := rest[:cut]
	colon := strings.last_index_byte(auth, ':')
	if colon < 0 do return false
	host, port := auth[:colon], auth[colon + 1:]
	if host != "127.0.0.1" && host != "localhost" && host != "[::1]" do return false
	if len(port) == 0 || len(port) > 5 || port[0] < '1' || port[0] > '9' do return false
	for i in 0 ..< len(port) do if port[i] < '0' || port[i] > '9' do return false
	n, _ := strconv.parse_int(port, 10)
	if n < 1024 || n > 65535 do return false
	for i in cut ..< len(rest) do if rest[i] < 0x21 || rest[i] > 0x7e || rest[i] == '\\' do return false
	return true
}

@(private = "file")
ref_open_ok :: proc(v: string) -> bool {
	if len(v) > MOD_OPEN_MAX do return false
	if v == "details" do return true
	name_ok :: proc(s: string) -> bool {return mod_id_ok(s)} // the action and service name rule is a mod id's
	for prefix in ([]string{"action:", "service:", "url:"}) {
		if len(v) < len(prefix) || v[:len(prefix)] != prefix do continue
		after := v[len(prefix):]
		return prefix == "url:" ? ref_url_ok(after) : name_ok(after)
	}
	return false
}

// The value as a TOML basic string's body (the parser's escapes).
@(private = "file")
toml_escape :: proc(v: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< len(v) {
		switch c := v[i]; c {
		case '"':  strings.write_string(&b, `\"`)
		case '\\': strings.write_string(&b, `\\`)
		case '\t': strings.write_string(&b, `\t`)
		case '\n': strings.write_string(&b, `\n`)
		case:      strings.write_byte(&b, c)
		}
	}
	return strings.to_string(b)
}

@(private = "file")
manifest_with :: proc(key, v: string) -> string {
	return fmt.tprintf("id = \"m\"\nversion = \"1\"\napi = 1\n%s = \"%s\"\n", key, toml_escape(v))
}

@(test)
mod_open_values_accepted_iff_valid :: proc(t: ^testing.T) {
	schemes := []string{"http://", "https://", "HTTP://", "ftp://", "http:/", "javascript:", ""}
	hosts := []string{"127.0.0.1", "localhost", "[::1]", "127.0.0.2", "localhost.", "LOCALHOST", "0.0.0.0", "[::]", "example.com", "user:pass@127.0.0.1", "u@localhost", "[::1", "::1", "127.0.0.1:80@example.com"}
	ports := []string{"", ":", ":80", ":1023", ":1024", ":8787", ":65535", ":65536", ":08787", ":+8787", ":8787a", ":99999", ":123456", ":0", ": 8787"}
	long := strings.repeat("a", 520, context.temp_allocator)
	tails := []string{"", "/", "/x?y=1#z", "?q", "#f", "/a b", "/a\\b", "/%2F", "/\t", "/é", "@evil.com", "/@x", "/\"q\"", strings.concatenate({"/", long}, context.temp_allocator), strings.concatenate({"/", long[:490]}, context.temp_allocator)}
	accepted, refused, total := 0, 0, 0
	check :: proc(t: ^testing.T, v: string, accepted, refused, total: ^int) {
		want := ref_open_ok(v)
		_, _, got := mod_open_parse(v)
		m, ok, _ := mod_manifest_parse(manifest_with("open", v))
		testing.expectf(t, got == want, "mod_open_parse(%q) = %v, the reference says %v", v, got, want)
		testing.expectf(t, ok == want, "a manifest with open = %q accepted %v, the reference says %v", v, ok, want)
		if ok do testing.expectf(t, m.open == v, "open kept as written: %q", m.open)
		total^ += 1
		if want do accepted^ += 1
		else do refused^ += 1
	}
	for s in schemes do for h in hosts do for p in ports do for tl in tails {
		check(t, fmt.tprintf("url:%s%s%s%s", s, h, p, tl), &accepted, &refused, &total)
	}
	for v in ([]string{"details", "Details", "details ", "", "action:sync", "action:Sync", "action:", "action:a.b", strings.concatenate({"action:", strings.repeat("a", 48, context.temp_allocator)}, context.temp_allocator),
		strings.concatenate({"action:", strings.repeat("a", 49, context.temp_allocator)}, context.temp_allocator), "service:server", "service:", "service:a/b", "service:../x", "panel:x", "url:", "page", "url:http://127.0.0.1:8787/"}) {
		check(t, v, &accepted, &refused, &total)
	}
	// sometimes: the sweep reaches both answers, and enough of each
	testing.expectf(t, total >= 2000 && accepted >= 100 && refused >= 1000, "sweep: %d values, %d accepted, %d refused", total, accepted, refused)
}

@(test)
mod_icon_values_accepted_iff_listed :: proc(t: ^testing.T) {
	ref_icon_ok :: proc(name: string) -> bool {
		if name == "none" || name == "skipper" || name == "deckhand" do return false
		for p in ([]string{"mark_", "logo_", "harness_"}) do if strings.has_prefix(name, p) do return false
		for ic in Icon do if enum_wire_name(ic) == name do return true
		return false
	}
	names := make([dynamic]string, context.temp_allocator)
	for ic in Icon do append(&names, enum_wire_name(ic))
	append(&names, "", "Clock", "clock ", "puzzle", "../clock", "mark_done", "logo_claude", "harness_codex")
	accepted, refused := 0, 0
	for n in names {
		want := ref_icon_ok(n)
		testing.expectf(t, mod_icon_ok(n) == want, "mod_icon_ok(%q): the reference says %v", n, want)
		_, ok, _ := mod_manifest_parse(manifest_with("icon", n))
		testing.expectf(t, ok == want, "a manifest with icon = %q accepted %v, the reference says %v", n, ok, want)
		if want do accepted += 1
		else do refused += 1
	}
	testing.expectf(t, accepted >= 40 && refused >= 15, "icons: %d accepted, %d refused", accepted, refused)
	testing.expect(t, mod_icon_ok(MOD_ICON_DEFAULT), "the default icon is one a mod may name")
}

// The hash covers mod.toml's bytes: a mod that names neither key hashes as it always did (the
// golden is SHA-256 over the documented framing, computed apart from Deckhand: Python's hashlib),
// and naming one is a new version to approve.
@(test)
mod_hash_unchanged_without_card_keys :: proc(t: ^testing.T) {
	TOML :: "id = \"pr-dash\"\nversion = \"1.4\"\napi = 1\nname = \"PR Dashboard\"\ncapabilities = [\"display\"]\n"
	toml := TOML
	worker := "deck.log('hi')\n"
	testing.expect_value(t, mod_snapshot_hash(toml, worker), MOD_HASH_GOLDEN)
	_, ok, _ := mod_manifest_parse(toml)
	testing.expect(t, ok)
	with_icon := TOML + "icon = \"clock\"\n"
	_, iok, _ := mod_manifest_parse(with_icon)
	testing.expect(t, iok && mod_snapshot_hash(with_icon, worker) != MOD_HASH_GOLDEN, "icon is inside the approved hash")
	with_open := TOML + "open = \"url:http://127.0.0.1:8787/\"\n"
	_, ook, _ := mod_manifest_parse(with_open)
	testing.expect(t, ook && mod_snapshot_hash(with_open, worker) != MOD_HASH_GOLDEN, "open is inside the approved hash")
}

@(private = "file")
MOD_HASH_GOLDEN :: "f1f0d4a7ea903661f8f417495bc8582a9f20e0b8839cb43a481bd3329a24b59c"

// What a card says a click does is Deckhand's wording, for every form of open.
@(test)
mod_open_label_words :: proc(t: ^testing.T) {
	testing.expect_value(t, mod_open_label("details"), "Opens its details")
	testing.expect_value(t, mod_open_label("action:sync", "Sync PRs"), "Runs its action: Sync PRs")
	testing.expect_value(t, mod_open_label("action:sync"), "Runs its action: sync")
	testing.expect_value(t, mod_open_label("url:http://127.0.0.1:8787/prs?x=1"), "Opens 127.0.0.1:8787 in a browser tab")
	testing.expect_value(t, mod_open_label("url:https://[::1]:9000"), "Opens [::1]:9000 in a browser tab")
	testing.expect_value(t, mod_open_label("service:server"), "Opens its service's page (services are not available yet)")
	testing.expect_value(t, mod_open_label("bogus"), "Opens its details")
}

// The palette's two ways to the Mods page agree: Atlas: Mods and Show mods run the same command.
@(test)
mod_open_palette_rows_open_the_page :: proc(t: ^testing.T) {
	b := strings.builder_make(context.temp_allocator)
	ui_palette_actions(&b, &state, 0, false)
	v, err := json.parse_string(strings.to_string(b), allocator = context.temp_allocator)
	if !testing.expect(t, err == nil, "the palette is JSON") do return
	commands: map[string]string
	commands.allocator = context.temp_allocator
	for it in v.(json.Object)["items"].(json.Array) {
		o := it.(json.Object)
		id := string(o["id"].(json.String) or_else "")
		if id != "atlas_tab_mods" && id != "show_mods" do continue
		c, _ := json.marshal(o["command"], {sort_maps_by_key = true}, allocator = context.temp_allocator)
		commands[id] = string(c)
	}
	testing.expect_value(t, len(commands), 2)
	testing.expect_value(t, commands["atlas_tab_mods"], commands["show_mods"])
	testing.expect(t, strings.contains(commands["show_mods"], `"mods"`), commands["show_mods"])
}
