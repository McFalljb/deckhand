package core

// The control plane's file snapshot (#635; docs/plans/state-model.md): its gather never waits on
// the disk. A slow open(2) (an antivirus scanner holding it) froze the window for seconds while the
// gather read its few known files on the UI thread.
//
// One thread per process keeps a snapshot of exactly the (operation, path) pairs a gather asked
// for. Every FSNAP_EVERY, or at once when woken, it makes a pass: stat, lstat and realpath again;
// a read or a list again only when its signature (stat, or lstat for an O_NOFOLLOW read) moved. It
// publishes each pass as an immutable snapshot through one locked slot (counted references: a
// gather holds the one it began with until it ends).
//
// The gather's code is unchanged. In a converted part of a supervisor gather (fsnap_part) the
// helpers it calls (path_stat, fs_real_resolve, memory_is_symlink_path, the bounded reads,
// fsnap_list) answer from the snapshot and record what they were asked; anywhere else (commands,
// writes, launches) they call the OS. The operation is in the key: each safety check sees what its
// own system call would return.
//
// Rules:
// - A miss (a pair the snapshot does not hold yet) is never "absent": the gather is incomplete,
//   the supervisor keeps its last result, and the pair is queued for the next pass.
// - No cache is written while the snapshot is read (claude_marked, agy_marked_cached), so a miss
//   never latches; the gather never writes (delegation_load_locked, json_store_write).
// - Credentials: the gather builds a Credential_Snapshot from the snapshot at its end and hands it
//   over when it had no miss. Until it has one the thread reads no file; with it, it refuses a
//   credential by inode and real path before reading a byte, and again on every pass.
// - A command that changed a store pokes the thread (ui_control_plane_bump): the next gather waits
//   for a pass that began after the poke (fsnap_ready); nothing blocks meanwhile.
//
// Tests: fsnap_on is false in unit tests (the gather reads the disk, as before) but for the tests
// that turn it on (fsnap_test.odin).

import "base:runtime"
import "core:mem/virtual"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"

FSNAP_EVERY :: 2 * time.Second
FSNAP_KEEP :: 10 * time.Minute // a pair no gather asked for this long is dropped
FSNAP_READ_MAX :: LEDGER_FILE_CAP // the cap of a converted reader that had none (the ledger's)

Fsnap_Op :: enum u8 {
	Stat, // stat(2): path_stat
	Lstat, // lstat(2): path_lstat
	Real, // fs_real_resolve (realpath of the path or its nearest parent)
	Read, // open(2), fstat, F_GETPATH, read: fsnap_read_disk
	Read_Nofollow, // the same with O_NOFOLLOW
	List, // a folder's entries: fsnap_list
}

// What one open of a path showed (fsnap_read_disk).
Fsnap_Read :: struct {
	errno:   posix.Errno, // open's (.NONE: it opened)
	stat_ok: bool, // fstat answered
	regular: bool,
	links:   int, // fstat's link count
	stamp:   Disk_Stamp, // fstat's
	real:    string, // the open file's real path (F_GETPATH; "" = unknown)
	refused: string, // why its bytes were not read ("" = not refused)
	read_ok: bool, // text is the whole file: regular, size <= max, read without an error
	cut:     bool, // text is the file's first max bytes: it is bigger (read_ok false)
	text:    string,
}

Fsnap_Dirent :: struct {
	name: string,
	type: os.File_Type,
}

// A stat or lstat, as a read's or a list's signature (and path_lstat's answer).
Fsnap_Sig :: struct {
	ok:    bool,
	link:  bool,
	kind:  Path_Kind, // .Other for a link
	stamp: Disk_Stamp,
	ctime: i64, // ns: a rewrite in place that kept the size and mtime (cp -p, touch -r) moves it
}

Fsnap_Entry :: struct {
	asked:       time.Tick, // when a gather last asked for it
	filled:      bool, // a pass answered it (false: a miss)
	parts:       Ui_Cp_Parts, // which control-plane parts asked for this pair
	changed_gen: u64, // snapshot gen when this entry was created or last moved
	sig:         Fsnap_Sig, // Read, Read_Nofollow, List: what the answer was made at
	kind:        Path_Kind, // Stat, Lstat
	link:        bool, // Lstat: a symlink
	stamp:       Disk_Stamp, // Stat, Lstat
	real:        string, // Real
	partial:     bool, // Real: fs_real_resolve's incomplete
	read:        Fsnap_Read, // Read, Read_Nofollow
	list:        []Fsnap_Dirent, // List
	list_ok:     bool,
	cap:         int, // Read, Read_Nofollow: the largest cap a gather asked for (bytes held: at most this)
}

Fsnap_Asked :: struct {
	cap:      int,
	parts:    Ui_Cp_Parts,
	seen_gen: [Ui_Cp_Part]u64, // earliest snapshot gen observed by each part in parts
}

Fsnap_Snap :: struct {
	arena:      virtual.Arena, // every key and answer
	entries:    map[string]Fsnap_Entry, // fsnap_key -> answer
	gen:        u64, // one more than the snapshot before it
	moved:      u64, // the gen of the last snapshot that changed an answer or answered a poke
	poke:       u64, // fsnap.pokes when its pass began: it answers every poke up to this one
	all_poke:   u64, // fsnap.all_pokes when its pass began
	part_poke:  [Ui_Cp_Part]u64, // fsnap.part_pokes when its pass began
	part_moved: [Ui_Cp_Part]u64, // per-part gen when any of that part's entries or pokes moved
	refs:       int, // the slot's, and each gather's that holds it (fsnap.mu)
}

Fsnap_Counts :: struct {
	passes, reads, lists, refused: int, // the thread's
	timed:                         int, // passes begun because FSNAP_EVERY passed, not woken
	misses, incomplete:            int, // the gathers'
}

@(private = "file")
fsnap: struct {
	mu:         sync.Mutex,
	cond:       sync.Cond,
	snap:       ^Fsnap_Snap, // the published one (nil: none yet)
	pokes:      u64,
	all_pokes:  u64, // untargeted fsnap_poke() calls (invalidate every part)
	part_pokes: [Ui_Cp_Part]u64, // per-part pokes (fsnap_poke_parts)
	woken:      bool, // a poke, new pairs or credentials: a pass now
	asked:      map[string]Fsnap_Asked, // heap: the pairs gathers asked for since the last pass, and a read's cap + parts
	creds:      ^Credential_Snapshot, // heap: the latest whole one a gather made, for the next pass
	thread:     ^thread.Thread,
	stop:       bool,
	counts:     Fsnap_Counts,
}

// Gathers read the snapshot (false: the disk, as before). Unit tests turn it on themselves.
fsnap_on := !ODIN_TEST

@(thread_local)
fsnap_cur: ^Fsnap_Snap // the snapshot this thread's gather holds (fsnap_begin)
@(thread_local)
fsnap_reading: bool // this thread's file helpers answer from fsnap_cur (fsnap_scope)
@(thread_local, private = "file")
fsnap_cur_part: Ui_Cp_Parts // control-plane part(s) currently gathering on this thread
@(thread_local, private = "file")
fsnap_asked: map[string]Fsnap_Asked // heap: what this gather asked for (a read: its largest cap + parts)
@(thread_local, private = "file")
fsnap_missed: int // misses in this gather

// ---- the gather's side ----

// Whether a gather may run now: the snapshot answers every poke so far. Starts the thread.
fsnap_ready :: proc() -> bool {
	if !fsnap_on do return true
	sync.guard(&fsnap.mu)
	if fsnap.thread == nil && !fsnap.stop {
		fsnap.thread = thread.create_and_start(fsnap_thread)
	}
	return fsnap.snap != nil && fsnap.snap.poke >= fsnap.pokes
}

// The generation of the last snapshot that changed an answer or answered a poke: the gather's
// parts are read again when it moves (no timer). In a scope: the snapshot the scope reads (what
// the gather's answers came from, never a later one). Without the snapshot (unit tests): the pokes.
fsnap_moved :: proc() -> u64 {
	if fsnap_reading do return fsnap_cur.moved
	sync.guard(&fsnap.mu)
	if !fsnap_on do return fsnap.pokes
	return fsnap.snap == nil ? 0 : fsnap.snap.moved
}

// Per-part snapshot movement generation: advances only when a file read by `part` changed,
// `part` was poked via fsnap_poke_parts, or an untargeted fsnap_poke() ran.
fsnap_part_moved :: proc(part: Ui_Cp_Part) -> u64 {
	if fsnap_reading do return fsnap_cur.part_moved[part]
	sync.guard(&fsnap.mu)
	if !fsnap_on do return fsnap.part_pokes[part]
	return fsnap.snap == nil ? 0 : fsnap.snap.part_moved[part]
}

// Tag every fsnap query made during this scope with `part`, so external edits on disk
// invalidate only the part(s) that actually read that file.
@(deferred_out = fsnap_part_scope_end)
fsnap_part_scope :: proc(part: Ui_Cp_Part) -> Ui_Cp_Parts {
	prev := fsnap_cur_part
	fsnap_cur_part = {part}
	return prev
}

@(private = "file")
fsnap_part_scope_end :: proc(prev: Ui_Cp_Parts) {
	fsnap_cur_part = prev
}

// The frame's scope (ui_window_view, ui_supervisor_views): every file helper on this thread
// answers from the published snapshot until the caller's scope ends. Scopes nest.
@(deferred_none = fsnap_scope_end)
fsnap_scope :: proc() {
	if !fsnap_on do return
	fsnap_depth += 1
	if fsnap_depth > 1 do return
	sync.lock(&fsnap.mu)
	if fsnap.snap != nil {
		fsnap.snap.refs += 1
		fsnap_cur = fsnap.snap
	} else {
		fsnap_cur = &fsnap_empty
	}
	sync.unlock(&fsnap.mu)
	fsnap_reading, fsnap_missed = true, 0
	if fsnap_asked == nil do fsnap_asked = make(map[string]Fsnap_Asked, 256, runtime.heap_allocator())
}

@(thread_local, private = "file")
fsnap_depth: int

@(private = "file")
fsnap_empty: Fsnap_Snap // before the first pass: every pair is a miss

// Misses on this thread in the scope so far: a part read whole when it did not move them.
fsnap_misses :: proc() -> int {return fsnap_missed}

// The scope ends: hands the pairs it asked for to the thread, and the credentials as this snapshot
// has them, when they were read whole and something moved since the last ones.
fsnap_scope_end :: proc() {
	if !fsnap_on do return
	fsnap_depth -= 1
	if fsnap_depth > 0 do return
	assert(fsnap_cur != nil)
	heap := runtime.heap_allocator()
	creds: ^Credential_Snapshot
	moved := fsnap_cur.moved
	if last, ok := fsnap_creds_moved.?; fsnap_missed > 0 || !ok || moved != last {
		before := fsnap_missed
		creds = new(Credential_Snapshot, heap)
		creds^ = credential_snapshot(heap)
		if fsnap_missed == before do fsnap_creds_moved = moved
		else {
			credential_snapshot_free(creds, heap)
			free(creds, heap)
			creds = nil
		}
	}
	missed := fsnap_missed
	when ODIN_TEST do fsnap_last_asked = len(fsnap_asked)
	fsnap_reading, fsnap_missed = false, 0
	cur := fsnap_cur
	fsnap_cur = nil
	sync.lock(&fsnap.mu)
	fsnap.counts.misses += missed
	stale_hit := false
	if fsnap.snap != nil && cur != fsnap.snap {
		for k, m in fsnap_asked {
			if cur_e, ok := fsnap.snap.entries[k]; ok {
				for p in m.parts do if m.seen_gen[p] < cur_e.changed_gen && fsnap.snap.part_moved[p] < cur_e.changed_gen {
					stale_hit = true
					break
				}
			}
			if stale_hit do break
		}
	}
	if fsnap.asked == nil {
		fsnap.asked, fsnap_asked = fsnap_asked, nil
	} else {
		for k, m in fsnap_asked {
			if prev_asked, has := &fsnap.asked[k]; has {
				prev_asked.cap = max(prev_asked.cap, m.cap)
				for p in m.parts {
					if p not_in prev_asked.parts || m.seen_gen[p] < prev_asked.seen_gen[p] {
						prev_asked.seen_gen[p] = m.seen_gen[p]
					}
				}
				prev_asked.parts += m.parts
				delete(k, heap)
			} else do fsnap.asked[k] = m
		}
		clear(&fsnap_asked)
	}
	if creds != nil do fsnap.creds, creds = creds, fsnap.creds
	if missed > 0 || stale_hit {
		fsnap.woken = true // pairs to answer (or a concurrent pass already moved a hit)
		sync.cond_signal(&fsnap.cond)
	}
	sync.unlock(&fsnap.mu)
	if creds != nil {
		credential_snapshot_free(creds, heap)
		free(creds, heap)
	}
	if cur != &fsnap_empty do fsnap_release(cur)
	fsnap_missed = 0
}

@(thread_local, private = "file")
fsnap_creds_moved: Maybe(u64) // the snapshot's moved when this thread last handed credentials

// A gather that missed (fsnap_misses moved): counted, for the tests' "sometimes".
fsnap_note_incomplete :: proc() {
	sync.guard(&fsnap.mu)
	fsnap.counts.incomplete += 1
}

// A command or external write changed files (untargeted): wakes the thread and moves every part.
fsnap_poke :: proc() {
	sync.guard(&fsnap.mu)
	fsnap.pokes += 1
	fsnap.all_pokes += 1
	for p in Ui_Cp_Part do fsnap.part_pokes[p] += 1
	fsnap.woken = true
	sync.cond_signal(&fsnap.cond)
}

// A command changed specific control-plane part(s): gates the next gather on a pass begun after
// now (fsnap_ready) while advancing only those parts' fsnap_part_moved counters.
fsnap_poke_parts :: proc(parts: Ui_Cp_Parts) {
	if parts == {} do return
	sync.guard(&fsnap.mu)
	fsnap.pokes += 1
	for p in parts do fsnap.part_pokes[p] += 1
	fsnap.woken = true
	sync.cond_signal(&fsnap.cond)
}

// The pair's answer (nil: a miss, recorded; the gather is incomplete).
@(private = "file")
fsnap_find :: proc(op: Fsnap_Op, path: string, cap := 0) -> ^Fsnap_Entry {
	assert(fsnap_reading && fsnap_cur != nil)
	key := fsnap_key(op, path, context.temp_allocator)
	cur_gen := fsnap_cur.gen
	if m, has := &fsnap_asked[key]; has {
		m.cap = max(m.cap, cap)
		for p in fsnap_cur_part {
			if p not_in m.parts || cur_gen < m.seen_gen[p] do m.seen_gen[p] = cur_gen
		}
		m.parts += fsnap_cur_part
	} else {
		req := Fsnap_Asked{cap = cap, parts = fsnap_cur_part}
		for p in fsnap_cur_part do req.seen_gen[p] = cur_gen
		fsnap_asked[strings.clone(key, runtime.heap_allocator())] = req
	}
	e, ok := &fsnap_cur.entries[key]
	if !ok || !e.filled || e.cap < cap { // (a read under a smaller cap: read again under this one)
		fsnap_missed += 1
		return nil
	}
	return e
}

fsnap_stat :: proc(path: string) -> (Path_Kind, Disk_Stamp) {
	e := fsnap_find(.Stat, path)
	if e == nil do return .Missing, {}
	return e.kind, e.stamp
}

fsnap_lstat :: proc(path: string) -> (Path_Kind, bool, Disk_Stamp) {
	e := fsnap_find(.Lstat, path)
	if e == nil do return .Missing, false, {}
	return e.kind, e.link, e.stamp
}

fsnap_real :: proc(path: string, allocator: runtime.Allocator, incomplete: ^bool) -> string {
	e := fsnap_find(.Real, path)
	if e == nil do return strings.clone(path, allocator)
	if incomplete != nil && e.partial do incomplete^ = true
	return strings.clone(e.real, allocator)
}

// A read's answer under the caller's cap, its strings in allocator (a miss: an open that failed,
// never a missing file).
fsnap_read :: proc(path: string, nofollow: bool, cap: int, allocator := context.temp_allocator) -> Fsnap_Read {
	e := fsnap_find(nofollow ? .Read_Nofollow : .Read, path, cap)
	if e == nil do return {errno = .EAGAIN}
	r := e.read
	r.real, r.text = strings.clone(r.real, allocator), strings.clone(r.text[:min(len(r.text), cap)], allocator)
	if r.stamp.size > i64(cap) do r.read_ok, r.cut = false, r.regular && r.refused == "" // held under a larger cap: as the disk's under this one
	return r
}

// A folder's entries (name and type only in a gather): the snapshot's in a converted part, the
// disk's anywhere else.
fsnap_list :: proc(path: string, allocator := context.temp_allocator) -> (ents: []os.File_Info, ok: bool) {
	if !fsnap_reading {
		infos, err := os.read_all_directory_by_path(fio(path), allocator)
		return infos, err == nil
	}
	e := fsnap_find(.List, path)
	if e == nil || !e.list_ok do return nil, false
	ents = make([]os.File_Info, len(e.list), allocator)
	base := strings.trim_right(path, "/")
	for d, i in e.list {
		name := strings.clone(d.name, allocator)
		ents[i] = {fullpath = strings.concatenate({base, "/", name}, allocator), name = name, type = d.type}
	}
	return ents, true
}

// ---- reads, for both sides ----

// The whole file at path when it is regular and at most max bytes (nofollow: O_NOFOLLOW), else its
// first max bytes (cut): the snapshot's in a gather (it holds up to the largest max asked; a
// credential refused), the disk's anywhere else. read_ok false and errno .NONE: it opened but was
// not read whole (not regular, bigger: cut, refused).
// live: on the disk, a credential is refused too (fsnap_read_disk).
path_read :: proc(path: string, nofollow: bool, max: int, allocator := context.temp_allocator, live := false) -> Fsnap_Read {
	if !fsnap_reading do return fsnap_read_disk(path, nofollow, max, live = live, allocator = allocator)
	return fsnap_read(path, nofollow, max, allocator)
}

// open(2) (O_NOFOLLOW when nofollow; never blocking), fstat, the real path, and the whole file
// when it is regular and at most max bytes. A credential is refused before a byte is read: by
// creds (the thread), or when live by credential_fd and the antigravity profile guard (the bounded
// native reader). Strings in allocator.
fsnap_read_disk :: proc(path: string, nofollow: bool, max: int, live := false, creds: ^Credential_Snapshot = nil, marks: ^Credential_Mark_Cache = nil, allocator := context.temp_allocator) -> (r: Fsnap_Read) {
	res := fsio_read(path, {
		max_bytes    = max,
		nofollow     = nofollow,
		allow_cut    = true,
		live_cred    = live,
		refuse_agy   = live,
		resolve_real = true,
		creds        = creds,
		marks        = marks,
		use_fsnap    = false,
	}, allocator)
	r.errno = res.stat_ok ? .NONE : res.errno
	r.stat_ok = res.stat_ok
	r.regular = res.regular
	r.links = res.links
	r.stamp = res.stamp
	r.real = res.real
	r.refused = res.refused
	if res.err == .None {
		r.text = res.text
		if res.cut do r.cut = true
		else do r.read_ok = true
	}
	return
}

// Why the thread will not hold this file's bytes ("" = it may): a credential by its inode, or by
// its real path (the path asked for when the kernel gave none).
@(private = "file")
fsnap_refuse :: proc(creds: ^Credential_Snapshot, marks: ^Credential_Mark_Cache, path: string, r: Fsnap_Read) -> string {
	return fsio_cred_refuse_snap(creds, marks, path, r.real, r.regular, r.stamp)
}

// ---- the thread ----

@(private = "file")
fsnap_thread :: proc() {
	for {
		sync.lock(&fsnap.mu)
		for !fsnap.stop && !fsnap.woken {
			if !sync.cond_wait_with_timeout(&fsnap.cond, &fsnap.mu, FSNAP_EVERY) do break
		}
		if !fsnap.stop && !fsnap.woken do fsnap.counts.timed += 1
		stop := fsnap.stop
		sync.unlock(&fsnap.mu)
		if stop do return
		fsnap_pass()
		free_all(context.temp_allocator)
	}
}

// The thread's credentials: the latest whole set a gather handed over (fsnap_end).
@(private = "file")
fsnap_thread_creds: ^Credential_Snapshot

when TEST_HOOKS && ODIN_TEST {
	// Test-only hook invoked inside fsnap_pass right before locking fsnap.mu to publish `next`.
	fsnap_pass_before_publish_hook: proc()

	fsnap_woken_for_test :: proc() -> bool {
		sync.lock(&fsnap.mu)
		defer sync.unlock(&fsnap.mu)
		return fsnap.woken
	}
}

// One pass: every pair kept or asked for, answered again (or kept, when its signature did not
// move), published as the next snapshot.
fsnap_pass :: proc() {
	heap := runtime.heap_allocator()
	sync.lock(&fsnap.mu)
	asked := fsnap.asked
	fsnap.asked = nil
	if fsnap.creds != nil {
		if fsnap_thread_creds != nil {
			credential_snapshot_free(fsnap_thread_creds, heap)
			free(fsnap_thread_creds, heap)
		}
		fsnap_thread_creds, fsnap.creds = fsnap.creds, nil
	}
	poke := fsnap.pokes
	all_poke := fsnap.all_pokes
	part_pokes := fsnap.part_pokes
	fsnap.woken = false
	old := fsnap.snap
	if old != nil do old.refs += 1
	sync.unlock(&fsnap.mu)
	defer {
		for k in asked do delete(k, heap)
		delete(asked)
	}

	next := new(Fsnap_Snap, heap)
	if virtual.arena_init_growing(&next.arena) != nil {
		free(next, heap)
		fsnap_release(old)
		return
	}
	a := virtual.arena_allocator(&next.arena)
	next.entries = make(map[string]Fsnap_Entry, 64, a)
	marks := credential_mark_cache_init(context.temp_allocator)
	now := time.tick_now()
	next_gen := (old == nil ? 0 : old.gen) + 1
	changed := false
	moved_parts: Ui_Cp_Parts
	counts: Fsnap_Counts
	if old != nil do for key, &prev in old.entries {
		req, was_asked := asked[key]
		asked_at := was_asked ? now : prev.asked
		if time.tick_diff(asked_at, now) > FSNAP_KEEP {
			changed = true
			moved_parts += prev.parts
			continue
		}
		e, moved := fsnap_answer(key, &prev, max(prev.cap, req.cap), &marks, &counts, a)
		e.asked = asked_at
		e.parts = prev.parts + req.parts
		e.changed_gen = moved ? next_gen : prev.changed_gen
		next.entries[strings.clone(key, a)] = e
		if moved {
			changed = true
			moved_parts += e.parts
		} else if was_asked {
			for p in req.parts {
				if req.seen_gen[p] < prev.changed_gen && old.part_moved[p] < prev.changed_gen {
					changed = true
					moved_parts += {p}
				}
			}
		}
	}
	for key, req in asked do if old == nil || key not_in old.entries {
		e, _ := fsnap_answer(key, nil, req.cap, &marks, &counts, a)
		e.asked = now
		e.parts = req.parts
		e.changed_gen = next_gen
		next.entries[strings.clone(key, a)] = e
		changed = true
		moved_parts += e.parts
	}
	when TEST_HOOKS do if why := fsnap_snap_check(next); why != "" do panic(why)
	when TEST_HOOKS && ODIN_TEST {
		if h := fsnap_pass_before_publish_hook; h != nil do h()
	}

	sync.lock(&fsnap.mu)
	prev := fsnap.snap
	next.gen, next.poke, next.refs = (prev == nil ? 0 : prev.gen) + 1, poke, 1
	assert(next.gen == next_gen, "fsnap_pass snapshots are published serially")
	next.all_poke, next.part_poke = all_poke, part_pokes
	answered := prev == nil || poke > prev.poke
	all_answered := prev == nil || all_poke > prev.all_poke
	next.moved = changed || answered ? next.gen : prev.moved
	for p in Ui_Cp_Part {
		part_changed := all_answered || part_pokes[p] > prev.part_poke[p] || (p in moved_parts)
		next.part_moved[p] = part_changed ? next.gen : prev.part_moved[p]
	}
	assert(prev == nil || next.poke >= prev.poke, "a snapshot answers no fewer pokes than the one before")
	fsnap.snap = next
	if changed && len(fsnap.asked) > 0 {
		for k, req in fsnap.asked {
			if e, ok := next.entries[k]; ok {
				for p in req.parts do if req.seen_gen[p] < e.changed_gen && next.part_moved[p] < e.changed_gen {
					fsnap.woken = true
					break
				}
			}
			if fsnap.woken do break
		}
	}
	fsnap.counts.passes += 1
	fsnap.counts.reads += counts.reads
	fsnap.counts.lists += counts.lists
	fsnap.counts.refused += counts.refused
	sync.unlock(&fsnap.mu)
	fsnap_release(prev)
	fsnap_release(old)
	// the main thread checks again (ui_cp_snapshot_due) only when there is something new
	if (changed || answered) && platform.wake != nil do platform.wake()
}

// One pair's answer now (prev: the last one, kept when its signature did not move). moved: it
// differs from prev.
@(private = "file")
fsnap_answer :: proc(key: string, prev: ^Fsnap_Entry, cap: int, marks: ^Credential_Mark_Cache, counts: ^Fsnap_Counts, a: runtime.Allocator) -> (e: Fsnap_Entry, moved: bool) {
	op, path := Fsnap_Op(key[0]), key[1:]
	creds := fsnap_thread_creds
	switch op {
	case .Stat:
		e.kind, e.stamp = path_stat(path)
		e.filled = true
		moved = prev == nil || !prev.filled || prev.kind != e.kind || prev.stamp != e.stamp
	case .Lstat:
		sig := fsnap_sig(path, follow = false)
		e.kind, e.link, e.stamp, e.filled = sig.kind, sig.link, sig.stamp, true
		moved = prev == nil || !prev.filled || prev.kind != e.kind || prev.link != e.link || prev.stamp != e.stamp
	case .Real:
		e.real = fs_real_resolve(path, a, &e.partial)
		e.filled = true
		moved = prev == nil || !prev.filled || prev.real != e.real || prev.partial != e.partial
	case .Read, .Read_Nofollow:
		if creds == nil do return // no file is read before the thread can refuse credentials
		e.sig, e.cap = fsnap_sig(path, follow = op == .Read), cap
		if prev != nil && prev.filled && prev.sig == e.sig && prev.cap >= cap {
			e.read = prev.read
			e.read.real = strings.clone(prev.read.real, a)
			// the credentials may have moved since it was read: refused now, its bytes go
			if why := fsnap_refuse(creds, marks, path, e.read); why != "" && e.read.refused == "" {
				e.read.refused, e.read.text, e.read.read_ok = why, "", false
				moved = true
			} else {
				e.read.text = strings.clone(prev.read.text, a)
			}
		} else {
			e.read = fsnap_read_disk(path, op == .Read_Nofollow, cap, creds = creds, marks = marks, allocator = a)
			counts.reads += 1
			if e.read.refused != "" do counts.refused += 1
			moved = true
		}
		e.filled = true
	case .List:
		e.sig = fsnap_sig(path, follow = true)
		if prev != nil && prev.filled && prev.sig == e.sig {
			e.list_ok = prev.list_ok
			e.list = make([]Fsnap_Dirent, len(prev.list), a)
			for d, i in prev.list do e.list[i] = {strings.clone(d.name, a), d.type}
		} else {
			infos, err := os.read_all_directory_by_path(fio(path), context.temp_allocator)
			e.list_ok = err == nil
			e.list = make([]Fsnap_Dirent, len(infos), a)
			for x, i in infos do e.list[i] = {strings.clone(x.name, a), x.type}
			counts.lists += 1
			moved = true
		}
		e.filled = true
	}
	return
}

@(private = "file")
fsnap_sig :: proc(path: string, follow: bool) -> (sig: Fsnap_Sig) {
	sb: posix.stat_t
	cpath := fio_c(strings.clone_to_cstring(path, context.temp_allocator))
	if (follow ? posix.stat(cpath, &sb) : posix.lstat(cpath, &sb)) != .OK do return
	return {true, posix.S_ISLNK(sb.st_mode), kind_of_stat(&sb), stamp_of_stat(&sb), i64(sb.st_ctim.tv_sec) * 1e9 + i64(sb.st_ctim.tv_nsec)}
}

@(private = "file")
fsnap_key :: proc(op: Fsnap_Op, path: string, allocator: runtime.Allocator) -> string {
	b := [1]u8{u8(op)}
	return strings.concatenate({string(b[:]), path}, allocator)
}

@(private = "file")
fsnap_release :: proc(s: ^Fsnap_Snap) {
	if s == nil do return
	sync.lock(&fsnap.mu)
	s.refs -= 1
	last := s.refs == 0
	sync.unlock(&fsnap.mu)
	if last {
		virtual.arena_destroy(&s.arena)
		free(s, runtime.heap_allocator())
	}
}

// ---- checks ----

// What is wrong with a snapshot ("" = sound): every key an operation and a path; no answer of a
// credential holds bytes; a read's bytes are no more than its fstat's size and only when read
// whole; a miss holds no answer.
fsnap_snap_check :: proc(s: ^Fsnap_Snap) -> string {
	for key, e in s.entries {
		if len(key) < 2 || key[0] > u8(max(Fsnap_Op)) do return "fsnap: a key without an operation and a path"
		if !e.filled {
			if e.read.text != "" || len(e.list) > 0 || e.real != "" do return "fsnap: a miss holds an answer"
			continue
		}
		r := e.read
		if r.refused != "" && (r.text != "" || r.read_ok) do return "fsnap: a credential's bytes in the snapshot"
		if r.text != "" && (!r.read_ok && !r.cut || i64(len(r.text)) > r.stamp.size) do return "fsnap: a read's bytes past its size"
		if r.read_ok && r.cut do return "fsnap: a read both whole and cut"
		if len(r.text) > e.cap do return "fsnap: a read past its cap"
	}
	return ""
}

// The published snapshot's soundness, its generation and the pokes it answers against the slot's.
fsnap_check :: proc() -> string {
	sync.guard(&fsnap.mu)
	s := fsnap.snap
	if s == nil do return ""
	if s.refs < 1 do return "fsnap: the published snapshot has no reference"
	if s.poke > fsnap.pokes do return "fsnap: a snapshot answers a poke not made"
	if s.all_poke > fsnap.all_pokes do return "fsnap: a snapshot answers an untargeted poke not made"
	for p in Ui_Cp_Part {
		if s.part_poke[p] > fsnap.part_pokes[p] do return "fsnap: a snapshot answers a part poke not made"
		if s.part_moved[p] > s.gen do return "fsnap: a part's moved generation is past the snapshot's"
	}
	for _, e in s.entries {
		if e.changed_gen > s.gen do return "fsnap: an entry's changed generation is past the snapshot's"
	}
	return fsnap_snap_check(s)
}

fsnap_counts :: proc() -> Fsnap_Counts {
	sync.guard(&fsnap.mu)
	return fsnap.counts
}

when ODIN_TEST {
	// The thread stopped, the snapshot and every count gone; fsnap_on as before the test.
	fsnap_reset :: proc() {
		sync.lock(&fsnap.mu)
		fsnap.stop = true
		sync.cond_signal(&fsnap.cond)
		th := fsnap.thread
		sync.unlock(&fsnap.mu)
		if th != nil {
			thread.join(th)
			thread.destroy(th)
		}
		heap := runtime.heap_allocator()
		for k in fsnap.asked do delete(k, heap)
		delete(fsnap.asked)
		for c in ([2]^Credential_Snapshot{fsnap.creds, fsnap_thread_creds}) do if c != nil {
			credential_snapshot_free(c, heap)
			free(c, heap)
		}
		fsnap_thread_creds = nil
		fsnap_release(fsnap.snap)
		fsnap = {}
		fsnap_creds_moved = nil
		fsnap_last_asked = 0
		library_store_reset()
	}

	@(thread_local, private = "file")
	fsnap_last_asked: int

	// How many distinct (op, path) pairs the most recent fsnap_scope on this thread queried.
	fsnap_last_asked_count :: proc() -> int {
		return fsnap_last_asked
	}

	// Wakes the thread for a pass now, as a miss does (no poke: no part moves, no gather is gated),
	// so a test's wait for the next pass need not sit out FSNAP_EVERY.
	fsnap_wake :: proc() {
		sync.guard(&fsnap.mu)
		fsnap.woken = true
		sync.cond_signal(&fsnap.cond)
	}

	// Waits until a snapshot newer than gen is out (false after ~10 s).
	fsnap_wait :: proc(gen: u64) -> bool {
		for start := time.tick_now(); time.tick_since(start) < 10 * time.Second; {
			if fsnap_gen() > gen do return true
			time.sleep(time.Millisecond)
		}
		return false
	}

	fsnap_gen :: proc() -> u64 {
		sync.guard(&fsnap.mu)
		return fsnap.snap == nil ? 0 : fsnap.snap.gen
	}

	// Each entry of the published snapshot (key without its operation, entry), for a test's look.
	fsnap_entries :: proc() -> []Fsnap_Entry_View {
		out := make([dynamic]Fsnap_Entry_View, context.temp_allocator)
		sync.guard(&fsnap.mu)
		if fsnap.snap != nil do for k, e in fsnap.snap.entries do append(&out, Fsnap_Entry_View{Fsnap_Op(k[0]), strings.clone(k[1:], context.temp_allocator), e.filled, e.read.refused, strings.clone(e.read.text, context.temp_allocator)})
		return out[:]
	}

	Fsnap_Entry_View :: struct {
		op:      Fsnap_Op,
		path:    string,
		filled:  bool,
		refused: string,
		text:    string,
	}
}
