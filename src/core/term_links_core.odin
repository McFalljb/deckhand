package core

import "core:path/filepath"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:unicode/utf8"

// From src/term_links.odin (scripts/core-move.py): the core uses these, the window keeps
// the rest of that file.

Terminal_Link :: struct {
	tab_id:   u64, // a pi or shell tab (Home's Atlas too)
	url:      string `cmd:"red=url"`,
	external: bool `cmd:"omit"`, // the default browser even for http(s) (⌘-click, Open link; ⇧⌘-click: a browser tab)
}

// A link on the grid: its URL (or resolved absolute file path when is_file) and
// its first and last cells (viewport col, row; in reading order, the rows
// between are whole).
Term_Link :: struct {
	url:     string,
	a, b:    [2]int,
	osc8:    bool, // an OSC 8 hyperlink (its text may differ from its target)
	is_file: bool, // a local file path (opened inside Deckhand, never via Terminal_Link)
	line:    int, // 1-based source line (0 = none)
	anchor:  string, // Markdown heading id without '#' ("" = none)
	// an OSC 8 web link's cells on its rows, hard-wrapped ones too (a program re-opens the link on
	// each row it breaks it onto, as in a table cell): underlined instead of a..b when nsegs > 0
	segs:    [TERM_LINK_SEGS]Term_Link_Seg,
	nsegs:   int,
}

TERM_LINK_SEGS :: 24

// A run of cells on viewport row y, columns x0 ..= x1.
Term_Link_Seg :: struct {
	y, x0, x1: int,
}

// What a hover lookup depended on: looked up again only when it changes.
Link_Key :: struct {
	at:     [2]f32,
	pane:   [2]f32, // the pane's x, y (a moved pane under a still pointer)
	bytes:  int, // the terminal's output so far
	offset: u64, // its scroll position
	cols, rows: u16,
	cmd:    bool,
}

// Whether url may open from terminal output: http(s) with a host, or mailto
// with an address. Refused: spaces, control, invisible and direction
// characters (anything one_line would change), invalid UTF-8, a backslash
// anywhere (NSURL and Chromium read https://a.com\@b.com differently) and
// user info before the host (https://good@evil: the host shown must be the
// host opened). The scheme compares as ASCII (İ lowercases to i).
term_url_allowed :: proc(url: string) -> bool {
	if url == "" || !utf8.valid_string(url) do return false
	for i in 0 ..< len(url) do if url[i] <= 0x20 || url[i] == 0x7f || url[i] == '\\' do return false
	if one_line(url, context.temp_allocator) != url do return false
	for p in ([]string{"https://", "http://"}) {
		if !ascii_prefix(url, p) do continue
		rest := url[len(p):]
		if rest == "" || rest[0] == '/' || rest[0] == '?' || rest[0] == '#' do return false
		auth := rest
		if k := strings.index_any(rest, "/?#"); k >= 0 do auth = rest[:k]
		return strings.index_byte(auth, '@') < 0
	}
	if ascii_prefix(url, "mailto:") do return len(url) > len("mailto:")
	return false
}

// s starts with the lowercase ASCII prefix p, in any ASCII case.
ascii_prefix :: proc(s, p: string) -> bool {
	if len(s) < len(p) do return false
	for i in 0 ..< len(p) {
		c := s[i]
		if c >= 'A' && c <= 'Z' do c += 'a' - 'A'
		if c != p[i] do return false
	}
	return true
}

@(private = "file")
hex_val :: proc(c: u8) -> (u8, bool) {
	switch c {
	case '0' ..= '9': return c - '0', true
	case 'a' ..= 'f': return c - 'a' + 10, true
	case 'A' ..= 'F': return c - 'A' + 10, true
	}
	return 0, false
}

// Parses a URL/path fragment (with or without leading '#') into a 1-based line
// number (#L123, #L123-L145, #L123-145) or a Markdown heading anchor (#my-heading).
file_parse_fragment :: proc(frag: string) -> (line: int, anchor: string) {
	f := strings.trim_prefix(frag, "#")
	if f == "" do return 0, ""
	if len(f) >= 2 && (f[0] == 'L' || f[0] == 'l') && f[1] >= '0' && f[1] <= '9' {
		i := 1
		for i < len(f) && f[i] >= '0' && f[i] <= '9' do i += 1
		first := f[1:i]
		rest := f[i:]
		valid := rest == ""
		if !valid && len(rest) >= 2 && rest[0] == '-' {
			j := 1
			if j < len(rest) && (rest[j] == 'L' || rest[j] == 'l') do j += 1
			start := j
			for j < len(rest) && rest[j] >= '0' && rest[j] <= '9' do j += 1
			valid = j > start && j == len(rest)
		}
		if valid {
			if n, ok := strconv.parse_int(first); ok && n >= 1 && n <= 1073741824 {
				return n, ""
			}
		}
	}
	return 0, f
}

@(private = "file")
file_url_host_is_local :: proc(host: string) -> bool {
	if host == "" do return true
	low := strings.to_lower(host, context.temp_allocator)
	if low == "localhost" do return true
	if strings.index_byte(low, '@') >= 0 || strings.index_byte(low, ':') >= 0 do return false
	buf: [256]u8
	if posix.gethostname(raw_data(buf[:]), len(buf)) != .OK do return false
	n := 0
	for n < len(buf) && buf[n] != 0 do n += 1
	if n == 0 do return false
	local := strings.to_lower(string(buf[:n]), context.temp_allocator)
	if low == local do return true
	if strings.has_suffix(local, ".local") {
		short := local[:len(local) - len(".local")]
		if low == short do return true
	} else {
		if low == strings.concatenate({local, ".local"}, context.temp_allocator) do return true
	}
	return false
}

// Parses a local file://, file://localhost/..., or file://<this-hostname>/... URI
// (as emitted by GNU ls --hyperlink, rg, eza, kitty) into a percent-decoded absolute
// path and optional 1-based line or Markdown heading anchor.
// Refuses non-local hosts, NUL bytes, control characters, malformed percent escapes,
// and invalid UTF-8.
file_url_parse :: proc(uri: string, allocator := context.temp_allocator) -> (path: string, line: int, anchor: string, ok: bool) {
	if !ascii_prefix(uri, "file://") || !utf8.valid_string(uri) do return
	for i in 0 ..< len(uri) {
		if uri[i] < 0x20 || uri[i] == 0x7f do return
	}
	rest := uri[len("file://"):]
	slash := strings.index_byte(rest, '/')
	if slash < 0 do return
	host := rest[:slash]
	if !file_url_host_is_local(host) do return
	raw_path := rest[slash:]
	frag := ""
	if h := strings.index_byte(raw_path, '#'); h >= 0 {
		frag = raw_path[h + 1:]
		raw_path = raw_path[:h]
	}
	if q := strings.index_byte(raw_path, '?'); q >= 0 {
		raw_path = raw_path[:q]
	}
	if len(raw_path) < 2 || raw_path[0] != '/' do return
	b := strings.builder_make(allocator)
	for i := 0; i < len(raw_path); {
		if raw_path[i] == '%' {
			if i + 2 >= len(raw_path) do return
			hi, ok1 := hex_val(raw_path[i + 1])
			lo, ok2 := hex_val(raw_path[i + 2])
			if !ok1 || !ok2 do return
			c := (hi << 4) | lo
			if c < 0x20 || c == 0x7f do return // NUL or control byte
			strings.write_byte(&b, c)
			i += 3
		} else {
			strings.write_byte(&b, raw_path[i])
			i += 1
		}
	}
	decoded := strings.to_string(b)
	if !utf8.valid_string(decoded) || !strings.has_prefix(decoded, "/") do return
	line, anchor = file_parse_fragment(frag)
	return decoded, line, anchor, true
}

// Cheap pure-string pre-check (zero filesystem I/O) before any stat/realpath:
// refuses slow network/automount paths (/net, /Volumes) and devices (/dev/...).
term_file_precheck_refused :: proc(path: string) -> bool {
	if path == "" do return true
	clean, _ := filepath.clean(path, context.temp_allocator)
	return show_slow_path(clean) || show_device(clean)
}

// Whether a resolved local file path is refused as a terminal file link:
// slow network/automount paths (/net, /Volumes), devices (/dev/...),
// Deckhand/agent credentials (settings_credential), secrets/keys (show_secret),
// and .env / .env.* files. Slow paths are checked BEFORE fs_real so hovering
// never triggers macOS /net automounts or disconnected SMB hangs.
term_file_refused :: proc(path: string) -> bool {
	if path == "" do return true
	clean, _ := filepath.clean(path, context.temp_allocator)
	if show_slow_path(clean) || show_device(clean) do return true
	rp := fs_real(clean)
	if show_slow_path(rp) || show_device(rp) do return true
	if settings_credential(clean) || settings_credential(rp) do return true
	if show_secret(clean) || show_secret(rp) do return true
	for p in ([2]string{clean, rp}) {
		base := strings.to_lower(filepath.base(p), context.temp_allocator)
		if base == ".env" || strings.has_prefix(base, ".env.") do return true
	}
	return false
}
