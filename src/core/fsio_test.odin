package core

// Unit tests for fsio.odin: bounded reads, symlink/hardlink/uid/size/growth/credential refusals,
// tail reads, procfs zero-size chunked reads, openat reads, fsnap integration, fio hook firing,
// and result invariant checks.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"

when ODIN_TEST {
	@(test)
	fsio_read_basic_missing_symlink_nonregular :: proc(t: ^testing.T) {
		dir := tk_dir(t, "fsio-basic")
		reg := fmt.tprintf("%s/hello.txt", dir)
		empty := fmt.tprintf("%s/empty.txt", dir)
		link := fmt.tprintf("%s/link.txt", dir)
		fifo := fmt.tprintf("%s/pipe.fifo", dir)
		missing := fmt.tprintf("%s/does-not-exist.txt", dir)

		testing.expect(t, tk_write(reg, "hello world"))
		testing.expect(t, tk_write(empty, ""))
		testing.expect(t, posix.symlink(strings.clone_to_cstring(reg, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator)) == .OK)
		testing.expect(t, posix.mkfifo(strings.clone_to_cstring(fifo, context.temp_allocator), {.IRUSR, .IWUSR}) == .OK)

		// Normal bounded read + exact size == max_bytes boundary.
		r := fsio_read(reg, {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r.err, Fsio_Read_Error.None)
		testing.expect_value(t, r.text, "hello world")
		testing.expect_value(t, string(r.bytes), "hello world")
		testing.expect_value(t, r.cut, false)
		testing.expect_value(t, r.stat_ok, true)
		testing.expect_value(t, r.regular, true)
		testing.expect_value(t, r.size, i64(11))

		r_exact := fsio_read(reg, {max_bytes = 11, nofollow = true})
		testing.expect_value(t, r_exact.err, Fsio_Read_Error.None)
		testing.expect_value(t, r_exact.text, "hello world")
		testing.expect_value(t, r_exact.cut, false)

		b, berr := fsio_read_bytes(reg, {max_bytes = 11, nofollow = true})
		testing.expect_value(t, berr, Fsio_Read_Error.None)
		testing.expect_value(t, string(b), "hello world")

		// Empty 0-byte file.
		r_empty := fsio_read(empty, {max_bytes = 16, nofollow = true})
		testing.expect_value(t, r_empty.err, Fsio_Read_Error.None)
		testing.expect_value(t, r_empty.text, "")
		testing.expect_value(t, len(r_empty.bytes), 0)
		testing.expect_value(t, r_empty.size, i64(0))

		// Missing paths: ENOENT, ENOTDIR, and empty path string.
		r_miss := fsio_read(missing, {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_miss.err, Fsio_Read_Error.Missing)
		testing.expect_value(t, r_miss.errno, posix.Errno.ENOENT)

		r_notdir := fsio_read(fmt.tprintf("%s/child", reg), {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_notdir.err, Fsio_Read_Error.Missing)
		testing.expect_value(t, r_notdir.errno, posix.Errno.ENOTDIR)

		r_blank := fsio_read("", {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_blank.err, Fsio_Read_Error.Missing)

		// Invalid inputs: negative max_bytes, embedded NUL.
		r_neg := fsio_read(reg, {max_bytes = -1, nofollow = true})
		testing.expect_value(t, r_neg.err, Fsio_Read_Error.Io_Error)
		r_nul := fsio_read("a\x00b", {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_nul.err, Fsio_Read_Error.Io_Error)

		// Symlink: refused with nofollow = true, followed with nofollow = false.
		r_sym_refused := fsio_read(link, {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_sym_refused.err, Fsio_Read_Error.Symlink)
		testing.expect_value(t, r_sym_refused.errno, posix.Errno.ELOOP)
		testing.expect_value(t, r_sym_refused.text, "")

		r_sym_follow := fsio_read(link, {max_bytes = 64, nofollow = false})
		testing.expect_value(t, r_sym_follow.err, Fsio_Read_Error.None)
		testing.expect_value(t, r_sym_follow.text, "hello world")

		// Non-regular: directory and FIFO (must not block).
		r_dir := fsio_read(dir, {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_dir.err, Fsio_Read_Error.Not_Regular)
		testing.expect_value(t, r_dir.stat_ok, true)
		testing.expect_value(t, r_dir.regular, false)

		r_fifo := fsio_read(fifo, {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_fifo.err, Fsio_Read_Error.Not_Regular)
		testing.expect_value(t, r_fifo.stat_ok, true)
		testing.expect_value(t, r_fifo.regular, false)
	}

	@(test)
	fsio_read_caps_cut_hardlinks_uid_and_read_at :: proc(t: ^testing.T) {
		dir := tk_dir(t, "fsio-caps")
		p := fmt.tprintf("%s/data.txt", dir)
		hard := fmt.tprintf("%s/hard.txt", dir)
		link := fmt.tprintf("%s/sym.txt", dir)
		empty := fmt.tprintf("%s/empty.txt", dir)

		testing.expect(t, tk_write(p, "0123456789abcdef")) // 16 bytes
		testing.expect(t, tk_write(empty, ""))
		testing.expect(t, posix.link(strings.clone_to_cstring(p, context.temp_allocator), strings.clone_to_cstring(hard, context.temp_allocator)) == .OK)
		testing.expect(t, posix.symlink(strings.clone_to_cstring(p, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator)) == .OK)

		// Too large without allow_cut vs truncated with allow_cut.
		r_big := fsio_read(p, {max_bytes = 10, nofollow = true})
		testing.expect_value(t, r_big.err, Fsio_Read_Error.Too_Large)
		testing.expect_value(t, r_big.text, "")
		testing.expect_value(t, r_big.cut, false)
		testing.expect_value(t, r_big.size, i64(16))

		r_cut := fsio_read(p, {max_bytes = 10, nofollow = true, allow_cut = true})
		testing.expect_value(t, r_cut.err, Fsio_Read_Error.None)
		testing.expect_value(t, r_cut.cut, true)
		testing.expect_value(t, r_cut.text, "0123456789")
		testing.expect_value(t, r_cut.size, i64(16))

		// max_bytes == 0 edge cases.
		r_z_empty := fsio_read(empty, {max_bytes = 0, nofollow = true})
		testing.expect_value(t, r_z_empty.err, Fsio_Read_Error.None)
		testing.expect_value(t, r_z_empty.cut, false)
		testing.expect_value(t, len(r_z_empty.bytes), 0)

		r_z_big := fsio_read(p, {max_bytes = 0, nofollow = true})
		testing.expect_value(t, r_z_big.err, Fsio_Read_Error.Too_Large)

		r_z_cut := fsio_read(p, {max_bytes = 0, nofollow = true, allow_cut = true})
		testing.expect_value(t, r_z_cut.err, Fsio_Read_Error.None)
		testing.expect_value(t, r_z_cut.cut, true)
		testing.expect_value(t, len(r_z_cut.bytes), 0)

		// Hardlink refusal when check_hardlinks = true, allowed when false.
		r_hl := fsio_read(p, {max_bytes = 64, nofollow = true, check_hardlinks = true})
		testing.expect_value(t, r_hl.err, Fsio_Read_Error.Hard_Linked)
		testing.expect(t, r_hl.links >= 2)
		testing.expect_value(t, r_hl.text, "")

		r_hl_ok := fsio_read(p, {max_bytes = 64, nofollow = true, check_hardlinks = false})
		testing.expect_value(t, r_hl_ok.err, Fsio_Read_Error.None)
		testing.expect(t, r_hl_ok.links >= 2)

		// UID check on our own file passes.
		r_uid := fsio_read(empty, {max_bytes = 64, nofollow = true, check_uid = true})
		testing.expect_value(t, r_uid.err, Fsio_Read_Error.None)

		// Heap allocation clean-free check (tracking allocator verifies zero leaks).
		r_heap := fsio_read(p, {max_bytes = 64, nofollow = true, check_growth = true}, context.allocator)
		testing.expect_value(t, r_heap.err, Fsio_Read_Error.None)
		testing.expect_value(t, r_heap.text, "0123456789abcdef")
		delete(r_heap.bytes, context.allocator)

		r_heap_empty := fsio_read(empty, {max_bytes = 64, nofollow = true, check_growth = true}, context.allocator)
		testing.expect_value(t, r_heap_empty.err, Fsio_Read_Error.None)
		testing.expect(t, r_heap_empty.bytes == nil)

		// fsio_read_at relative to an open directory fd.
		dfd := posix.open(strings.clone_to_cstring(dir, context.temp_allocator), {.DIRECTORY, .CLOEXEC})
		testing.expect(t, dfd >= 0)
		defer posix.close(dfd)

		ra_ok := fsio_read_at(dfd, "data.txt", {max_bytes = 64, nofollow = true, check_growth = true})
		testing.expect_value(t, ra_ok.err, Fsio_Read_Error.None)
		testing.expect_value(t, ra_ok.text, "0123456789abcdef")

		ra_sym := fsio_read_at(dfd, "sym.txt", {max_bytes = 64, nofollow = true})
		testing.expect_value(t, ra_sym.err, Fsio_Read_Error.Symlink)

		ra_miss := fsio_read_at(dfd, "nope.txt", {max_bytes = 64, nofollow = true})
		testing.expect_value(t, ra_miss.err, Fsio_Read_Error.Missing)

		ra_big := fsio_read_at(dfd, "data.txt", {max_bytes = 4, nofollow = true})
		testing.expect_value(t, ra_big.err, Fsio_Read_Error.Too_Large)
	}

	@(test)
	fsio_read_tail_and_procfs :: proc(t: ^testing.T) {
		dir := tk_dir(t, "fsio-tail-procfs")
		empty := fmt.tprintf("%s/empty.txt", dir)
		small := fmt.tprintf("%s/small.txt", dir)
		big := fmt.tprintf("%s/big.txt", dir)

		testing.expect(t, tk_write(empty, ""))
		testing.expect(t, tk_write(small, "abcdefghij")) // 10 bytes

		// > 4096 bytes so procfs exercises multi-chunk reads.
		big_buf := make([]u8, 6000, context.temp_allocator)
		for i in 0 ..< len(big_buf) do big_buf[i] = u8('a' + (i % 26))
		big_str := string(big_buf)
		testing.expect(t, tk_write(big, big_str))

		// Tail reads: empty, smaller, equal, larger, zero cap.
		t_empty := fsio_read(empty, {max_bytes = 10, nofollow = true, tail = true})
		testing.expect_value(t, t_empty.err, Fsio_Read_Error.None)
		testing.expect_value(t, t_empty.cut, false)
		testing.expect_value(t, t_empty.text, "")

		t_small := fsio_read(small, {max_bytes = 32, nofollow = true, tail = true})
		testing.expect_value(t, t_small.err, Fsio_Read_Error.None)
		testing.expect_value(t, t_small.cut, false)
		testing.expect_value(t, t_small.text, "abcdefghij")

		t_eq := fsio_read(small, {max_bytes = 10, nofollow = true, tail = true})
		testing.expect_value(t, t_eq.err, Fsio_Read_Error.None)
		testing.expect_value(t, t_eq.cut, false)
		testing.expect_value(t, t_eq.text, "abcdefghij")

		t_big := fsio_read(small, {max_bytes = 4, nofollow = true, tail = true})
		testing.expect_value(t, t_big.err, Fsio_Read_Error.None)
		testing.expect_value(t, t_big.cut, true)
		testing.expect_value(t, t_big.text, "ghij")

		t_zero := fsio_read(small, {max_bytes = 0, nofollow = true, tail = true})
		testing.expect_value(t, t_zero.err, Fsio_Read_Error.None)
		testing.expect_value(t, t_zero.cut, true)
		testing.expect_value(t, len(t_zero.bytes), 0)

		// Procfs chunked read path: real 0-byte file + simulated st_size == 0 on multi-chunk file.
		p_empty := fsio_read(empty, {max_bytes = 64, nofollow = false, procfs = true}, context.allocator)
		testing.expect_value(t, p_empty.err, Fsio_Read_Error.None)
		testing.expect_value(t, p_empty.text, "")
		testing.expect(t, p_empty.bytes == nil)

		fsio_test_force_zero_size = true
		defer { fsio_test_force_zero_size = false }

		p_full := fsio_read(big, {max_bytes = 8192, nofollow = false, procfs = true})
		testing.expect_value(t, p_full.err, Fsio_Read_Error.None)
		testing.expect_value(t, p_full.cut, false)
		testing.expect_value(t, p_full.size, i64(6000))
		testing.expect_value(t, p_full.text, big_str)

		p_exact := fsio_read(big, {max_bytes = 6000, nofollow = false, procfs = true})
		testing.expect_value(t, p_exact.err, Fsio_Read_Error.None)
		testing.expect_value(t, p_exact.cut, false)
		testing.expect_value(t, p_exact.text, big_str)

		p_too_big := fsio_read(big, {max_bytes = 5000, nofollow = false, procfs = true}, context.allocator)
		testing.expect_value(t, p_too_big.err, Fsio_Read_Error.Too_Large)
		testing.expect_value(t, p_too_big.text, "")

		p_cut := fsio_read(big, {max_bytes = 5000, nofollow = false, procfs = true, allow_cut = true})
		testing.expect_value(t, p_cut.err, Fsio_Read_Error.None)
		testing.expect_value(t, p_cut.cut, true)
		testing.expect_value(t, p_cut.text, big_str[:5000])

		// Regression: doc_disk_read must read zero-st_size files (Linux /proc/*, FUSE) via procfs chunking.
		ddata, dbase, drefused := doc_disk_read(big, context.temp_allocator)
		testing.expect_value(t, drefused, "")
		testing.expect_value(t, string(ddata), big_str)
		testing.expect_value(t, dbase.size, i64(6000))
	}

	@(private = "file")
	fsio_growth_hits: int

	@(private = "file")
	fsio_grow_one_byte :: proc(path: string) {
		fsio_growth_hits += 1
		fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.WRONLY, .APPEND, .CLOEXEC})
		if fd < 0 do return
		defer posix.close(fd)
		b := [1]u8{'!'}
		_ = posix.write(fd, &b[0], 1)
	}

	@(test)
	fsio_read_check_growth :: proc(t: ^testing.T) {
		dir := tk_dir(t, "fsio-growth")
		p := fmt.tprintf("%s/grow.txt", dir)
		empty := fmt.tprintf("%s/grow-empty.txt", dir)
		testing.expect(t, tk_write(p, "12345"))
		testing.expect(t, tk_write(empty, ""))

		// Exact boundary without growth succeeds.
		r_ok := fsio_read(p, {max_bytes = 5, nofollow = true, check_growth = true})
		testing.expect_value(t, r_ok.err, Fsio_Read_Error.None)
		testing.expect_value(t, r_ok.text, "12345")

		// Concurrent growth between fstat and read is caught when check_growth = true.
		fsio_growth_hits = 0
		fsio_test_after_fstat = fsio_grow_one_byte
		defer { fsio_test_after_fstat = nil }

		r_changed := fsio_read(p, {max_bytes = 64, nofollow = true, check_growth = true}, context.allocator)
		testing.expect_value(t, r_changed.err, Fsio_Read_Error.Changed)
		testing.expect_value(t, r_changed.text, "")
		testing.expect(t, fsio_growth_hits == 1, "growth hook must have fired (sometimes)")

		// 0-byte file growing by 1 byte is also caught without leaking.
		r_empty_changed := fsio_read(empty, {max_bytes = 64, nofollow = true, check_growth = true}, context.allocator)
		testing.expect_value(t, r_empty_changed.err, Fsio_Read_Error.Changed)
		testing.expect_value(t, fsio_growth_hits, 2)

		// Without check_growth, returns the fstat-sized prefix cleanly.
		r_no_check := fsio_read(p, {max_bytes = 64, nofollow = true, check_growth = false})
		testing.expect_value(t, r_no_check.err, Fsio_Read_Error.None)
		testing.expect_value(t, r_no_check.text, "12345!") // grew once above to 6 bytes before this fstat
		testing.expect_value(t, fsio_growth_hits, 3)
	}

	@(test)
	fsio_read_credentials_and_invariants :: proc(t: ^testing.T) {
		dir := tk_dir(t, "fsio-cred")
		secret := fmt.tprintf("%s/secret.json", dir)
		testing.expect(t, tk_write(secret, `{"token":"super-secret"}`))

		kind, st := fsio_stat(secret)
		testing.expect_value(t, kind, Path_Kind.File)

		// Pure snapshot credential refusal by inode (dev, ino).
		ids := make([dynamic]Cred_Id, context.temp_allocator)
		append(&ids, Cred_Id{dev = st.dev, inode = st.inode})
		snap := Credential_Snapshot{ids = ids}
		r := fsio_read(secret, {max_bytes = 1024, nofollow = true, creds = &snap, use_fsnap = false})
		testing.expect_value(t, r.err, Fsio_Read_Error.Refused)
		testing.expect(t, r.refused != "")
		testing.expect_value(t, r.text, "")
		testing.expect_value(t, len(r.bytes), 0)

		// Result invariant checker catches deliberate faults (mutants).
		testing.expect(t, fsio_read_result_check({err = .Too_Large, text = "leak", bytes = transmute([]u8)string("leak")}, {max_bytes = 4}) != "")
		testing.expect(t, fsio_read_result_check({err = .None, stat_ok = true, regular = true, refused = "cred"}, {max_bytes = 4}) != "")
		testing.expect(t, fsio_read_result_check({err = .None, stat_ok = true, regular = true, cut = true}, {max_bytes = 4}) != "")
		testing.expect(t, fsio_read_result_check({err = .None, stat_ok = true, regular = true, text = "12345", bytes = transmute([]u8)string("12345")}, {max_bytes = 4}) != "")
		testing.expect(t, fsio_read_result_check({err = .None, stat_ok = false, regular = false}, {max_bytes = 4}) != "")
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

			// Disk reads outside fsnap_scope fire the fio hook inside frame_io_scope.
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
		entries, derr := os.read_all_directory_by_path(core_dir, context.temp_allocator)
		testing.expectf(t, derr == nil, "could not list %s: %v", core_dir, derr)

		scanned := 0
		for e in entries {
			if e.type != .Regular do continue
			if !strings.has_suffix(e.name, ".odin") || strings.has_suffix(e.name, "_test.odin") do continue
			scanned += 1
			data, rerr := fsio_read_bytes(e.fullpath, {max_bytes = 4 << 20, use_fsnap = false})
			testing.expectf(t, rerr == .None, "could not read %s: %v", e.name, rerr)
			if rerr != .None do continue
			rest := string(data)
			line_no := 0
			for line in strings.split_lines_iterator(&rest) {
				line_no += 1
				if fsio_line_has_unbounded_read(line) {
					testing.expectf(t, false, "src/core/%s:%d uses os.read_entire_file; use fsio_read / fsio_read_bytes instead", e.name, line_no)
				}
			}
		}
		testing.expectf(t, scanned > 100, "expected to scan >100 non-test core files, got %d", scanned)
	}
}
