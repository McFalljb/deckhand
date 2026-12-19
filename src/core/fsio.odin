package core

// Single audited bounded file-read boundary for core (docs/plans/restructure/step-1-fsio.md).
//
// Leaf-module discipline: zero references to State, Settings, or harness globals.
// Every disk open passes its path through fio_c (frame_io.odin) and uses O_NONBLOCK | O_CLOEXEC
// (plus O_NOFOLLOW when opts.nofollow), verifies S_ISREG via fstat on the open descriptor, checks
// optional uid/hardlink/credential guards before reading a single byte, and bounds reads to
// opts.max_bytes. When fsnap_reading is active (control-plane gathers) and opts.use_fsnap is not
// explicitly false, compatible reads answer from the control plane's snapshot with zero disk I/O.

import "base:runtime"
import "core:os"
import "core:strings"
import "core:sys/posix"

Fsio_Read_Error :: enum u8 {
	None,
	Missing,      // ENOENT or ENOTDIR (or empty path)
	Symlink,      // ELOOP with O_NOFOLLOW
	Not_Regular,  // opened, not a regular file (dir, FIFO, socket, device)
	Uid_Mismatch, // check_uid && st_uid != getuid()
	Hard_Linked,  // check_hardlinks && st_nlink > 1
	Too_Large,    // !allow_cut && !tail && size > max_bytes
	Changed,      // check_growth && file grew after fstat
	Refused,      // credential or antigravity profile refusal (r.refused says why)
	Io_Error,     // other open/fstat/lseek/read error or fsnap miss (EAGAIN)
}

Fsio_Read_Opts :: struct {
	max_bytes:       int,
	nofollow:        bool,
	allow_cut:       bool,                   // return first max_bytes with cut = true instead of .Too_Large
	check_growth:    bool,                   // probe +1 byte after fstat size -> .Changed
	check_uid:       bool,                   // require st_uid == getuid() -> .Uid_Mismatch
	check_hardlinks: bool,                   // refuse st_nlink > 1 -> .Hard_Linked
	tail:            bool,                   // lseek to max(0, size - max_bytes) and read tail
	procfs:          bool,                   // chunked read loop when fstat reports st_size == 0 (Linux /proc/*)
	live_cred:       bool,                   // check credential_fd (or credential_open on fsnap) before reading
	refuse_agy:      bool,                   // refuse antigravity profile paths before reading
	resolve_real:    bool,                   // populate r.real in allocator via fd_real_path
	creds:           ^Credential_Snapshot,   // pure snapshot credential check (workers / fsnap)
	marks:           ^Credential_Mark_Cache, // optional cache for creds
	use_fsnap:       Maybe(bool),            // nil -> true (dispatch through fsnap when fsnap_reading)
}

Fsio_Read_Result :: struct {
	err:     Fsio_Read_Error,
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
	// Test-only hooks for exercising concurrent file growth and zero-size procfs reads on macOS.
	fsio_test_after_fstat:     proc(path: string)
	fsio_test_force_zero_size: bool
}

// Invariant check for any Fsio_Read_Result ("" = sound).
fsio_read_result_check :: proc(r: Fsio_Read_Result, opts: Fsio_Read_Opts) -> string {
	if r.refused != "" {
		if r.err != .Refused || len(r.bytes) != 0 || r.text != "" {
			return "fsio: refused result must carry .Refused and no bytes"
		}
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

// Pure snapshot credential check shared by fsio_read_fd and fsnap_refuse.
fsio_cred_refuse_snap :: proc(creds: ^Credential_Snapshot, marks: ^Credential_Mark_Cache, path, real: string, regular: bool, stamp: Disk_Stamp) -> string {
	if !regular || creds == nil do return ""
	for c in creds.ids do if c.dev == stamp.dev && c.inode == stamp.inode do return "credential path refused"
	if credential_path_snap(real != "" ? real : path, creds, marks) do return "credential path refused"
	return ""
}

@(private = "file")
fsio_open_error :: proc(e: posix.Errno) -> Fsio_Read_Error {
	#partial switch e {
	case .ENOENT, .ENOTDIR: return .Missing
	case .ELOOP:            return .Symlink
	}
	return .Io_Error
}

// Bounded read of a regular file at path.
fsio_read :: proc(path: string, opts: Fsio_Read_Opts, allocator := context.temp_allocator) -> (r: Fsio_Read_Result) {
	when TEST_HOOKS do defer if why := fsio_read_result_check(r, opts); why != "" do panic(why)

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

	if fsnap_reading && (opts.use_fsnap.? or_else true) && !opts.tail && !opts.procfs && !opts.check_uid && !opts.check_hardlinks && !opts.check_growth && opts.creds == nil {
		return fsio_read_from_fsnap(path, opts, allocator)
	}

	flags := posix.O_Flags{.NONBLOCK, .CLOEXEC}
	if opts.nofollow do flags += {.NOFOLLOW}
	fd := posix.open(fio_c(strings.clone_to_cstring(path, context.temp_allocator)), flags)
	if fd < 0 {
		r.errno = posix.errno()
		r.err = fsio_open_error(r.errno)
		return
	}
	defer posix.close(fd)
	return fsio_read_fd(fd, path, opts, allocator)
}

// Ergonomic bytes-only helper over fsio_read.
fsio_read_bytes :: proc(path: string, opts: Fsio_Read_Opts, allocator := context.temp_allocator) -> (bytes: []u8, err: Fsio_Read_Error) {
	r := fsio_read(path, opts, allocator)
	return r.bytes, r.err
}

// Bounded read relative to an open directory descriptor (openat with O_NONBLOCK | O_CLOEXEC).
fsio_read_at :: proc(dir_fd: posix.FD, name: string, opts: Fsio_Read_Opts, allocator := context.temp_allocator) -> (r: Fsio_Read_Result) {
	when TEST_HOOKS do defer if why := fsio_read_result_check(r, opts); why != "" do panic(why)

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
	fd := posix.openat(dir_fd, fio_c(strings.clone_to_cstring(name, context.temp_allocator)), flags)
	if fd < 0 {
		r.errno = posix.errno()
		r.err = fsio_open_error(r.errno)
		return
	}
	defer posix.close(fd)
	return fsio_read_fd(fd, name, opts, allocator)
}

// Bounded read from an already-open descriptor. Caller owns fd.
fsio_read_fd :: proc(fd: posix.FD, path: string, opts: Fsio_Read_Opts, allocator := context.temp_allocator) -> (r: Fsio_Read_Result) {
	when TEST_HOOKS do defer if why := fsio_read_result_check(r, opts); why != "" do panic(why)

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
	if opts.resolve_real || opts.creds != nil || opts.refuse_agy {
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
		if why := fsio_cred_refuse_snap(opts.creds, opts.marks, path, real_tmp, r.regular, r.stamp); why != "" {
			r.refused = why
			r.err = .Refused
			return
		}
	} else if opts.live_cred {
		if credential_fd(fd, r.stamp.dev, r.stamp.inode) {
			r.refused = "credential path refused"
			r.err = .Refused
			return
		}
	}
	if opts.refuse_agy && real_tmp != "" && customization_is_agy_profile_path(real_tmp) {
		r.refused = "antigravity profile paths are refused"
		r.err = .Refused
		return
	}

	if r.size < 0 {
		r.err = .Io_Error
		return
	}

	when ODIN_TEST {
		if fsio_test_after_fstat != nil do fsio_test_after_fstat(path)
		if fsio_test_force_zero_size do r.size = 0
	}

	// Linux /proc/* (and /sys/*) regular files report st_size == 0 in fstat while read() returns bytes.
	if opts.procfs && r.size == 0 {
		buf := make([dynamic]u8, allocator)
		chunk: [4096]u8
		for {
			n := posix.read(fd, &chunk[0], len(chunk))
			if n < 0 {
				if posix.errno() == .EINTR do continue
				delete(buf)
				r.errno = posix.errno()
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
				if posix.errno() == .EINTR do continue
				delete(buf, allocator)
				r.errno = posix.errno()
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
				if posix.errno() == .EINTR do continue
				delete(buf, allocator)
				r.errno = posix.errno()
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
				if posix.errno() == .EINTR do continue
				if buf != nil do delete(buf, allocator)
				r.errno = posix.errno()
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

@(private = "file")
fsio_read_from_fsnap :: proc(path: string, opts: Fsio_Read_Opts, allocator: runtime.Allocator) -> (r: Fsio_Read_Result) {
	sr := fsnap_read(path, opts.nofollow, opts.max_bytes, allocator)
	r.errno = sr.errno
	r.stat_ok = sr.stat_ok
	r.regular = sr.regular
	r.links = sr.links
	r.stamp = sr.stamp
	r.size = sr.stamp.size
	r.real = sr.real
	r.refused = sr.refused

	discard_text :: proc(s: string, a: runtime.Allocator) {
		if len(s) > 0 do delete(s, a)
	}

	if sr.errno != .NONE {
		discard_text(sr.text, allocator)
		r.err = fsio_open_error(sr.errno)
		return
	}
	if !sr.stat_ok {
		discard_text(sr.text, allocator)
		r.err = .Io_Error
		return
	}
	if !sr.regular {
		discard_text(sr.text, allocator)
		r.err = .Not_Regular
		return
	}
	if sr.refused != "" {
		discard_text(sr.text, allocator)
		r.err = .Refused
		return
	}
	if opts.live_cred && credential_open(r.real, r.stamp.dev, r.stamp.inode) {
		discard_text(sr.text, allocator)
		r.refused = "credential path refused"
		r.err = .Refused
		return
	}
	if opts.refuse_agy && r.real != "" && customization_is_agy_profile_path(r.real) {
		discard_text(sr.text, allocator)
		r.refused = "antigravity profile paths are refused"
		r.err = .Refused
		return
	}
	if sr.stamp.size < 0 {
		discard_text(sr.text, allocator)
		r.err = .Io_Error
		return
	}
	if sr.stamp.size > i64(opts.max_bytes) {
		if opts.allow_cut && sr.cut {
			r.text = sr.text
			r.bytes = transmute([]u8)sr.text
			r.cut = true
			r.err = .None
			return
		}
		discard_text(sr.text, allocator)
		r.err = .Too_Large
		return
	}
	if !sr.read_ok {
		discard_text(sr.text, allocator)
		r.err = .Io_Error
		return
	}
	r.text = sr.text
	r.bytes = transmute([]u8)sr.text
	r.err = .None
	return
}

// Stat (follows symlinks), fsnap-aware and fio-instrumented.
fsio_stat :: proc(path: string) -> (kind: Path_Kind, st: Disk_Stamp) {
	return path_stat(path)
}

// Lstat (never follows symlinks), fsnap-aware and fio-instrumented.
fsio_lstat :: proc(path: string) -> (kind: Path_Kind, link: bool, st: Disk_Stamp) {
	return path_lstat(path)
}

// Directory listing, fsnap-aware and fio-instrumented.
fsio_list :: proc(path: string, allocator := context.temp_allocator) -> (ents: []os.File_Info, ok: bool) {
	return fsnap_list(path, allocator)
}
