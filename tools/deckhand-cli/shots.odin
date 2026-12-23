package deckhand_cli

// A screenshot's PNG, checked rather than trusted: after
// resolving symlinks it must be directly in realpath(DECKHAND_SHOTS_DIR), named `<tab>-<n>.png`, a
// regular file (opened without following a link) of at most SHOT_MAX bytes starting with the PNG
// signature. Only then is its path printed for Claude to Read.

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"

SHOT_MAX :: 8 << 20

real_path :: proc(p: string) -> (string, bool) {
	if p == "" do return "", false
	r := posix.realpath(strings.clone_to_cstring(p), nil)
	if r == nil do return "", false
	s := strings.clone(string(r))
	posix.free(rawptr(r))
	return s, true
}

shot_name_ok :: proc(tab: i64, base: string) -> bool {
	prefix := fmt.aprintf("%d-", tab)
	if !strings.has_prefix(base, prefix) || !strings.has_suffix(base, ".png") do return false
	digits := base[len(prefix):len(base) - 4]
	if len(digits) == 0 do return false
	for c in transmute([]u8)digits do if c < '0' || c > '9' do return false
	return true
}

// The checked real path, or why not.
shot_check :: proc(tab: i64, file, shots_dir: string) -> (path: string, why: string) {
	no := "not a Deckhand screenshot of this tab"
	if shots_dir == "" do return "", "DECKHAND_SHOTS_DIR is not set"
	if !strings.has_prefix(file, "/") do return "", no
	real, ok := real_path(file)
	if !ok do return "", "the file could not be read"
	want, wok := real_path(shots_dir)
	if !wok do return "", no
	if filepath.dir(real) != want || !shot_name_ok(tab, filepath.base(real)) do return "", no
	fd := posix.open(strings.clone_to_cstring(real), {.NOFOLLOW})
	if fd < 0 do return "", "the file could not be read"
	defer posix.close(fd)
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) do return "", no
	if st.st_size > SHOT_MAX do return "", "over 8 MB; ask for a smaller --rect"
	magic: [8]u8
	n := posix.read(fd, raw_data(magic[:]), 8)
	PNG :: [8]u8{0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a}
	if n != 8 || magic != PNG do return "", "not a PNG"
	return real, ""
}

// `deckhand shot [--attach] [OUT.png]`: a picture of the window, which the window's own binary
// (window/, GPUI) draws offscreen. It takes this process's place, so its output and exit status are
// the command's.
run_shot :: proc(c: ^Ctx, args: []string) -> int {
	exe, _ := os.get_executable_path(context.allocator)
	bin := window_bin(exe)
	if bin == "" {
		println_out(c, local_error("shot", "the GPUI window is not built: cargo build --manifest-path window/Cargo.toml"))
		return 1
	}
	argv := make([dynamic]cstring)
	append(&argv, strings.clone_to_cstring(bin), "shot")
	for a in args do append(&argv, strings.clone_to_cstring(a))
	append(&argv, nil)
	posix.execv(argv[0], raw_data(argv[:]))
	println_out(c, local_error("shot", fmt.aprintf("%s did not start: %s", bin, posix.strerror(posix.errno()))))
	return 1
}

// The GPUI window's binary for the CLI at `exe`, "" when there is none: in the app the CLI is in, itself
// or in the Deckhand Core.app of its Helpers (deckhand-window, or the app's Deckhand when that is the
// window), or else a checkout's own build. Never the CLI itself, which a disk that ignores case has as
// Deckhand too; nor one that only happens to be where the app would have it.
window_bin :: proc(exe: string) -> string {
	real, ok := real_path(exe)
	if !ok do return ""
	dir := filepath.dir(real)
	bundled :: proc(places: ^[dynamic]string, contents: string) {
		for name in ([]string{"deckhand-window", "Deckhand"}) do append(places, strings.concatenate({contents, "/MacOS/", name}))
	}
	places := make([dynamic]string)
	if contents := bundle_contents(dir); contents != "" {
		bundled(&places, contents)
		helpers := filepath.dir(filepath.dir(contents))
		if outer := filepath.dir(helpers); filepath.base(helpers) == "Helpers" && is_bundle(outer) {
			bundled(&places, outer)
		}
	} else {
		for build in ([]string{"release", "debug"}) do append(&places, strings.concatenate({dir, "/../window/target/", build, "/deckhand"}))
	}
	for path in places do if posix.access(strings.clone_to_cstring(path), {.X_OK}) == .OK && !same_file(path, real) do return path
	return ""
}

same_file :: proc(a, b: string) -> bool {
	sa, sb: posix.stat_t
	if posix.stat(strings.clone_to_cstring(a), &sa) != .OK || posix.stat(strings.clone_to_cstring(b), &sb) != .OK do return false
	return sa.st_dev == sb.st_dev && sa.st_ino == sb.st_ino
}

// The Contents of the app whose MacOS folder `dir` is, "" when it is none's.
bundle_contents :: proc(dir: string) -> string {
	contents := filepath.dir(dir)
	return contents if filepath.base(dir) == "MacOS" && is_bundle(contents) else ""
}

is_bundle :: proc(contents: string) -> bool {
	return filepath.base(contents) == "Contents" && strings.has_suffix(filepath.dir(contents), ".app") && os.is_file(strings.concatenate({contents, "/Info.plist"}))
}
