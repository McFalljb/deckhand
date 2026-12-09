package main

// Evidence refs on Atlas cards: `sess_<16hex>#turn` chips, and the one Evidence panel open per page,
// under the card whose chip was clicked. The panel reads a few turns around the cited one with
// memory_read_session (local user only; redacted and data-fenced by the core, never a path).
//
// API for any Atlas card: atlas_evidence_chips(owner, refs, w, id_name) draws the chips (owner: a
// stable key for the card, such as its proposal or Case id); atlas_evidence_panel(owner, w) draws the
// panel when that card owns it. Esc or Close closes it; opening another ref replaces it.

import "base:runtime"
import "core:fmt"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:time"
import "core"
import clay "../build/clay-odin"

ATLAS_EVIDENCE_CONTEXT :: 2 // turns read either side of the cited one
ATLAS_EVIDENCE_MORE :: 5 // turns each Show more reads
ATLAS_EVIDENCE_CHIPS_MAX :: 8 // chips per card (the rest: "+N more")
ATLAS_EVIDENCE_TIMEOUT :: 30 * time.Second
ATLAS_EVIDENCE_TURN_CAP :: 1500 // bytes of one turn laid out (the core caps a read at 32 KiB)

@(private = "file")
Atlas_Evidence_Chip :: struct {
	owner: string, // heap
	ref:   string, // heap
}

// What memory_read_session answers (the window reads only these keys).
@(private = "file")
Atlas_Evidence_Read :: struct {
	harness:       string `json:"harness"`,
	date:          string `json:"date"`,
	project:       string `json:"project"`,
	title:         string `json:"title"`,
	returned_from: int    `json:"returned_from"`,
	returned_to:   int    `json:"returned_to"`,
	turn_count:    int    `json:"turn_count"`,
	next_turn:     int    `json:"next_turn"`,
	stale_ref:     bool   `json:"stale_ref"`,
	content:       string `json:"content"`,
}

Atlas_Evidence :: struct {
	chips:          [dynamic]Atlas_Evidence_Chip, // the last layout's chips: what a click opens
	owner:          string, // heap: the card the panel is open under ("" = closed)
	drawn:          bool, // the last layout drew it (its card is on the current Atlas tab): Esc closes it
	ref:            string, // heap: the chip clicked
	session_id:     string, // heap
	cite_from:      int,
	cite_to:        int,
	meta:           string, // heap: harness · date · project
	body:           string, // heap: the turns read so far ("[Turn N]" lines start each)
	first_turn:     int,
	last_turn:      int,
	next_turn:      int,    // the next turn Show more reads; 0: none left
	stale:          bool,
	err:            string, // heap
	loading:        bool,
	appending:      bool,
	async:          Client_Async,
	wait_req:       u64, // a pending read: its Finished_Event carries the reply
	wait_since:     time.Tick,
	calling:        bool, // in a synchronous (in-process) call: a Finished_Event may come first
	mu:             sync.Mutex,
	early:          [dynamic]core.Finished_Event, // heap results that came while calling
	finished:       core.Result, // heap clone, when finished_ready
	finished_ready: bool,
}

atlas_ev: Atlas_Evidence

// ---- refs ----

// "sess_<16hex>", "sess_<16hex>#<turn>", "#<a>-<b>" or "#<turn>@<6hex>": the session handle and the
// cited turns (0, 0: none named).
atlas_evidence_parse :: proc(ref: string) -> (sid: string, from, to: int, ok: bool) {
	r := strings.trim_space(ref)
	spec := ""
	sid = r
	if h := strings.index_byte(r, '#'); h >= 0 {
		sid, spec = r[:h], r[h + 1:]
	}
	if !strings.has_prefix(sid, "sess_") || len(sid) != 5 + 16 do return "", 0, 0, false
	for c in sid[5:] {
		if !((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f')) do return "", 0, 0, false
	}
	if at := strings.index_byte(spec, '@'); at >= 0 do spec = spec[:at]
	if spec == "" do return sid, 0, 0, true
	a, b := spec, spec
	if d := strings.index_byte(spec, '-'); d >= 0 do a, b = spec[:d], spec[d + 1:]
	fa, aok := strconv.parse_int(a, 10)
	fb, bok := strconv.parse_int(b, 10)
	if !aok || !bok || fa < 1 || fb < fa do return sid, 0, 0, true
	return sid, fa, fb, true
}

// The chip's text: the handle's first 8 hex digits and the turns ("sess_8879d3a3#14").
atlas_evidence_label :: proc(ref: string) -> string {
	sid, from, to, ok := atlas_evidence_parse(ref)
	if !ok do return ref
	short := sid[:13]
	if from == 0 do return short
	if to > from do return fmt.tprintf("%s#%d-%d", short, from, to)
	return fmt.tprintf("%s#%d", short, from)
}

// The valid refs of a comma-separated list (a memory note's refs).
atlas_evidence_split_csv :: proc(csv: string, allocator := context.temp_allocator) -> []string {
	out := make([dynamic]string, 0, 4, allocator)
	rest := csv
	for tok in strings.split_iterator(&rest, ",") {
		t := strings.trim_space(tok)
		if _, _, _, ok := atlas_evidence_parse(t); ok do append(&out, t)
	}
	return out[:]
}

// ---- state ----

atlas_evidence_is_open :: proc() -> bool {
	return atlas_ev.owner != ""
}

// Open and drawn by the last layout: what Esc closes (a panel left on another Atlas tab is not).
atlas_evidence_is_shown :: proc() -> bool {
	return atlas_ev.owner != "" && atlas_ev.drawn
}

@(private = "file")
atlas_evidence_set :: proc(dst: ^string, val: string) {
	heap := runtime.heap_allocator()
	next := val != "" ? strings.clone(val, heap) : ""
	delete(dst^, heap)
	dst^ = next
}

// Before each layout (atlas_page_sync): the chips are registered again as they are drawn.
atlas_evidence_frame_begin :: proc() {
	atlas_ev.drawn = false
	heap := runtime.heap_allocator()
	for c in atlas_ev.chips {
		delete(c.owner, heap)
		delete(c.ref, heap)
	}
	clear(&atlas_ev.chips)
}

@(private = "file")
atlas_evidence_drop_early :: proc() {
	for e in atlas_ev.early do core.result_free(e.result)
	clear(&atlas_ev.early)
	if atlas_ev.finished_ready do core.result_free(atlas_ev.finished)
	atlas_ev.finished = {}
	atlas_ev.finished_ready = false
}

atlas_evidence_close :: proc() {
	client_async_drop(&atlas_ev.async)
	sync.lock(&atlas_ev.mu)
	atlas_evidence_drop_early()
	atlas_ev.wait_req = 0
	sync.unlock(&atlas_ev.mu)
	for s in ([]^string{&atlas_ev.owner, &atlas_ev.ref, &atlas_ev.session_id, &atlas_ev.meta, &atlas_ev.body, &atlas_ev.err}) do atlas_evidence_set(s, "")
	atlas_ev.cite_from, atlas_ev.cite_to = 0, 0
	atlas_ev.first_turn, atlas_ev.last_turn, atlas_ev.next_turn = 0, 0, 0
	atlas_ev.stale, atlas_ev.loading, atlas_ev.appending = false, false, false
	app.redraw = true
}

// Everything, chips too (atlas_page_cleanup).
atlas_evidence_cleanup :: proc() {
	atlas_evidence_close()
	atlas_evidence_frame_begin()
	delete(atlas_ev.chips)
	delete(atlas_ev.early)
	atlas_ev.chips = {}
	atlas_ev.early = {}
}

// Opens the panel under owner's card at ref (the same chip again closes it).
atlas_evidence_open :: proc(owner, ref: string) {
	if atlas_ev.owner == owner && atlas_ev.ref == ref {
		atlas_evidence_close()
		return
	}
	owner_t := strings.clone(owner, context.temp_allocator)
	ref_t := strings.clone(ref, context.temp_allocator)
	atlas_evidence_close()
	sid, from, to, ok := atlas_evidence_parse(ref_t)
	atlas_evidence_set(&atlas_ev.owner, owner_t)
	atlas_evidence_set(&atlas_ev.ref, ref_t)
	if !ok {
		atlas_evidence_set(&atlas_ev.err, "This is not a session reference Deckhand can open.")
		return
	}
	atlas_evidence_set(&atlas_ev.session_id, sid)
	atlas_ev.cite_from, atlas_ev.cite_to = from, to
	if from == 0 {
		atlas_evidence_read(1, 1 + 2 * ATLAS_EVIDENCE_CONTEXT)
	} else {
		atlas_evidence_read(max(1, from - ATLAS_EVIDENCE_CONTEXT), to + ATLAS_EVIDENCE_CONTEXT)
	}
}

atlas_evidence_more :: proc() {
	if atlas_ev.loading || atlas_ev.next_turn <= 0 || atlas_ev.session_id == "" do return
	atlas_evidence_read(atlas_ev.next_turn, atlas_ev.next_turn + ATLAS_EVIDENCE_MORE - 1, append_ = true)
}

@(private = "file")
atlas_evidence_read :: proc(from, to: int, append_ := false) {
	atlas_ev.loading = true
	atlas_ev.appending = append_
	atlas_evidence_set(&atlas_ev.err, "")
	app.redraw = true
	cmd := core.Memory_Read_Session{session_id = strings.clone(atlas_ev.session_id, context.temp_allocator), from_turn = from, to_turn = to}
	if client.sock == nil {
		// in process: answered at once, or pending with the request id its Finished_Event names
		atlas_ev.calling = true
		r, rid := ui_send_user_cmd(cmd, 0)
		atlas_ev.calling = false
		atlas_evidence_reply(r, rid)
		return
	}
	if _, _, err := client_async_start(&atlas_ev.async, cmd); err != "" {
		atlas_evidence_fail(err)
	}
}

@(private = "file")
atlas_evidence_fail :: proc(msg: string) {
	atlas_ev.loading = false
	atlas_ev.appending = false
	plain := msg
	switch {
	case strings.contains(msg, "not found or out of scope"):
		plain = "This session is not in Deckhand's search index on this Mac, or it belongs to a project or account this window cannot read."
	case strings.contains(msg, "already in flight") || strings.contains(msg, "too many concurrent"):
		plain = "Another session is still being read. Try again in a moment."
	case strings.contains(msg, "shutting down"):
		plain = "Deckhand's search index is shutting down. Try again once it restarts."
	case msg == "":
		plain = "Could not read this session."
	case !strings.has_prefix(msg, "Timed out") && msg != LOST_NOTE:
		plain = fmt.tprintf("Could not read this session: %s", msg)
	}
	atlas_evidence_set(&atlas_ev.err, plain)
	app.redraw = true
}

@(private = "file")
atlas_evidence_reply :: proc(r: core.Result, rid: u64) {
	if !r.ok {
		atlas_evidence_fail(r.error)
		return
	}
	if r.pending {
		if rid == 0 {
			atlas_evidence_fail("")
			return
		}
		sync.lock(&atlas_ev.mu)
		atlas_ev.wait_req = rid
		atlas_ev.wait_since = time.tick_now()
		for e, i in atlas_ev.early { // it finished while the call was still returning
			if e.request_id != rid do continue
			atlas_ev.finished = e.result
			atlas_ev.finished_ready = true
			ordered_remove(&atlas_ev.early, i)
			break
		}
		for e in atlas_ev.early do core.result_free(e.result)
		clear(&atlas_ev.early)
		sync.unlock(&atlas_ev.mu)
		return
	}
	atlas_evidence_apply(r.data)
}

@(private = "file")
atlas_evidence_apply :: proc(data: string) {
	rd: Atlas_Evidence_Read
	if ok, _ := core.atlas_wire_decode(data, &rd); !ok {
		atlas_evidence_fail("")
		return
	}
	text := strings.trim_space(rd.content)
	text = strings.trim_prefix(text, core.MEMORY_FENCE_START)
	text = strings.trim_suffix(text, core.MEMORY_FENCE_END)
	text = strings.trim_space(text)
	if atlas_ev.appending && atlas_ev.body != "" {
		if text != "" do atlas_evidence_set(&atlas_ev.body, fmt.tprintf("%s\n\n%s", atlas_ev.body, text))
	} else {
		atlas_evidence_set(&atlas_ev.body, text)
		atlas_ev.first_turn = rd.returned_from
		parts := make([dynamic]string, 0, 3, context.temp_allocator)
		if rd.harness != "" do append(&parts, rd.harness)
		if rd.date != "" do append(&parts, rd.date)
		if rd.project != "" do append(&parts, rd.project)
		atlas_evidence_set(&atlas_ev.meta, strings.join(parts[:], " · ", context.temp_allocator))
		atlas_ev.stale = rd.stale_ref
	}
	if rd.returned_to > 0 do atlas_ev.last_turn = rd.returned_to
	atlas_ev.next_turn = rd.next_turn
	if atlas_ev.next_turn == 0 && rd.turn_count > atlas_ev.last_turn && atlas_ev.last_turn > 0 do atlas_ev.next_turn = atlas_ev.last_turn + 1
	if atlas_ev.body == "" && !atlas_ev.appending do atlas_evidence_set(&atlas_ev.err, "No text was recorded for these turns.")
	atlas_ev.loading = false
	atlas_ev.appending = false
	app.redraw = true
}

// A pending read's end (main.odin's test_event: the core's Finished_Event).
atlas_evidence_on_event :: proc(ev: core.Event) {
	f, ok := ev.(core.Finished_Event)
	if !ok do return
	sync.lock(&atlas_ev.mu)
	defer sync.unlock(&atlas_ev.mu)
	if atlas_ev.wait_req != 0 && f.request_id == atlas_ev.wait_req {
		if atlas_ev.finished_ready do core.result_free(atlas_ev.finished)
		atlas_ev.finished = core.result_clone(f.result, runtime.heap_allocator())
		atlas_ev.finished_ready = true
		app.redraw = true
		return
	}
	if atlas_ev.calling && len(atlas_ev.early) < 4 {
		if atlas_ev.early.allocator.procedure == nil do atlas_ev.early.allocator = runtime.heap_allocator()
		append(&atlas_ev.early, core.Finished_Event{request_id = f.request_id, result = core.result_clone(f.result, runtime.heap_allocator())})
	}
}

// Per tick (atlas_page_tick): a separate core's reply, a pending read's end, or a timeout.
atlas_evidence_poll :: proc() -> bool {
	changed := false
	if atlas_ev.async.active {
		rid := client.pending[atlas_ev.async.req_id] or_else 0 // taken with the result: read it first
		status, r := client_async_poll(&atlas_ev.async, ATLAS_EVIDENCE_TIMEOUT)
		#partial switch status {
		case .Done:
			atlas_evidence_reply(r, rid)
			changed = true
		case .Lost:
			atlas_evidence_fail(LOST_NOTE)
			changed = true
		case .Timed_Out:
			atlas_evidence_fail("Timed out reading this session.")
			changed = true
		}
	}
	sync.lock(&atlas_ev.mu)
	res, ready := atlas_ev.finished, atlas_ev.finished_ready
	timed_out := !ready && atlas_ev.wait_req != 0 && time.tick_since(atlas_ev.wait_since) >= ATLAS_EVIDENCE_TIMEOUT
	if ready || timed_out {
		atlas_ev.finished = {}
		atlas_ev.finished_ready = false
		atlas_ev.wait_req = 0
	}
	sync.unlock(&atlas_ev.mu)
	if ready {
		r := core.result_clone(res, context.temp_allocator)
		core.result_free(res)
		atlas_evidence_reply(r, 0)
		changed = true
	} else if timed_out {
		atlas_evidence_fail("Timed out reading this session.")
		changed = true
	}
	return changed
}

// ---- drawing ----

// label ("Evidence:") and a chip per ref; a click opens the panel under owner's card. id_name keeps
// the chips' element ids apart from another view's (e.g. "atlas_ev_inb").
atlas_evidence_chips :: proc(owner: string, refs: []string, w: f32, id_name: string, id_base: u32, label := "Evidence:") {
	if len(refs) == 0 do return
	th := theme()
	heap := runtime.heap_allocator()
	n := min(len(refs), ATLAS_EVIDENCE_CHIPS_MAX)
	labels := make([]string, n, context.temp_allocator)
	widths := make([dynamic]f32, 0, n + 2, context.temp_allocator)
	append(&widths, text_w(label, FONT_UI_SMALL))
	for i in 0 ..< n {
		labels[i] = clip(atlas_evidence_label(refs[i]), max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL)
		append(&widths, atlas_pill_w(labels[i]))
	}
	more := len(refs) - n
	more_s := more > 0 ? fmt.tprintf("+%d more", more) : ""
	if more > 0 do append(&widths, text_w(more_s, FONT_UI_SMALL))
	for row in ui_flow_rows(widths[:], w, px(SP_1)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			for k in row[0] ..< row[1] {
				switch {
				case k == 0:
					clay.TextDynamic(label, txt_single(th.text_secondary, FONT_UI_SMALL))
				case k <= n:
					i := k - 1
					reg := len(atlas_ev.chips)
					append(&atlas_ev.chips, Atlas_Evidence_Chip{owner = strings.clone(owner, heap), ref = strings.clone(refs[i], heap)})
					open := atlas_ev.owner == owner && atlas_ev.ref == refs[i]
					atlas_pill_btn(clay.ID(id_name, id_base * ATLAS_EVIDENCE_CHIPS_MAX + u32(i)), labels[i], {what = .Evidence_Open, idx = reg}, active = open)
				case:
					clay.TextDynamic(more_s, txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
		}
	}
}

// The turns read, under owner's card (nothing unless that card owns the panel).
atlas_evidence_panel :: proc(owner: string, w: f32) {
	if owner == "" || atlas_ev.owner != owner do return
	atlas_ev.drawn = true
	th := theme()
	inner := max(px(80), w - px(2 * SP_2))
	if clay.UI(clay.ID("atlas_ev_panel"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_app),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		head := fmt.tprintf("Evidence · %s", atlas_evidence_label(atlas_ev.ref))
		close_w := atlas_pill_w("Close")
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.TextDynamic(clip(head, max(px(40), inner - close_w - px(SP_2)), FONT_UI_SMALL | WEIGHT_BOLD), txt_single(th.text, FONT_UI_SMALL | WEIGHT_BOLD))
			spacer()
			atlas_pill_btn(clay.ID("atlas_ev_close"), "Close", {what = .Evidence_Close})
		}
		if atlas_ev.meta != "" do atlas_wrap_text(atlas_ev.meta, inner, th.text_muted, 2)
		if atlas_ev.stale do atlas_wrap_text("This turn has changed since it was cited.", inner, th.waiting, 2)
		if atlas_ev.loading && !atlas_ev.appending {
			clay.Text("Reading the session…", txt_single(th.text_muted, FONT_UI_SMALL))
		}
		if atlas_ev.err != "" do ui_err_line(atlas_ev.err, inner, max_lines = 3)
		if atlas_ev.body != "" && !(atlas_ev.loading && !atlas_ev.appending) {
			atlas_evidence_turns(atlas_ev.body, inner)
			if atlas_ev.next_turn > 0 {
				if atlas_ev.loading {
					atlas_updating_label()
				} else {
					atlas_pill_btn(clay.ID("atlas_ev_more"), "Show more", {what = .Evidence_More})
				}
			}
			atlas_wrap_text("A redacted excerpt from Deckhand's local search index.", inner, th.text_muted, 2)
		}
	}
}

@(private = "file")
atlas_evidence_turns :: proc(body: string, w: f32) {
	th := theme()
	Turn :: struct {
		n:    int,
		text: string,
	}
	turns := make([dynamic]Turn, 0, 8, context.temp_allocator)
	cur := Turn{}
	started := false
	start, off := 0, 0
	rest := body
	for line in strings.split_lines_iterator(&rest) {
		line_start := off
		off = min(off + len(line) + 1, len(body))
		l := strings.trim_space(line)
		if strings.has_prefix(l, "[Turn ") && strings.has_suffix(l, "]") {
			if n, ok := strconv.parse_int(l[6:len(l) - 1], 10); ok {
				if started do append(&turns, Turn{cur.n, strings.trim_space(body[start:line_start])})
				cur, started, start = Turn{n = n}, true, off
				continue
			}
		}
		if !started do cur, started, start = Turn{}, true, line_start
	}
	if started do append(&turns, Turn{cur.n, strings.trim_space(body[start:])})
	for t in turns {
		cited := atlas_ev.cite_from > 0 && t.n >= atlas_ev.cite_from && t.n <= atlas_ev.cite_to
		if t.n > 0 {
			lbl := cited ? fmt.tprintf("Turn %d · cited", t.n) : fmt.tprintf("Turn %d", t.n)
			clay.TextDynamic(lbl, txt_single(cited ? th.accent : th.text_secondary, FONT_UI_SMALL | WEIGHT_BOLD))
		}
		text := t.text
		if len(text) > ATLAS_EVIDENCE_TURN_CAP do text = fmt.tprintf("%s…", core.cut_utf8(text, ATLAS_EVIDENCE_TURN_CAP))
		if text != "" do atlas_wrap_text(text, w, cited ? th.text : th.text_secondary, cited ? 14 : 6)
	}
}

atlas_evidence_click :: proc(h: Hit_Atlas) -> bool {
	#partial switch h.what {
	case .Evidence_Open:
		if h.idx >= 0 && h.idx < len(atlas_ev.chips) {
			c := atlas_ev.chips[h.idx]
			atlas_evidence_open(c.owner, c.ref)
		}
	case .Evidence_More:
		atlas_evidence_more()
	case .Evidence_Close:
		atlas_evidence_close()
	case:
		return false
	}
	return true
}
