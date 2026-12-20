package core

// Mtime-cached typed memory snapshot & `memory_list` command for Atlas v2.2 "What Atlas knows".
//
// Caches parsed typed entries across the 6 active memory files under <notes_root>/memory/:
//   - memory/USER.md              (tier="loaded", target="user",   cap 1,500 chars)
//   - memory/MEMORY.md            (tier="loaded", target="memory", cap 4,000 chars)
//   - memory/recall/fact.md       (tier="recall", target="recall")
//   - memory/recall/preference.md (tier="recall", target="recall")
//   - memory/recall/lesson.md     (tier="recall", target="recall")
//   - memory/recall/project.md    (tier="recall", target="recall")
//
// Concurrency & memory safety:
//   - Protected by `memory_snapshot_mu`.
//   - Each of the 6 file slots owns its own `virtual.Arena`, freed cleanly on slot reload so
//     refreshing never leaks heap memory and write-through updates to one file never re-parse
//     the other 5 files.
//   - All strings returned to callers are cloned into the caller's allocator (or serialized to JSON
//     while holding the lock), never borrowing snapshot arena memory across unlock.
//   - Out-of-band edits are detected via throttled `lstat` checks (every 2 s, comparing exists,
//     mtime_sec, mtime_nsec, size, and inode).
//   - NEVER exposes raw absolute paths in `memory_list` responses — only relative `memory/...` paths.

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import "core:unicode/utf8"

// ---- commands ----

Memory_List :: struct {
	tier:  string `cmd:"omit"`,         // "", "loaded", "recall"
	kind:  string `cmd:"omit"`,         // "", "user", "memory", "fact", "preference", "lesson", "project"
	after: string `cmd:"omit"`,         // optional cursor (entry id)
	limit: int    `cmd:"omit,nonneg"`,   // default 50, max 100
}

// ---- constants & types ----

MEMORY_SNAPSHOT_SLOTS :: 6
MEMORY_SNAPSHOT_RECHECK_INTERVAL :: 2 * time.Second
MEMORY_SNAPSHOT_INLINE_RELOAD_MAX :: 64 * 1024
MEMORY_LIST_DEFAULT_LIMIT :: 50
MEMORY_LIST_MAX_LIMIT :: 100
MEMORY_LIST_MAX_JSON_BYTES :: 64 * 1024
MEMORY_PREVIEW_MAX_BYTES :: 240

@(private = "file")
Memory_Slot_Def :: struct {
	rel_in_mem: string, // e.g. "USER.md", "recall/fact.md"
	rel_file:   string, // e.g. "memory/USER.md", "memory/recall/fact.md" (never absolute)
	tier:       string, // "loaded" | "recall"
	target:     string, // "user" | "memory" | "recall"
}

@(private = "file")
MEMORY_SLOT_DEFS := [MEMORY_SNAPSHOT_SLOTS]Memory_Slot_Def{
	{rel_in_mem = "USER.md",               rel_file = "memory/USER.md",               tier = "loaded", target = "user"},
	{rel_in_mem = "MEMORY.md",             rel_file = "memory/MEMORY.md",             tier = "loaded", target = "memory"},
	{rel_in_mem = "recall/fact.md",        rel_file = "memory/recall/fact.md",        tier = "recall", target = "recall"},
	{rel_in_mem = "recall/preference.md",  rel_file = "memory/recall/preference.md",  tier = "recall", target = "recall"},
	{rel_in_mem = "recall/lesson.md",      rel_file = "memory/recall/lesson.md",      tier = "recall", target = "recall"},
	{rel_in_mem = "recall/project.md",     rel_file = "memory/recall/project.md",     tier = "recall", target = "recall"},
}

Memory_Snapshot_Entry :: struct {
	id:         string,
	version:    int,
	tier:       string, // "loaded" | "recall"
	target:     string, // "user" | "memory" | "recall"
	file:       string, // relative only: "memory/USER.md", etc.
	line:       int,    // 1-based line number in file
	kind:       string, // "fact" | "preference" | "lesson" | "project"
	source:     string, // src: provenance
	project:    string,
	refs:       []string,
	locked:     bool,
	archived:   bool,
	date:       string, // YYYY-MM-DD (UTC, from file mtime)
	preview:    string, // redacted preview <= 240 bytes
	text:       string, // redacted full text <= MEMORY_ENTRY_TEXT_MAX bytes
	line_chars: int,    // exact L0 budget rune contribution of that line (+ '\n', excluding refs:...)
}

Memory_Capacities :: struct {
	user_used:   int,
	user_cap:    int,
	memory_used: int,
	memory_cap:  int,
}

@(private = "file")
Memory_File_Sig :: struct {
	exists:     bool,
	mtime_sec:  i64,
	mtime_nsec: i64,
	size:       i64,
	ino:        u64,
}

@(private = "file")
Memory_Snapshot_Slot :: struct {
	arena:      virtual.Arena,
	arena_init: bool,
	sig:        Memory_File_Sig,
	chars:      int,
	entries:    [dynamic]Memory_Snapshot_Entry,
}

@(private = "file")
Memory_Snapshot_Cache :: struct {
	valid:           bool,
	meta_arena:      virtual.Arena,
	meta_arena_init: bool,
	mem_dir:         string,
	last_check:      time.Tick,
	slots:           [MEMORY_SNAPSHOT_SLOTS]Memory_Snapshot_Slot,
}

@(private = "file")
memory_snapshot_mu: sync.Mutex
@(private = "file")
memory_snapshot: Memory_Snapshot_Cache
@(private = "file")
memory_snapshot_disk_reads: int // test-observable counter of disk file reads

// ---- test helpers ----

@(private = "package")
memory_snapshot_disk_reads_for_test :: proc() -> int {
	sync.lock(&memory_snapshot_mu)
	defer sync.unlock(&memory_snapshot_mu)
	return memory_snapshot_disk_reads
}

@(private = "package")
memory_snapshot_reset_for_test :: proc() {
	sync.lock(&memory_snapshot_mu)
	defer sync.unlock(&memory_snapshot_mu)
	memory_snapshot.valid = false
	memory_snapshot.last_check = {}
	memory_snapshot_disk_reads = 0
}

@(private = "package")
memory_snapshot_expire_recheck_for_test :: proc() {
	sync.lock(&memory_snapshot_mu)
	defer sync.unlock(&memory_snapshot_mu)
	memory_snapshot.last_check = {}
}

// ---- invalidation & stat helpers ----

@(private = "package")
memory_snapshot_invalidate :: proc() {
	sync.lock(&memory_snapshot_mu)
	defer sync.unlock(&memory_snapshot_mu)
	memory_snapshot.valid = false
	memory_snapshot.last_check = {}
}

@(private = "file")
memory_slot_index_for_rel :: proc(rel_in_mem: string) -> int {
	for def, i in MEMORY_SLOT_DEFS {
		if def.rel_in_mem == rel_in_mem do return i
	}
	return -1
}

// lstat of a store file for mtime-validated caches: whether it exists, whether it is a symlink
// (refused by the stores' readers), and its mtime and size.
@(private = "package")
file_stat_sig :: proc(path: string) -> (exists, is_symlink: bool, mtime_sec, mtime_nsec, size: i64) {
	if path == "" do return false, false, 0, 0, 0
	kind, link, st := path_lstat(path)
	if kind == .Missing do return false, false, 0, 0, 0
	return true, link, st.mtime / 1e9, st.mtime % 1e9, st.size
}

@(private = "file")
memory_file_stat_sig :: proc(path: string) -> Memory_File_Sig {
	if path == "" do return {}
	kind, _, st := path_lstat(path)
	if kind != .File do return {}
	return Memory_File_Sig{exists = true, mtime_sec = st.mtime / 1e9, mtime_nsec = st.mtime % 1e9, size = st.size, ino = st.inode}
}

@(private = "file")
memory_sig_equal :: proc(a, b: Memory_File_Sig) -> bool {
	if a.exists != b.exists do return false
	if !a.exists do return true
	return a.mtime_sec == b.mtime_sec && a.mtime_nsec == b.mtime_nsec && a.size == b.size && a.ino == b.ino
}

@(private = "file")
memory_date_from_mtime :: proc(mtime_sec: i64, alloc: runtime.Allocator) -> string {
	if mtime_sec <= 0 do return ""
	y, m, d := time.date(time.unix(mtime_sec, 0))
	return fmt.aprintf("%04d-%02d-%02d", y, int(m), d, allocator = alloc)
}

@(private = "file")
memory_snapshot_resolve_dir :: proc() -> (dir: string, exists: bool) {
	raw_dir := memory_store_dir(context.temp_allocator)
	if raw_dir == "" || memory_is_symlink_path(raw_dir) do return "", false
	if path_kind(raw_dir) != .Dir do return raw_dir, false
	real := fs_real(raw_dir)
	if real == "" do return raw_dir, false
	return strings.trim_right(real, "/"), true
}

@(private = "file")
memory_slot_reset_arena :: proc(slot: ^Memory_Snapshot_Slot) -> runtime.Allocator {
	if !slot.arena_init {
		_ = virtual.arena_init_growing(&slot.arena)
		slot.arena_init = true
	} else {
		virtual.arena_free_all(&slot.arena)
	}
	return virtual.arena_allocator(&slot.arena)
}

@(private = "file")
memory_snapshot_parse_slot :: proc(slot: ^Memory_Snapshot_Slot, slot_idx: int, raw: string, sig: Memory_File_Sig) {
	ca := memory_slot_reset_arena(slot)
	def := MEMORY_SLOT_DEFS[slot_idx]
	slot.sig = sig
	slot.chars = def.tier == "loaded" ? memory_budget_runes(raw, memory_ref_overhead_for_target(def.target)) : utf8.rune_count_in_string(raw)
	slot.entries = make([dynamic]Memory_Snapshot_Entry, 0, 16, ca)
	if raw == "" do return

	date_s := memory_date_from_mtime(sig.mtime_sec, ca)
	ref_cap := memory_refs_cap_for_tier(def.tier)

	// Fast single-pass line scan without allocating a full []string slice for all lines.
	pos := 0
	line_no := 0
	n := len(raw)
	for pos < n {
		line_no += 1
		end := pos
		for end < n && raw[end] != '\n' {
			end += 1
		}
		line := raw[pos:end]
		if len(line) > 0 && line[len(line) - 1] == '\r' {
			line = line[:len(line) - 1]
		}
		pos = end < n ? end + 1 : n

		if len(line) < 10 do continue
		e, ok := memory_parse_entry_line(line, ref_cap)
		if !ok do continue

		redacted := memory_redact(e.text)
		full_txt := cut_utf8(redacted, MEMORY_ENTRY_TEXT_MAX)
		prev_txt := cut_utf8(full_txt, MEMORY_PREVIEW_MAX_BYTES)
		next_v := e
		next_v.version += 1
		next_v.refs = nil // refs:... metadata incurs zero L0 budget tax
		formatted_next := memory_format_entry(next_v, context.temp_allocator)
		line_chars := utf8.rune_count_in_string(formatted_next) + 1 // exact L0 budget line at v+1 + '\n' contribution

		refs_copy: []string
		if len(e.refs) > 0 {
			rc := make([]string, len(e.refs), ca)
			for r, ri in e.refs {
				rc[ri] = strings.clone(r, ca)
			}
			refs_copy = rc
		}

		append(&slot.entries, Memory_Snapshot_Entry{
			id         = strings.clone(e.id, ca),
			version    = e.version,
			tier       = def.tier,
			target     = def.target,
			file       = def.rel_file,
			line       = line_no,
			kind       = strings.clone(e.kind, ca),
			source     = strings.clone(e.source, ca),
			project    = strings.clone(e.project, ca),
			refs       = refs_copy,
			locked     = e.locked,
			archived   = false,
			date       = date_s,
			preview    = strings.clone(prev_txt, ca),
			text       = strings.clone(full_txt, ca),
			line_chars = line_chars,
		})
	}
}

@(private = "file")
memory_snapshot_load_slot_disk :: proc(mem_dir: string, slot_idx: int) {
	def := MEMORY_SLOT_DEFS[slot_idx]
	slot := &memory_snapshot.slots[slot_idx]
	abs_path := fmt.tprintf("%s/%s", mem_dir, def.rel_in_mem)
	// Stat BEFORE reading so concurrent edits never cache stale bytes under a newer signature.
	sig := memory_file_stat_sig(abs_path)
	if !sig.exists {
		memory_snapshot_parse_slot(slot, slot_idx, "", {})
		return
	}
	memory_snapshot_disk_reads += 1
	raw, exists, rerr := memory_read_text_nofollow(abs_path, context.temp_allocator)
	if rerr != "" || !exists {
		memory_snapshot_parse_slot(slot, slot_idx, "", {})
		return
	}
	memory_snapshot_parse_slot(slot, slot_idx, raw, sig)
}

@(private = "file")
memory_snapshot_ensure_fresh_locked :: proc() {
	defer if fsnap_misses() > 0 do memory_snapshot.valid, memory_snapshot.last_check = false, {} // a gather's miss is never kept (fsnap.odin)
	defer if fsnap_reading do memory_snapshot.last_check = {} // the file snapshot's stats: never a live command's throttle
	mem_dir, dir_exists := memory_snapshot_resolve_dir()

	if memory_snapshot.valid && memory_snapshot.mem_dir == mem_dir {
		// Warm fast path within recheck throttle window: 0 syscalls, 0 disk reads. A gather never:
		// its stats are the file snapshot's (free), and a change it is gathered for must show.
		if !fsnap_reading && memory_snapshot.last_check != {} && time.tick_since(memory_snapshot.last_check) < MEMORY_SNAPSHOT_RECHECK_INTERVAL {
			return
		}
		if !dir_exists {
			// Directory does not exist; ensure all slots are empty.
			for i in 0 ..< MEMORY_SNAPSHOT_SLOTS {
				if memory_snapshot.slots[i].sig.exists {
					memory_snapshot_parse_slot(&memory_snapshot.slots[i], i, "", {})
				}
			}
			memory_snapshot.last_check = time.tick_now()
			return
		}
		// Throttled stat check across the 6 files; reload only slots whose (exists, mtime, size, ino) changed.
		for i in 0 ..< MEMORY_SNAPSHOT_SLOTS {
			abs_path := fmt.tprintf("%s/%s", mem_dir, MEMORY_SLOT_DEFS[i].rel_in_mem)
			cur_sig := memory_file_stat_sig(abs_path)
			if !memory_sig_equal(cur_sig, memory_snapshot.slots[i].sig) {
				if cur_sig.exists && cur_sig.size <= MEMORY_SNAPSHOT_INLINE_RELOAD_MAX {
					memory_snapshot_load_slot_disk(mem_dir, i)
				} else {
					memory_snapshot_load_slot_disk(mem_dir, i)
				}
			}
		}
		memory_snapshot.last_check = time.tick_now()
		return
	}

	// Cold load or notes root changed.
	if !memory_snapshot.meta_arena_init {
		_ = virtual.arena_init_growing(&memory_snapshot.meta_arena)
		memory_snapshot.meta_arena_init = true
	} else {
		virtual.arena_free_all(&memory_snapshot.meta_arena)
	}
	ma := virtual.arena_allocator(&memory_snapshot.meta_arena)
	memory_snapshot.mem_dir = strings.clone(mem_dir, ma)
	memory_snapshot.valid = false

	if !dir_exists || mem_dir == "" {
		for i in 0 ..< MEMORY_SNAPSHOT_SLOTS {
			memory_snapshot_parse_slot(&memory_snapshot.slots[i], i, "", {})
		}
		memory_snapshot.valid = true
		memory_snapshot.last_check = time.tick_now()
		return
	}

	for i in 0 ..< MEMORY_SNAPSHOT_SLOTS {
		memory_snapshot_load_slot_disk(mem_dir, i)
	}
	memory_snapshot.valid = true
	memory_snapshot.last_check = time.tick_now()
}

// Write-through update called after memory_batch_commit writes a memory file.
// Updates ONLY the modified slot in-memory with zero disk reads.
@(private = "package")
memory_snapshot_update_file :: proc(mem_dir, rel_in_mem, abs_path, next_raw: string) {
	slot_idx := memory_slot_index_for_rel(rel_in_mem)
	if slot_idx < 0 do return

	sync.lock(&memory_snapshot_mu)
	defer sync.unlock(&memory_snapshot_mu)

	if !memory_snapshot.valid do return
	cur_dir := strings.trim_right(mem_dir, "/")
	if memory_snapshot.mem_dir != cur_dir {
		memory_snapshot.valid = false
		memory_snapshot.last_check = {}
		return
	}
	sig := memory_file_stat_sig(abs_path)
	if !sig.exists && next_raw != "" {
		// Fallback if stat failed right after write: invalidate so next read reloads cleanly.
		memory_snapshot.valid = false
		memory_snapshot.last_check = {}
		return
	}
	memory_snapshot_parse_slot(&memory_snapshot.slots[slot_idx], slot_idx, next_raw, sig)
	memory_snapshot.last_check = time.tick_now()
}

// ---- filtering & serialization ----

@(private = "file")
memory_list_entry_matches :: proc(e: Memory_Snapshot_Entry, tier_filter, kind_filter: string) -> bool {
	if tier_filter != "" && e.tier != tier_filter do return false
	if kind_filter != "" {
		switch kind_filter {
		case "user":
			if e.target != "user" do return false
		case "memory":
			if e.target != "memory" do return false
		case:
			if e.kind != kind_filter do return false
		}
	}
	return true
}

@(private = "file")
memory_json_quoted_len :: proc(s: string) -> int {
	n := 2 // surrounding quotes
	for r in s {
		switch r {
		case '"', '\\', '\n', '\r', '\t':
			n += 2
		case 0 ..< 0x20, 0x7f, 0x2028, 0x2029:
			n += 6 // \uXXXX
		case:
			n += utf8.rune_size(r)
		}
	}
	return n
}

@(private = "file")
memory_int_digits :: proc(v: int) -> int {
	buf: [32]u8
	return len(strconv.write_int(buf[:], i64(v), 10))
}

// Exact byte length of memory_list_format_item(e) without allocating JSON.
@(private = "package")
memory_list_item_json_len :: proc(e: Memory_Snapshot_Entry) -> int {
	n := len(`{"id":`) + memory_json_quoted_len(e.id)
	n += len(`,"version":`) + memory_int_digits(e.version)
	n += len(`,"tier":`) + memory_json_quoted_len(e.tier)
	n += len(`,"kind":`) + memory_json_quoted_len(e.kind)
	n += len(`,"source":`) + memory_json_quoted_len(e.source)
	n += len(`,"project":`) + memory_json_quoted_len(e.project)
	if len(e.refs) > 0 {
		n += len(`,"refs":[`)
		for r, ri in e.refs {
			if ri > 0 do n += 1
			n += memory_json_quoted_len(r)
		}
		n += 1 // ']'
	}
	n += len(`,"locked":`) + (e.locked ? 4 : 5)
	n += len(`,"archived":`) + (e.archived ? 4 : 5)
	n += len(`,"date":`) + memory_json_quoted_len(e.date)
	n += len(`,"file":`) + memory_json_quoted_len(e.file)
	n += len(`,"line":`) + memory_int_digits(e.line)
	n += len(`,"line_chars":`) + memory_int_digits(e.line_chars)
	n += len(`,"preview":`) + memory_json_quoted_len(e.preview)
	n += len(`,"text":`) + memory_json_quoted_len(e.text)
	n += 1 // '}'
	return n
}

@(private = "package")
memory_list_format_item :: proc(b: ^strings.Builder, e: Atlas_Wire_Memory_Item) {
	strings.write_byte(b, '{')
	strings.write_string(b, `"id":`); json_quote(b, e.id)
	fmt.sbprintf(b, `,"version":%d`, e.version)
	strings.write_string(b, `,"tier":`); json_quote(b, e.tier)
	strings.write_string(b, `,"kind":`); json_quote(b, e.kind)
	strings.write_string(b, `,"source":`); json_quote(b, e.source)
	strings.write_string(b, `,"project":`); json_quote(b, e.project)
	if len(e.refs) > 0 {
		strings.write_string(b, `,"refs":[`)
		for r, ri in e.refs {
			if ri > 0 do strings.write_byte(b, ',')
			json_quote(b, r)
		}
		strings.write_byte(b, ']')
	}
	fmt.sbprintf(b, `,"locked":%v,"archived":%v`, e.locked, e.archived)
	strings.write_string(b, `,"date":`); json_quote(b, e.date)
	strings.write_string(b, `,"file":`); json_quote(b, e.file)
	fmt.sbprintf(b, `,"line":%d,"line_chars":%d`, e.line, e.line_chars)
	strings.write_string(b, `,"preview":`); json_quote(b, e.preview)
	strings.write_string(b, `,"text":`); json_quote(b, e.text)
	strings.write_byte(b, '}')
}

// ---- memory_list command handler ----

@(private = "package")
memory_list_collect :: proc(
	tier := "",
	kind := "",
	limit := 0,
	after := "",
	allocator := context.temp_allocator,
) -> (out: Atlas_Wire_Memory_List, err: string) {
	tier_filter := strings.to_lower(strings.trim_space(tier), context.temp_allocator)
	if tier_filter != "" && tier_filter != "loaded" && tier_filter != "recall" {
		return {}, "tier must be loaded or recall"
	}
	kind_filter := strings.to_lower(strings.trim_space(kind), context.temp_allocator)
	if kind_filter != "" {
		switch kind_filter {
		case "user", "memory", "fact", "preference", "lesson", "project":
		case:
			return {}, "kind must be user, memory, fact, preference, lesson, or project"
		}
	}

	lim := limit
	if lim <= 0 do lim = MEMORY_LIST_DEFAULT_LIMIT
	if lim > MEMORY_LIST_MAX_LIMIT do lim = MEMORY_LIST_MAX_LIMIT
	after_raw := strings.trim_space(after)

	use_offset := after_raw == "" || strings.has_prefix(after_raw, "pos:")
	start_offset := 0
	if strings.has_prefix(after_raw, "pos:") {
		off, ok := strconv.parse_int(after_raw[4:])
		if !ok || off < 0 {
			return {}, "invalid after cursor"
		}
		start_offset = off
	}

	sync.lock(&memory_snapshot_mu)
	defer sync.unlock(&memory_snapshot_mu)

	memory_snapshot_ensure_fresh_locked()

	out.capacities = Atlas_Wire_Memory_Capacities{
		user_used   = memory_snapshot.slots[0].chars,
		user_cap    = MEMORY_USER_CAP,
		memory_used = memory_snapshot.slots[1].chars,
		memory_cap  = MEMORY_MEMORY_CAP,
	}

	// Reserve headroom for footer fields so the total JSON payload strictly obeys <= 64 KB.
	FOOTER_RESERVE :: 288
	json_bytes := len(`{"items":[`)

	items := make([dynamic]Atlas_Wire_Memory_Item, 0, min(lim, 64), allocator)

	total := 0
	has_more := false
	next_offset := 0
	past_after := use_offset
	found_legacy_id := false

	for slot_idx in 0 ..< MEMORY_SNAPSHOT_SLOTS {
		entries := memory_snapshot.slots[slot_idx].entries[:]
		for e in entries {
			if !memory_list_entry_matches(e, tier_filter, kind_filter) do continue
			match_idx := total
			total += 1

			if use_offset {
				if match_idx < start_offset do continue
			} else if !past_after {
				if e.id == after_raw {
					past_after = true
					found_legacy_id = true
				}
				continue
			}

			if has_more {
				// Still counting total matching items across all slots.
				continue
			}
			if len(items) >= lim {
				has_more = true
				continue
			}

			item_bytes := (len(items) > 0 ? 1 : 0) + memory_list_item_json_len(e)
			if json_bytes + item_bytes + FOOTER_RESERVE > MEMORY_LIST_MAX_JSON_BYTES {
				has_more = true
				continue
			}
			json_bytes += item_bytes

			refs: []string
			if len(e.refs) > 0 {
				refs = make([]string, len(e.refs), allocator)
				for r, ri in e.refs do refs[ri] = strings.clone(r, allocator)
			}
			append(&items, Atlas_Wire_Memory_Item{
				id         = strings.clone(e.id, allocator),
				version    = e.version,
				tier       = strings.clone(e.tier, allocator),
				kind       = strings.clone(e.kind, allocator),
				source     = strings.clone(e.source, allocator),
				project    = strings.clone(e.project, allocator),
				refs       = refs,
				locked     = e.locked,
				archived   = e.archived,
				date       = strings.clone(e.date, allocator),
				file       = strings.clone(e.file, allocator),
				line       = e.line,
				line_chars = e.line_chars,
				preview    = strings.clone(e.preview, allocator),
				text       = strings.clone(e.text, allocator),
			})
			next_offset = match_idx + 1
		}
	}

	out.items = items[:]
	out.total = total
	out.has_more = has_more
	out.stale_cursor = !use_offset && after_raw != "" && !found_legacy_id
	out.next_cursor = has_more ? fmt.aprintf("pos:%d", next_offset, allocator = allocator) : ""
	return out, ""
}

memory_list_apply :: proc(c: Memory_List, caller: Caller) -> (Result, bool) {
	out, err := memory_list_collect(c.tier, c.kind, c.limit, c.after, context.temp_allocator)
	if err != "" do return fail(err), false

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"items":[`)
	for e, i in out.items {
		if i > 0 do strings.write_byte(&b, ',')
		memory_list_format_item(&b, e)
	}
	fmt.sbprintf(&b, `],"total":%d,"has_more":%v,"stale_cursor":%v,"next_cursor":`, out.total, out.has_more, out.stale_cursor)
	json_quote(&b, out.next_cursor)
	fmt.sbprintf(
		&b,
		`,"capacities":{{"user_used":%d,"user_cap":%d,"memory_used":%d,"memory_cap":%d}}}}`,
		out.capacities.user_used, out.capacities.user_cap, out.capacities.memory_used, out.capacities.memory_cap,
	)
	return {ok = true, data = strings.to_string(b)}, false
}
