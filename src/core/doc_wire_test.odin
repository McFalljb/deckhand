package core

// doc.patch on the link (doc_wire.odin): a batch goes to the attached link only when that link's
// own client has a view of the document, never to the client whose doc_edit it is (its reply is
// its ack), never to a hub, never for a file outside the link's reach; its origin_serial and
// doc_open's link_serial are the exact u64 (as decimal strings) and parse back.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:thread"
import cw "../corewire"

@(private = "file")
dw_env :: proc(t: ^testing.T) -> (dir: string, a: runtime.Allocator) {
	a = tk_state(t)
	context.allocator = a
	testing.cleanup(t, proc(_: rawptr) {
		doc_service_reset()
		working_sets_reset()
		workspace_ids_reset()
	}, nil)
	dir = tk_dir(t, "docwire")
	tk_env(t, "DECKHAND_DATA_DIR", strings.concatenate({dir, "/data"}, context.temp_allocator))
	tk_env(t, "PI_CODING_AGENT_DIR", strings.concatenate({dir, "/agent"}, context.temp_allocator))
	workspace_ids_reset()
	append(&state.projects, Project{id = 1, group = .Projects, cwd = strings.clone(dir)})
	return
}

@(private = "file")
dw_open :: proc(t: ^testing.T, path: string, caller: Caller, tab: u64 = 0, loc := #caller_location) -> (id: u64, reply: Doc_Open_Reply) {
	r := run_command(Doc_Open{path = path, tab_id = tab, attach = true}, caller)
	if !testing.expectf(t, r.ok, "doc_open %s: %s", path, r.error, loc = loc) do return
	ok: bool
	reply, ok = doc_open_reply_parse(r.data)
	testing.expectf(t, ok, "doc_open's reply reads: %s", r.data, loc = loc)
	return reply.doc_id, reply
}

@(private = "file")
dw_edit :: proc(id, base: u64, op: Doc_Op, caller: Caller) -> Result {
	return run_command(Doc_Edit{doc_id = id, base_rev = base, ops = {doc_op_json(op)}}, caller)
}

// The doc.patch frames the in-process window got since the last call.
@(private = "file")
dw_window_patches :: proc(end: cw.Mem_End) -> []Doc_Patch_Msg {
	out := make([dynamic]Doc_Patch_Msg, context.temp_allocator)
	for {
		f, err := cw.mem_recv(end, context.temp_allocator)
		if err != .None do break
		text := string(f.payload)
		if !strings.contains(text, `"doc.patch"`) do continue
		m, ok := doc_patch_parse(text)
		if ok do append(&out, m)
	}
	return out[:]
}

@(private = "file")
dw_sock_patches :: proc(s: ^cw.Sock_Transport) -> []Doc_Patch_Msg {
	out := make([dynamic]Doc_Patch_Msg, context.temp_allocator)
	for {
		f, err := cw.sock_recv(s, context.temp_allocator)
		if err != .None do break
		m, ok := doc_patch_parse(string(f.payload))
		if ok do append(&out, m)
	}
	return out[:]
}

@(test)
doc_wire_patch_goes_to_attached_non_originators :: proc(t: ^testing.T) {
	dir, a := dw_env(t)
	context.allocator = a
	shared := strings.concatenate({dir, "/shared.txt"}, context.temp_allocator)
	web_only := strings.concatenate({dir, "/web_only.txt"}, context.temp_allocator)
	tk_write(shared, "hello\n")
	tk_write(web_only, "w\n")
	ui := Caller{kind = .UI}
	web := Caller{kind = .UI, web = true, web_device = web_device_key("dev-a")}
	agent := Caller{kind = .Script}
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()

	id, nat := dw_open(t, shared, ui, tab = 7)
	_, wr := dw_open(t, shared, web)
	// each caller's own serial, exactly (a browser's is past 2^53: a string, not a JSON number)
	testing.expect_value(t, nat.link_serial, doc_client_of(ui).link_serial)
	testing.expect_value(t, wr.link_serial, doc_client_of(web).link_serial)
	testing.expect(t, wr.link_serial > 1 << 53, "the browser's serial is past what a JSON number holds")
	wid, _ := dw_open(t, web_only, web)
	_ = dw_window_patches(end)

	// the window's own edit: acked by its reply, no patch to it
	testing.expect(t, dw_edit(id, 0, {at = 5, ins = "!"}, ui).ok)
	testing.expect_value(t, len(dw_window_patches(end)), 0)
	// the browser's: to the window, as applied, with the browser's serial
	testing.expect(t, dw_edit(id, 1, {at = 0, ins = "> "}, web).ok)
	got := dw_window_patches(end)
	if testing.expect_value(t, len(got), 1) {
		m := got[0]
		testing.expect(t, m.doc_id == id && m.rev == 2 && m.dirty && m.saved_rev == 0 && !m.resnap, fmt.tprint(m))
		testing.expect_value(t, m.origin_serial, doc_client_of(web).link_serial)
		testing.expect(t, len(m.ops) == 1 && m.ops[0] == Doc_Op{at = 0, del = 0, ins = "> "}, fmt.tprint(m.ops))
	}
	// an agent with no view of it: to the window (which has one)
	testing.expect(t, dw_edit(id, 2, {at = 0, del = 2}, agent).ok)
	testing.expect_value(t, len(dw_window_patches(end)), 1)
	// a document the window has no view of: nothing
	testing.expect(t, dw_edit(wid, 0, {at = 0, ins = "x"}, web).ok)
	testing.expect_value(t, len(dw_window_patches(end)), 0)
	// the window's own undo: it comes back to it (it has not got its text otherwise)
	testing.expect(t, run_command(Doc_Undo{doc_id = id}, ui).ok)
	got = dw_window_patches(end)
	testing.expect(t, len(got) == 1 && got[0].origin_serial == doc_client_of(ui).link_serial && got[0].ops[0] == Doc_Op{at = 5, del = 1}, fmt.tprint(got))
	// the window lets its view go: nothing more
	testing.expect(t, run_command(Doc_Close{doc_id = id, tab_id = 7}, ui).ok)
	testing.expect(t, dw_edit(id, doc_find(Doc_Id(id)).rev, {at = 0, ins = "y"}, web).ok)
	testing.expect_value(t, len(dw_window_patches(end)), 0)

	when TEST_HOOKS {
		// a paired browser's link (device dev-a) instead of the window
		fds: [2]posix.FD
		if !testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK) do return
		core_side, peer: cw.Sock_Transport
		cw.sock_open(&core_side, fds[0])
		cw.sock_open(&peer, fds[1])
		defer {cw.sock_destroy(&core_side); cw.sock_destroy(&peer)}
		// (while a browser's link is the attached one, the ui caller is that browser: caller_from_web)
		fake := Window_Link{web = true, web_device = "dev-a", sock = &core_side}
		prev := window_link_swap_for_test(&fake)
		viewport_switch(web_device_key(fake.web_device))
		defer {
			_ = window_link_swap_for_test(prev)
			viewport_switch(web_device_key(window_link_web_device()))
		}
		rev := doc_find(Doc_Id(id)).rev
		testing.expect(t, dw_edit(id, rev, {at = 0, ins = "u"}, agent).ok)
		bp := dw_sock_patches(&peer)
		testing.expect(t, len(bp) == 1 && bp[0].rev == rev + 1 && bp[0].origin_serial == doc_client_of(agent).link_serial, fmt.tprint(bp))
		// its own edit: no patch
		testing.expect(t, dw_edit(id, rev + 1, {at = 0, ins = "b"}, web).ok)
		testing.expect_value(t, len(dw_sock_patches(&peer)), 0)
		// another browser (dev-b) on that link has no view: nothing, though dev-a has one
		fake.web_device = "dev-b"
		viewport_switch(web_device_key(fake.web_device))
		testing.expect(t, dw_edit(id, rev + 2, {at = 0, ins = "c"}, agent).ok)
		testing.expect_value(t, len(dw_sock_patches(&peer)), 0)
		fake.web_device = "dev-a"
		viewport_switch(web_device_key(fake.web_device))
		// out of the browser's reach now (no longer a project's file): never sent to it
		clear(&state.projects)
		testing.expect(t, dw_edit(id, rev + 3, {at = 0, ins = "d"}, Caller{kind = .Internal}).ok)
		testing.expect_value(t, len(dw_sock_patches(&peer)), 0)
		append(&state.projects, Project{id = 1, group = .Projects, cwd = strings.clone(dir)})
		testing.expect(t, dw_edit(id, rev + 4, {at = 0, ins = "e"}, agent).ok)
		testing.expect_value(t, len(dw_sock_patches(&peer)), 1)
		// a hub's link: never
		fake.web, fake.hub = false, true
		viewport_switch(0)
		testing.expect(t, dw_edit(id, rev + 5, {at = 0, ins = "f"}, web).ok)
		testing.expect_value(t, len(dw_sock_patches(&peer)), 0)
	}
	testing.expect_value(t, doc_service_check(), "")
}

// The sometimes side of the routing (rule 5): over every (link, attached, sender) the patch goes
// exactly when the link's client is attached and is not the doc_edit's sender; counted, so each
// branch ran.
@(test)
doc_wire_patch_routing_table :: proc(t: ^testing.T) {
	dir, a := dw_env(t)
	context.allocator = a
	path := strings.concatenate({dir, "/r.txt"}, context.temp_allocator)
	tk_write(path, "r\n")
	ui := Caller{kind = .UI}
	web := Caller{kind = .UI, web = true, web_device = web_device_key("dev-a")}
	agent := Caller{kind = .Script}
	end, attached := core_attach_window(proc() {})
	if !testing.expect(t, attached) do return
	defer core_detach_window()
	id, _ := dw_open(t, path, agent) // an agent's view keeps it open
	sent, held := 0, 0
	for attach in ([]bool{false, true}) {
		if attach do _, _ = dw_open(t, path, ui, tab = 9)
		for sender in ([]Caller{ui, web, agent}) {
			rev := doc_find(Doc_Id(id)).rev
			if !testing.expect(t, dw_edit(id, rev, {at = 0, ins = "z"}, sender).ok) do continue
			n := len(dw_window_patches(end))
			want := attach && sender != ui
			testing.expectf(t, n == (want ? 1 : 0), "attached %v, sender %v: %d patches", attach, sender.kind, n)
			if want do sent += 1
			else do held += 1
		}
	}
	testing.expect(t, sent == 2 && held == 4, fmt.tprint(sent, held))
}

// A batch too large for a frame goes as a resnap; serials parse exactly or not at all.
@(test)
doc_wire_patch_shapes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	d := Doc{id = 3, rev = 1}
	big := strings.repeat("x", DOC_PATCH_MAX + 1, context.temp_allocator)
	ops := []Doc_Op{{at = 0, ins = big}}
	b := Doc_Batch{rev = 1, origin = {link_serial = max(u64)}, ops = ops}
	m, ok := doc_patch_parse(doc_patch_json(&d, &b))
	testing.expect(t, ok && m.resnap && len(m.ops) == 0 && m.origin_serial == max(u64) && m.rev == 1, fmt.tprint(m))
	small := Doc_Batch{rev = 1, origin = {link_serial = 2 << 56 | 1 << 55 | 12345}, ops = []Doc_Op{{at = 1, del = 2, ins = "é\"\n"}}}
	m, ok = doc_patch_parse(doc_patch_json(&d, &small))
	testing.expect(t, ok && !m.resnap && m.origin_serial == small.origin.link_serial && len(m.ops) == 1 && m.ops[0] == small.ops[0], fmt.tprint(m))
	for s in ([]string{"18446744073709551615", "0"}) {
		_, sok := doc_serial_parse(s)
		testing.expect(t, sok, s)
	}
	for s in ([]string{"18446744073709551616", "-1", "", "0x10", "1e3", "123456789012345678901"}) {
		_, sok := doc_serial_parse(s)
		testing.expect(t, !sok, s)
	}
}

// A tab shows one document: attaching it to another file drops its view of the first (a clean
// one closes, an unsaved one stays open, unattached), never another client's view of it.
@(test)
doc_wire_tab_views_one_document :: proc(t: ^testing.T) {
	dir, a := dw_env(t)
	context.allocator = a
	pa := strings.concatenate({dir, "/a.txt"}, context.temp_allocator)
	pb := strings.concatenate({dir, "/b.txt"}, context.temp_allocator)
	pc := strings.concatenate({dir, "/c.txt"}, context.temp_allocator)
	for p in ([]string{pa, pb, pc}) do tk_write(p, "x\n")
	ui := Caller{kind = .UI}
	web := Caller{kind = .UI, web = true, web_device = web_device_key("dev-a")}
	ida, _ := dw_open(t, pa, ui, tab = 5)
	_, _ = dw_open(t, pb, ui, tab = 5)
	testing.expect(t, doc_find(Doc_Id(ida)) == nil, "the clean one closed")
	testing.expect(t, dw_edit(doc_find_path(pb), 0, {at = 0, ins = "u"}, ui).ok)
	_, _ = dw_open(t, pb, web, tab = 6)
	_, _ = dw_open(t, pc, ui, tab = 5)
	db := doc_find(Doc_Id(doc_find_path(pb)))
	testing.expect(t, db != nil && doc_dirty(db) && len(db.attachments) == 1 && db.attachments[0].tab_id == 6, "the unsaved one stays, with the browser's view only")
	testing.expect_value(t, doc_service_check(), "")
}

@(private = "file")
doc_find_path :: proc(path: string) -> u64 {
	if d := doc_by_key({path = fs_real(path)}); d != nil do return u64(d.id)
	return 0
}

// Only an attached browser gets current colours and the last delivered outline.
// The browser's own edits (no doc.patch echo) still produce a compact splice.
@(test)
doc_wire_browser_code :: proc(t: ^testing.T) {
	when TEST_HOOKS {
		dir, a := dw_env(t)
		context.allocator = a
		path := strings.concatenate({dir, "/code.py"}, context.temp_allocator)
		tk_write(path, "# 😀\r\ndef hello():\r\n    return 1\r\n")
		fds: [2]posix.FD
		if !testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK) do return
		core_side, peer: cw.Sock_Transport
		cw.sock_open(&core_side, fds[0])
		cw.sock_open(&peer, fds[1])
		defer {cw.sock_destroy(&core_side); cw.sock_destroy(&peer)}
		fake := Window_Link{web = true, web_device = "dev-a", sock = &core_side}
		prev := window_link_swap_for_test(&fake)
		viewport_switch(web_device_key(fake.web_device))
		defer {
			_ = window_link_swap_for_test(prev)
			viewport_switch(web_device_key(window_link_web_device()))
		}
		web := Caller{kind = .UI, web = true, web_device = web_device_key(fake.web_device)}
		r := run_command(Doc_Open{path = path, tab_id = 7, attach = true, interactive = true}, web)
		opened, ok := doc_open_reply_parse(r.data)
		if !testing.expect(t, ok) do return
		read :: proc(peer: ^cw.Sock_Transport) -> string {
			for {
				f, err := cw.sock_recv(peer, context.temp_allocator)
				if err != .None do return ""
				if strings.contains(string(f.payload), `"doc.syntax"`) do return string(f.payload)
			}
		}
		finish :: proc() {
			doc_service_tick()
			if doc_syntax_job != nil do thread.join(doc_syntax_job.worker)
			doc_service_tick()
		}
		finish()
		frame := read(&peer)
		testing.expect(t, strings.contains(frame, `"rev":0`) && strings.contains(frame, `"runs":[65,16,50,`) && !strings.contains(frame, dir), frame)
		outline := doc_syntax_outline(7)
		testing.expect(t, len(outline) == 1 && outline[0].name == "hello" && outline[0].line == 2)
		testing.expect(t, dw_edit(opened.doc_id, 0, {at = 12, del = 5, ins = "world"}, web).ok)
		outline = doc_syntax_outline(7)
		testing.expect(t, len(outline) == 1 && outline[0].name == "hello", "last delivered outline until replaced")
		testing.expect(t, read(&peer) == "", "no stale colours")
		finish()
		frame = read(&peer)
		testing.expect(t, strings.contains(frame, `"rev":1`) && strings.contains(frame, `"base":0`) && strings.contains(frame, `"runs":[]`), frame)
		outline = doc_syntax_outline(7)
		testing.expect(t, len(outline) == 1 && outline[0].name == "world")
		testing.expect(t, dw_edit(opened.doc_id, 1, {at = 0, ins = "# stale\n"}, web).ok)
		doc_service_tick()
		outline = doc_syntax_outline(7)
		testing.expect(t, len(outline) == 1 && outline[0].name == "world", "keep outline during job")
		testing.expect(t, dw_edit(opened.doc_id, 2, {at = 0, ins = "# newest\n"}, web).ok)
		finish()
		finish()
		frame = read(&peer)
		testing.expect(t, strings.contains(frame, `"rev":3`) && strings.contains(frame, `"base":1`) && read(&peer) == "", frame)
		// Oversize documents never enter the parser. A new open resets the base.
		big := strings.repeat("#", DOC_SYNTAX_MAX + 1, context.temp_allocator)
		testing.expect(t, dw_edit(opened.doc_id, 3, {at = 0, ins = big}, web).ok)
		finish()
		frame = read(&peer)
		testing.expect(t, strings.contains(frame, `"off":true`) && strings.contains(frame, `"reason":"large"`) && len(frame) < 128, frame)
		testing.expect(t, dw_edit(opened.doc_id, 4, {at = 0, del = len(big)}, web).ok)
		finish()
		frame = read(&peer)
		testing.expect(t, strings.contains(frame, `"runs":[`) && !strings.contains(frame, `"base":`), frame)
		testing.expect_value(t, len(doc_syntax_outline(7)), 1)
		d := doc_find(Doc_Id(opened.doc_id))
		// Reattach before delivery, including the same file in another pane.
		doc_attach(d, doc_client_of(web), 7, true)
		doc_service_tick()
		testing.expect(t, doc_syntax_job != nil)
		testing.expect(t, run_command(Doc_Open{path = path, tab_id = 8, attach = true, interactive = true}, web).ok)
		finish()
		finish()
		frame = read(&peer)
		testing.expect(t, strings.contains(frame, `"runs":[`) && !strings.contains(frame, `"base":`) && read(&peer) == "", frame)
		for tab in ([]u64{7, 8}) do testing.expect_value(t, len(doc_syntax_outline(tab)), 1)
		testing.expect_value(t, len(doc_syntax_outline(9)), 0)
		fake.web = false
		for hub in ([]bool{false, true}) {
			fake.hub = hub
			fake.serial += 1
			finish()
			testing.expect_value(t, len(doc_syntax_outline(7)), 0)
			testing.expect_value(t, read(&peer), "")
		}
		fake.web, fake.hub = true, false
		testing.expect(t, len(doc_syntax_outline(7)) == 0, "reconnect")
		finish()
		frame = read(&peer)
		testing.expect(t, strings.contains(frame, `"runs":[`) && !strings.contains(frame, `"base":`), frame)

		// Both are ready on the next tick. The edited first doc must yield a turn.
		other := strings.concatenate({dir, "/other.py"}, context.temp_allocator)
		prefix := strings.repeat("a", 159, context.temp_allocator)
		tk_write(other, strings.concatenate({"# comment\rdef ", prefix, "é():\r    pass\r"}, context.temp_allocator))
		doc_attach(d, doc_client_of(web), 7, true)
		doc_service_tick()
		r = run_command(Doc_Open{path = other, tab_id = 9, attach = true, interactive = true}, web)
		second, ok2 := doc_open_reply_parse(r.data)
		if !testing.expect(t, ok2) do return
		testing.expect(t, dw_edit(opened.doc_id, 5, {at = 0, ins = "# moved\n"}, web).ok)
		if doc_syntax_job != nil do thread.join(doc_syntax_job.worker)
		doc_service_tick()
		testing.expect(t, doc_syntax_job != nil && u64(doc_syntax_job.id) == second.doc_id, "second document's turn")
		finish()
		finish()
		outline = doc_syntax_outline(9)
		testing.expect(t, len(outline) == 1 && outline[0].line == 2 && outline[0].name == prefix, "lone CR and whole UTF-8 name")
		testing.expect(t, read(&peer) != "" && read(&peer) != "" && read(&peer) == "", "one delivery per document")
		other_doc := doc_find(Doc_Id(second.doc_id))
		doc_attach(other_doc, doc_client_of(web), 9, true)
		doc_service_tick()
		testing.expect(t, doc_syntax_job != nil && doc_syntax_job.id == other_doc.id)
		testing.expect(t, doc_detach(other_doc, doc_client_of(web), 9, false))
		finish()
		testing.expect_value(t, read(&peer), "")
		testing.expect_value(t, len(doc_syntax_outline(9)), 0)

		// A closed transport refuses the send; no new parse on the next tick.
		transport: cw.Mem_Transport
		fake.core_end, fake.win_end = cw.mem_open(&transport)
		defer cw.mem_destroy(&transport)
		cw.mem_close(fake.win_end)
		fake.sock = nil
		doc_attach(d, doc_client_of(web), 7, true)
		finish()
		testing.expect(t, doc_syntax_job == nil && d.code.rev == d.rev && len(d.code.tokens) == 0, "no retry after refused send")
		fake.sock = &core_side
		fake.serial += 1
		finish()
		testing.expect(t, read(&peer) != "" && len(doc_syntax_outline(7)) == 1)
		clear(&state.projects)
		testing.expect_value(t, len(doc_syntax_outline(7)), 0)
		testing.expect(t, dw_edit(opened.doc_id, 6, {at = 0, ins = "# hidden\n"}, Caller{kind = .Internal}).ok)
		finish()
		testing.expect_value(t, read(&peer), "")
		testing.expect(t, d.code.rev == d.rev, "refusal remembered for this revision")
	}
}
