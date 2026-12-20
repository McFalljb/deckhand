package core

// Core-side integration tests for fsio_core.odin: doc_disk_read procfs fallback,
// frame_io observer wiring (including strict zero-disk enforcement), fsnap snapshot
// integration, and the no-unbounded-reads guard across src/core/ and src/fsio/.
// Pure OS-level read/stat/hook unit tests live in src/fsio/read_test.odin.

import "core:fmt"
import "core:log"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "../fsio"

when ODIN_TEST {
	@(test)
	fsio_doc_disk_read_procfs_zero_size :: proc(t: ^testing.T) {
		dir := tk_dir(t, "fsio-doc-procfs")
		big := fmt.tprintf("%s/big.txt", dir)
		big_buf := make([]u8, 6000, context.temp_allocator)
		for i in 0 ..< len(big_buf) do big_buf[i] = u8('a' + (i % 26))
		big_str := string(big_buf)
		testing.expect(t, tk_write(big, big_str))

		fsio.test_force_zero_size = true
		defer { fsio.test_force_zero_size = false }

		// Regression: doc_disk_read must read zero-st_size files (Linux /proc/*, FUSE) via procfs chunking.
		ddata, dbase, drefused := doc_disk_read(big, context.temp_allocator)
		testing.expect_value(t, drefused, "")
		testing.expect_value(t, string(ddata), big_str)
		testing.expect_value(t, dbase.size, i64(6000))
	}

	when TEST_HOOKS {
		@(test)
		fsio_fio_hook_and_fsnap_integration :: proc(t: ^testing.T) {
			dir := tk_dir(t, "fsio-fsnap")
			tk_env(t, "HOME", dir)
			tk_env(t, "DECKHAND_DATA_DIR", fmt.tprintf("%s/data", dir))
			file := fmt.tprintf("%s/note.txt", dir)
			link := fmt.tprintf("%s/note-link.txt", dir)
			testing.expect(t, tk_write(file, "abcdefghij"))
			testing.expect(t, posix.symlink(strings.clone_to_cstring(file, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator)) == .OK)

			// Disk reads outside fsnap_scope fire the fio observer hook inside frame_io_scope.
			frame_io_take()
			{
				frame_io_scope("fsio-disk-test")
				r := fsio_read(file, {max_bytes = 64, nofollow = true, use_fsnap = false})
				testing.expect_value(t, r.err, Fsio_Read_Error.None)
				k, _ := fsio_stat(file)
				testing.expect_value(t, k, Path_Kind.File)
				lk, is_link, _ := fsio_lstat(link)
				testing.expect(t, is_link && lk == .Other)
				ents, lok := fsio_list(dir)
				testing.expect(t, lok && len(ents) >= 2)
			}
			disk_io := frame_io_take()
			testing.expectf(t, disk_io.calls >= 4, "expected fio hook on disk calls, got %d", disk_io.calls)

			// Strict frame_io_scope catches both fsio_read and fsio_write_atomic disk syscalls via frame_io_failures.
			saved_failures := frame_io_failures
			defer frame_io_failures = saved_failures
			prev_logger := context.logger
			strict_errors := 0
			context.logger = log.Logger{
				procedure = proc(data: rawptr, level: log.Level, text: string, options: log.Options, location := #caller_location) {
					if level >= .Error do (cast(^int)data)^ += 1
				},
				data = &strict_errors,
			}
			{
				frame_io_scope("fsio-strict-disk-test", strict = true)
				_ = fsio_read(file, {max_bytes = 64, nofollow = true, use_fsnap = false})
				werr, _ := fsio_write_atomic_string(fmt.tprintf("%s/strict-out.txt", dir), "x")
				testing.expect_value(t, werr, Fsio_Write_Error.None)
			}
			context.logger = prev_logger
			strict_io := frame_io_take()
			testing.expect(t, strict_io.calls >= 3, "strict scope must count fsio read + write syscalls")
			testing.expect(t, frame_io_failures >= saved_failures + 3, "strict scope must record frame_io_failures for fsio syscalls")
			testing.expect(t, strict_errors >= 3, "strict scope must log errors for fsio syscalls")
			frame_io_failures = saved_failures

			// Inside fsnap_scope, fsio_read/fsio_stat/fsio_lstat/fsio_list answer from snapshot with 0 disk I/O.
			fsnap_reset()
			prev_on := fsnap_on
			fsnap_on = true
			defer {
				fsnap_reset()
				fsnap_on = prev_on
			}

			// Warm fsnap: first scope + pass fills credential_snapshot paths; second scope hands whole
			// credentials to fsnap; second pass fills the file reads (fsnap never reads before creds exist).
			for _ in 0 ..< 2 {
				{
					fsnap_scope()
					_ = fsio_read(file, {max_bytes = 64, nofollow = true})
					_ = fsio_read(link, {max_bytes = 64, nofollow = true})
					_ = fsio_read(fmt.tprintf("%s/missing.txt", dir), {max_bytes = 64, nofollow = true})
					_, _ = fsio_stat(file)
					_, _, _ = fsio_lstat(link)
					_, _ = fsio_list(dir)
				}
				fsnap_pass()
			}

			frame_io_take()
			{
				frame_io_scope("fsio-fsnap-test", strict = true)
				fsnap_scope()
				r_ok := fsio_read(file, {max_bytes = 64, nofollow = true})
				testing.expect_value(t, r_ok.err, Fsio_Read_Error.None)
				testing.expect_value(t, r_ok.text, "abcdefghij")
				testing.expect_value(t, r_ok.cut, false)
				testing.expect_value(t, r_ok.real, "")

				// Heap-allocated reads inside fsnap_scope must not leak r.real when !resolve_real
				// (or via fsio_read_bytes, or on Too_Large error paths).
				r_heap := fsio_read(file, {max_bytes = 64, nofollow = true}, context.allocator)
				defer delete(r_heap.bytes)
				testing.expect_value(t, r_heap.err, Fsio_Read_Error.None)
				testing.expect_value(t, r_heap.text, "abcdefghij")
				testing.expect_value(t, r_heap.real, "")

				b_heap, b_err := fsio_read_bytes(file, {max_bytes = 64, nofollow = true, resolve_real = true}, context.allocator)
				defer delete(b_heap)
				testing.expect_value(t, b_err, Fsio_Read_Error.None)
				testing.expect_value(t, string(b_heap), "abcdefghij")

				r_big_heap := fsio_read(file, {max_bytes = 4, nofollow = true}, context.allocator)
				testing.expect_value(t, r_big_heap.err, Fsio_Read_Error.Too_Large)
				testing.expect_value(t, r_big_heap.text, "")
				testing.expect_value(t, r_big_heap.real, "")

				// Smaller cap on a larger cached read: Too_Large when !allow_cut, cut when allow_cut.
				r_big := fsio_read(file, {max_bytes = 4, nofollow = true})
				testing.expect_value(t, r_big.err, Fsio_Read_Error.Too_Large)
				testing.expect_value(t, r_big.text, "")

				r_cut := fsio_read(file, {max_bytes = 4, nofollow = true, allow_cut = true})
				testing.expect_value(t, r_cut.err, Fsio_Read_Error.None)
				testing.expect_value(t, r_cut.cut, true)
				testing.expect_value(t, r_cut.text, "abcd")

				r_sym := fsio_read(link, {max_bytes = 64, nofollow = true})
				testing.expect_value(t, r_sym.err, Fsio_Read_Error.Symlink)

				r_miss := fsio_read(fmt.tprintf("%s/missing.txt", dir), {max_bytes = 64, nofollow = true})
				testing.expect_value(t, r_miss.err, Fsio_Read_Error.Missing)

				k, _ := fsio_stat(file)
				testing.expect_value(t, k, Path_Kind.File)

				_, is_link, _ := fsio_lstat(link)
				testing.expect_value(t, is_link, true)

				ents, lok := fsio_list(dir)
				testing.expect(t, lok && len(ents) >= 2)
			}
			snap_io := frame_io_take()
			testing.expect_value(t, snap_io.calls, 0)
		}
	}

	@(private = "file")
	fsio_line_has_unbounded_read :: proc(line: string) -> bool {
		trimmed := strings.trim_space(line)
		if trimmed == "" || strings.has_prefix(trimmed, "//") do return false
		// Strip trailing // comments outside double-quoted string literals.
		code := trimmed
		in_str := false
		escaped := false
		for i := 0; i < len(trimmed); i += 1 {
			c := trimmed[i]
			if in_str {
				if escaped {
					escaped = false
				} else if c == '\\' {
					escaped = true
				} else if c == '"' {
					in_str = false
				}
				continue
			}
			if c == '"' {
				in_str = true
			} else if c == '/' && i + 1 < len(trimmed) && trimmed[i + 1] == '/' {
				code = trimmed[:i]
				break
			}
		}
		return strings.contains(code, "os.read_entire_file")
	}

	@(test)
	fsio_no_unbounded_reads_in_core :: proc(t: ^testing.T) {
		// Self-check that the scanner catches real calls and ignores comment lines.
		testing.expect(t, fsio_line_has_unbounded_read(`data, err := os.read_entire_file(p, context.temp_allocator)`))
		testing.expect(t, fsio_line_has_unbounded_read(`data, err := os.read_entire_file_from_path(p, context.temp_allocator)`))
		testing.expect(t, !fsio_line_has_unbounded_read(`// os.read_entire_file(p, context.temp_allocator)`))
		testing.expect(t, !fsio_line_has_unbounded_read(`data, err := fsio_read_bytes(p, {max_bytes = 64}) // replaces os.read_entire_file`))

		core_dir := strings.trim_right(#directory, "/")
		src_dir := filepath.dir(core_dir)
		fsio_dir := fmt.tprintf("%s/fsio", src_dir)
		parsers_dir := fmt.tprintf("%s/parsers", src_dir)
		transcript_dir := fmt.tprintf("%s/transcript", src_dir)
		scan_dir :: proc(t: ^testing.T, label, dir: string) -> int {
			entries, derr := os.read_all_directory_by_path(dir, context.temp_allocator)
			testing.expectf(t, derr == nil, "could not list %s: %v", dir, derr)
			n := 0
			for e in entries {
				if e.type != .Regular do continue
				if !strings.has_suffix(e.name, ".odin") || strings.has_suffix(e.name, "_test.odin") do continue
				n += 1
				data, rerr := fsio_read_bytes(e.fullpath, {max_bytes = 4 << 20, use_fsnap = false})
				testing.expectf(t, rerr == .None, "could not read %s/%s: %v", label, e.name, rerr)
				if rerr != .None do continue
				rest := string(data)
				line_no := 0
				for line in strings.split_lines_iterator(&rest) {
					line_no += 1
					if fsio_line_has_unbounded_read(line) {
						testing.expectf(t, false, "%s/%s:%d uses os.read_entire_file; use fsio_read / fsio_read_bytes instead", label, e.name, line_no)
					}
				}
			}
			return n
		}
		core_scanned := scan_dir(t, "src/core", core_dir)
		fsio_scanned := scan_dir(t, "src/fsio", fsio_dir)
		parsers_scanned := scan_dir(t, "src/parsers", parsers_dir)
		transcript_scanned := scan_dir(t, "src/transcript", transcript_dir)
		testing.expectf(t, core_scanned > 100, "expected to scan >100 non-test core files, got %d", core_scanned)
		testing.expectf(t, fsio_scanned >= 7, "expected to scan >=7 non-test fsio files, got %d", fsio_scanned)
		testing.expectf(t, parsers_scanned >= 3, "expected to scan >=3 non-test parsers files, got %d", parsers_scanned)
		testing.expectf(t, transcript_scanned >= 5, "expected to scan >=5 non-test transcript files, got %d", transcript_scanned)
	}
}
