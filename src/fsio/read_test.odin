package fsio

// Unit tests for read.odin, stat.odin, fd_path_*.odin, and hooks.odin:
// bounded reads, symlink/hardlink/uid/size/growth/credential/callback refusals,
// tail reads, procfs zero-size chunked reads, openat reads, result_destroy,
// stat/lstat/fd_real_path, I/O observer hook firing, and result invariant checks.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"

when ODIN_TEST {
	@(test)
	read_basic_missing_symlink_nonregular :: proc(t: ^testing.T) {
		dir := test_dir(t, "fsio-basic")
		reg := fmt.tprintf("%s/hello.txt", dir)
		empty := fmt.tprintf("%s/empty.txt", dir)
		link := fmt.tprintf("%s/link.txt", dir)
		fifo := fmt.tprintf("%s/pipe.fifo", dir)
		missing := fmt.tprintf("%s/does-not-exist.txt", dir)

		testing.expect(t, test_write(reg, "hello world"))
		testing.expect(t, test_write(empty, ""))
		testing.expect(t, posix.symlink(strings.clone_to_cstring(reg, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator)) == .OK)
		testing.expect(t, posix.mkfifo(strings.clone_to_cstring(fifo, context.temp_allocator), {.IRUSR, .IWUSR}) == .OK)

		// Normal bounded read + exact size == max_bytes boundary.
		r := read(reg, {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r.err, Read_Error.None)
		testing.expect_value(t, r.text, "hello world")
		testing.expect_value(t, string(r.bytes), "hello world")
		testing.expect_value(t, r.cut, false)
		testing.expect_value(t, r.stat_ok, true)
		testing.expect_value(t, r.regular, true)
		testing.expect_value(t, r.size, i64(11))

		r_exact := read(reg, {max_bytes = 11, nofollow = true})
		testing.expect_value(t, r_exact.err, Read_Error.None)
		testing.expect_value(t, r_exact.text, "hello world")
		testing.expect_value(t, r_exact.cut, false)

		b, berr := read_bytes(reg, {max_bytes = 11, nofollow = true})
		testing.expect_value(t, berr, Read_Error.None)
		testing.expect_value(t, string(b), "hello world")

		txt, terr := read_text(reg, {max_bytes = 11, nofollow = true})
		testing.expect_value(t, terr, Read_Error.None)
		testing.expect_value(t, txt, "hello world")

		// Empty 0-byte file.
		r_empty := read(empty, {max_bytes = 16, nofollow = true})
		testing.expect_value(t, r_empty.err, Read_Error.None)
		testing.expect_value(t, r_empty.text, "")
		testing.expect_value(t, len(r_empty.bytes), 0)
		testing.expect_value(t, r_empty.size, i64(0))

		// Missing paths: ENOENT, ENOTDIR, and empty path string.
		r_miss := read(missing, {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_miss.err, Read_Error.Missing)
		testing.expect_value(t, r_miss.errno, posix.Errno.ENOENT)

		r_notdir := read(fmt.tprintf("%s/child", reg), {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_notdir.err, Read_Error.Missing)
		testing.expect_value(t, r_notdir.errno, posix.Errno.ENOTDIR)

		r_blank := read("", {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_blank.err, Read_Error.Missing)

		// Invalid inputs: negative max_bytes, embedded NUL.
		r_neg := read(reg, {max_bytes = -1, nofollow = true})
		testing.expect_value(t, r_neg.err, Read_Error.Io_Error)
		r_nul := read("a\x00b", {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_nul.err, Read_Error.Io_Error)

		// Symlink: refused with nofollow = true, followed with nofollow = false.
		r_sym_refused := read(link, {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_sym_refused.err, Read_Error.Symlink)
		testing.expect_value(t, r_sym_refused.errno, posix.Errno.ELOOP)
		testing.expect_value(t, r_sym_refused.text, "")

		r_sym_follow := read(link, {max_bytes = 64, nofollow = false})
		testing.expect_value(t, r_sym_follow.err, Read_Error.None)
		testing.expect_value(t, r_sym_follow.text, "hello world")

		// Non-regular: directory and FIFO (must not block).
		r_dir := read(dir, {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_dir.err, Read_Error.Not_Regular)
		testing.expect_value(t, r_dir.stat_ok, true)
		testing.expect_value(t, r_dir.regular, false)

		r_fifo := read(fifo, {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r_fifo.err, Read_Error.Not_Regular)
		testing.expect_value(t, r_fifo.stat_ok, true)
		testing.expect_value(t, r_fifo.regular, false)
	}

	@(test)
	read_caps_cut_hardlinks_uid_and_read_at :: proc(t: ^testing.T) {
		dir := test_dir(t, "fsio-caps")
		p := fmt.tprintf("%s/data.txt", dir)
		hard := fmt.tprintf("%s/hard.txt", dir)
		link := fmt.tprintf("%s/sym.txt", dir)
		empty := fmt.tprintf("%s/empty.txt", dir)

		testing.expect(t, test_write(p, "0123456789abcdef")) // 16 bytes
		testing.expect(t, test_write(empty, ""))
		testing.expect(t, posix.link(strings.clone_to_cstring(p, context.temp_allocator), strings.clone_to_cstring(hard, context.temp_allocator)) == .OK)
		testing.expect(t, posix.symlink(strings.clone_to_cstring(p, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator)) == .OK)

		// Too large without allow_cut vs truncated with allow_cut.
		r_big := read(p, {max_bytes = 10, nofollow = true})
		testing.expect_value(t, r_big.err, Read_Error.Too_Large)
		testing.expect_value(t, r_big.text, "")
		testing.expect_value(t, r_big.cut, false)
		testing.expect_value(t, r_big.size, i64(16))

		r_cut := read(p, {max_bytes = 10, nofollow = true, allow_cut = true})
		testing.expect_value(t, r_cut.err, Read_Error.None)
		testing.expect_value(t, r_cut.cut, true)
		testing.expect_value(t, r_cut.text, "0123456789")
		testing.expect_value(t, r_cut.size, i64(16))

		// max_bytes == 0 edge cases.
		r_z_empty := read(empty, {max_bytes = 0, nofollow = true})
		testing.expect_value(t, r_z_empty.err, Read_Error.None)
		testing.expect_value(t, r_z_empty.cut, false)
		testing.expect_value(t, len(r_z_empty.bytes), 0)

		r_z_big := read(p, {max_bytes = 0, nofollow = true})
		testing.expect_value(t, r_z_big.err, Read_Error.Too_Large)

		r_z_cut := read(p, {max_bytes = 0, nofollow = true, allow_cut = true})
		testing.expect_value(t, r_z_cut.err, Read_Error.None)
		testing.expect_value(t, r_z_cut.cut, true)
		testing.expect_value(t, len(r_z_cut.bytes), 0)

		// Hardlink refusal when check_hardlinks = true, allowed when false.
		r_hl := read(p, {max_bytes = 64, nofollow = true, check_hardlinks = true})
		testing.expect_value(t, r_hl.err, Read_Error.Hard_Linked)
		testing.expect(t, r_hl.links >= 2)
		testing.expect_value(t, r_hl.text, "")

		r_hl_ok := read(p, {max_bytes = 64, nofollow = true, check_hardlinks = false})
		testing.expect_value(t, r_hl_ok.err, Read_Error.None)
		testing.expect(t, r_hl_ok.links >= 2)

		// UID check on our own file passes.
		r_uid := read(empty, {max_bytes = 64, nofollow = true, check_uid = true})
		testing.expect_value(t, r_uid.err, Read_Error.None)

		// Heap allocation clean-free check via result_destroy (tracking allocator verifies zero leaks).
		r_heap := read(p, {max_bytes = 64, nofollow = true, check_growth = true, resolve_real = true}, context.allocator)
		testing.expect_value(t, r_heap.err, Read_Error.None)
		testing.expect_value(t, r_heap.text, "0123456789abcdef")
		testing.expect(t, r_heap.real != "")
		result_destroy(&r_heap, context.allocator)
		testing.expect(t, r_heap.bytes == nil && r_heap.text == "" && r_heap.real == "")

		r_heap_empty := read(empty, {max_bytes = 64, nofollow = true, check_growth = true}, context.allocator)
		testing.expect_value(t, r_heap_empty.err, Read_Error.None)
		testing.expect(t, r_heap_empty.bytes == nil)

		// read_at & read_text_at relative to an open directory fd.
		dfd := posix.open(strings.clone_to_cstring(dir, context.temp_allocator), {.DIRECTORY, .CLOEXEC})
		testing.expect(t, dfd >= 0)
		defer posix.close(dfd)

		ra_ok := read_at(dfd, "data.txt", {max_bytes = 64, nofollow = true, check_growth = true})
		testing.expect_value(t, ra_ok.err, Read_Error.None)
		testing.expect_value(t, ra_ok.text, "0123456789abcdef")

		rt_ok, rt_err := read_text_at(dfd, "data.txt", {max_bytes = 64, nofollow = true})
		testing.expect_value(t, rt_err, Read_Error.None)
		testing.expect_value(t, rt_ok, "0123456789abcdef")

		ra_sym := read_at(dfd, "sym.txt", {max_bytes = 64, nofollow = true})
		testing.expect_value(t, ra_sym.err, Read_Error.Symlink)

		ra_miss := read_at(dfd, "nope.txt", {max_bytes = 64, nofollow = true})
		testing.expect_value(t, ra_miss.err, Read_Error.Missing)

		ra_big := read_at(dfd, "data.txt", {max_bytes = 4, nofollow = true})
		testing.expect_value(t, ra_big.err, Read_Error.Too_Large)
	}

	@(test)
	read_tail_and_procfs :: proc(t: ^testing.T) {
		dir := test_dir(t, "fsio-tail-procfs")
		empty := fmt.tprintf("%s/empty.txt", dir)
		small := fmt.tprintf("%s/small.txt", dir)
		big := fmt.tprintf("%s/big.txt", dir)

		testing.expect(t, test_write(empty, ""))
		testing.expect(t, test_write(small, "abcdefghij")) // 10 bytes

		// > 4096 bytes so procfs exercises multi-chunk reads.
		big_buf := make([]u8, 6000, context.temp_allocator)
		for i in 0 ..< len(big_buf) do big_buf[i] = u8('a' + (i % 26))
		big_str := string(big_buf)
		testing.expect(t, test_write(big, big_str))

		// Tail reads: empty, smaller, equal, larger, zero cap.
		t_empty := read(empty, {max_bytes = 10, nofollow = true, tail = true})
		testing.expect_value(t, t_empty.err, Read_Error.None)
		testing.expect_value(t, t_empty.cut, false)
		testing.expect_value(t, t_empty.text, "")

		t_small := read(small, {max_bytes = 32, nofollow = true, tail = true})
		testing.expect_value(t, t_small.err, Read_Error.None)
		testing.expect_value(t, t_small.cut, false)
		testing.expect_value(t, t_small.text, "abcdefghij")

		t_eq := read(small, {max_bytes = 10, nofollow = true, tail = true})
		testing.expect_value(t, t_eq.err, Read_Error.None)
		testing.expect_value(t, t_eq.cut, false)
		testing.expect_value(t, t_eq.text, "abcdefghij")

		t_big := read(small, {max_bytes = 4, nofollow = true, tail = true})
		testing.expect_value(t, t_big.err, Read_Error.None)
		testing.expect_value(t, t_big.cut, true)
		testing.expect_value(t, t_big.text, "ghij")

		t_zero := read(small, {max_bytes = 0, nofollow = true, tail = true})
		testing.expect_value(t, t_zero.err, Read_Error.None)
		testing.expect_value(t, t_zero.cut, true)
		testing.expect_value(t, len(t_zero.bytes), 0)

		// Procfs chunked read path: real 0-byte file + simulated st_size == 0 on multi-chunk file.
		p_empty := read(empty, {max_bytes = 64, nofollow = false, procfs = true}, context.allocator)
		testing.expect_value(t, p_empty.err, Read_Error.None)
		testing.expect_value(t, p_empty.text, "")
		testing.expect(t, p_empty.bytes == nil)

		test_force_zero_size = true
		defer { test_force_zero_size = false }

		p_full := read(big, {max_bytes = 8192, nofollow = false, procfs = true})
		testing.expect_value(t, p_full.err, Read_Error.None)
		testing.expect_value(t, p_full.cut, false)
		testing.expect_value(t, p_full.size, i64(6000))
		testing.expect_value(t, p_full.text, big_str)

		p_exact := read(big, {max_bytes = 6000, nofollow = false, procfs = true})
		testing.expect_value(t, p_exact.err, Read_Error.None)
		testing.expect_value(t, p_exact.cut, false)
		testing.expect_value(t, p_exact.text, big_str)

		p_too_big := read(big, {max_bytes = 5000, nofollow = false, procfs = true}, context.allocator)
		testing.expect_value(t, p_too_big.err, Read_Error.Too_Large)
		testing.expect_value(t, p_too_big.text, "")

		p_cut := read(big, {max_bytes = 5000, nofollow = false, procfs = true, allow_cut = true})
		testing.expect_value(t, p_cut.err, Read_Error.None)
		testing.expect_value(t, p_cut.cut, true)
		testing.expect_value(t, p_cut.text, big_str[:5000])
	}

	@(thread_local, private = "file")
	growth_hits: int

	@(private = "file")
	grow_one_byte :: proc(path: string) {
		growth_hits += 1
		fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.WRONLY, .APPEND, .CLOEXEC})
		if fd < 0 do return
		defer posix.close(fd)
		b := [1]u8{'!'}
		_ = posix.write(fd, &b[0], 1)
	}

	@(test)
	read_check_growth :: proc(t: ^testing.T) {
		dir := test_dir(t, "fsio-growth")
		p := fmt.tprintf("%s/grow.txt", dir)
		empty := fmt.tprintf("%s/grow-empty.txt", dir)
		testing.expect(t, test_write(p, "12345"))
		testing.expect(t, test_write(empty, ""))

		// Exact boundary without growth succeeds.
		r_ok := read(p, {max_bytes = 5, nofollow = true, check_growth = true})
		testing.expect_value(t, r_ok.err, Read_Error.None)
		testing.expect_value(t, r_ok.text, "12345")

		// Concurrent growth between fstat and read is caught when check_growth = true.
		growth_hits = 0
		test_after_fstat = grow_one_byte
		defer { test_after_fstat = nil }

		r_changed := read(p, {max_bytes = 64, nofollow = true, check_growth = true}, context.allocator)
		testing.expect_value(t, r_changed.err, Read_Error.Changed)
		testing.expect_value(t, r_changed.text, "")
		testing.expect(t, growth_hits == 1, "growth hook must have fired (sometimes)")

		// 0-byte file growing by 1 byte is also caught without leaking.
		r_empty_changed := read(empty, {max_bytes = 64, nofollow = true, check_growth = true}, context.allocator)
		testing.expect_value(t, r_empty_changed.err, Read_Error.Changed)
		testing.expect_value(t, growth_hits, 2)

		// Without check_growth, returns the fstat-sized prefix cleanly.
		r_no_check := read(p, {max_bytes = 64, nofollow = true, check_growth = false})
		testing.expect_value(t, r_no_check.err, Read_Error.None)
		testing.expect_value(t, r_no_check.text, "12345!") // grew once above to 6 bytes before this fstat
		testing.expect_value(t, growth_hits, 3)
	}

	@(test)
	read_credentials_callbacks_and_invariants :: proc(t: ^testing.T) {
		dir := test_dir(t, "fsio-cred")
		secret := fmt.tprintf("%s/secret.json", dir)
		testing.expect(t, test_write(secret, `{"token":"super-secret"}`))

		kind, st := stat_raw(secret)
		testing.expect_value(t, kind, Path_Kind.File)

		// Pure snapshot credential refusal by inode (dev, ino).
		ids := make([dynamic]Cred_Id, context.temp_allocator)
		append(&ids, Cred_Id{dev = st.dev, inode = st.inode})
		snap := Credential_Snapshot{ids = ids}
		r := read(secret, {max_bytes = 1024, nofollow = true, creds = &snap})
		testing.expect_value(t, r.err, Read_Error.Refused)
		testing.expect(t, r.refused != "")
		testing.expect_value(t, r.text, "")
		testing.expect_value(t, len(r.bytes), 0)

		// live_cred_fd callback refusal.
		r_live := read(secret, {
			max_bytes    = 1024,
			nofollow     = true,
			live_cred_fd = proc(_: posix.FD, _, _: u64) -> bool { return true },
		})
		testing.expect_value(t, r_live.err, Read_Error.Refused)
		testing.expect(t, r_live.refused != "")
		testing.expect_value(t, r_live.text, "")

		// refuse_real callback refusal.
		r_real := read(secret, {
			max_bytes   = 1024,
			nofollow    = true,
			refuse_real = proc(real: string) -> string {
				return strings.has_suffix(real, "/secret.json") ? "custom policy refused" : ""
			},
		})
		testing.expect_value(t, r_real.err, Read_Error.Refused)
		testing.expect_value(t, r_real.refused, "custom policy refused")
		testing.expect_value(t, r_real.text, "")

		// Result invariant checker catches deliberate faults (mutants).
		testing.expect(t, read_result_check({err = .Too_Large, text = "leak", bytes = transmute([]u8)string("leak")}, {max_bytes = 4}) != "")
		testing.expect(t, read_result_check({err = .None, stat_ok = true, regular = true, refused = "cred"}, {max_bytes = 4}) != "")
		testing.expect(t, read_result_check({err = .None, stat_ok = true, regular = true, cut = true}, {max_bytes = 4}) != "")
		testing.expect(t, read_result_check({err = .None, stat_ok = true, regular = true, text = "12345", bytes = transmute([]u8)string("12345")}, {max_bytes = 4}) != "")
		testing.expect(t, read_result_check({err = .None, stat_ok = false, regular = false}, {max_bytes = 4}) != "")
		testing.expect(t, read_result_check({err = .Missing, real = "/some/path"}, {max_bytes = 4, resolve_real = false}) != "")
	}

	@(private = "file")
	obs_mu: sync.Mutex
	@(private = "file")
	obs_prefix: string
	@(private = "file")
	obs_hits: int

	@(private = "file")
	obs_locs: [16]runtime.Source_Code_Location
	@(private = "file")
	obs_loc_count: int

	@(private = "file")
	obs_callback :: proc(path: string, loc: runtime.Source_Code_Location) {
		sync.guard(&obs_mu)
		if obs_prefix != "" && strings.has_prefix(path, obs_prefix) {
			obs_hits += 1
			seen := false
			for i in 0 ..< obs_loc_count {
				if obs_locs[i].file_path == loc.file_path && obs_locs[i].line == loc.line {
					seen = true
					break
				}
			}
			if !seen && obs_loc_count < len(obs_locs) {
				obs_locs[obs_loc_count] = loc
				obs_loc_count += 1
			}
		}
	}

	@(test)
	stat_fd_real_path_and_io_observer :: proc(t: ^testing.T) {
		dir := test_dir(t, "fsio-stat-obs")
		file := fmt.tprintf("%s/real/f.txt", dir)
		moved := fmt.tprintf("%s/moved/f.txt", dir)
		link := fmt.tprintf("%s/link.txt", dir)
		testing.expect(t, test_write(file, "payload"))
		testing.expect(t, os.make_directory_all(fmt.tprintf("%s/moved", dir)) == nil)
		testing.expect(t, posix.symlink(strings.clone_to_cstring(file, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator)) == .OK)

		// stat_raw & lstat_raw
		k, st := stat_raw(file)
		testing.expect_value(t, k, Path_Kind.File)
		testing.expect_value(t, st.size, i64(7))
		lk, is_link, _ := lstat_raw(link)
		testing.expect(t, is_link && lk == .Other)
		mk, _ := stat_raw(fmt.tprintf("%s/missing", dir))
		testing.expect_value(t, mk, Path_Kind.Missing)

		// fd_real_path tracks renames on the open descriptor and handles -1 cleanly.
		fd := posix.open(strings.clone_to_cstring(link, context.temp_allocator), {.CLOEXEC})
		testing.expect(t, fd >= 0)
		defer posix.close(fd)
		testing.expect_value(t, fd_real_path(fd), file)
		testing.expect(t, os.rename(file, moved) == nil)
		testing.expect_value(t, fd_real_path(fd), moved)
		testing.expect_value(t, fd_real_path(-1), "")

		// I/O observer seam sees stat_raw, lstat_raw, read, and write_atomic calls with distinct source locations.
		sync.lock(&obs_mu)
		obs_prefix = dir
		obs_hits = 0
		obs_loc_count = 0
		sync.unlock(&obs_mu)
		prev := set_io_observer(obs_callback)
		defer {
			set_io_observer(prev)
			sync.lock(&obs_mu)
			obs_prefix = ""
			sync.unlock(&obs_mu)
		}

		_, _ = stat_raw(moved)
		_, _, _ = lstat_raw(link)
		r := read(moved, {max_bytes = 64, nofollow = true})
		testing.expect_value(t, r.err, Read_Error.None)
		out := fmt.tprintf("%s/written.txt", dir)
		werr, _ := write_text_atomic(out, "ok")
		testing.expect_value(t, werr, Write_Error.None)

		sync.lock(&obs_mu)
		hits := obs_hits
		distinct_locs := obs_loc_count
		sync.unlock(&obs_mu)
		testing.expectf(t, hits >= 5, "expected observer hits on stat/lstat/read/write, got %d", hits)
		testing.expectf(t, distinct_locs >= 4, "expected distinct syscall source locations across stat/lstat/read/write, got %d", distinct_locs)
	}
}
