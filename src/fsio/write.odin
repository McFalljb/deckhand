package fsio

// Unified atomic file writer (temp file + optional fchmod/fsync + rename).
//
// Zero Deckhand internal imports: every filesystem path passes through note_io / note_io_c
// so callers' I/O observers see it, and all atomic writes share one audited path for
// O_EXCL | O_NOFOLLOW | O_CLOEXEC, random 16-hex temp names, EINTR-safe writes, and
// cleanup on error.

import "base:runtime"
import "core:crypto"
import "core:encoding/hex"
import "core:fmt"
import "core:io"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"

Write_Error :: enum u8 {
	None,
	In_Snapshot,
	Target_Not_Regular,
	Mkdir_Failed,
	Open_Failed,
	Write_Failed,
	Chmod_Failed,
	Sync_Failed,
	Rename_Failed,
}

Write_Opts :: struct {
	mode:                 posix.mode_t, // default (when {}) is 0600 ({.IRUSR, .IWUSR})
	force_chmod:          bool,         // apply fchmod even for 0600 (any explicit mode != 0600 always fchmods)
	check_target_regular: bool,         // refuse existing non-regular target (symlink, dir, FIFO, etc.) via lstat
	mkdir:                bool,         // create missing parent directories first
	dir_mode:             posix.mode_t, // parent dir mode when mkdir=true; default (when {}) is 0700 (posix.S_IRWXU)
	no_sync:              bool,         // skip fsync(fd) before close+rename (default false = fsync on)
	dot_prefix:           bool,         // temp file as <dir>/.<base>.tmp-<16 hex> instead of <path>.tmp-<16 hex>
}

WRITE_DEFAULT_MODE :: posix.mode_t{.IRUSR, .IWUSR}

@(private = "file")
posix_to_os_perms :: proc(m: posix.mode_t) -> (p: os.Permissions) {
	if .IRUSR in m do p += {.Read_User}
	if .IWUSR in m do p += {.Write_User}
	if .IXUSR in m do p += {.Execute_User}
	if .IRGRP in m do p += {.Read_Group}
	if .IWGRP in m do p += {.Write_Group}
	if .IXGRP in m do p += {.Execute_Group}
	if .IROTH in m do p += {.Read_Other}
	if .IWOTH in m do p += {.Write_Other}
	if .IXOTH in m do p += {.Execute_Other}
	return
}

// Writes `data` to `path` atomically: creates a private 0600 temp file beside `path`
// (O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 8-byte random hex suffix),
// writes all bytes (retrying EINTR), optionally fchmods and fsyncs, closes, and
// atomically renames over `path`. On any failure after open, unlinks the temp file
// and leaves `path` untouched.
write_atomic :: proc(path: string, data: []u8, opts := Write_Opts{}) -> (err: Write_Error, errno: posix.Errno) {
	if path == "" do return .Open_Failed, .EINVAL

	if opts.mkdir {
		dir := filepath.dir(path)
		if dir != "" && dir != "." && dir != "/" {
			cdir := strings.clone_to_cstring(dir, context.temp_allocator)
			dst: posix.stat_t
			if posix.stat(note_io_c(cdir), &dst) != .OK || !posix.S_ISDIR(dst.st_mode) {
				dmode := opts.dir_mode != {} ? opts.dir_mode : posix.S_IRWXU
				if merr := os.make_directory_all(note_io(dir), posix_to_os_perms(dmode)); merr != nil {
					if posix.stat(note_io_c(cdir), &dst) != .OK {
						return .Mkdir_Failed, os_err_to_errno(merr)
					}
					if !posix.S_ISDIR(dst.st_mode) {
						return .Mkdir_Failed, .ENOTDIR
					}
				}
			}
		}
	}

	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	if opts.check_target_regular {
		st: posix.stat_t
		if posix.lstat(note_io_c(cpath), &st) == .OK && !posix.S_ISREG(st.st_mode) {
			return .Target_Not_Regular, .NONE
		}
	}

	rnd: [8]u8
	crypto.rand_bytes(rnd[:])
	suffix := string(hex.encode(rnd[:], context.temp_allocator))
	tmp: string
	if opts.dot_prefix {
		dir, base := filepath.split(path)
		if dir == "" {
			tmp = fmt.tprintf(".%s.tmp-%s", base, suffix)
		} else if strings.has_suffix(dir, "/") {
			tmp = fmt.tprintf("%s.%s.tmp-%s", dir, base, suffix)
		} else {
			tmp = fmt.tprintf("%s/.%s.tmp-%s", dir, base, suffix)
		}
	} else {
		tmp = fmt.tprintf("%s.tmp-%s", path, suffix)
	}
	ctmp := strings.clone_to_cstring(tmp, context.temp_allocator)

	fd := posix.open(note_io_c(ctmp), {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, WRITE_DEFAULT_MODE)
	if fd < 0 {
		return .Open_Failed, posix.errno()
	}

	rest := data
	for len(rest) > 0 {
		n := posix.write(fd, raw_data(rest), uint(len(rest)))
		if n < 0 {
			e := posix.errno()
			if e == .EINTR do continue
			posix.close(fd)
			posix.unlink(note_io_c(ctmp))
			return .Write_Failed, e
		}
		if n == 0 {
			posix.close(fd)
			posix.unlink(note_io_c(ctmp))
			return .Write_Failed, .EIO
		}
		rest = rest[n:]
	}

	target_mode := opts.mode != {} ? opts.mode : WRITE_DEFAULT_MODE
	if opts.force_chmod || (opts.mode != {} && opts.mode != WRITE_DEFAULT_MODE) {
		if posix.fchmod(fd, target_mode) != .OK {
			e := posix.errno()
			posix.close(fd)
			posix.unlink(note_io_c(ctmp))
			return .Chmod_Failed, e
		}
	}

	if !opts.no_sync {
		if posix.fsync(fd) != .OK {
			e := posix.errno()
			posix.close(fd)
			posix.unlink(note_io_c(ctmp))
			return .Sync_Failed, e
		}
	}

	posix.close(fd)

	if posix.rename(note_io_c(ctmp), cpath) != 0 {
		e := posix.errno()
		posix.unlink(note_io_c(ctmp))
		return .Rename_Failed, e
	}

	return .None, .NONE
}

write_text_atomic :: proc(path, text: string, opts := Write_Opts{}) -> (Write_Error, posix.Errno) {
	return write_atomic(path, transmute([]u8)text, opts)
}

// Human-readable reason for a failed write_atomic call ("" on .None). Temp allocator.
write_error_string :: proc(err: Write_Error, errno: posix.Errno) -> string {
	switch err {
	case .None:
		return ""
	case .In_Snapshot:
		return "the control plane's gather never writes"
	case .Target_Not_Regular:
		return "not a regular file (symlink or special file)"
	case .Mkdir_Failed:
		return errno != .NONE ? fmt.tprintf("cannot create parent directory: %s", posix.strerror(errno)) : "cannot create parent directory"
	case .Open_Failed:
		return errno != .NONE ? fmt.tprintf("cannot create temp file: %s", posix.strerror(errno)) : "cannot create temp file"
	case .Write_Failed:
		return errno != .NONE ? fmt.tprintf("cannot write temp file: %s", posix.strerror(errno)) : "cannot write temp file"
	case .Chmod_Failed:
		return errno != .NONE ? fmt.tprintf("cannot set permissions: %s", posix.strerror(errno)) : "cannot set permissions"
	case .Sync_Failed:
		return errno != .NONE ? fmt.tprintf("cannot sync temp file: %s", posix.strerror(errno)) : "cannot sync temp file"
	case .Rename_Failed:
		return errno != .NONE ? fmt.tprintf("cannot rename temp file: %s", posix.strerror(errno)) : "cannot rename temp file"
	}
	return "write failed"
}

@(private = "file")
os_err_to_errno :: proc(err: os.Error) -> posix.Errno {
	if code, ok := os.is_platform_error(err); ok {
		return posix.Errno(code)
	}
	switch e in err {
	case os.General_Error:
		#partial switch e {
		case .Exist:
			return .EEXIST
		case .Not_Exist:
			return .ENOENT
		case .Timeout:
			return .ETIMEDOUT
		case .Broken_Pipe:
			return .EPIPE
		case .Invalid_File:
			return .EBADF
		case .Invalid_Dir, .Invalid_Path:
			return .EINVAL
		}
	case io.Error:
		#partial switch e {
		case .Permission_Denied:
			return .EACCES
		case .Unsupported:
			return .ENOSYS
		}
	case runtime.Allocator_Error:
		#partial switch e {
		case .Out_Of_Memory:
			return .ENOMEM
		}
	case os.Platform_Error:
		return posix.Errno(i32(e))
	}
	return .EIO
}
