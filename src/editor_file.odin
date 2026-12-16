package main

// Editor files: loading (refusing binary and huge files), the format a file
// keeps (line endings, indentation), atomic saves that keep permissions,
// and following the file on disk. Agents edit files all the time, so the
// rules are strict: a clean buffer follows the disk silently (cursor and
// scroll stay, the reload is one undo step); a dirty buffer is never
// touched: the "Changed on disk" banner offers Reload, Keep mine and
// Compare. Our own saves are recognised by content hash, not by time.
//
// Change notices come from the platform watcher (FSEvents on macOS,
// editor_watch.odin) and, as a fallback, a cheap stat of every open file
// every EDITOR_POLL.

import "core:fmt"
import "core:hash"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import "core:time"
import "core"


text_hash :: proc(data: []u8) -> u64 {return hash.fnv64a(data)}

buffer_hash :: proc(b: ^Text_Buffer) -> u64 {
	h: u64 = 0xcbf29ce484222325
	at := 0
	for at < tb_len(b) {
		c := tb_chunk(b, at)
		h = hash.fnv64a(c, h)
		at += len(c)
	}
	return h
}

// Line endings and indentation, from the first lines of the text.
detect_format :: proc(e: ^Editor) {
	data := tb_chunk(&e.buf, 0) // the original file is one piece
	head := data[:min(len(data), 1 << 20)]
	crlf, lf := 0, 0
	for c, i in head do if c == '\n' {
		if i > 0 && head[i - 1] == '\r' do crlf += 1
		else do lf += 1
	}
	e.eol = crlf > lf ? "\r\n" : "\n"
	tabs, spaces := 0, 0
	steps: [9]int // indentation increases of 1..8 spaces
	prev := 0
	lines := 0
	hs := string(head)
	for line in strings.split_lines_iterator(&hs) {
		lines += 1
		if lines > 2000 do break
		if strings.trim_space(line) == "" do continue
		if line[0] == '\t' {
			tabs += 1
			continue
		}
		n := 0
		for n < len(line) && line[n] == ' ' do n += 1
		if n > 0 do spaces += 1
		if d := n - prev; d >= 2 && d <= 8 do steps[d] += 1
		prev = n
	}
	e.indent_w = 4
	switch {
	case tabs > spaces:
		e.indent_tabs = true
	case spaces > 0:
		e.indent_tabs = false
		best := 0
		for w in ([]int{2, 4, 8}) do if steps[w] > best {
			best = steps[w]
			e.indent_w = w
		}
	case:
		// nothing indented yet: the language's custom
		name := e.sx.lang != nil ? e.sx.lang.name : ""
		e.indent_tabs = name == "go" || name == "odin" || filepath.base(e.path) == "Makefile"
		if name == "yaml" || name == "json" || name == "markdown" || name == "tsx" || name == "typescript" || name == "javascript" do e.indent_w = 2
	}
	if e.indent_tabs do e.indent_w = EDITOR_TAB_WIDTH
}

disk_stamp :: proc(path: string) -> (st: core.Disk_Stamp, ok: bool) {
	k, s := core.path_stat(path)
	return s, k != .Missing
}

// The stamp of an open file (fstat: never opens the path again).
@(private = "file")
fd_stamp :: proc(f: ^os.File) -> (st: core.Disk_Stamp, ok: bool) {
	sb: posix.stat_t
	if posix.fstat(posix.FD(os.fd(f)), &sb) != .OK do return {}, false
	return core.stamp_of_stat(&sb), posix.S_ISREG(sb.st_mode)
}

// Reads a file the editor may show: a regular file (symlinks followed), at
// most EDITOR_MAX_BYTES, not binary. Otherwise refused says why (data nil).
// Opened non-blocking and checked again on the open file, so a FIFO or a
// device (even one swapped in after the stat) never blocks or streams.
// limit, binary_ok: an image's (image_view.odin). block_secrets: implicit Markdown reads, not
// explicit file opens. prefix: a larger file is not refused, only its first `limit` bytes read
// (an image's header: every other refusal stands; st is the whole file's).
disk_read :: proc(path: string, allocator := context.allocator, limit := i64(core.EDITOR_MAX_BYTES), binary_ok := false, block_secrets := false, prefix := false) -> (data: []u8, st: core.Disk_Stamp, refused: string) {
	// agents' sign-ins and state are never read, by any name (settings_files.odin)
	if core.settings_credential(path) do return nil, {}, core.CREDENTIALS_NOT_OPENED
	if block_secrets && (disk_secret_name(path) || disk_secret_name(core.fs_real(path))) do return nil, {}, core.CREDENTIALS_NOT_OPENED
	kind, pre := core.path_stat(path)
	switch kind {
	case .Missing: return nil, {}, "Cannot open: no such file"
	case .Dir:     return nil, {}, "This is a folder"
	case .Other:   return nil, {}, "Not a regular file (a pipe, device or socket): not opened"
	case .File:
	}
	if pre.size > limit && !prefix do return nil, {}, too_large(pre.size, limit)
	f, oerr := os.open(path, {.Read, .Non_Blocking})
	if oerr != nil do return nil, {}, fmt.tprintf("Cannot read: %v", oerr)
	defer os.close(f)
	ff, fok := fd_stamp(f)
	if !fok do return nil, {}, "Not a regular file (a pipe, device or socket): not opened"
	fd := posix.FD(os.fd(f))
	if core.credential_fd(fd, ff.dev, ff.inode) do return nil, {}, core.CREDENTIALS_NOT_OPENED // swapped in after the check (by inode, or the open file's real path)
	if block_secrets {
		real := core.fd_real_path(fd)
		if real == "" || disk_secret_name(real) do return nil, {}, core.CREDENTIALS_NOT_OPENED
	}
	if ff.size > limit && !prefix do return nil, {}, too_large(ff.size, limit)
	buf := make([dynamic]u8, 0, int(min(ff.size, limit)), allocator)
	chunk: [64 * 1024]u8
	for {
		n, rerr := core.disk_read_chunk(f, chunk[:])
		if n > 0 do append(&buf, ..chunk[:n])
		if prefix && i64(len(buf)) >= limit {
			resize(&buf, int(limit))
			break
		}
		if i64(len(buf)) > limit {
			delete(buf)
			return nil, {}, too_large(i64(len(buf)), limit)
		}
		if rerr == .EOF || (rerr == nil && n == 0) do break
		if rerr != nil {
			// never a short file: a truncated buffer would be saved over the real one
			delete(buf)
			return nil, {}, fmt.tprintf("Cannot read: %v", rerr)
		}
	}
	if !binary_ok && core.looks_binary(buf[:]) {
		delete(buf)
		return nil, {}, "Binary file: not shown"
	}
	return buf[:], ff, ""
}

@(private = "file")
disk_secret_name :: proc(path: string) -> bool {
	base := strings.to_lower(filepath.base(path), context.temp_allocator)
	return base == ".env" || strings.has_prefix(base, ".env.") || core.show_secret(path)
}

@(private = "file")
too_large :: proc(size, limit: i64) -> string {
	return fmt.tprintf("Too large to open (%.1f MB; the editor opens files up to %d MB)", f64(size) / (1 << 20), limit >> 20)
}

// Reads path into e (a fresh editor). False with e.refused set when the
// file cannot be shown; the tab still opens and says why.
editor_load :: proc(e: ^Editor, path: string) -> bool {
	e.goal_col = -1
	e.mc_search_pos = -1
	e.eol = "\n"
	e.indent_w = 4
	e.path = strings.clone(path)
	if image_load(e) do return true // a PNG, JPEG…: its picture, decoded at its first draw (image_view.odin)
	data, st, refused := disk_read(path)
	if refused != "" {
		e.refused = strings.clone(refused)
		tb_init(&e.buf, nil)
		e.readonly = true
		return false
	}
	e.disk_hash = text_hash(data)
	tb_init(&e.buf, data)
	e.disk = st
	// big files are plain text (highlighting them costs more than it helps)
	syntax_open(&e.sx, len(data) <= SYNTAX_MAX_BYTES ? language_for_path(path) : nil, &e.buf)
	detect_format(e)
	// Atlas's copy of the user guide (agent.odin) is rewritten at startup: never edited
	if editor_guide_copy(path) || core.doc_bundled(path) do e.readonly = true
	// Codex's hooks (hooks.json, hooks/): shown, never written (its config files are the user's to edit)
	e.codex_view_only = core.codex_view_only(path)
	if e.codex_view_only do e.readonly = true
	return true
}

// editor_save's refusals by what the file is
SAVE_REFUSED_CREDENTIAL :: "not saved: a sign-in or state file (Deckhand never writes those)"
SAVE_REFUSED_CODEX :: "not saved: Codex's hooks are read-only here"

editor_guide_copy :: proc(path: string) -> bool {
	g := core.agent_guide_path()
	return g != "" && path == g
}

// Writes the buffer to its file atomically: a temporary file next to it,
// synced, given the file's permissions, then renamed over it. A symlink
// stays a symlink (its target is written). Returns an error message.
editor_save :: proc(e: ^Editor) -> string {
	if e.view != .File do return "this view is read-only"
	if e.refused != "" do return e.refused
	if e.readonly do return "a read-only copy: not saved"
	if doc_win_of(e) != nil {
		// a core document's view: the core writes it (doc_save), every view of it is saved then
		tab := e.tab_id
		err := doc_win_save(e)
		if editor_of(tab) != e do return err != "" ? err : DOC_TAB_GONE // its wait ran the tab's view_drop
		if err == "" {
			e.break_group = true
			app.redraw = true
		}
		return err
	}
	target := e.path
	if real := posix.realpath(strings.clone_to_cstring(e.path, context.temp_allocator), nil); real != nil {
		target = strings.clone(string(real), context.temp_allocator)
		posix.free(real)
	}
	mode := os.Permissions_Default_File
	if st, ok := disk_stamp(target); ok {
		mode = os.perm_number(int(st.mode))
		// the rename below would replace it anyway: say so instead
		if posix.access(strings.clone_to_cstring(target, context.temp_allocator), {.W_OK}) != .OK do return fmt.tprintf("%s is read-only (no write permission): not saved", filepath.base(target))
	}
	// never over a credentials or state file (Codex's sign-in, sessions, history; pi's, Claude's), nor
	// Codex's hooks, by any name: what the path leads to now, not only what it was when opened
	if core.settings_credential(e.path) || core.settings_credential(target) do return SAVE_REFUSED_CREDENTIAL
	if core.codex_view_only(e.path) || core.codex_view_only(target) do return SAVE_REFUSED_CODEX
	if core.doc_bundled(target) do return "not saved: Bundled with Deckhand · read-only"
	dir, base := filepath.split(target)
	tmp := fmt.tprintf("%s/.%s.deckhand-%d.tmp", dir, base, time.now()._nsec)
	f, err := os.open(tmp, {.Write, .Create, .Excl}, mode)
	if err != nil do return fmt.tprintf("cannot write %s: %v", dir, err)
	ok := true
	at := 0
	for at < tb_len(&e.buf) && ok {
		c := tb_chunk(&e.buf, at)
		n, werr := os.write(f, c)
		ok = werr == nil && n == len(c)
		at += len(c)
	}
	ok = ok && os.sync(f) == nil
	ok = ok && os.change_mode(tmp, mode) == nil // the umask may have narrowed it
	// our file's stamp, taken before the rename: a write that lands right
	// after it is someone else's (the next check sees a different stamp)
	saved, sok := fd_stamp(f)
	os.close(f)
	ok = ok && sok
	if !ok || os.rename(tmp, target) != nil {
		os.remove(tmp)
		return fmt.tprintf("could not save %s", e.path)
	}
	e.disk = saved
	e.disk_hash = buffer_hash(&e.buf)
	e.saved_group = len(e.undo) > 0 ? e.undo[len(e.undo) - 1].id : 0
	e.break_group = true
	e.missing = false
	editor_drop_disk_text(e)
	e.git.stale = true
	app.redraw = true
	return ""
}

editor_drop_disk_text :: proc(e: ^Editor) {
	delete(e.disk_text)
	e.disk_text = ""
	delete(e.disk_refused)
	e.disk_refused = ""
	e.disk_changed = false
}

// Loads the file again from scratch (it can no longer be shown, or the
// user reloads it): history, highlighting and the buffer start over; a
// file that cannot be shown leaves a read-only tab that says why.
editor_reopen :: proc(e: ^Editor) {
	path := strings.clone(e.path, context.temp_allocator)
	tab := e.tab_id
	doc_win_view_gone(e, close = true) // its view of the core's document, made again after the load
	if tab != 0 && editor_of(tab) != e do return // its wait ran the tab's view_drop: gone
	image_free(e)
	e.image_tab = false
	tb_destroy(&e.buf)
	syntax_close(&e.sx)
	editor_symbols_free(&e.sym_cache)
	ed_clear_history(e)
	editor_drop_disk_text(e)
	delete(e.path)
	delete(e.refused)
	delete(e.comment_file)
	delete(e.comment_file_of)
	e.path, e.refused = "", ""
	e.comment_file, e.comment_file_of = "", ""
	e.comment_file_tab, e.comment_file_ok = 0, false
	e.readonly = e.always_readonly
	e.cursor, e.anchor, e.top, e.top_sub, e.frac, e.scroll_x = 0, 0, 0, 0, 0, 0
	clear(&e.extra_cursors)
	e.mc_search_pos = -1
	e.saved_group = 0
	e.gen += 1
	e.git.stale = true
	editor_load(e, path)
	if e.tab_id != 0 && editor_of(e.tab_id) == e do doc_win_attach(e)
	app.redraw = true
}

// Looks at the file on disk: a clean buffer reloads, a dirty one gets the
// banner. Cheap when nothing changed (one stat).
editor_check_disk :: proc(e: ^Editor) {
	if e.image_tab {
		image_check_disk(e) // image_view.odin
		return
	}
	if e.view != .File || e.refused != "" do return
	st, ok := disk_stamp(e.path)
	if !ok {
		if !e.missing {
			e.missing = true
			app.redraw = true
		}
		return
	}
	was_missing := e.missing
	e.missing = false
	if !was_missing && st == e.disk do return
	e.disk = st
	data, _, refused := disk_read(e.path)
	if refused != "" {
		// became something we cannot show (binary, huge, not a file): keep
		// the buffer and ask; Reload then shows why instead of the bytes
		set_disk_text(e, "")
		delete(e.disk_refused)
		e.disk_refused = strings.clone(refused)
		e.disk_hash = 0
		return
	}
	defer delete(data)
	h := text_hash(data)
	if h == e.disk_hash && !was_missing {
		app.redraw = true
		return // touched, or our own save
	}
	if w := doc_win_of(e); w != nil {
		// a core document's view: the core follows the file (doc_client.odin)
		if w.pre < 0 && !w.inflight && buffer_hash(&e.buf) == h {
			doc_win_mark_clean(w) // it did already (its own check came first): the text is the file's
			return
		}
		// never over unsaved text, the view's or the core's (another client's edits)
		if !editor_dirty(e) && !w.core_dirty && !e.disk_changed {
			tab := e.tab_id
			if doc_win_reload(e) == "" || editor_of(tab) != e do return
		}
		set_disk_text(e, string(data))
		e.disk_hash = h
		return
	}
	if !editor_dirty(e) && !e.disk_changed {
		editor_reload_text(e, string(data))
		e.disk_hash = h
		return
	}
	set_disk_text(e, string(data))
	e.disk_hash = h
}

@(private = "file")
set_disk_text :: proc(e: ^Editor, text: string) {
	delete(e.disk_text)
	e.disk_text = strings.clone(text)
	e.disk_changed = true
	app.redraw = true
}

// Replaces the buffer's text with `text` as one undoable step that leaves it
// clean: only the changed middle is replaced, so the cursor, the selection
// and the scroll stay on the same text.
editor_reload_text :: proc(e: ^Editor, text: string) {
	old_len := tb_len(&e.buf)
	p := 0 // common prefix
	for p < old_len && p < len(text) {
		c := tb_chunk(&e.buf, p)
		k := min(len(c), len(text) - p)
		j := 0
		for j < k && c[j] == text[p + j] do j += 1
		p += j
		if j < k do break
	}
	s := 0 // common suffix, not overlapping the prefix
	for s < old_len - p && s < len(text) - p && tb_byte(&e.buf, old_len - 1 - s) == text[len(text) - 1 - s] do s += 1
	lo, hi := p, old_len - s
	ins := text[p:len(text) - s]
	if lo == hi && ins == "" do return
	map_pos :: proc(pos, lo, hi, n: int) -> int {
		if pos <= lo do return pos
		if pos >= hi do return pos + n - (hi - lo)
		return min(pos, lo + n)
	}
	a, c := map_pos(e.anchor, lo, hi, len(ins)), map_pos(e.cursor, lo, hi, len(ins))
	extras := make([]Ed_Cursor, len(e.extra_cursors), context.temp_allocator)
	for ec, i in e.extra_cursors {
		extras[i] = Ed_Cursor{
			pos      = map_pos(ec.pos, lo, hi, len(ins)),
			anchor   = map_pos(ec.anchor, lo, hi, len(ins)),
			goal_col = -1,
		}
	}
	top, sub, frac := e.top, e.top_sub, e.frac
	was_readonly := e.readonly
	e.readonly = false
	e.break_group = true
	ed_replace(e, lo, hi, ins, .Other)
	e.readonly = was_readonly
	e.break_group = true
	e.anchor, e.cursor = a, c
	clear(&e.extra_cursors)
	for ec in extras do append(&e.extra_cursors, ec)
	if len(e.extra_cursors) > 0 do ed_normalize_cursors(e)
	if len(e.undo) > 0 {
		g := &e.undo[len(e.undo) - 1]
		g.after = {e.anchor, e.cursor}
		delete(g.after_extra)
		g.after_extra = len(e.extra_cursors) > 0 ? slice.clone(e.extra_cursors[:]) : nil
	}
	e.top, e.top_sub, e.frac = min(top, tb_line_count(&e.buf) - 1), sub, frac
	e.follow = false
	e.saved_group = len(e.undo) > 0 ? e.undo[len(e.undo) - 1].id : 0
	// a huge change is not worth keeping as history
	if hi - lo + len(ins) > 8 << 20 do ed_clear_history(e)
}

// The banner's Reload: the disk version replaces the buffer (undoable).
editor_take_disk :: proc(e: ^Editor) {
	if !e.disk_changed do return
	if e.disk_refused != "" {
		editor_reopen(e) // not showable now: the tab says why
		return
	}
	if doc_win_of(e) != nil {
		// the core's document takes the file now (it reads it again: the newest)
		tab := e.tab_id
		if doc_win_reload(e) == "" || editor_of(tab) != e do return
	}
	if e.disk_text != "" || tb_len(&e.buf) > 0 do editor_reload_text(e, e.disk_text)
	e.disk_hash = text_hash(transmute([]u8)e.disk_text)
	editor_drop_disk_text(e)
}

// The banner's Keep mine: the buffer stays (dirty); saving overwrites the file.
editor_keep_mine :: proc(e: ^Editor) {
	editor_drop_disk_text(e)
	e.saved_group = max(u64) // dirty until saved, even after undoing back
	doc_win_keep(e) // a core document's: its conflict and its other views' banners too
	app.redraw = true
}
