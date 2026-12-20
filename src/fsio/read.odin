package fsio

// Single audited bounded file-read boundary (pure OS layer).
//
// Zero Deckhand internal imports: every disk open passes its path through note_io_c
// (hooks.odin) and uses O_NONBLOCK | O_CLOEXEC (plus O_NOFOLLOW when opts.nofollow),
// verifies S_ISREG via fstat on the open descriptor, checks optional uid/hardlink/
// credential guards before reading a single byte, and bounds reads to opts.max_bytes.

import "core:strings"
import "core:sys/posix"

@(private = "file")
FSIO_TEST_HOOKS :: #config(DECKHAND_TEST_HOOKS, true)

Read_Error :: enum u8 {
	None,
	Missing,      // ENOENT or ENOTDIR (or empty path)
	Symlink,      // ELOOP with O_NOFOLLOW
	Not_Regular,  // opened, not a regular file (dir, FIFO, socket, device)
	Uid_Mismatch, // check_uid && st_uid != getuid()
	Hard_Linked,  // check_hardlinks && st_nlink > 1
	Too_Large,    // !allow_cut && !tail && size > max_bytes
	Changed,      // check_growth && file grew after fstat
	Refused,      // credential or caller-policy refusal (r.refused says why)
	Io_Error,     // other open/fstat/lseek/read error
}

Read_Opts :: struct {
	max_bytes:       int,
	nofollow:        bool,
	allow_cut:       bool,                                         // return first max_bytes with cut = true instead of .Too_Large
	check_growth:    bool,                                         // probe +1 byte after fstat size -> .Changed
	check_uid:       bool,                                         // require st_uid == getuid() -> .Uid_Mismatch
	check_hardlinks: bool,                                         // refuse st_nlink > 1 -> .Hard_Linked
	tail:            bool,                                         // lseek to max(0, size - max_bytes) and read tail
	procfs:          bool,                                         // chunked read loop when fstat reports st_size == 0 (Linux /proc/*)
	resolve_real:    bool,                                         // populate r.real in allocator via fd_real_path
	creds:           ^Credential_Snapshot,                         // pure snapshot credential check
	marks:           ^Credential_Mark_Cache,                       // optional cache for creds
	stat_kind:       proc(path: string) -> Path_Kind,              // optional stat hook for creds marker walk (nil -> path_kind_raw)
	live_cred_fd:    proc(fd: posix.FD, dev: u64, ino: u64) -> bool, // optional live credential check (used when creds == nil)
	refuse_real:     proc(real: string) -> string,                 // optional real-path refusal callback (non-empty reason refuses)
}

Read_Result :: struct {
	err:     Read_Error,
	errno:   posix.Errno,
	text:    string,
	bytes:   []u8,
	cut:     bool,
	stat_ok: bool,
	regular: bool,
	links:   int,
	stamp:   Disk_Stamp,
	real:    string,
	refused: string,
	size:    i64,
}

when ODIN_TEST {
	// Test-only hooks (thread-local so parallel tests stay isolated) for exercising
	// concurrent file growth and zero-size procfs reads on macOS.
	@(thread_local)
	test_after_fstat:     proc(path: string)
	@(thread_local)
	test_force_zero_size: bool
}

// Frees heap buffers owned by a Read_Result allocated with allocator.
result_destroy :: proc(r: ^Read_Result, allocator := context.allocator) {
	if r == nil do return
	if r.bytes != nil do delete(r.bytes, allocator)
	if r.real != "" do delete(r.real, allocator)
	r.bytes = nil
	r.text = ""
	r.real = ""
}

// Invariant check for any Read_Result ("" = sound).
read_result_check :: proc(r: Read_Result, opts: Read_Opts) -> string {
	if r.refused != "" {
		if r.err != .Refused || len(r.bytes) != 0 || r.text != "" {
			return "fsio: refused result must carry .Refused and no bytes"
		}
	}
	if !opts.resolve_real && r.real != "" {
		return "fsio: real set without resolve_real"
	}
	if r.err != .None {
		if len(r.bytes) != 0 || r.text != "" || r.cut {
			return "fsio: failed read must not return bytes or cut"
		}
		return ""
	}
	if !r.stat_ok || !r.regular {
		return "fsio: successful read must be a verified regular file"
	}
	if len(r.bytes) != len(r.text) || raw_data(r.bytes) != raw_data(r.text) {
		return "fsio: bytes and text must alias the same buffer"
	}
	if opts.max_bytes >= 0 && len(r.bytes) > opts.max_bytes {
		return "fsio: read bytes exceed max_bytes"
	}
	if r.cut && !opts.allow_cut && !opts.tail {
		return "fsio: cut set without allow_cut or tail"
	}
	return ""
}

open_error :: proc(e: posix.Errno) -> Read_Error {
	#partial switch e {
	case .ENOENT, .ENOTDIR: return .Missing
	case .ELOOP:            return .Symlink
	}
	return .Io_Error
}

// Bounded read of a regular file at path.
read :: proc(path: string, opts: Read_Opts, allocator := context.temp_allocator) -> (r: Read_Result) {
	when FSIO_TEST_HOOKS do defer if why := read_result_check(r, opts); why != "" do panic(why)

	if path == "" {
		r.errno = .ENOENT
		r.err = .Missing
		return
	}
	if strings.index_byte(path, 0) >= 0 || opts.max_bytes < 0 {
		r.errno = .EINVAL
		r.err = .Io_Error
		return
	}

	flags := posix.O_Flags{.NONBLOCK, .CLOEXEC}
	if opts.nofollow do flags += {.NOFOLLOW}
	fd := posix.open(note_io_c(strings.clone_to_cstring(path, context.temp_allocator)), flags)
	if fd < 0 {
		r.errno = posix.errno()
		r.err = open_error(r.errno)
		return
	}
	defer posix.close(fd)
	return read_fd(fd, path, opts, allocator)
}

// Ergonomic bytes-only helper over read.
read_bytes :: proc(path: string, opts: Read_Opts, allocator := context.temp_allocator) -> (bytes: []u8, err: Read_Error) {
	o := opts
	o.resolve_real = false
	r := read(path, o, allocator)
	return r.bytes, r.err
}

// Ergonomic text-only helper over read.
read_text :: proc(path: string, opts: Read_Opts, allocator := context.temp_allocator) -> (text: string, err: Read_Error) {
	o := opts
	o.resolve_real = false
	r := read(path, o, allocator)
	return r.text, r.err
}

// Bounded read relative to an open directory descriptor (openat with O_NONBLOCK | O_CLOEXEC).
read_at :: proc(dir_fd: posix.FD, name: string, opts: Read_Opts, allocator := context.temp_allocator) -> (r: Read_Result) {
	when FSIO_TEST_HOOKS do defer if why := read_result_check(r, opts); why != "" do panic(why)

	if name == "" {
		r.errno = .ENOENT
		r.err = .Missing
		return
	}
	if strings.index_byte(name, 0) >= 0 || opts.max_bytes < 0 {
		r.errno = .EINVAL
		r.err = .Io_Error
		return
	}

	flags := posix.O_Flags{.NONBLOCK, .CLOEXEC}
	if opts.nofollow do flags += {.NOFOLLOW}
	fd := posix.openat(dir_fd, note_io_c(strings.clone_to_cstring(name, context.temp_allocator)), flags)
	if fd < 0 {
		r.errno = posix.errno()
		r.err = open_error(r.errno)
		return
	}
	defer posix.close(fd)
	return read_fd(fd, name, opts, allocator)
}

// Ergonomic text-only helper over read_at.
read_text_at :: proc(dir_fd: posix.FD, name: string, opts: Read_Opts, allocator := context.temp_allocator) -> (text: string, err: Read_Error) {
	o := opts
	o.resolve_real = false
	r := read_at(dir_fd, name, o, allocator)
	return r.text, r.err
}

// Bounded read from an already-open descriptor. Caller owns fd.
read_fd :: proc(fd: posix.FD, path: string, opts: Read_Opts, allocator := context.temp_allocator) -> (r: Read_Result) {
	when FSIO_TEST_HOOKS do defer if why := read_result_check(r, opts); why != "" do panic(why)

	if opts.max_bytes < 0 {
		r.errno = .EINVAL
		r.err = .Io_Error
		return
	}

	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK {
		r.errno = posix.errno()
		r.err = .Io_Error
		return
	}
	r.stat_ok = true
	r.regular = posix.S_ISREG(st.st_mode)
	r.links = int(st.st_nlink)
	r.stamp = stamp_of_stat(&st)
	r.size = i64(st.st_size)

	real_tmp := ""
	if opts.resolve_real || opts.creds != nil || opts.refuse_real != nil {
		real_tmp = fd_real_path(fd)
		if opts.resolve_real && real_tmp != "" {
			r.real = strings.clone(real_tmp, allocator)
		}
	}

	if !r.regular {
		r.err = .Not_Regular
		return
	}
	if opts.check_uid && st.st_uid != posix.getuid() {
		r.err = .Uid_Mismatch
		return
	}
	if opts.check_hardlinks && st.st_nlink > 1 {
		r.err = .Hard_Linked
		return
	}

	if opts.creds != nil {
		sk := opts.stat_kind != nil ? opts.stat_kind : path_kind_raw
		if why := cred_refuse_snap(opts.creds, opts.marks, path, real_tmp, r.regular, r.stamp, sk); why != "" {
			r.refused = why
			r.err = .Refused
			return
		}
	} else if opts.live_cred_fd != nil {
		if opts.live_cred_fd(fd, r.stamp.dev, r.stamp.inode) {
			r.refused = "credential path refused"
			r.err = .Refused
			return
		}
	}
	if opts.refuse_real != nil && real_tmp != "" {
		if why := opts.refuse_real(real_tmp); why != "" {
			r.refused = why
			r.err = .Refused
			return
		}
	}

	if r.size < 0 {
		r.err = .Io_Error
		return
	}

	when ODIN_TEST {
		if test_after_fstat != nil do test_after_fstat(path)
		if test_force_zero_size do r.size = 0
	}

	// Linux /proc/* (and /sys/*) regular files report st_size == 0 in fstat while read() returns bytes.
	if opts.procfs && r.size == 0 {
		buf := make([dynamic]u8, allocator)
		chunk: [4096]u8
		for {
			n := posix.read(fd, &chunk[0], len(chunk))
			if n < 0 {
				e := posix.errno()
				if e == .EINTR do continue
				delete(buf)
				r.errno = e
				r.err = .Io_Error
				return
			}
			if n == 0 do break
			if len(buf) + int(n) > opts.max_bytes {
				if opts.allow_cut {
					rem := opts.max_bytes - len(buf)
					if rem > 0 do append(&buf, ..chunk[:rem])
					r.cut = true
					break
				}
				delete(buf)
				r.err = .Too_Large
				return
			}
			append(&buf, ..chunk[:n])
		}
		if len(buf) == 0 {
			delete(buf)
			r.bytes = nil
			r.text = ""
		} else {
			r.bytes = buf[:]
			r.text = string(r.bytes)
		}
		r.size = i64(len(r.bytes))
		r.err = .None
		return
	}

	// Tail read: seek to max(0, size - max_bytes) and read up to max_bytes.
	if opts.tail {
		if r.size == 0 || opts.max_bytes == 0 {
			r.cut = r.size > 0 && opts.max_bytes == 0
			r.err = .None
			return
		}
		offset := r.size > i64(opts.max_bytes) ? r.size - i64(opts.max_bytes) : 0
		is_cut := offset > 0
		if offset > 0 {
			if posix.lseek(fd, posix.off_t(offset), .SET) < 0 {
				r.errno = posix.errno()
				r.err = .Io_Error
				return
			}
		}
		want := int(min(r.size - offset, i64(opts.max_bytes)))
		buf := make([]u8, want, allocator)
		got := 0
		for got < want {
			n := posix.read(fd, raw_data(buf[got:]), uint(want - got))
			if n < 0 {
				e := posix.errno()
				if e == .EINTR do continue
				delete(buf, allocator)
				r.errno = e
				r.err = .Io_Error
				return
			}
			if n == 0 do break
			got += int(n)
		}
		if got == 0 {
			delete(buf, allocator)
			r.bytes = nil
			r.text = ""
		} else {
			r.bytes = buf[:got]
			r.text = string(r.bytes)
		}
		r.cut = is_cut
		r.err = .None
		return
	}

	// Standard bounded read from offset 0.
	is_cut := false
	if r.size > i64(opts.max_bytes) {
		if !opts.allow_cut {
			r.err = .Too_Large
			return
		}
		is_cut = true
	}

	want := is_cut ? opts.max_bytes : int(r.size)
	buf: []u8
	got := 0
	if want > 0 {
		buf = make([]u8, want, allocator)
		for got < want {
			n := posix.read(fd, &buf[got], uint(want - got))
			if n < 0 {
				e := posix.errno()
				if e == .EINTR do continue
				delete(buf, allocator)
				r.errno = e
				r.err = .Io_Error
				return
			}
			if n == 0 do break
			got += int(n)
		}
	}

	if opts.check_growth && !is_cut && got == want {
		extra: [1]u8
		for {
			n := posix.read(fd, &extra[0], 1)
			if n < 0 {
				e := posix.errno()
				if e == .EINTR do continue
				if buf != nil do delete(buf, allocator)
				r.errno = e
				r.err = .Io_Error
				return
			}
			if n > 0 {
				if buf != nil do delete(buf, allocator)
				r.err = .Changed
				return
			}
			break
		}
	}

	if got == 0 {
		if buf != nil do delete(buf, allocator)
		r.bytes = nil
		r.text = ""
	} else {
		r.bytes = buf[:got]
		r.text = string(r.bytes)
	}
	r.cut = is_cut
	r.err = .None
	return
}
