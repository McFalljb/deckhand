package core

// One worker for the attached browser. Its inputs are owned snapshots, never
// a live Doc or a path. Only the core tick may accept a result and publish it.
import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:sync"
import "core:thread"
import "../syntax"

DOC_SYNTAX_MAX :: 512 << 10 // input bytes and (independently) maximum wire frame

Doc_Syntax :: struct {
	client, link, rev: u64,
	tokens: []u8, // token per textarea UTF-16 unit, CRLF folded to LF
	outline: []Ui_Outline_Symbol,
}

Doc_Syntax_Job :: struct {
	id: Doc_Id,
	lang: ^syntax.Language,
	text: string,
	prev, result: Doc_Syntax,
	frame: string,
	worker: ^thread.Thread,
	large: bool,
	reset: bool, // core only: doc_open/detach invalidated prev, not just this revision
	cancel, done: bool, // atomic
}

@(private = "package")
doc_syntax_job: ^Doc_Syntax_Job

@(private = "file")
doc_syntax_next: int

@(private = "file")
doc_syntax_free :: proc(code: ^Doc_Syntax) {
	h := runtime.heap_allocator()
	for s in code.outline do delete(s.name, h)
	delete(code.outline, h)
	delete(code.tokens, h)
	code^ = {}
}

// A new doc_open needs a full frame even if this browser already saw this rev.
doc_syntax_reset :: proc(d: ^Doc) {
	if j := doc_syntax_job; j != nil && j.id == d.id {
		j.reset = true
		sync.atomic_store(&j.cancel, true)
	}
	doc_syntax_free(&d.code)
}

@(private = "package")
doc_syntax_attached :: proc(d: ^Doc, client: u64, tab: u64 = 0) -> bool {
	// A split can have several attached tabs but only one interactive bit.
	interactive, attached := false, tab == 0
	for a in d.attachments {
		if a.client.kind != .Web || a.client.link_serial != client do continue
		interactive ||= a.interactive
		attached ||= a.tab_id == tab
	}
	return interactive && attached
}

// Borrowed by exactly one Lua view projection. No symbol names in State or events.
doc_syntax_outline :: proc(tab: u64) -> []Ui_Outline_Symbol {
	caller, ok := window_link_doc_caller()
	if !ok || !caller.web || tab == 0 do return nil
	client := doc_client_of(caller).link_serial
	for row in state.docs {
		attached := false
		for id in row.tabs do if id == tab do attached = true
		if !attached do continue
		d := doc_find(row.id)
		if d == nil || !doc_syntax_attached(d, client, tab) do continue
		// While reparsing, the worker owns the immutable last delivery.
		code := &d.code
		if j := doc_syntax_job; j != nil && j.id == d.id && !j.reset do code = &j.prev
		if code.client != client || code.link != window_link_serial() || len(code.outline) == 0 do continue
		if _, err := doc_path_for(d.key.path, caller); err == "" do return code.outline
	}
	return nil
}

// Keep the unchanged prefix and suffix even when edits shift the suffix.
// Each run is (length << 4) | Syntax_Token. No source, names or paths here:
// the same result's symbols travel via the existing files.outline_symbols.
@(private = "file")
doc_syntax_frame :: proc(j: ^Doc_Syntax_Job) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"doc.syntax","doc_id":%d,"rev":%d`, PROTOCOL_VERSION, u64(j.id), j.result.rev)
	tokens, old := j.result.tokens, j.prev.tokens
	off := strings.builder_len(b)
	if len(tokens) > 0 {
		lo, hi, end := 0, len(tokens), len(old)
		if len(old) > 0 {
			for lo < min(hi, end) && tokens[lo] == old[lo] do lo += 1
			for hi > lo && end > lo && tokens[hi-1] == old[end-1] do hi, end = hi-1, end-1
			fmt.sbprintf(&b, `,"base":%d,"at":%d,"del":%d`, j.prev.rev, lo, end-lo)
		}
		strings.write_string(&b, `,"runs":[`)
		for i := lo; i < hi; {
			k := i+1
			for k < hi && tokens[k] == tokens[i] do k += 1
			if i > lo do strings.write_byte(&b, ',')
			strings.write_int(&b, (k-i)<<4 | int(tokens[i]))
			if strings.builder_len(b) > DOC_SYNTAX_MAX-2 do break
			i = k
		}
		if strings.builder_len(b) <= DOC_SYNTAX_MAX-2 {
			strings.write_string(&b, "]}")
			return strings.clone(strings.to_string(b))
		}
		delete(j.result.tokens)
		j.result.tokens = nil
		j.large = true
	}
	reason := j.large ? "large" : "unavailable"
	return strings.concatenate({strings.to_string(b)[:off], `,"off":true,"reason":"`, reason, `"}`})
}

@(private = "file")
doc_syntax_worker :: proc(j: ^Doc_Syntax_Job) {
	context.allocator = runtime.heap_allocator()
	defer {
		delete(j.text)
		free_all(context.temp_allocator)
		sync.atomic_store(&j.done, true)
		if platform.wake != nil do platform.wake()
	}
	if j.text != "" && !sync.atomic_load(&j.cancel) {
		// Tree-sitter counts LF rows. Match the textarea on lone CRs too,
		// in the worker's private copy without shifting byte offsets.
		bytes := transmute([]u8)j.text
		for ch, i in bytes do if ch == '\r' && (i+1 == len(bytes) || bytes[i+1] != '\n') do bytes[i] = '\n'
		source := syntax.snapshot(j.text)
		sx: syntax.Syntax
		syntax.syntax_open(&sx, j.lang, &source, &j.cancel)
		defer syntax.syntax_close(&sx)
		scratch: [dynamic]u8
		defer delete(scratch)
		toks := syntax.syntax_tokens(&sx, &source, 0, len(j.text), &scratch)
		if sync.atomic_load(&j.cancel) do return
		if len(toks) > 0 {
			units := make([]u8, len(toks))
			n := 0
			for r, at in j.text {
				if r == '\r' && at+1 < len(j.text) && j.text[at+1] == '\n' do continue
				units[n] = u8(toks[at]); n += 1
				if r > 0xffff {units[n] = u8(toks[at]); n += 1}
			}
			j.result.tokens = units[:n]
			syms := syntax.editor_symbols_extract(j.lang, &sx, &source)
			j.result.outline = make([]Ui_Outline_Symbol, len(syms))
			for s, i in syms {
				j.result.outline[i] = {strings.clone(cut_utf8(s.name, 160)), syntax.SYMBOL_KIND_LABELS[s.kind], s.line, s.end_line, s.depth}
			}
		}
	}
	if !sync.atomic_load(&j.cancel) do j.frame = doc_syntax_frame(j)
}

// One result or launch per tick. Check reach again at delivery, including
// device and connection identity (a reconnect has no base for a splice).
doc_syntax_tick :: proc(docs: []^Doc, shutdown := false) {
	caller, ok := window_link_doc_caller()
	web := ok && caller.web && !shutdown
	client := web ? doc_client_of(caller).link_serial : 0
	link := window_link_serial()
	if j := doc_syntax_job; j != nil {
		d := doc_find(j.id)
		attached := web && d != nil && !j.reset && j.result.client == client && j.result.link == link && doc_syntax_attached(d, client)
		current := attached && j.result.rev == d.rev
		if !current do sync.atomic_store(&j.cancel, true)
		if !shutdown && !sync.atomic_load(&j.done) do return
		thread.join(j.worker)
		thread.destroy(j.worker)
		if current && !sync.atomic_load(&j.cancel) {
			if _, err := doc_path_for(d.key.path, caller); err == "" && window_link_send_doc(j.frame) {
				d.code, j.result = j.result, {}
			} else {
				d.code = {client = client, link = link, rev = d.rev}
			}
			ui_sup.sent_version = ~state.version
			view_stream_mark_dirty() // its outline goes to a view.subscribe client too (view_stream.odin)
		} else if attached && j.result.rev != d.rev {
			// Still the same reader: its next splice uses the last delivery.
			d.code, j.prev = j.prev, {}
		}
		doc_syntax_free(&j.prev)
		doc_syntax_free(&j.result)
		delete(j.frame, runtime.heap_allocator())
		free(j, runtime.heap_allocator())
		doc_syntax_job = nil
	}
	if !web do return
	for offset in 0 ..< len(docs) {
		i := (doc_syntax_next + offset) % len(docs)
		d := docs[i]
		if !doc_syntax_attached(d, client) do continue
		if d.code.client != client || d.code.link != link do doc_syntax_free(&d.code)
		if d.code.client == client && d.code.rev == d.rev do continue
		lang := syntax.language_for_path(d.key.path)
		if _, err := doc_path_for(d.key.path, caller); lang == nil || err != "" {
			doc_syntax_free(&d.code)
			d.code = {client = client, link = link, rev = d.rev}
			continue
		}
		h := runtime.heap_allocator()
		j := new_clone(Doc_Syntax_Job{id = d.id, lang = lang, prev = d.code, result = {client = client, link = link, rev = d.rev}}, h)
		j.large = tb_len(&d.buf) > DOC_SYNTAX_MAX
		if !j.large do j.text = tb_text(&d.buf, h)
		doc_syntax_next = i + 1
		j.worker = thread.create_and_start_with_poly_data(j, doc_syntax_worker)
		if j.worker == nil {
			delete(j.text, h)
			free(j, h)
			doc_syntax_free(&d.code)
			d.code = {client = client, link = link, rev = d.rev}
			return
		}
		d.code, doc_syntax_job = {}, j
		return
	}
}
