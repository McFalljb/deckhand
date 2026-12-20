package fsio

// Pure OS stat/lstat primitives and Disk_Stamp / Path_Kind value types.
// Every syscall path passes through note_io_c so callers' I/O observers see it.

import "core:strings"
import "core:sys/posix"

Disk_Stamp :: struct {
	size:  i64,
	mtime: i64, // ns
	inode: u64,
	dev:   u64,
	mode:  u32, // permission bits
}

Path_Kind :: enum {
	Missing,
	File, // regular
	Dir,
	Other, // FIFO, device, socket
}

kind_of_stat :: proc(sb: ^posix.stat_t) -> Path_Kind {
	switch {
	case posix.S_ISREG(sb.st_mode): return .File
	case posix.S_ISDIR(sb.st_mode): return .Dir
	}
	return .Other
}

// A stat result as a Disk_Stamp.
stamp_of_stat :: proc(sb: ^posix.stat_t) -> Disk_Stamp {
	return {size = i64(sb.st_size), mtime = i64(sb.st_mtim.tv_sec) * 1e9 + i64(sb.st_mtim.tv_nsec), inode = u64(sb.st_ino), dev = u64(sb.st_dev), mode = u32(transmute(posix._mode_t)sb.st_mode) & 0o7777}
}

// stat(2) (symlinks followed) without opening anything: core:os's stat
// opens the path, which blocks on a FIFO.
stat_raw :: proc(path: string, loc := #caller_location) -> (kind: Path_Kind, st: Disk_Stamp) {
	sb: posix.stat_t
	if posix.stat(note_io_c(strings.clone_to_cstring(path, context.temp_allocator), loc), &sb) != .OK do return .Missing, {}
	return kind_of_stat(&sb), stamp_of_stat(&sb)
}

path_kind_raw :: proc(path: string) -> Path_Kind {
	k, _ := stat_raw(path)
	return k
}

// lstat(2): a symlink is link (kind .Other), never followed.
lstat_raw :: proc(path: string, loc := #caller_location) -> (kind: Path_Kind, link: bool, st: Disk_Stamp) {
	sb: posix.stat_t
	if posix.lstat(note_io_c(strings.clone_to_cstring(path, context.temp_allocator), loc), &sb) != .OK do return .Missing, false, {}
	return kind_of_stat(&sb), posix.S_ISLNK(sb.st_mode), stamp_of_stat(&sb)
}
