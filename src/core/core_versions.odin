package core

// Installed cores (docs/plans/background-core.md §7.1, §10.3 M4-E): `deckhand-core-serve install`
// and `check`.
//
//   <data>/core/<version>-<sha12>/Deckhand Core.app   one installed copy per build: <version> is
//                                                    Core.app's (dev for a development build),
//                                                    <sha12> the hash of its two binaries
//   <data>/core/current, <data>/core/previous        symlinks to one of those, switched by rename
//
// core_install_app copies a Core.app there (holder_install's bundle copy: ditto into a temp dir,
// checked against the designated requirement our own signature gives, then its quarantine
// stripped, then renamed into place) and points `current` at it and `previous` at what `current`
// was. It removes nothing: the window or `install` that runs it cannot know what the running
// core's tabs use. The core collects instead, once it has adopted its tabs
// (core_collect_after_adopt): a version is removed when it is neither current nor previous, no
// process names it in its command line (the holder, a core, a Claude tab's status line or a Codex
// tab's hooks), and no running pi tab loads Deckhand's pi integration from its folder (pi sets
// its process title, so `ps` shows just `pi`; each pi tab records its folder: Tab_Reload.origin,
// pi_integration.odin). While a pi tab adopted from a core older than that record runs, or the
// holder did not attach (it may run sessions this core does not know), nothing is collected.
// Installs and the collection take <vdir>/.install.lock (core_install_lock): an install from
// before it makes or reuses its version's folder until current points at it, the collection while
// it reads the links and `ps` and removes; a collection that finds it taken skips, the next core
// start tries again. The holder of an installed core runs in place (holder_install leaves a binary
// under <data>/core/ alone).
//
// A known gap (older than the pi tabs' record, not made wider by it): an Antigravity or Copilot
// tab, and a Claude tab without Deckhand's status line in its --settings (the status line off,
// managed settings, its own --settings file), name their version's folder only in their
// environment (DECKHAND_CLI), which `ps -o args` does not show. Their version can be removed under
// them two updates on: their hooks then find no CLI and do nothing until the tab restarts.
//
// check (core_check_json): what a core is, for the old core of a handover to read before it hands
// over: its version, generation, snapshot formats, holder_rev, holder wire and build.

import "base:runtime"
import "core:c"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:strconv"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"

import cw "../corewire"
import hw "../holderwire"

CORE_VERSIONS_DIR :: "core"
CORE_CURRENT :: "current"
CORE_PREVIOUS :: "previous"
CORE_USE_PREVIOUS :: "use-previous" // the user's Use previous core: the current key it turned from

// <data>/core
core_versions_dir :: proc(data: string) -> string {
	return fmt.tprintf("%s/%s", strings.trim_right(data, "/"), CORE_VERSIONS_DIR)
}

// The sha256 (hex) of a Core.app's two binaries (the holder's and serve's, beside each other in
// dir), the install's key; "" if either is unreadable.
core_pair_sum :: proc(dir: string) -> string {
	hs, herr := fsio_read_bytes(fmt.tprintf("%s/%s", dir, HOLDER_BIN), {max_bytes = 128 << 20, use_fsnap = false})
	ss, serr := fsio_read_bytes(fmt.tprintf("%s/%s", dir, CORE_SERVE_BIN), {max_bytes = 128 << 20, use_fsnap = false})
	if herr != .None || serr != .None do return ""
	both := strings.concatenate({holder_sha256(hs), holder_sha256(ss)}, context.temp_allocator)
	return holder_sha256(transmute([]u8)both)
}

// The build a serve binary is (the hello's and check's `build`): the first 12 of core_pair_sum
// of its dir ("" unknown). Temp.
core_build_of :: proc(serve: string) -> string {
	sum := core_pair_sum(filepath.dir(serve))
	return sum == "" ? "" : sum[:12]
}

// This process's build (a serve core's): read once.
core_build :: proc() -> string {
	@(static) value: string
	@(static) done: bool
	if !done {
		done = true
		if exe := executable_path(); exe != "" do value = strings.clone(core_build_of(exe))
	}
	return value
}

// A Core.app's install dir name: "<version>-<sha12>" (version "dev" when its Info.plist has no
// release version). "" when its binaries are unreadable.
core_key :: proc(app: string) -> string {
	sum := core_pair_sum(fmt.tprintf("%s/Contents/MacOS", app))
	if sum == "" do return ""
	v := plist_value(fmt.tprintf("%s/Contents/Info.plist", app), "CFBundleShortVersionString")
	if _, ok := cw.version_parse(v); !ok do v = "dev"
	return fmt.tprintf("%s-%s", v, sum[:12])
}

// Installs app (a Deckhand Core.app) into <data>/core/<key>/, makes it current (the old current
// becomes previous) and collects what is unused. serve: the installed copy's deckhand-core-serve.
core_install_app :: proc(app, data: string) -> (serve: string, ok: bool, why: string) {
	key := core_key(app)
	if key == "" do return "", false, fmt.tprintf("cannot read %s", app)
	vdir := core_versions_dir(data)
	dir := fmt.tprintf("%s/%s", vdir, key)
	sum := holder_sha256_file(fmt.tprintf("%s/Contents/MacOS/%s", app, HOLDER_BIN))
	lock := core_install_lock(vdir, wait = true) // until current points at it: no collection removes it meanwhile
	defer core_install_unlock(lock)
	p, iok, iwhy := holder_install_bundle(app, dir, sum)
	if !iok do return "", false, iwhy
	delete(p)
	serve = fmt.tprintf("%s/%s/Contents/MacOS/%s", dir, CORE_APP, CORE_SERVE_BIN)
	if got := core_pair_sum(filepath.dir(serve)); len(got) < 12 || got[:12] != key[len(key) - 12:] do return "", false, fmt.tprintf("%s changed while it was copied", app)
	if w := core_make_current(vdir, key); w != "" do return "", false, w
	return strings.clone(serve), true, "" // nothing collected: the core does (core_collect_after_adopt)
}

// current -> key, and previous -> what current was (unless that was key already). "" = done.
core_make_current :: proc(vdir, key: string) -> string {
	old := core_link_read(vdir, CORE_CURRENT)
	if old == key do return ""
	os.remove(fmt.tprintf("%s/%s", vdir, CORE_USE_PREVIOUS)) // another version: Use previous core ends
	if old != "" && !core_link_set(vdir, CORE_PREVIOUS, old) do return fmt.tprintf("cannot point %s/%s at %s", vdir, CORE_PREVIOUS, old)
	if !core_link_set(vdir, CORE_CURRENT, key) do return fmt.tprintf("cannot point %s/%s at %s", vdir, CORE_CURRENT, key)
	return ""
}

// Use previous core (the palette's, or the window's offer when no core comes up): sticky while
// current stays the build the user turned from; making another build current ends it
// (core_make_current). No timer: only the user's choice and an install change it.
core_use_previous_set :: proc(data: string) -> string {
	vdir := core_versions_dir(data)
	cur := core_link_read(vdir, CORE_CURRENT)
	if cur == "" || core_serve_of(data, CORE_PREVIOUS) == "" do return "no previous core is installed"
	if err := os.write_entire_file(fmt.tprintf("%s/%s", vdir, CORE_USE_PREVIOUS), transmute([]u8)cur); err != nil do return fmt.tprintf("cannot write %s/%s", vdir, CORE_USE_PREVIOUS)
	return ""
}

// The serve binary to run while Use previous core holds (the marker names current), else "". Temp.
core_use_previous_serve :: proc(data: string) -> string {
	vdir := core_versions_dir(data)
	cur := core_link_read(vdir, CORE_CURRENT)
	b, err := fsio_read_bytes(fmt.tprintf("%s/%s", vdir, CORE_USE_PREVIOUS), {max_bytes = 64 * 1024, use_fsnap = false})
	if err != .None || cur == "" || strings.trim_space(string(b)) != cur do return ""
	return core_serve_of(data, CORE_PREVIOUS)
}

// The serve binary that <data>/core/<which> (current or previous) points at, "" if none. Temp.
core_serve_of :: proc(data, which: string) -> string {
	vdir := core_versions_dir(data)
	key := core_link_read(vdir, which)
	if key == "" do return ""
	p := fmt.tprintf("%s/%s/%s", vdir, key, core_serve_rel())
	return os.is_file(p) ? p : ""
}

// The serve binary's path inside an install dir: in its Core.app on macOS, alone on Linux
// (launch_linux.odin). Temp.
core_serve_rel :: proc() -> string {
	when ODIN_OS == .Linux do return CORE_SERVE_BIN
	return fmt.tprintf("%s/Contents/MacOS/%s", CORE_APP, CORE_SERVE_BIN)
}

// What <vdir>/<name> points at: a key (one path element), else "".
core_link_read :: proc(vdir, name: string) -> string {
	t, err := os.read_link(fmt.tprintf("%s/%s", vdir, name), context.temp_allocator)
	if err != nil || t == "" || strings.contains_rune(t, '/') || t == "." || t == ".." do return ""
	return t
}

// Points <vdir>/<name> at key: a new link beside it, renamed over it.
@(private = "file")
core_link_set :: proc(vdir, name, key: string) -> bool {
	tmp := fmt.tprintf("%s/.%s.%d.tmp", vdir, name, posix.getpid())
	ctmp := strings.clone_to_cstring(tmp, context.temp_allocator)
	posix.unlink(ctmp)
	if posix.symlink(strings.clone_to_cstring(key, context.temp_allocator), ctmp) != .OK do return false
	if posix.rename(ctmp, strings.clone_to_cstring(fmt.tprintf("%s/%s", vdir, name), context.temp_allocator)) != 0 {
		posix.unlink(ctmp)
		return false
	}
	return true
}

// Every process's command line (this user's and others': ps shows them all), one per line. Temp.
core_in_use :: proc() -> string {
	argv := []string{"/bin/ps", "-axww", "-o", "args="}
	when ODIN_OS == .Linux do argv = {"ps", "-e", "-ww", "-o", "args="} // procps
	out, st := run_group(argv, 10 * time.Second)
	return st == .Ok ? out : "?" // unknown: nothing is collected
}

CORE_INSTALL_LOCK :: ".install.lock" // in <data>/core: dot-named, so core_collect never takes it for a version

// The installs' and the collection's lock on vdir (made 0700 if missing): its fd, -1 when it
// cannot be opened, or (wait false) when another holds it. An install waits for it (a collection
// holds it for a ps and some removals) and goes on unlocked when it cannot be opened: a collection
// cannot open it either then, and skips.
core_install_lock :: proc(vdir: string, wait: bool) -> posix.FD {
	os.make_directory_all(vdir, {.Read_User, .Write_User, .Execute_User})
	p := strings.clone_to_cstring(fmt.tprintf("%s/%s", vdir, CORE_INSTALL_LOCK), context.temp_allocator)
	fd := posix.open(p, {.RDWR, .CREAT, .CLOEXEC, .NOFOLLOW}, {.IRUSR, .IWUSR})
	if fd < 0 do return -1
	for {
		if flock(c.int(fd), wait ? LOCK_EX : LOCK_EX | LOCK_NB) == 0 do return fd
		if wait && posix.errno() == .EINTR do continue
		posix.close(fd)
		return -1
	}
}

// Lets go of core_install_lock's fd (-1: none).
core_install_unlock :: proc(fd: posix.FD) {
	if fd >= 0 do posix.close(fd)
}

// core_collect under core_install_lock, the command lines (in_use) read inside it: false (nothing
// removed) when an install holds it or it cannot be taken.
core_collect_locked :: proc(vdir: string, keep: []u64, in_use: proc() -> string = core_in_use) -> bool {
	fd := core_install_lock(vdir, wait = false)
	if fd < 0 do return false
	defer core_install_unlock(fd)
	core_collect(vdir, in_use(), keep) // it reads current and previous itself, under the lock
	return true
}

// Removes every dir in vdir that current and previous don't point at, that no command line in
// in_use names ("<vdir>/<name>/") and whose build (core_key_build) is not in keep (the versions
// the core's pi tabs load the integration from: core_collect_keep). Nothing when ps failed ("?")
// or unknown (a pi tab whose folder is not known runs). Pure but for the file system
// (core_versions_test.odin).
core_collect :: proc(vdir, in_use: string, keep: []u64 = nil, unknown := false) {
	if in_use == "?" || unknown do return
	real := "" // the command lines may name it by its resolved path
	if r := posix.realpath(strings.clone_to_cstring(vdir, context.temp_allocator), nil); r != nil {
		real = strings.clone(string(r), context.temp_allocator)
		posix.free(r)
	}
	// ...or by the data dir's old name, when that is the flip's link to vdir's (data_dir_move): a
	// process started before the move (a holder, a keeper, a mod host) names <old>/core/<name>/
	via_old := ""
	if filepath.base(vdir) == "core" {
		if old := data_dir_old_link(filepath.dir(vdir)); old != "" do via_old = fmt.tprintf("%s/core", old)
	}
	links := []string{core_link_read(vdir, CORE_CURRENT), core_link_read(vdir, CORE_PREVIOUS)}
	entries, err := os.read_all_directory_by_path(vdir, context.temp_allocator)
	if err != nil do return
	next: for e in entries {
		if e.name == CORE_CURRENT || e.name == CORE_PREVIOUS || strings.has_prefix(e.name, ".") do continue
		for k in links do if k == e.name do continue next
		st: posix.stat_t
		if posix.lstat(strings.clone_to_cstring(e.fullpath, context.temp_allocator), &st) != .OK || !posix.S_ISDIR(st.st_mode) do continue
		if strings.contains(in_use, fmt.tprintf("%s/%s/", vdir, e.name)) do continue
		if real != "" && strings.contains(in_use, fmt.tprintf("%s/%s/", real, e.name)) do continue
		if via_old != "" && strings.contains(in_use, fmt.tprintf("%s/%s/", via_old, e.name)) do continue
		if b, ok := core_key_build(e.name); ok && slice.contains(keep, b) do continue
		log_ln("Deckhand: background core: removing an unused version,", e.fullpath)
		remove_tree(e.fullpath)
	}
}

// The installed versions this core's tabs use (core_collect's keep): the version each running pi
// tab loads the integration from by that version's own folder (Pi_Origin.Version; one through
// core/current needs nothing but current, which is kept anyway). unknown: some pi tab's folder is
// not known (adopted from a core older than the record, kept running unseen with no record, or
// waiting for a session holder that did not attach). Temp.
core_collect_keep :: proc() -> (keep: []u64, unknown: bool) {
	// a holder that did not attach (or was lost) may run pi tabs this core has no record of
	if hc.unreachable || hc.refused_secret || sync.atomic_load(&hc.lost) do unknown = true
	out := make([dynamic]u64, context.temp_allocator)
	add :: proc(out: ^[dynamic]u64, origin: Pi_Origin, build: u64) -> (unknown: bool) {
		#partial switch origin {
		case .Unknown: return true
		case .Version: append(out, build)
		}
		return false
	}
	for &s in state.open_sessions {
		if s.machine != 0 do continue // another machine's tabs are its core's
		for &t in s.tabs {
			if t.held_away != 0 do unknown = true // runs on in a holder that did not attach: not known
			if _, is := t.kind.(Pi_Tab); !is || t.machine != 0 || t.status != .Running do continue
			if add(&out, t.reload.origin, t.reload.build) do unknown = true
		}
	}
	// terminals no tab claimed, kept running unseen: what tokens.json says they were started as
	kept := make([dynamic]u32, context.temp_allocator)
	sync.lock(&hc.mu)
	for id, h in hc.held do if h.kept && !h.eof do append(&kept, id)
	sync.unlock(&hc.mu)
	for id in kept {
		st, ok := socket_tokens_start_of(id)
		if !ok do unknown = true
		else if st.kind == .Pi && add(&out, st.origin, st.build) do unknown = true
	}
	return out[:], unknown
}

// After a core adopted its tabs (coremain/serve.odin): the installed versions nothing uses any more
// are removed (core_collect), on a thread of its own (ps can take seconds; the core's loop goes on).
// Only a core installed under <data>/core/<key>/ does it, never one in test mode.
core_collect_after_adopt :: proc(data: string) {
	if replica_process || autotest_active do return
	vdir := core_versions_dir(data)
	if !core_runs_installed(executable_path(), real_path(vdir)) do return
	keep, unknown := core_collect_keep()
	if unknown {
		log_ln("Deckhand: background core: no old version removed: a pi tab from an older Deckhand (or one not known) may use one; they go once it restarts or closes")
		return
	}
	Job :: struct {
		vdir: string,
		keep: []u64,
	}
	thread.create_and_start_with_poly_data(Job{strings.clone(vdir, runtime.heap_allocator()), slice.clone(keep, runtime.heap_allocator())}, proc(j: Job) {
		defer free_all(context.temp_allocator)
		defer delete(j.vdir, runtime.heap_allocator())
		defer delete(j.keep, runtime.heap_allocator())
		if !core_collect_locked(j.vdir, j.keep) do log_ln("Deckhand: background core: no old version removed: an install is under way")
	}, self_cleanup = true)
}

// Whether exe (a real path) is an installed core's: in <real_vdir>/<version>-<sha12>/ (real_vdir:
// <data>/core's real path). Pure.
core_runs_installed :: proc(exe, real_vdir: string) -> bool {
	if exe == "" || real_vdir == "" || !strings.has_prefix(exe, strings.concatenate({real_vdir, "/"}, context.temp_allocator)) do return false
	rest := exe[len(real_vdir) + 1:]
	slash := strings.index_byte(rest, '/')
	if slash <= 0 do return false
	_, ok := core_key_build(rest[:slash])
	return ok
}

// ---- check ----

Core_Check :: struct {
	version:     string, // "" for a development build
	generation:  i64,
	snapshot:    []string,
	holder_rev:  i64,
	holder_wire: i64,
	build:       string,
}

// `deckhand-core-serve check`'s line: this core's facts.
core_check_json :: proc() -> string {
	c := Core_Check{version = core_version(), generation = cw.GENERATION, snapshot = SNAPSHOT_FORMATS[:], holder_rev = HOLDER_REV, holder_wire = hw.WIRE, build = core_build()}
	b, _ := json.marshal(c, {}, context.temp_allocator)
	return string(b)
}

// Runs `serve check` (an installed core's binary) and reads its line. Temp.
core_check :: proc(serve: string) -> (c: Core_Check, ok: bool, why: string) {
	out, st := run_group({serve, "check"}, 10 * time.Second)
	if st != .Ok do return {}, false, fmt.tprintf("%s check: %v", serve, st)
	line := strings.trim_space(out)
	gen, gok := strconv.parse_i64(json_path(line, "generation"))
	if !gok || gen <= 0 do return {}, false, fmt.tprintf("%s check: not its answer", serve)
	c = {version = json_path(line, "version"), generation = gen, build = json_path(line, "build")}
	c.holder_rev, _ = strconv.parse_i64(json_path(line, "holder_rev"))
	c.holder_wire, _ = strconv.parse_i64(json_path(line, "holder_wire"))
	snaps := make([dynamic]string, context.temp_allocator)
	for f in SNAPSHOT_FORMATS do if strings.contains(json_path(line, "snapshot"), fmt.tprintf("%q", f)) do append(&snaps, f)
	c.snapshot = snaps[:]
	return c, true, ""
}
