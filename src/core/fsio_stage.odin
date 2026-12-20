package core

// Staging never resolves an untrusted path before walking it. Every operation
// below the checked parent uses a single name relative to a pinned directory.
import "core:crypto"
import "core:encoding/hex"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:time"

FSIO_DIR_FLAGS :: posix.O_Flags{.DIRECTORY, .NOFOLLOW, .CLOEXEC}

fsio_component :: proc(name: string) -> bool {
	return name != "" && name != "." && name != ".." && strings.index_byte(name, '/') < 0 && strings.index_byte(name, 0) < 0
}

// Only the configured root (install, data or notes) may itself be an alias.
// Pin it before looking up any managed component; never realpath the suffix.
fsio_open_subpath_nofollow :: proc(trusted_root, rel_path: string, create := false) -> posix.FD {
	if !filepath.is_abs(trusted_root) || filepath.is_abs(rel_path) || strings.index_byte(trusted_root, 0) >= 0 {
		posix.set_errno(.EINVAL)
		return -1
	}
	name := strings.clone_to_cstring(trusted_root, context.temp_allocator)
	root := posix.open(fio_c(name), {.DIRECTORY, .CLOEXEC})
	if root < 0 && create && posix.errno() == .ENOENT {
		os.make_directory_all(trusted_root, {.Read_User, .Write_User, .Execute_User})
		root = posix.open(fio_c(name), {.DIRECTORY, .CLOEXEC})
	}
	if root < 0 do return -1
	if rel_path == "" do return root
	fd := fsio_open_dir_nofollow(rel_path, create, root)
	err := posix.errno()
	posix.close(root)
	if fd < 0 do posix.set_errno(err)
	return fd
}

// Absolute path, or a relative path below base. The caller owns the returned fd.
fsio_open_dir_nofollow :: proc(path: string, create := false, base: posix.FD = -1) -> posix.FD {
	if filepath.is_abs(path) != (base < 0) || strings.index_byte(path, 0) >= 0 {
		posix.set_errno(.EINVAL)
		return -1
	}
	path := path
	when ODIN_OS == .Darwin {
		// Spell just the two system temp aliases physically, even for a
		// missing descendant. No user-controlled component is resolved.
		if path == "/tmp" || path == "/var" || strings.has_prefix(path, "/tmp/") || strings.has_prefix(path, "/var/") {
			path = fmt.tprintf("/private%s", path)
		}
	}
	fd := base < 0 ? posix.open(fio_c("/"), FSIO_DIR_FLAGS) : posix.openat(base, fio_c("."), FSIO_DIR_FLAGS)
	if fd < 0 do return -1
	for part in strings.split(path, "/", context.temp_allocator) {
		if part == "" || part == "." do continue
		if part == ".." {
			posix.close(fd)
			posix.set_errno(.EINVAL)
			return -1
		}
		name := strings.clone_to_cstring(part, context.temp_allocator)
		next := posix.openat(fd, fio_c(name), FSIO_DIR_FLAGS)
		if next < 0 && create && posix.errno() == .ENOENT {
			if posix.mkdirat(fd, name, posix.S_IRWXU) == .OK || posix.errno() == .EEXIST {
				next = posix.openat(fd, fio_c(name), FSIO_DIR_FLAGS)
			}
		}
		if next < 0 {
			err := posix.errno()
			posix.close(fd)
			posix.set_errno(err)
			return -1
		}
		posix.close(fd)
		fd = next
	}
	return fd
}

// Snapshot names before unlinking anything. An independent open leaves the
// caller's fd (including its directory offset) alone.
fsio_names_at :: proc(fd: posix.FD, limit := max(int)) -> (names: [dynamic]string, ok: bool) {
	copy := posix.openat(fd, fio_c("."), FSIO_DIR_FLAGS)
	if copy < 0 do return
	d := posix.fdopendir(copy)
	if d == nil {
		posix.close(copy)
		return
	}
	defer posix.closedir(d)
	names = make([dynamic]string, context.temp_allocator)
	for {
		posix.set_errno(nil)
		e := posix.readdir(d)
		if e == nil do return names, posix.errno() == nil
		n := string(cstring(&e.d_name[0]))
		if n == "." || n == ".." do continue
		if len(names) >= limit do return names, false
		append(&names, strings.clone(n, context.temp_allocator))
	}
}

// Best effort, including links themselves, never their referents. The root
// must be a single entry: neither '..' nor a path with unchecked ancestors.
fsio_remove_tree_at :: proc(parent: posix.FD, name: string, depth_left := 256) {
	if !fsio_component(name) do return
	n := strings.clone_to_cstring(name, context.temp_allocator)
	st: posix.stat_t
	if posix.fstatat(parent, fio_c(n), &st, {.SYMLINK_NOFOLLOW}) != .OK do return
	if !posix.S_ISDIR(st.st_mode) {
		posix.unlinkat(parent, n, {})
		return
	}
	if depth_left < 0 do return
	fd := posix.openat(parent, fio_c(n), FSIO_DIR_FLAGS)
	if fd < 0 do return
	defer posix.close(fd)
	names, _ := fsio_names_at(fd)
	for child in names do fsio_remove_tree_at(fd, child, depth_left - 1)
	posix.unlinkat(parent, n, {.REMOVEDIR})
}

fsio_stage_random_name :: proc() -> string {
	rnd: [8]u8
	crypto.rand_bytes(rnd[:])
	return string(hex.encode(rnd[:], context.temp_allocator))
}

Fsio_Stage_File :: struct {
	rel, data: string,
	exec: bool,
}

// Nil entries denote directories (including empty ones).
Fsio_Stage_Tree :: map[string]^Fsio_Stage_File

fsio_stage_write :: proc(root: posix.FD, f: Fsio_Stage_File, private_file := false) -> (err: string) {
	parent, base := filepath.split(f.rel)
	if !fsio_component(base) do return "invalid asset relative path"
	dir := fsio_open_dir_nofollow(parent, true, root)
	if dir < 0 do return "refused non-directory in export staging path"
	defer posix.close(dir)
	mode := posix.mode_t{.IRUSR, .IWUSR}
	if f.exec do mode += {.IXUSR}
	if !private_file {
		mode += {.IRGRP, .IROTH}
		if f.exec do mode += {.IXGRP, .IXOTH}
	}
	name := strings.clone_to_cstring(base, context.temp_allocator)
	fd := posix.openat(dir, fio_c(name), {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, mode)
	if fd < 0 do return fmt.tprintf("cannot create exported file: %s", posix.strerror(posix.errno()))
	defer posix.close(fd)
	defer if err != "" do posix.unlinkat(dir, name, {})
	rest := transmute([]u8)f.data
	for len(rest) > 0 {
		n := posix.write(fd, raw_data(rest), uint(len(rest)))
		if n < 0 && posix.errno() == .EINTR do continue
		if n <= 0 do return "failed writing exported skill file"
		rest = rest[n:]
	}
	if private_file && posix.fsync(fd) != .OK do return "failed writing exported skill file"
	return ""
}

// Exact membership matters: an extra hook or agent is as unsafe as a changed file.
fsio_stage_matches :: proc(fd: posix.FD, tree: Fsio_Stage_Tree) -> bool {
	walk :: proc(dir: posix.FD, prefix: string, tree: Fsio_Stage_Tree, count: ^int) -> bool {
		names, ok := fsio_names_at(dir, len(tree) - count^)
		if !ok do return false
		for name in names {
			rel := fmt.tprintf("%s%s", prefix, name)
			f, expected := tree[rel]
			if !expected do return false
			count^ += 1
			if f == nil {
				child := posix.openat(dir, fio_c(strings.clone_to_cstring(name, context.temp_allocator)), FSIO_DIR_FLAGS)
				if child < 0 do return false
				defer posix.close(child)
				if !walk(child, fmt.tprintf("%s/", rel), tree, count) do return false
			} else {
				r := fsio_read_at(dir, name, {max_bytes = len(f.data), nofollow = true, check_hardlinks = true, check_growth = true})
				if r.err != .None || r.text != f.data do return false
				if f.exec ? r.stamp.mode & 0o100 == 0 : r.stamp.mode & 0o111 != 0 do return false
			}
		}
		return true
	}
	count := 0
	return walk(fd, "", tree, &count) && count == len(tree)
}

Fsio_Stage_Validator :: proc(fd: posix.FD, tree: Fsio_Stage_Tree) -> bool

fsio_stage_verify_dir :: proc(parent: posix.FD, name: string, tree: Fsio_Stage_Tree, validate: Fsio_Stage_Validator, touch := false) -> bool {
	if !fsio_component(name) do return false
	n := strings.clone_to_cstring(name, context.temp_allocator)
	fd := posix.openat(parent, fio_c(n), FSIO_DIR_FLAGS)
	if fd < 0 do return false
	defer posix.close(fd)
	if !validate(fd, tree) do return false
	if touch {
		now := posix.timespec{tv_sec = posix.time_t(time.time_to_unix(time.now()))}
		times := [2]posix.timespec{now, now}
		posix.utimensat(fd, ".", &times, {.SYMLINK_NOFOLLOW})
	}
	// Reject an entry exchanged while the validator was reading it.
	opened, current: posix.stat_t
	return posix.fstat(fd, &opened) == .OK && posix.fstatat(parent, n, &current, {.SYMLINK_NOFOLLOW}) == .OK &&
	       opened.st_dev == current.st_dev && opened.st_ino == current.st_ino
}

// Content-addressed directories are immutable. A racing publisher may win,
// but neither it nor a damaged cache entry may be replaced or repaired.
fsio_stage_publish_dir :: proc(parent: posix.FD, hash: string, tree: Fsio_Stage_Tree, validate: Fsio_Stage_Validator) -> string {
	if !fsio_component(hash) do return ""
	if fsio_stage_verify_dir(parent, hash, tree, validate, touch = true) do return hash

	tmp := fmt.tprintf(".tmp-%s", fsio_stage_random_name())
	ctmp := strings.clone_to_cstring(tmp, context.temp_allocator)
	if posix.mkdirat(parent, ctmp, posix.S_IRWXU) != .OK do return ""
	published := false
	defer if !published do fsio_remove_tree_at(parent, tmp)
	fd := posix.openat(parent, fio_c(ctmp), FSIO_DIR_FLAGS)
	if fd < 0 do return ""
	defer posix.close(fd)
	for rel, f in tree {
		if f == nil {
			dir := fsio_open_dir_nofollow(rel, true, fd)
			if dir < 0 do return ""
			posix.close(dir)
		} else if fsio_stage_write(fd, f^) != "" do return ""
	}
	if !validate(fd, tree) do return ""

	name := hash
	for _ in 0 ..< 3 {
		cn := strings.clone_to_cstring(name, context.temp_allocator)
		if rename_exclusive_at(parent, ctmp, cn) == .Ok {
			published = true
			return fsio_stage_verify_dir(parent, name, tree, validate) ? name : ""
		}
		st: posix.stat_t
		if posix.fstatat(parent, cn, &st, {.SYMLINK_NOFOLLOW}) != .OK do return ""
		if fsio_stage_verify_dir(parent, name, tree, validate, touch = true) do return name
		name = fsio_stage_random_name()
	}
	return ""
}
