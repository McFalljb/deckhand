package core

import "base:runtime"
import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:time"

// Literal content search is an explicit, bundled action, not a side effect
// of reading a selector. Yield between files and bound the amount retained.
Ui_Search :: struct {
	root, query: string,
	next: int,
	creds: Credential_Snapshot,
	marks: Credential_Mark_Cache,
	hits: [dynamic]Ui_Search_Match,
}

ui_search_free :: proc(s: ^Ui_Search) {
	if s.root == "" do return
	a := s.hits.allocator
	for x in s.hits {
		delete(x.path, a)
		delete(x.text, a)
	}
	delete(s.hits)
	delete(s.root, a)
	delete(s.query, a)
	credential_snapshot_free(&s.creds, a)
	credential_mark_cache_free(&s.marks)
	s^ = {}
}

ui_search_start :: proc(s: ^Ui_Search, root, text: string, a: runtime.Allocator) -> string {
	ui_search_free(s)
	if text == "" do return ""
	creds := credential_snapshot(a)
	if root == "" || root == "/" || root == creds.real_home || fsio_cred_match_path(root, &creds) {
		credential_snapshot_free(&creds, a)
		return "select a project folder"
	}
	s^ = {root = strings.clone(root, a), query = strings.clone(text, a), creds = creds,
	      hits = make([dynamic]Ui_Search_Match, a), marks = credential_mark_cache_init(a)}
	return ""
}

ui_search_step :: proc(s: ^Ui_Search, root: string, web := false) -> bool {
	if s.root == "" || s.next < 0 do return false
	if s.root != root {
		ui_search_free(s)
		return true
	}
	files: []string
	if web {
		ready: bool
		files, ready = fs_project_files_cached(root)
		if !ready do return false
	} else do files = fs_project_files(root)
	buf := make([dynamic]u8, context.temp_allocator)
	started := time.tick_now()
	before := len(s.hits)
	for s.next < len(files) && len(s.hits) < 200 {
		if time.tick_since(started) >= 3 * time.Millisecond do break
		rel := files[s.next]
		s.next += 1
		if rel == "" || fs_in_git(rel) || wt_secret_name(filepath.base(rel)) do continue
		path := fmt.tprintf("%s/%s", s.root, rel)
		if web && (fs_real(path) != path || fs_credential_place(path)) do continue
		if fsio_cred_match_path(path, &s.creds, &s.marks) || fsio_secret_path(path, s.creds.home, s.creds.real_home) do continue
		data, ok := ui_search_text(s.root, path, &s.creds, &s.marks, &buf)
		if !ok || !strings.contains(string(data), s.query) do continue
		rest, line := string(data), 0
		for row in strings.split_lines_iterator(&rest) {
			line += 1
			if !strings.contains(row, s.query) do continue
			a := s.hits.allocator
			append(&s.hits, Ui_Search_Match{strings.clone(path, a), strings.clone(cut_utf8(row, 320), a), line})
			if len(s.hits) == 200 do break
		}
	}
	if s.next >= len(files) || len(s.hits) >= 200 do s.next = -1
	return before != len(s.hits)
}

@(private = "file")
ui_search_text :: proc(root, abs_path: string, creds: ^Credential_Snapshot, marks: ^Credential_Mark_Cache, buf: ^[dynamic]u8) -> ([]u8, bool) {
	cpath := strings.clone_to_cstring(abs_path, context.temp_allocator)
	// Refuse direct file symlinks (O_NOFOLLOW) and never block on FIFOs (O_NONBLOCK).
	fd := posix.open(cpath, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if fd < 0 do return nil, false
	defer posix.close(fd)

	sb: posix.stat_t
	if posix.fstat(fd, &sb) != .OK || !posix.S_ISREG(sb.st_mode) do return nil, false
	if sb.st_size <= 0 || i64(sb.st_size) > 1 << 20 do return nil, false
	if fsio_cred_inode_match(u64(sb.st_dev), u64(sb.st_ino), creds.ids[:]) do return nil, false

	// Resolve real path of the open fd to catch symlinked parent directories pointing into
	// credential or secret folders (fail closed if kernel cannot resolve path).
	real := fd_real_path(fd)
	if real == "" || !strings.has_prefix(real, root) || len(real) <= len(root) || real[len(root)] != '/' do return nil, false
	if wt_secret_name(filepath.base(real)) || fs_in_git(real) do return nil, false
	if fsio_secret_path(real, creds.home, creds.real_home) || fsio_cred_match_path(real, creds, marks) do return nil, false

	want := int(sb.st_size)
	resize(buf, want)
	got := 0
	for got < want {
		n := posix.read(fd, raw_data(buf[got:want]), uint(want - got))
		if n > 0 {
			got += int(n)
			continue
		}
		if n == 0 do break
		if posix.errno() == .EINTR do continue
		return nil, false
	}
	if got <= 0 do return nil, false
	data := buf[:got]
	if looks_binary(data) do return nil, false
	return data, true
}
