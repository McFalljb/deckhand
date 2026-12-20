package core

import "core:encoding/json"
import "core:fmt"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import "core:unicode/utf8"
import sq "../sqlite"

Memory_Note :: struct {
	text: string `cmd:"red=len"`,
	project_id: u64 `cmd:"omit"`,
	source: string `cmd:"omit"`,
}
Memory_Timeline :: struct {
	project_id: u64 `cmd:"omit"`,
	scope: string `cmd:"omit"`,
	block: string `cmd:"omit"`,
	max_lines: int `cmd:"omit"`,
	pending_only: bool `cmd:"omit"`,
}
Memory_Nap :: struct {
	project_id: u64 `cmd:"omit"`,
	scope: string `cmd:"omit"`,
	lo, width, rev: int,
	text: string `cmd:"red=len"`,
	source: string `cmd:"omit"`,
}
Memory_Forget_Block :: struct {
	project_id: u64 `cmd:"omit"`,
	scope: string `cmd:"omit"`,
	lo, width: int,
}

// The authoritative database is never dropped by an index rebuild. A missing
// file is an empty diary for readers (including the job's pending pre-check).
MEMORY_TREE_DB_NAME :: "memory-timelines.db"

memory_tree_path :: proc() -> string {
	return memory_data_file_path(MEMORY_TREE_DB_NAME)
}

memory_tree_open :: proc(write := false, snapshot_path := "") -> (db: ^sq.DB, err: string) {
	path := snapshot_path != "" ? snapshot_path : memory_tree_path()
	if path == "" do return nil, "data directory is not available"
	if !write {
		sb, exists := memory_lstat(path)
		if !exists {
			if posix.errno() == .ENOENT do return nil, ""
			return nil, "cannot inspect memory timelines"
		}
		if !posix.S_ISREG(sb.st_mode) do return nil, "invalid memory timelines file"
		if sb.st_size == 0 do return nil, ""
		db, err = sq.open_readonly_wal(path)
		if err != "" do return
		// A first writer may have created the file but not yet committed the schema.
		switch tree_int(db, "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='entries'") {
		case 1: return db, ""
		case 0: sq.close(db); return nil, ""
		case:   sq.close(db); return nil, "cannot read timeline schema"
		}
	}
	if !ensure_0600_nofollow(path) do return nil, "cannot open memory timelines"
	db, err = sq.open_readwrite(path)
	if err != "" do return
	err = sq.exec(db, `
		BEGIN IMMEDIATE;
		CREATE TABLE IF NOT EXISTS entries (
			scope TEXT NOT NULL, seq INTEGER NOT NULL CHECK(seq >= 0), at INTEGER NOT NULL,
			actor TEXT NOT NULL, source TEXT NOT NULL, text TEXT NOT NULL, PRIMARY KEY(scope,seq));
		CREATE INDEX IF NOT EXISTS agent_entries ON entries(at) WHERE actor != 'user';
		CREATE TABLE IF NOT EXISTS blocks (
			scope TEXT NOT NULL, lo INTEGER NOT NULL, width INTEGER NOT NULL,
			rev INTEGER NOT NULL DEFAULT 0 CHECK(rev >= 0), summary TEXT, PRIMARY KEY(scope,lo,width),
			CHECK(lo >= 0 AND width >= 2 AND (width & (width-1)) = 0 AND lo % width = 0));
		CREATE INDEX IF NOT EXISTS pending_blocks ON blocks(scope,width,lo) WHERE summary IS NULL;
		COMMIT;`)
	if err != "" {
		sq.rollback(db)
		sq.close(db)
		return nil, err
	}
	return
}

// All tree SQL uses positional parameters and only text and integer values.
Tree_Value :: union {string, int}
tree_stmt :: proc(db: ^sq.DB, sql: string, args: ..Tree_Value) -> ^sq.Stmt {
	st, err := sq.prepare_any(db, sql)
	if err != "" do return nil
	for arg, i in args {
		ok := false
		switch v in arg {
		case string: ok = sq.bind_text(st, i+1, v) == sq.OK
		case int: ok = sq.bind_int64(st, i32(i+1), i64(v)) == sq.OK
		}
		if !ok {
			sq.finalize(st)
			return nil
		}
	}
	return st
}

tree_exec :: proc(db: ^sq.DB, sql: string, args: ..Tree_Value) -> bool {
	st := tree_stmt(db, sql, ..args)
	if st == nil do return false
	defer sq.finalize(st)
	return sq.step(st) == sq.DONE
}

// Nonnegative scalar results; -1 is a missing row or an error, never a count.
tree_int :: proc(db: ^sq.DB, sql: string, args: ..Tree_Value) -> int {
	st := tree_stmt(db, sql, ..args)
	if st == nil do return -1
	defer sq.finalize(st)
	if sq.step(st) != sq.ROW do return -1
	return int(sq.column_int64(st, 0))
}

memory_tree_count_recent_agent_entries :: proc(db: ^sq.DB, since: int) -> int {
	return tree_int(db, "SELECT count(*) FROM entries WHERE actor != 'user' AND at >= ?1", since)
}

// Called under memory_write_mu by both Markdown and timeline writers.
memory_agent_cap_error :: proc(tree: ^sq.DB = nil) -> string {
	db := tree
	if db == nil {
		err: string
		db, err = memory_tree_open()
		if err != "" do return err
	}
	defer if tree == nil && db != nil do sq.close(db)
	recent := ledger_count_recent_changes(.Memory, 86400, exclude_user = true)
	if db != nil {
		count := memory_tree_count_recent_agent_entries(db, int(time.time_to_unix(time.now()))-86400)
		if count < 0 do return "cannot check daily memory write limit"
		recent += count
	}
	if recent >= memory_daily_agent_cap do return fmt.tprintf("daily memory write limit reached (%d/%d changes in 24h)", recent, memory_daily_agent_cap)
	return ""
}

memory_tree_size :: proc(db: ^sq.DB, scope: string) -> int {
	return tree_int(db, "SELECT coalesce(max(seq)+1,0) FROM entries WHERE scope=?1", scope)
}

memory_tree_has_entries :: proc(scope: string) -> bool {
	db, _ := memory_tree_open()
	if db == nil do return false
	defer sq.close(db)
	return memory_tree_size(db, scope) > 0
}

// Dense leaves plus exactly floor(N/w) distinct aligned in-range nodes at
// each width prove completeness. No completed node may have a pending child.
memory_tree_check :: proc(db: ^sq.DB, scope: string) -> string {
	n := memory_tree_size(db, scope)
	if n < 0 || n != tree_int(db, "SELECT count(*) FROM entries WHERE scope=?1", scope) do return "non-dense timeline"
	expected := 0
	for count := n/2; count > 0; count /= 2 do expected += count
	if expected != tree_int(db, "SELECT count(*) FROM blocks WHERE scope=?1", scope) do return "incomplete timeline"
	if tree_int(db, `SELECT count(*) FROM blocks b WHERE scope=?1 AND
		(lo > ?2-width OR (summary IS NOT NULL AND width>2 AND 2 !=
		(SELECT count(summary) FROM blocks c WHERE c.scope=b.scope AND c.width=b.width/2
		 AND c.lo IN (b.lo,b.lo+b.width/2))))`, scope, n) != 0 {return "invalid timeline block"}
	return ""
}

memory_tree_scope :: proc(caller: Caller, project_id: u64, requested: string, write: bool) -> (scope: string, own: bool, err: string) {
	global := memory_is_local_user(caller) || memory_caller_is_atlas(caller)
	owner := "atlas"
	if !global {
		s, tab := memory_caller_project_session(caller)
		if !tab || s == nil || caller.kind == .Mod || caller_from_hub(caller) || caller_from_web(caller) do return "", false, "timeline out of scope"
		owner = scope_canonical_project(s.cwd)
		if owner == "" || owner == "atlas" do return "", false, "no owning project"
	}
	scope = requested
	if project_id != 0 {
		p := find_project(project_id)
		if p == nil || p.machine != 0 do return "", false, "no such local project"
		root := scope_canonical_project(p.cwd)
		if root == "" || root == "atlas" || (scope != "" && scope != root) do return "", false, "project and scope disagree"
		scope = root
	}
	if scope == "" do scope = owner
	if global {
		// A drainer can address an existing canonical diary even after its
		// project is closed. Never interpret a caller-supplied scope as a file.
		if scope != "atlas" && !strings.has_prefix(scope, "/") do return "", false, "invalid timeline scope"
		return scope, true, ""
	}
	if scope == owner do return scope, true, ""
	if !write && scope != "atlas" {
		allowed, _, _, aerr := memory_allowed_projects_for(caller)
		if aerr == "" && list_index(allowed, scope) >= 0 do return scope, false, ""
	}
	return "", false, "timeline out of scope"
}

memory_tree_validate :: proc(caller: Caller, text, source: string, nap: bool) -> (src, err: string) {
	local := memory_is_local_user(caller)
	ok: bool
	default_src := local ? "user" : "agent"
	if caller.job_run != 0 do default_src = "job"
	src, ok = memory_normalize_source(source, default_src)
	if !ok || src == "atlas_auto" || (caller.job_run != 0 && src == "agent") || (!local && (src == "user" || src == "user_approved")) {
		return "", "invalid source"
	}
	if !local {
		if !agent_memory_enabled() do return "", "Agent memory is off"
		dial := safety_dial_of(.Atlas_Memory)
		if dial == .Strict || (dial == .Balanced && memory_source_is_untrusted(src) && !(nap && src == "job")) {
			return "", "timeline write refused by Safety Dial"
		}
	}
	if len(text) > 280 || !utf8.valid_string(text) || strings.contains_any(text, "\r\n") do return "", "expected one UTF-8 line of at most 280 bytes"
	if scan := memory_scan_write_text_opts(text, 280, allow_tabs = false); scan != "" do return "", scan
	if dir := memory_store_dir(); dir != "" {
		sb, exists := memory_lstat(dir)
		if !exists && posix.errno() == .ENOENT do return src, ""
		if !exists || !posix.S_ISDIR(sb.st_mode) do return "", "invalid memory directory"
		if _, hit, ferr := memory_check_forgotten(dir, text); hit || ferr != "" do return "", "refused by FORGOTTEN.md"
	}
	return src, ""
}

memory_tree_aligned :: proc(lo, width: int) -> bool {
	return width >= 2 && (width & (width-1)) == 0 && lo >= 0 && lo <= max(int)-width && lo%width == 0
}

Memory_Tree_Line :: struct {
	lo, hi, width: int,
	kind, text: string,
}

// A preview is presentation only. Task generation and CAS use ready children
// exclusively, never the output of this fallback.
memory_tree_line :: proc(db: ^sq.DB, scope: string, lo, width: int, preview: bool) -> (line: Memory_Tree_Line, ok: bool) {
	line = {lo, lo+width-1, width, "entry", ""}
	if width == 1 {
		st := tree_stmt(db, "SELECT text FROM entries WHERE scope=?1 AND seq=?2", scope, lo)
		if st == nil do return
		defer sq.finalize(st)
		if sq.step(st) != sq.ROW do return
		line.text = sq.column_text(st, 0)
		return line, true
	}
	st := tree_stmt(db, "SELECT summary FROM blocks WHERE scope=?1 AND lo=?2 AND width=?3", scope, lo, width)
	if st == nil do return
	defer sq.finalize(st)
	if sq.step(st) != sq.ROW do return
	if sq.column_type(st, 0) != sq.NULL {
		line.kind, line.text = "summary", sq.column_text(st, 0)
		return line, true
	}
	if !preview do return
	first, a := memory_tree_line(db, scope, lo, 1, false)
	last, b := memory_tree_line(db, scope, line.hi, 1, false)
	if !a || !b do return
	line.kind = "preview"
	line.text = fmt.tprintf("[extractive preview %d-%d, %d entries] %s … %s", lo, line.hi, width, first.text, last.text)
	return line, true
}

memory_tree_children :: proc(db: ^sq.DB, scope: string, lo, width: int, preview: bool) -> (children: [2]Memory_Tree_Line, ok: bool) {
	for &child, i in children {
		child, ok = memory_tree_line(db, scope, lo+i*(width/2), width/2, preview)
		if !ok do return
	}
	return
}

memory_tree_read_cover :: proc(db: ^sq.DB, scope: string, max_lines := 0) -> (lines: []Memory_Tree_Line, omitted: int, err: string) {
	n := memory_tree_size(db, scope)
	if n < 0 do return nil, 0, "cannot read timeline"
	rows := make([dynamic]Memory_Tree_Line, context.temp_allocator)
	cursor := n
	max_w := 1
	for cursor > 0 && (max_lines <= 0 || len(rows) < max_lines) {
		age := n-cursor
		for max_w <= age/4 do max_w *= 2
		w := min(cursor & -cursor, max_w)
		cursor -= w
		row, ok := memory_tree_line(db, scope, cursor, w, true)
		if !ok do return nil, 0, "incomplete timeline"
		append(&rows, row)
	}
	slice.reverse(rows[:])
	return rows[:], cursor, ""
}

// The first pending block by (width,lo) always has two ready children:
// any missing summary would itself precede this block in the partial index.
memory_tree_next_nap :: proc(b: ^strings.Builder, db: ^sq.DB, scope: string) -> bool {
	st := tree_stmt(db, `SELECT lo,width,rev FROM blocks WHERE scope=?1 AND summary IS NULL ORDER BY width,lo LIMIT 1`, scope)
	if st == nil do return false
	defer sq.finalize(st)
	rc := sq.step(st)
	if rc != sq.ROW do return rc == sq.DONE
	lo, width, rev := int(sq.column_int64(st, 0)), int(sq.column_int64(st, 1)), int(sq.column_int64(st, 2))
	children, ready := memory_tree_children(db, scope, lo, width, false)
	if !ready do return false
	raw, err := json.marshal(children, allocator = context.temp_allocator)
	if err != nil do return false
	fmt.sbprintf(b, `,"next_nap":{{"lo":%d,"hi":%d,"width":%d,"rev":%d,"children":%s}}`, lo, lo+width-1, width, rev, raw)
	return true
}

memory_tree_pending :: proc(db: ^sq.DB, scope: string, writable: bool) -> Result {
	if db == nil do return {ok = true, data = `{"total_pending":0,"scopes":[]}`}
	sql := "SELECT scope,count(*) FROM blocks WHERE summary IS NULL"
	if scope != "" do sql = fmt.tprintf("%s AND scope=?1", sql)
	st := tree_stmt(db, fmt.tprintf("%s GROUP BY scope ORDER BY scope", sql))
	if st == nil do return fail("cannot list pending blocks")
	defer sq.finalize(st)
	if scope != "" do sq.bind_text(st, 1, scope)
	b := strings.builder_make(context.temp_allocator)
	total := 0
	for {
		rc := sq.step(st)
		if rc == sq.DONE do break
		if rc != sq.ROW do return fail("cannot list pending blocks")
		root, count := sq.column_text(st, 0), int(sq.column_int64(st, 1))
		if total > 0 do strings.write_byte(&b, ',')
		total += count
		id: u64
		for p in state.projects {
			if p.machine == 0 && scope_canonical_project(p.cwd) == root {
				id = p.id
				break
			}
		}
		strings.write_string(&b, `{"scope":`); json_quote(&b, root)
		fmt.sbprintf(&b, `,"project_id":%d,"pending_count":%d,"label":`, id, count)
		json_quote(&b, root == "atlas" ? "Atlas" : memory_project_label(root))
		if writable && !memory_tree_next_nap(&b, db, root) do return fail("cannot read pending task")
		strings.write_byte(&b, '}')
	}
	return {ok = true, data = fmt.tprintf(`{{"total_pending":%d,"scopes":[%s]}}`, total, strings.to_string(b))}
}

memory_timeline_apply :: proc(c: Memory_Timeline, caller: Caller) -> (Result, bool) {
	scope, own, err := memory_tree_scope(caller, c.project_id, c.scope, false)
	if err != "" do return fail(err), false
	if c.max_lines < 0 || (c.pending_only && c.block != "") do return fail("invalid timeline options"), false
	db, oerr := memory_tree_open()
	if oerr != "" do return fail(oerr), false
	if db != nil && sq.exec(db, "BEGIN") != "" {
		sq.close(db)
		return fail("cannot read timeline"), false
	}
	defer if db != nil do sq.close(db)
	writable := own && (memory_is_local_user(caller) || (agent_memory_enabled() && safety_dial_of(.Atlas_Memory) != .Strict))
	if c.pending_only {
		if c.project_id == 0 && c.scope == "" && (memory_is_local_user(caller) || memory_caller_is_atlas(caller)) do scope = ""
		return memory_tree_pending(db, scope, writable), false
	}
	lines: []Memory_Tree_Line
	omitted := 0
	if c.block != "" {
		sep := strings.index_byte(c.block, '-')
		if sep <= 0 do return fail("invalid timeline block"), false
		left, right := c.block[:sep], c.block[sep+1:]
		lo, a := strconv.parse_int(left, 10)
		hi, z := strconv.parse_int(right, 10)
		if !a || !z || lo < 0 || hi < lo || hi == max(int) || c.block != fmt.tprintf("%d-%d", lo, hi) ||
		   !memory_tree_aligned(lo, hi-lo+1) || db == nil || hi >= memory_tree_size(db, scope) {
			return fail("invalid timeline block"), false
		}
		children, ok := memory_tree_children(db, scope, lo, hi-lo+1, true)
		if !ok do return fail("incomplete timeline"), false
		lines = make([]Memory_Tree_Line, 2, context.temp_allocator)
		copy(lines, children[:])
	} else if db != nil {
		lines, omitted, err = memory_tree_read_cover(db, scope, c.max_lines)
		if err != "" do return fail(err), false
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"scope":`); json_quote(&b, scope)
	fmt.sbprintf(&b, `,"omitted_entries":%d,"lines":`, omitted)
	if len(lines) == 0 {
		strings.write_string(&b, "[]")
	} else {
		raw, merr := json.marshal(lines, allocator = context.temp_allocator)
		if merr != nil do return fail("cannot encode timeline"), false
		strings.write_string(&b, string(raw))
	}
	if writable && db != nil && !memory_tree_next_nap(&b, db, scope) do return fail("cannot read pending task"), false
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

memory_note_apply :: proc(c: Memory_Note, caller: Caller) -> (Result, bool) {
	scope, _, err := memory_tree_scope(caller, c.project_id, "", true)
	if err != "" do return fail(err), false
	sync.lock(&memory_write_mu)
	defer sync.unlock(&memory_write_mu)
	src, verr := memory_tree_validate(caller, c.text, c.source, false)
	if verr != "" do return fail(verr), false
	db, oerr := memory_tree_open(write = true)
	if oerr != "" do return fail(oerr), false
	defer sq.close(db)
	if berr := sq.begin_immediate(db); berr != "" do return fail(berr), false
	committed := false
	defer if !committed do sq.rollback(db)
	now := int(time.time_to_unix(time.now()))
	if !memory_is_local_user(caller) {
		if cap_err := memory_agent_cap_error(db); cap_err != "" do return fail(cap_err), false
	}
	seq := memory_tree_size(db, scope)
	if seq < 0 || !tree_exec(db, `INSERT INTO entries(scope,seq,at,actor,source,text) VALUES(?,?,?,?,?,?)`, scope, seq, now, memory_who_label(caller), src, c.text) {
		return fail("cannot append timeline entry"), false
	}
	n := seq+1
	for w := 2; w <= n && n%w == 0; w *= 2 {
		if !tree_exec(db, "INSERT INTO blocks(scope,lo,width) VALUES(?,?,?)", scope, n-w, w) do return fail("cannot create timeline block"), false
	}
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"seq":%d,"scope":`, seq); json_quote(&b, scope)
	if !memory_tree_next_nap(&b, db, scope) do return fail("cannot read pending task"), false
	strings.write_byte(&b, '}')
	if cerr := sq.commit(db); cerr != "" do return fail(cerr), false
	committed = true
	if !memory_tree_try_project(db, scope) do memory_sync_mark_dirty()
	return {ok = true, data = strings.to_string(b)}, false
}

memory_nap_apply :: proc(c: Memory_Nap, caller: Caller) -> (Result, bool) {
	scope, _, err := memory_tree_scope(caller, c.project_id, c.scope, true)
	if err != "" do return fail(err), false
	if !memory_tree_aligned(c.lo, c.width) || c.rev < 0 do return fail("invalid block or revision"), false
	sync.lock(&memory_write_mu)
	defer sync.unlock(&memory_write_mu)
	if _, verr := memory_tree_validate(caller, c.text, c.source, true); verr != "" do return fail(verr), false
	db, oerr := memory_tree_open(write = true)
	if oerr != "" do return fail(oerr), false
	defer sq.close(db)
	if berr := sq.begin_immediate(db); berr != "" do return fail(berr), false
	committed := false
	defer if !committed do sq.rollback(db)
	if _, ready := memory_tree_children(db, scope, c.lo, c.width, false); !ready do return fail("children not ready"), false
	if !tree_exec(db, `UPDATE blocks SET summary=?1 WHERE scope=?2 AND lo=?3 AND width=?4 AND rev=?5 AND summary IS NULL`, c.text, scope, c.lo, c.width, c.rev) || sq.changes(db) != 1 {
		return fail("stale or completed timeline block"), false
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"scope":`); json_quote(&b, scope)
	fmt.sbprintf(&b, `,"lo":%d,"hi":%d,"width":%d,"rev":%d`, c.lo, c.lo+c.width-1, c.width, c.rev)
	if !memory_tree_next_nap(&b, db, scope) do return fail("cannot read pending task"), false
	strings.write_byte(&b, '}')
	if cerr := sq.commit(db); cerr != "" do return fail(cerr), false
	committed = true
	return {ok = true, data = strings.to_string(b)}, false
}

memory_forget_block_apply :: proc(c: Memory_Forget_Block, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) do return fail("local user only"), false
	scope, _, err := memory_tree_scope(caller, c.project_id, c.scope, true)
	if err != "" do return fail(err), false
	if !memory_tree_aligned(c.lo, c.width) do return fail("invalid timeline block"), false
	db, oerr := memory_tree_open(write = true)
	if oerr != "" do return fail(oerr), false
	defer sq.close(db)
	if berr := sq.begin_immediate(db); berr != "" do return fail(berr), false
	committed := false
	defer if !committed do sq.rollback(db)
	invalidated := 0
	for w := c.width; w > 0; w *= 2 {
		if !tree_exec(db, `UPDATE blocks SET summary=NULL,rev=rev+1 WHERE scope=? AND lo=? AND width=?`, scope, c.lo-c.lo%w, w) do return fail("cannot invalidate block"), false
		if sq.changes(db) == 0 do break
		invalidated += 1
	}
	rev := tree_int(db, "SELECT rev FROM blocks WHERE scope=? AND lo=? AND width=?", scope, c.lo, c.width)
	if rev < 0 || invalidated == 0 do return fail("no such timeline block"), false
	if cerr := sq.commit(db); cerr != "" do return fail(cerr), false
	committed = true
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"scope":`); json_quote(&b, scope)
	fmt.sbprintf(&b, `,"lo":%d,"hi":%d,"width":%d,"new_rev":%d,"invalidated":%d}}`, c.lo, c.lo+c.width-1, c.width, rev, invalidated)
	return {ok = true, data = strings.to_string(b)}, false
}

// The index writer lock serializes inline projection with rebuilds. Read the
// committed watermark only after acquiring it, and advance it atomically with
// chunks and FTS membership. The authoritative tree is never locked for write.
memory_tree_project_fts :: proc(index, db: ^sq.DB, only_scope := "") -> string {
	if berr := sq.begin_immediate(index); berr != "" do return berr
	committed := false
	defer if !committed do sq.rollback(index)
	// Walk distinct scopes via primary-key seeks, not a scan over old entries.
	scope := only_scope
	for {
		if only_scope == "" {
			st := tree_stmt(db, "SELECT scope FROM entries WHERE scope>? ORDER BY scope LIMIT 1", scope)
			if st == nil do return "cannot enumerate timelines"
			defer sq.finalize(st)
			rc := sq.step(st)
			if rc == sq.DONE do break
			if rc != sq.ROW do return "cannot read timeline scopes"
			scope = sq.column_text(st, 0)
		}
		path := fmt.tprintf("timeline:%s", scope)
		n := tree_int(index, "SELECT coalesce((SELECT turn_count FROM sources WHERE path=?1),0)", path)
		if n < 0 do return "cannot read timeline watermark"
		rows := tree_stmt(db, "SELECT seq,at,text FROM entries WHERE scope=?1 AND seq>=?2 ORDER BY seq", scope, n)
		if rows == nil do return "cannot read timeline entries"
		defer sq.finalize(rows)
		start := n
		for {
			rc := sq.step(rows)
			if rc == sq.DONE do break
			if rc != sq.ROW || int(sq.column_int64(rows, 0)) != n do return "incomplete timeline projection"
			date := log_stamp(time.unix(sq.column_int64(rows, 1), 0))[:10]
			body := memory_redact(sq.column_text(rows, 2))
			id := memory_chunk_id("timeline", path, n, n, 0)
			if !tree_exec(index, `INSERT INTO chunks(chunk_id,source_path,kind,account_id,account_label,project_path,canonical_project,date,title,start_pos,end_pos,body)
				VALUES(?1,?2,'timeline','','',?3,?3,?4,'',?5,?5,?6)`, id, path, scope, date, n, body) ||
			   !tree_exec(index, `INSERT INTO curated_fts(rowid,title,body) VALUES(last_insert_rowid(),'',?1)`, body) {return "cannot index timeline entry"}
			n += 1
		}
		if n != start && !tree_exec(index, `INSERT INTO sources(path,source_id,kind,account_id,account_label,project_path,canonical_project,title,turn_count,mtime_ns,size,updated_at)
			VALUES(?1,?2,'timeline','','',?3,?3,'',?4,0,0,unixepoch()) ON CONFLICT(path) DO UPDATE SET turn_count=excluded.turn_count,updated_at=excluded.updated_at`,
			path, int(memory_source_id_for_path(path)), scope, n) {return "cannot advance timeline watermark"}
		if only_scope != "" do break
	}
	err := sq.commit(index)
	committed = err == ""
	return err
}

memory_tree_try_project :: proc(tree: ^sq.DB, scope: string) -> bool {
	db, err := memory_open_db(memory_db_path(), busy_ms = 15)
	if err != "" do return false
	defer sq.close(db)
	return memory_tree_project_fts(db, tree, scope) == ""
}

memory_tree_window :: proc(scope: string, seq, before, after: int) -> (content: string, lo, hi: int, found: bool) {
	db, _ := memory_tree_open()
	if db == nil do return
	defer sq.close(db)
	st := tree_stmt(db, "SELECT seq,text FROM entries WHERE scope=? AND seq BETWEEN ? AND ? ORDER BY seq", scope, seq-clamp(before,0,50), seq+clamp(after,0,50))
	if st == nil do return
	defer sq.finalize(st)
	b := strings.builder_make(context.temp_allocator)
	for {
		rc := sq.step(st)
		if rc == sq.DONE do break
		if rc != sq.ROW do return "", 0, 0, false
		hi = int(sq.column_int64(st, 0))
		if hi == seq do found = true
		if strings.builder_len(b) == 0 do lo = hi
		if strings.builder_len(b) > 0 do strings.write_string(&b, "\n\n")
		strings.write_string(&b, sq.column_text(st, 1))
	}
	return memory_redact(strings.to_string(b)), lo, hi, found
}
