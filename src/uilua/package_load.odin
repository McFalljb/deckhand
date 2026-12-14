package uilua

// A UI package (W01 §3.1, §4.2): its .lua files as bytes, each with its provider, trust and
// sha256, and the whole package's hash. Read from the bundled `ui/` folder (the app's
// Resources/ui, the Linux tarball's ui/, the repository's ui/ in a dev build) and, when asked,
// a user's `<data_dir>/ui/overrides/<provider>.<name>.lua` and `<data_dir>/ui/components/<name>.lua`
// (provider "user"). Every open is O_NOFOLLOW (a link is refused, not followed), every file is
// a regular one under PACKAGE_FILE_MAX, the whole under PACKAGE_TOTAL_MAX. The headless host
// gets the same bytes from the core over its config fd (package_from_json).

import "core:crypto/sha2"
import "core:encoding/json"
import "core:fmt"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import jg "../jsonguard"
import "../uiir"

PACKAGE_FILE_MAX :: 256 * 1024
PACKAGE_TOTAL_MAX :: 8 * 1024 * 1024
PACKAGE_FILES_MAX :: 512
PACKAGE_DEPTH_MAX :: 6
BUNDLED_PROVIDER :: "deckhand"
USER_PROVIDER :: "user"
MODS_PREFIX :: "mods" // a mod's UI files: "mods/<id>/<name>.lua" (provider <id>, trust Mod)

Package_File :: struct {
	path:     string, // relative, "/"-separated: "deckhand/root.lua", "user/overrides/deckhand.sidebar.lua"
	provider: string,
	trust:    uiir.Trust,
	source:   string,
	sha256:   [32]u8,
}

Package :: struct {
	files: [dynamic]Package_File,
	hash:  [32]u8, // over each file's path and sha256, in path order
	bytes: int,
}

package_destroy :: proc(p: ^Package) {
	for f in p.files {
		delete(f.path, p.files.allocator)
		delete(f.provider, p.files.allocator)
		delete(f.source, p.files.allocator)
	}
	delete(p.files)
	p^ = {}
}

package_clone :: proc(p: ^Package, allocator := context.allocator) -> (c: Package) {
	c.files = make([dynamic]Package_File, 0, len(p.files), allocator)
	for f in p.files {
		append(&c.files, Package_File{strings.clone(f.path, allocator), strings.clone(f.provider, allocator), f.trust, strings.clone(f.source, allocator), f.sha256})
	}
	c.hash, c.bytes = p.hash, p.bytes
	return
}

// Adds a file (its bytes copied); refuses over the limits. The hash is finished by package_seal.
package_add :: proc(p: ^Package, path, provider: string, trust: uiir.Trust, source: string) -> string {
	if p.files.allocator.procedure == nil do p.files = make([dynamic]Package_File)
	if len(p.files) >= PACKAGE_FILES_MAX do return fmt.tprintf("more than %d files", PACKAGE_FILES_MAX)
	if len(source) > PACKAGE_FILE_MAX do return fmt.tprintf("%s: over %d bytes", path, PACKAGE_FILE_MAX)
	if p.bytes + len(source) > PACKAGE_TOTAL_MAX do return fmt.tprintf("the package is over %d bytes", PACKAGE_TOTAL_MAX)
	if strings.index_byte(source, 0) >= 0 do return fmt.tprintf("%s: a NUL byte", path)
	for f in p.files do if f.path == path do return fmt.tprintf("%s twice", path)
	a := p.files.allocator
	f := Package_File{strings.clone(path, a), strings.clone(provider, a), trust, strings.clone(source, a), {}}
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sha2.update(&ctx, transmute([]u8)source)
	sha2.final(&ctx, f.sha256[:])
	append(&p.files, f)
	p.bytes += len(source)
	return ""
}

// Sorts the files by path and computes the package hash.
package_seal :: proc(p: ^Package) {
	slice.sort_by(p.files[:], proc(a, b: Package_File) -> bool {return a.path < b.path})
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	for f in p.files {
		sha2.update(&ctx, transmute([]u8)f.path)
		zero := [1]u8{0}
		sha2.update(&ctx, zero[:])
		h := f.sha256
		sha2.update(&ctx, h[:])
	}
	sha2.final(&ctx, p.hash[:])
}

// The hash as 64 lowercase hex digits (temp).
package_hash_hex :: proc(p: ^Package) -> string {
	b := strings.builder_make(context.temp_allocator)
	for x in p.hash do fmt.sbprintf(&b, "%02x", x)
	return strings.to_string(b)
}

// Reads every .lua file under root (the bundled ui/ folder: provider = the first folder,
// api.lua is the bundled provider's). "" or why not.
package_read_bundled :: proc(p: ^Package, root: string) -> string {
	err := package_read_tree(p, root, "", 0, proc(rel: string) -> (string, uiir.Trust) {
		slash := strings.index_byte(rel, '/')
		return slash > 0 ? rel[:slash] : BUNDLED_PROVIDER, .Bundled
	})
	if err == "" do package_seal(p)
	return err
}

// Adds the user's overrides and one-file components under data_dir/ui (a missing folder is
// fine): paths "user/overrides/<provider>.<name>.lua", "user/components/<name>.lua".
package_read_user :: proc(p: ^Package, data_dir: string) -> string {
	for sub in ([]string{"overrides", "components"}) {
		dir := fmt.tprintf("%s/ui/%s", strings.trim_right(data_dir, "/"), sub)
		cdir := strings.clone_to_cstring(dir, context.temp_allocator)
		if posix.access(cdir, {}) != .OK do continue
		prefix := fmt.tprintf("%s/%s", USER_PROVIDER, sub)
		err := package_read_dir(p, dir, prefix, PACKAGE_DEPTH_MAX - 1, proc(rel: string) -> (string, uiir.Trust) {return USER_PROVIDER, .User})
		if err != "" do return err
	}
	package_seal(p)
	return ""
}

// Adds every mod's UI files: <mods_root>/<id>/ui/**.lua as "mods/<id>/…" (provider <id>, trust
// Mod; W01 §3.1). A mod without a ui/ folder (its init.lua hooks only) adds nothing; an id that
// is not [a-z0-9._-] or names the bundled or user provider, or a mod or ui folder that is a link,
// is skipped. Which mods are approved
// and enabled is the core's to decide (it passes only those): this reads what is there.
package_read_mods :: proc(p: ^Package, mods_root: string) -> string {
	root := strings.trim_right(mods_root, "/")
	croot := strings.clone_to_cstring(root, context.temp_allocator)
	if posix.access(croot, {}) != .OK do return ""
	fd := posix.open(croot, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if fd < 0 do return fmt.tprintf("%s: cannot open the folder", root)
	d := posix.fdopendir(fd)
	if d == nil {
		posix.close(fd)
		return fmt.tprintf("%s: cannot read the folder", root)
	}
	ids := make([dynamic]string, context.temp_allocator)
	for {
		e := posix.readdir(d)
		if e == nil do break
		n := strings.clone(string(cstring(raw_data(e.d_name[:]))), context.temp_allocator)
		if mod_id_ok(n) do append(&ids, n)
	}
	posix.closedir(d)
	slice.sort(ids[:])
	for id in ids {
		// <root>/<id> and <root>/<id>/ui: real folders, never a link (lstat each level)
		dir := fmt.tprintf("%s/%s/ui", root, id)
		st: posix.stat_t
		if posix.lstat(strings.clone_to_cstring(fmt.tprintf("%s/%s", root, id), context.temp_allocator), &st) != .OK || !posix.S_ISDIR(st.st_mode) do continue
		if posix.lstat(strings.clone_to_cstring(dir, context.temp_allocator), &st) != .OK || !posix.S_ISDIR(st.st_mode) do continue
		err := package_read_dir(p, dir, fmt.tprintf("%s/%s", MODS_PREFIX, id), 1, proc(rel: string) -> (string, uiir.Trust) {
			rest := rel[len(MODS_PREFIX) + 1:]
			return rest[:strings.index_byte(rest, '/')], .Mod
		})
		if err != "" do return err
	}
	package_seal(p)
	return ""
}

// Adds an approved mod's UI files: {path under its ui/, source} (the core's mods_running_ui: the
// bytes the user approved), paths "mods/<mod_id>/…" (as package_read_mods), provider mod_id, trust .Mod. The caller says
// which mods are approved and gives their approved bytes (the core's mod policy); this never
// decides it, and never reads a mod's folder itself.
package_add_mod :: proc(p: ^Package, mod_id: string, files: [][2]string) -> string {
	if mod_id == "" || mod_id == BUNDLED_PROVIDER || mod_id == USER_PROVIDER || strings.contains_any(mod_id, "/.\\") do return fmt.tprintf("%s: not a mod id", mod_id)
	for f in files {
		if f[0] == "" || strings.contains(f[0], "..") || strings.has_prefix(f[0], "/") || !strings.has_suffix(f[0], ".lua") do return fmt.tprintf("%s: not a UI file path: %s", mod_id, f[0])
		if err := package_add(p, fmt.tprintf("%s/%s/%s", MODS_PREFIX, mod_id, f[0]), mod_id, .Mod, f[1]); err != "" do return err
	}
	package_seal(p)
	return ""
}

@(private = "file")
mod_id_ok :: proc(id: string) -> bool {
	if id == "" || id[0] == '.' || id == BUNDLED_PROVIDER || id == USER_PROVIDER || id == MODS_PREFIX || len(id) > 64 do return false
	for ch in id do if !(ch >= 'a' && ch <= 'z' || ch >= '0' && ch <= '9' || ch == '-' || ch == '_' || ch == '.') do return false
	return true
}
@(private = "file")
Provider_Of :: #type proc(rel: string) -> (string, uiir.Trust)

@(private = "file")
package_read_tree :: proc(p: ^Package, root, rel: string, depth: int, provider_of: Provider_Of) -> string {
	return package_read_dir(p, root, rel, depth, provider_of)
}

// The .lua files in dir (and its folders, to PACKAGE_DEPTH_MAX), named rel/<name>.
@(private = "file")
package_read_dir :: proc(p: ^Package, dir, rel: string, depth: int, provider_of: Provider_Of) -> string {
	if depth > PACKAGE_DEPTH_MAX do return fmt.tprintf("%s: folders nested too deeply", rel)
	cdir := strings.clone_to_cstring(dir, context.temp_allocator)
	fd := posix.open(cdir, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if fd < 0 do return posix.errno() == .ELOOP ? fmt.tprintf("%s: a link (refused)", dir) : fmt.tprintf("%s: cannot open the folder", dir)
	d := posix.fdopendir(fd)
	if d == nil {
		posix.close(fd)
		return fmt.tprintf("%s: cannot read the folder", dir)
	}
	defer posix.closedir(d)
	names := make([dynamic]string, context.temp_allocator)
	for {
		e := posix.readdir(d)
		if e == nil do break
		n := strings.clone(string(cstring(raw_data(e.d_name[:]))), context.temp_allocator)
		if n == "." || n == ".." || strings.has_prefix(n, ".") do continue
		append(&names, n)
	}
	slice.sort(names[:])
	for n in names {
		cn := strings.clone_to_cstring(n, context.temp_allocator)
		child_rel := rel == "" ? n : fmt.tprintf("%s/%s", rel, n)
		st: posix.stat_t
		if posix.fstatat(fd, cn, &st, {.SYMLINK_NOFOLLOW}) != .OK do return fmt.tprintf("%s: cannot stat", child_rel)
		switch {
		case posix.S_ISDIR(st.st_mode):
			if err := package_read_dir(p, fmt.tprintf("%s/%s", dir, n), child_rel, depth + 1, provider_of); err != "" do return err
		case posix.S_ISLNK(st.st_mode):
			return fmt.tprintf("%s: a link (refused)", child_rel)
		case posix.S_ISREG(st.st_mode) && strings.has_suffix(n, ".lua"):
			body, err := read_file_at(fd, cn, child_rel)
			if err != "" do return err
			provider, trust := provider_of(child_rel)
			if e := package_add(p, child_rel, provider, trust, body); e != "" do return e
		}
	}
	return ""
}

@(private = "file")
read_file_at :: proc(dir_fd: posix.FD, name: cstring, rel: string) -> (body: string, err: string) {
	fd := posix.openat(dir_fd, name, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if fd < 0 do return "", posix.errno() == .ELOOP ? fmt.tprintf("%s: a link (refused)", rel) : fmt.tprintf("%s: cannot open", rel)
	defer posix.close(fd)
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) do return "", fmt.tprintf("%s: not a regular file", rel)
	if st.st_size < 0 || int(st.st_size) > PACKAGE_FILE_MAX do return "", fmt.tprintf("%s: over %d bytes", rel, PACKAGE_FILE_MAX)
	buf := make([]u8, int(st.st_size) + 1, context.temp_allocator)
	got := 0
	for got < len(buf) {
		n := posix.read(fd, &buf[got], uint(len(buf)) - uint(got))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", fmt.tprintf("%s: cannot read", rel)
		}
		if n == 0 do break
		got += int(n)
	}
	if got > int(st.st_size) do return "", fmt.tprintf("%s: changed while it was read", rel)
	return string(buf[:got]), ""
}

// {"files":[{"path","provider","trust","source"}]}: what the core sends the headless host
// (hashes are recomputed here, never taken from the sender).
package_from_json :: proc(p: ^Package, text: string) -> string {
	v, err := jg.parse_string(text, .JSON, true, context.temp_allocator)
	if err != nil do return "the package is not JSON"
	o, ok := v.(json.Object)
	if !ok do return "the package is not an object"
	files, fok := o["files"].(json.Array)
	if !fok do return "the package has no files"
	for f in files {
		fo, isobj := f.(json.Object)
		if !isobj do return "a package file is not an object"
		path, _ := fo["path"].(json.String)
		provider, _ := fo["provider"].(json.String)
		trust_name, _ := fo["trust"].(json.String)
		source, sok := fo["source"].(json.String)
		if path == "" || provider == "" || !sok || strings.contains(string(path), "..") do return "a package file without path, provider or source"
		trust := uiir.Trust.Bundled
		switch string(trust_name) {
		case "", "bundled": trust = .Bundled
		case "user": trust = .User
		case "mod": trust = .Mod
		case: return "a package file with an unknown trust"
		}
		if e := package_add(p, string(path), string(provider), trust, string(source)); e != "" do return e
	}
	package_seal(p)
	return ""
}

package_to_json :: proc(p: ^Package, allocator := context.allocator) -> string {
	b := strings.builder_make(allocator)
	strings.write_string(&b, `{"files":[`)
	for f, i in p.files {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"path":`)
		json_str(&b, f.path)
		strings.write_string(&b, `,"provider":`)
		json_str(&b, f.provider)
		strings.write_string(&b, `,"trust":`)
		json_str(&b, uiir.TRUST_NAMES[f.trust])
		strings.write_string(&b, `,"source":`)
		json_str(&b, f.source)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}")
	return strings.to_string(b)
}
