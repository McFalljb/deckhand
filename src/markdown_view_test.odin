package main

// Markdown tabs (markdown_view.odin, markdown_images.odin): link safety/callers/confirmations,
// view interactions & disk lifecycle, image security/caps, resize/scale contracts, viewport budget/
// prefetch invariants, and async decode worker cancellation/preemption.

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:math"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:thread"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"
import stbi "vendor:stb/image"

@(private = "file")
opened: [dynamic]string
@(private = "file")
md_events: [dynamic]string

@(private = "file")
md_clear_opened :: proc() {
	for s in opened do delete(s, runtime.heap_allocator())
	clear(&opened)
}

@(private = "file")
md_drop_all_tabs :: proc() {
	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids {
		md_drop(id)
		editor_drop(id)
	}
}

// Clean State + temp folder project + one laid-out Markdown tab. Registers temp_allocator reset
// FIRST in testing.cleanup (LIFO -> runs last) so every test exits with 0 leaks / 0 bad frees.
@(private = "file")
md_setup :: proc(t: ^testing.T, name, text: string) -> (dir: string, tab_id: u64) {
	testing.cleanup(t, proc(_: rawptr) { free_all(context.temp_allocator) }, nil)
	context.allocator = runtime.heap_allocator()
	md_drop_all_tabs()
	md_images_shutdown()
	context.allocator = tk_window_reset()
	md_clear_opened()
	win_os = {
		set_clipboard = proc(s: string) {},
		open_url      = proc(url: string) -> bool { append(&opened, strings.clone(url, runtime.heap_allocator())); return true },
	}
	dir = core.tk_dir(t, "deckhand-md-test")
	append(&state.projects, core.Project{id = core.new_id(), cwd = dir, label = "proj"})
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("s-1"), project_id = state.projects[0].id, cwd = dir}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	path := fmt.tprintf("%s/%s", dir, name)
	os.make_directory_all(filepath.dir(path))
	_ = os.write_entire_file(path, transmute([]u8)text)
	r := core.run_command(core.Markdown_Open{path = path}, {kind = .Script})
	testing.expect(t, r.ok, r.error)
	tab_id = r.created_id
	testing.cleanup(t, proc(_: rawptr) {
		md_images_shutdown()
		md_drop_all_tabs()
		images_frame_done()
		md_clear_opened()
	}, nil)
	md_layout_now(t, tab_id)
	return
}

@(private = "file")
md_layout_now :: proc(t: ^testing.T, tab_id: u64) {
	testing.expect(t, tk_ui_fonts(), "fonts")
	v, e := md_view_of(tab_id), editor_of(tab_id)
	if v != nil && e != nil do md_ensure_layout(v, e, 900)
}

@(private = "file")
md_tab_of :: proc(id: u64) -> core.Markdown_Tab {
	_, tab, _ := core.find_tab(id)
	if tab == nil do return {}
	return tab.kind.(core.Markdown_Tab) or_else {}
}

@(private = "file")
md_image_fixture :: proc(t: ^testing.T, dir, name, data: string) -> string {
	path := fmt.tprintf("%s/%s", dir, name)
	os.make_directory_all(filepath.dir(path))
	testing.expect_value(t, os.write_entire_file(path, transmute([]u8)data), nil)
	return path
}

// Sparse 8 bpp BMP (4-byte padded rows) under a .png name: sniffed content sets the format.
@(private = "file")
md_big_bmp :: proc(t: ^testing.T, dir, name: string, w, h: int) {
	bmp := [54]u8{0 = 'B', 1 = 'M', 10 = 0x36, 11 = 0x04, 14 = 40, 26 = 1, 28 = 8}
	(^u32le)(&bmp[18])^ = u32le(w)
	(^u32le)(&bmp[22])^ = u32le(h)
	p := md_image_fixture(t, dir, name, string(bmp[:]))
	testing.expect(t, posix.truncate(strings.clone_to_cstring(p, context.temp_allocator), posix.off_t(54 + 1024 + (w + 3) / 4 * 4 * h)) == .OK)
}

@(private = "file")
md_settle :: proc(v: ^Md_View, top, bottom: f32) {
	for _ in 0 ..< 64 {
		more := md_embeds_prepare(v, top, bottom)
		if !md_images_drain() && !more do break
	}
}

@(private = "file")
md_prepare_now :: proc(v: ^Md_View, top, bottom: f32) -> bool {
	more := md_embeds_prepare(v, top, bottom)
	md_images_drain()
	return more
}

@(private = "file")
md_queued :: proc() -> int {
	sync.lock(&md_images.mu)
	defer sync.unlock(&md_images.mu)
	return len(md_images.queue)
}

@(private = "file")
md_done_count :: proc() -> int {
	sync.lock(&md_images.mu)
	defer sync.unlock(&md_images.mu)
	return len(md_images.done)
}

@(private = "file")
md_image_piece_count :: proc(v: ^Md_View) -> (n: int) {
	for p in v.lay.pieces do if p.kind == .Image do n += 1
	return
}

// Read-only structural invariant over Md_View's embed cache accounting & scale bounds.
@(private = "file")
md_view_check :: proc(t: ^testing.T, v: ^Md_View, loc := #caller_location) {
	if v == nil do return
	held, reserved, bytes: i64
	testing.expectf(t, len(v.embeds) <= MD_EMBEDS_MAX, "embeds %d > max %d", len(v.embeds), MD_EMBEDS_MAX, loc = loc)
	for m, i in v.embeds {
		held += i64(m.pic.tw) * i64(m.pic.th)
		bytes += m.bytes
		testing.expectf(t, m.bytes >= 0, "embed %d negative bytes %d", i, m.bytes, loc = loc)
		testing.expectf(t, (m.job == 0) == (m.job_px == 0), "embed %d job=%d job_px=%d mismatch", i, m.job, m.job_px, loc = loc)
		if m.job != 0 do reserved += m.job_px
		if m.pic.w > 0 {
			testing.expectf(t, m.pic.tw <= m.pic.w && m.pic.th <= m.pic.h, "embed %d upscaled %dx%d -> %dx%d", i, m.pic.w, m.pic.h, m.pic.tw, m.pic.th, loc = loc)
		}
	}
	testing.expectf(t, v.embed_pixels == held, "embed_pixels=%d != held=%d", v.embed_pixels, held, loc = loc)
	testing.expectf(t, v.embed_reserved == reserved, "embed_reserved=%d != sum=%d", v.embed_reserved, reserved, loc = loc)
	testing.expectf(t, v.embed_bytes == bytes, "embed_bytes=%d != sum=%d", v.embed_bytes, bytes, loc = loc)
	testing.expectf(t, image_textures == 0, "headless image_textures=%d", image_textures, loc = loc)
}

@(private = "file")
md_click :: proc(x, y: f32, mods: u32 = 0, release_x: f32 = -1, release_y: f32 = -1) {
	down := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = x, mouse_y = y, modifiers = mods}
	markdown_event(core.focused_pane(), &down)
	core.inbox_drain()
	rx := release_x >= 0 ? release_x : x
	ry := release_y >= 0 ? release_y : y
	up := sapp.Event{type = .MOUSE_UP, mouse_button = .LEFT, mouse_x = rx, mouse_y = ry, modifiers = mods}
	markdown_event(core.focused_pane(), &up)
	core.inbox_drain()
}

// 1. Link callers, credential redaction, safety corpus (tests/markdown/corpus/safety.md), and
//    pi-bridge confirmation wire parity (build/pi-confirmations.json == fixtures/confirmations.json).
@(test)
markdown_links_safety_and_pi_confirmations :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ctl := core.Caller{kind = .Control}
	ui := core.Caller{kind = .UI}

	// Caller policy + redaction (user:pass@ and good@evil)
	_, tab := md_setup(t, "a.md", "# Top\n\n[site](https://example.com/x) [mail](mailto:a@example.invalid) [up](#top) [b](b.md) [cred](https://user:pass@host.example/p?q=1) [spoof](https://good.example@evil.example/x)\n")
	for url in ([]string{"https://example.com/x", "mailto:a@example.invalid"}) {
		r := core.run_command(core.Markdown_Follow{tab_id = tab, url = url}, ctl)
		testing.expect_value(t, r.error, "needs_confirmation")
		testing.expect(t, r.confirm_by_user && r.confirm_token == "", "only user confirms external link")
	}
	testing.expect_value(t, len(opened), 0)
	testing.expect_value(t, state.pending_confirmations[0].class, core.Command_Class.Open_Link)
	_ = core.run_command(core.Markdown_Follow{tab_id = tab, url = "https://example.com/x"}, ctl)
	testing.expect_value(t, len(state.pending_confirmations), 2) // deduped

	// User confirms first parked entry -> opens; user direct click opens without asking
	r := core.run_command(core.Markdown_Follow{tab_id = tab, url = "https://example.com/x", confirm = state.pending_confirmations[0].token}, ui)
	testing.expect(t, r.ok && len(opened) == 1 && opened[0] == "https://example.com/x", r.error)
	testing.expect(t, core.run_command(core.Markdown_Follow{tab_id = tab, url = "mailto:a@example.invalid"}, ui).ok)
	testing.expect_value(t, len(opened), 2)
	// Anchors and relative files open to every caller without confirmation
	testing.expect(t, core.run_command(core.Markdown_Follow{tab_id = tab, url = "#top"}, ctl).ok)
	testing.expect_value(t, core.run_command(core.Markdown_Follow{tab_id = tab, url = "b.md"}, ctl).error, "no such file")

	// Redaction in confirm summary, Command_Event JSON, and state_json()
	cred_cmd := core.Markdown_Follow{tab_id = tab, url = "https://user:pass@host.example/p?q=1"}
	rc := core.run_command(cred_cmd, ctl)
	testing.expect_value(t, rc.error, "needs_confirmation")
	testing.expectf(t, strings.has_suffix(rc.confirm_summary, ": open https://host.example/p?q=1?"), "%q", rc.confirm_summary)
	testing.expect(t, !strings.contains(core.event_json(core.Command_Event{caller = ctl, command = cred_cmd, result = rc}), "user:pass"), "event redacts user:pass")
	testing.expect(t, !strings.contains(core.state_json(), "user:pass"), "snapshot redacts user:pass")
	rs := core.run_command(core.Markdown_Follow{tab_id = tab, url = "https://good.example@evil.example/x"}, ctl)
	testing.expectf(t, strings.has_suffix(rs.confirm_summary, ": open https://evil.example/x?"), "%q", rs.confirm_summary)
	testing.expect_value(t, len(opened), 2)

	// pi-bridge confirmation fixture parity (integrations/pi/test/fixtures/confirmations.json)
	URLS :: [?]string{"https://user:pass@host.example/p?code=abc123&state=xyz#frag", "https://docs.example/a?q=1#sec", "mailto:alice@example.com?subject=hi"}
	doc := strings.builder_make(context.temp_allocator)
	for u in URLS do fmt.sbprintf(&doc, "[x](%s)\n\n", u)
	_, ptab := md_setup(t, "a.md", strings.to_string(doc))
	core.events_reset()
	saved := core.window.test_event
	defer core.window.test_event = saved
	core.window.test_event = proc(ev: core.Event) {
		if e, ok := ev.(core.Command_Event); ok && e.caller.kind == .UI do append(&md_events, strings.clone(core.event_json(ev), runtime.heap_allocator()))
	}
	out := strings.builder_make(context.temp_allocator)
	strings.write_string(&out, "{\"cases\":[")
	for u, i in URLS {
		for e in md_events do delete(e, runtime.heap_allocator())
		clear(&md_events)
		cmd := core.Markdown_Follow{tab_id = ptab, url = u}
		rp := core.run_command(cmd, ctl)
		testing.expect_value(t, rp.error, "needs_confirmation")
		pend, reply := strings.builder_make(context.temp_allocator), strings.builder_make(context.temp_allocator)
		core.write_pending_confirmations(&pend, state.pending_confirmations[:])
		core.write_result(&reply, rp)
		token := state.pending_confirmations[len(state.pending_confirmations) - 1].token
		ok := core.run_command(core.Markdown_Follow{tab_id = ptab, url = u, confirm = token}, ui)
		testing.expect(t, ok.ok && len(md_events) == 1, ok.error)
		id := fmt.tprintf("%d", rp.confirm_id)
		testing.expect(t, rp.confirm_id != 0, "reply has confirm_id")
		testing.expect(t, strings.contains(strings.to_string(reply), fmt.tprintf(`"id":%s`, id)), "reply id")
		testing.expect(t, strings.contains(strings.to_string(pend), fmt.tprintf(`"id":%s`, id)), "pending id")
		testing.expect(t, len(md_events) > 0 && strings.contains(md_events[0], fmt.tprintf(`"confirmation":%s`, id)), "event confirmation id")
		if i > 0 do strings.write_byte(&out, ',')
		fmt.sbprintf(&out, "\n{{\"sent\":%s,\n\"reply\":%s,\n\"state\":{{\"pending_confirmations\":%s}},\n\"event\":%s}}", core.command_json(cmd), strings.to_string(reply), strings.to_string(pend), len(md_events) > 0 ? md_events[0] : "null")
	}
	strings.write_string(&out, "]}\n")
	for e in md_events do delete(e, runtime.heap_allocator())
	clear(&md_events)
	got := strings.to_string(out)
	root := strings.trim_suffix(strings.trim_right(#directory, "/"), "/src")
	_ = os.write_entire_file(fmt.tprintf("%s/build/pi-confirmations.json", root), transmute([]u8)got)
	want, err := os.read_entire_file(fmt.tprintf("%s/integrations/pi/test/fixtures/confirmations.json", root), context.temp_allocator)
	testing.expectf(t, err == nil && string(want) == got, "integrations/pi/test/fixtures/confirmations.json differs from build/pi-confirmations.json")

	// Safety corpus: raw HTML dropped, images never links, dangerous schemes always refused
	_, stab := md_setup(t, "safety.md", #load("../tests/markdown/corpus/safety.md", string))
	v := md_view_of(stab)
	testing.expect(t, v != nil && v.laid, "safety corpus laid out")
	shown := md_shown_text()
	lower_shown := strings.to_lower(shown, context.temp_allocator)
	for tag in ([]string{"<a ", "<img", "<iframe", "<script", "<style", "<div", "onerror", "onclick", "<title", "<textarea"}) {
		testing.expectf(t, !strings.contains(lower_shown, tag), "preview leaked raw HTML %q", tag)
	}
	testing.expect(t, strings.contains(shown, "markdown inside an html block"), "HTML block text shown")
	for u in v.lay.links {
		testing.expectf(t, !strings.has_prefix(u, "https://tracker.") && u != "data:image/png;base64,iVBORw0KGgo=", "image src became link: %q", u)
	}
	for nonlink in ([]string{"https://tracker.example.com/pixel.gif", "javascript:alert(2)"}) {
		testing.expect_value(t, core.run_command(core.Markdown_Follow{tab_id = stab, url = nonlink}, ui).error, "not a link of this document")
	}
	links := make([dynamic]string, context.temp_allocator)
	for u in v.lay.links do append(&links, strings.clone(u, context.temp_allocator))
	testing.expect(t, len(links) >= 25, "safety corpus links parsed")
	refused := 0
	for u in links {
		before := len(opened)
		rf := core.run_command(core.Markdown_Follow{tab_id = stab, url = u}, ui)
		core.inbox_drain()
		scheme := ""
		for ch, i in u {
			if ch == ':' {
				if i > 1 do scheme = strings.to_lower(u[:i], context.temp_allocator)
				break
			}
			if !(ch < 128 && is_ascii_alnum(u8(ch)) || ch == '+' || ch == '-' || ch == '.') do break
		}
		web := scheme == "http" || scheme == "https" || scheme == "mailto"
		if len(opened) > before do testing.expectf(t, web, "opened non-web link %q", u)
		if scheme != "" && !web {
			testing.expectf(t, !rf.ok && len(opened) == before, "followed dangerous %q", u)
			refused += 1
		}
	}
	testing.expect(t, refused >= 15 && len(opened) >= 4, "sometimes witnesses: refused dangerous & opened web links")
}

// 2. View interactions & file lifecycle: rename tracking, deleted/binary banners, read-only reopen,
//    highlight caching, keyboard focus gate (⇧⌘V), mouse-up & tall-image link hits, CJK match x.
@(test)
palette_markdown_targets :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir, tab := md_setup(t, "sub/a.md", "# Document\n")
	web := core.Caller{kind = .UI, web = true}
	open, e := core.parse_command(fmt.tprintf(`{{"type":"markdown_open","tab":%d}}`, tab), context.temp_allocator)
	if testing.expect(t, e == "", "Edit by Markdown tab") {
		r := core.run_command(open, web)
		testing.expectf(t, r.ok && r.created_id != tab, "opens source editor: %s", r.error)
		reveal, err := core.parse_command(fmt.tprintf(`{{"type":"files_reveal","tab":%d}}`, r.created_id), context.temp_allocator)
		testing.expect(t, err == "" && core.run_command(reveal, web).ok && strings.has_suffix(core.files_ui.cursor, "/sub/a.md"), "Reveal by editor tab")
	}
	prev := core.home_root
	defer core.home_root = prev
	core.home_root = dir
	os.make_directory_all(fmt.tprintf("%s/atlas", dir))
	_ = os.write_entire_file(core.agent_guide_path(), transmute([]u8)string("# Guide\n"))
	guide, why := core.parse_command(`{"type":"markdown_open","guide":true}`, context.temp_allocator)
	testing.expect(t, why == "" && core.run_command(guide, web).ok, "open bundled guide without its path")
}

@(test)
markdown_view_interaction_and_lifecycle :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	// Rename tracking, read-only reopen, deleted & binary disk banners
	dir, tab := md_setup(t, "a.md", "# Kept text\n\n```go\nfunc main() {}\n```\n\n```\n日本語 x\n```\n\nSee `日本語 y`.\n")
	v, e := md_view_of(tab), editor_of(tab)
	// The IDE's document bar owns Source in both modes. The native toolbar keeps Find.
	check_toolbar :: proc(t: ^testing.T, e: ^Editor) {
		clay.SetLayoutDimensions({px(1000), px(300)})
		clay.BeginLayout()
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom}}) {
			editor_bars_layout_for(e, px(1000), true)
		}
		cmds := clay.EndLayout(0)
		find := false
		for i in 0 ..< cmds.length {
			r := clay.RenderCommandArray_Get(&cmds, i)
			if r.commandType != .Text do continue
			c := r.renderData.text.stringContents
			label := string(c.chars[:c.length])
			if label == "Find" do find = true
			testing.expect(t, label != "Source" && label != "Preview", label)
		}
		testing.expect(t, find)
	}
	check_toolbar(t, e)
	// Highlight memoization across width resizes
	hl0 := md_highlights
	for w in ([]f32{500, 700, 900}) do md_ensure_layout(v, e, w)
	testing.expect_value(t, md_highlights - hl0, 0)

	// Wide CJK find offsets: code block counts 2 cells/char, inline code uses shaped width
	block, inline: Md_Piece
	for p in v.lay.pieces do if p.kind == .Text && strings.has_prefix(p.text, "日本語") {
		if p.ink == .Syntax do block = p
		else if p.code do inline = p
	}
	testing.expect(t, block.text != "" && inline.text != "", "both CJK pieces")
	testing.expect_value(t, md_piece_x(block, len("日本語")), 6 * font.cell_w)
	testing.expect_value(t, md_piece_x(inline, len("日本語")), md_measure(inline.text[:len("日本語")], {font = inline.font, bold = inline.bold, italic = inline.italic, scale = inline.scale}))

	// ⇧⌘V requires focus_widget == ""
	ev := sapp.Event{type = .KEY_DOWN, key_code = .V, modifiers = sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT}
	state.focus_widget = "agent_input"
	testing.expect(t, !markdown_event(core.focused_pane(), &ev) && !md_takes_keys(), "agent_input blocks ⇧⌘V")
	core.inbox_drain()
	testing.expect(t, !md_tab_of(tab).source, "still preview")
	state.focus_widget = ""
	testing.expect(t, markdown_event(core.focused_pane(), &ev), "tab takes ⇧⌘V")
	core.inbox_drain()
	testing.expect(t, md_tab_of(tab).source, "switched to source")
	check_toolbar(t, e)

	// editor_reopen keeps source read-only; Rename_Path updates tab path, title, editor path
	editor_reopen(e)
	testing.expect(t, e.readonly, "read-only after reopen")
	to := fmt.tprintf("%s/c.md", dir)
	testing.expect(t, core.run_command(core.Rename_Path{from = fmt.tprintf("%s/a.md", dir), to = to}, {kind = .UI}).ok)
	_, tb, _ := core.find_tab(tab)
	testing.expect(t, md_tab_of(tab).path == to && tb != nil && tb.title == "c.md" && e.path == to, "rename tracked")

	// Deleted & binary on disk keep last text + show status banner
	os.remove(to)
	editor_check_disk(e)
	md_layout_now(t, tab)
	shown := md_shown_text()
	testing.expect(t, strings.contains(shown, "Kept text") && strings.contains(shown, "Deleted on disk"), shown)
	_ = os.write_entire_file(to, transmute([]u8)string("\x7fELF\x00\x00\x01"))
	editor_check_disk(e)
	md_layout_now(t, tab)
	shown = md_shown_text()
	testing.expect(t, strings.contains(shown, "Kept text") && strings.contains(shown, "cannot be shown"), shown)

	// Mouse-up link hit-test (down alone, ctrl-click, drag-off, and link beside tall image)
	dir2, tab2 := md_setup(t, "b.md", "![tall](tall.png) [site](https://example.com/)\n")
	md_image_fixture(t, dir2, "tall.png", TALL_PNG)
	v2, e2 := md_view_of(tab2), editor_of(tab2)
	md_embeds_check_disk(v2, e2)
	md_layout_now(t, tab2)
	v2.area = {0, 0, 900, 2500}
	pic, link: Md_Piece
	for p in v2.lay.pieces {
		if p.kind == .Image do pic = p
		if p.kind == .Text && p.link >= 0 do link = p
	}
	if !testing.expect(t, pic.h > 100 && link.w > 0, "tall image beside link") do return
	lx, ly := link.x + link.w / 2, link.y + link.base - 1
	// Mouse down alone does not open
	down := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = lx, mouse_y = ly}
	markdown_event(core.focused_pane(), &down)
	core.inbox_drain()
	testing.expect_value(t, len(opened), 0)
	// Release over link opens
	up := sapp.Event{type = .MOUSE_UP, mouse_button = .LEFT, mouse_x = lx, mouse_y = ly}
	markdown_event(core.focused_pane(), &up)
	core.inbox_drain()
	testing.expect_value(t, len(opened), 1)
	// Ctrl-click, drag-off, and clicking mid-height of tall image above link baseline all do nothing
	md_click(lx, ly, sapp.MODIFIER_CTRL)
	md_click(lx, ly, 0, release_x = 899, release_y = 2499)
	md_click(lx, pic.y + pic.h / 2)
	testing.expect_value(t, len(opened), 1)
	md_view_check(t, v2)
}

// 3. Image security refusals (static & TOCTOU symlink swap), distinct/repeated caps,
//    source pixel ceiling recovery, and head-bytes vs deep-EXIF JPEG sizing.
@(test)
markdown_image_security_and_caps :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	refusal_doc := `![missing](missing.png) ![unsupported](a.svg) ![webp](a.webp) ![invalid](bad.png)
![credential](alias.png) ![secret](key.png) ![fifo](fifo.png) ![oversized](big.png) ![dir](folder.png)
![remote](https://example.com/x.png) ![data](data:image/png;base64,x.png) ![file](file:///a.png)
![absolute](/a.png) ![protocol](//host/a.png) ![encoded](%2F%2Fhost/a.png) ![scheme](a%3ax.png)
![nul](x%00.png) ![empty](?v#x) ![[not a link](https://example.com/)](missing.png)`
	dir, tab := md_setup(t, "a.md", refusal_doc)
	config := fmt.tprintf("%s/pi", dir)
	core.tk_env(t, "PI_CODING_AGENT_DIR", config)
	auth := md_image_fixture(t, config, "auth.json", TINY_PNG)
	key := md_image_fixture(t, dir, "synthetic/id_ed25519", TINY_PNG)
	testing.expect_value(t, os.symlink(auth, fmt.tprintf("%s/alias.png", dir)), nil)
	testing.expect_value(t, os.symlink(key, fmt.tprintf("%s/key.png", dir)), nil)
	md_image_fixture(t, dir, "a.svg", TINY_PNG)
	md_image_fixture(t, dir, "a.webp", TINY_PNG)
	md_image_fixture(t, dir, "bad.png", "\x89PNG\r\n\x1a\nnot an image")
	os.make_directory_all(fmt.tprintf("%s/folder.png", dir))
	testing.expect(t, posix.mkfifo(strings.clone_to_cstring(fmt.tprintf("%s/fifo.png", dir), context.temp_allocator), {.IRUSR, .IWUSR}) == .OK)
	big := md_image_fixture(t, dir, "big.png", TINY_PNG)
	testing.expect(t, posix.truncate(strings.clone_to_cstring(big, context.temp_allocator), core.IMAGE_FILE_MAX + 1) == .OK)

	v, e := md_view_of(tab), editor_of(tab)
	editor_reopen(e)
	md_layout_now(t, tab)
	testing.expect_value(t, md_image_piece_count(v), 0)
	for m in v.embeds do if filepath.base(m.path) != "bad.png" do testing.expectf(t, m.bytes == 0 && m.pic.pixels == nil, "unexpected read: %s", m.path)
	testing.expect_value(t, len(v.embeds), 8) // /a.png is a local path now: read, missing
	testing.expect_value(t, len(v.lay.links), 0)
	for alt in ([]string{"missing", "unsupported", "credential", "remote", "data", "file", "absolute", "not a link"}) {
		found := false
		for p in v.lay.pieces do if p.kind == .Text && p.ink == .Muted && p.text == alt do found = true
		testing.expect(t, found, alt)
	}
	md_view_check(t, v)

	// TOCTOU: plain files laid out, then swapped to credential/secret symlinks before queueing
	dir2, tab2 := md_setup(t, "t.md", "![cred](a.png) ![secret](b.png)\n")
	cfg2 := fmt.tprintf("%s/pi", dir2)
	core.tk_env(t, "PI_CODING_AGENT_DIR", cfg2)
	fa, fb := md_image_fixture(t, dir2, "a.png", TINY_PNG), md_image_fixture(t, dir2, "b.png", TINY_PNG)
	v2, e2 := md_view_of(tab2), editor_of(tab2)
	md_embeds_check_disk(v2, e2)
	md_layout_now(t, tab2)
	if !testing.expect(t, len(v2.embeds) == 2 && v2.embeds[0].w == 2 && v2.embeds[1].w == 2, "laid out") do return
	auth2 := md_image_fixture(t, cfg2, "auth.json", TINY_PNG)
	key2 := md_image_fixture(t, dir2, "synthetic/id_ed25519", TINY_PNG)
	os.remove(fa); os.remove(fb)
	testing.expect_value(t, os.symlink(auth2, fa), nil)
	testing.expect_value(t, os.symlink(key2, fb), nil)
	for &m in v2.embeds do m.stamp, _ = disk_stamp(m.path)
	md_images_pause(true)
	md_embeds_prepare(v2, 0, 600)
	testing.expect_value(t, md_queued(), 0)
	for m in v2.embeds do testing.expect(t, m.job == 0 && m.pic.pixels == nil && !m.tried && m.w == 0, "refused before queue")
	md_images_pause(false)
	testing.expect(t, !md_images_drain(), "nothing decoded")
	md_layout_now(t, tab2)
	testing.expect_value(t, md_image_piece_count(v2), 0)
	md_view_check(t, v2)

	// Caps: MD_EMBEDS_MAX distinct images & 256 repeated references to 1 image
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..= MD_EMBEDS_MAX do fmt.sbprintf(&b, "![image %d](%d.png)\n\n", i, i)
	dir3, tab3 := md_setup(t, "cap.md", strings.to_string(b))
	for i in 0 ..= MD_EMBEDS_MAX do md_image_fixture(t, dir3, fmt.tprintf("%d.png", i), TINY_PNG)
	v3, e3 := md_view_of(tab3), editor_of(tab3)
	md_embeds_check_disk(v3, e3)
	md_layout_now(t, tab3)
	testing.expect(t, len(v3.embeds) == MD_EMBEDS_MAX && md_image_piece_count(v3) == MD_EMBEDS_MAX && strings.contains(md_shown_text(), "🖼"), "distinct cap")
	md_view_check(t, v3)

	dir4, tab4 := md_setup(t, "rep.md", strings.repeat("![thumb](shot.png) ", 300, context.temp_allocator))
	md_image_fixture(t, dir4, "shot.png", TINY_PNG)
	v4, e4 := md_view_of(tab4), editor_of(tab4)
	md_embeds_check_disk(v4, e4)
	md_layout_now(t, tab4)
	testing.expect(t, len(v4.embeds) == 1 && md_image_piece_count(v4) == 256 && strings.contains(md_shown_text(), "🖼"), "repeat cap")
	md_view_check(t, v4)

	// Source pixel ceiling (7072^2 refused, 7071^2 allowed) + recovery, and head-bytes vs deep-EXIF JPEG
	dir5, tab5 := md_setup(t, "lim.md", "![huge](a.png) ![large](b.png) ![bmp](c.png) ![jpeg](d.jpg)\n")
	md_big_bmp(t, dir5, "a.png", 7072, 7072)
	md_big_bmp(t, dir5, "b.png", 7071, 7071)
	md_big_bmp(t, dir5, "c.png", 1600, 1600)
	jpeg := strings.builder_make(context.temp_allocator)
	strings.write_string(&jpeg, "\xff\xd8")
	for _ in 0 ..< 2 {
		strings.write_string(&jpeg, "\xff\xe1\xff\xff")
		for _ in 0 ..< 0xffff - 2 do strings.write_byte(&jpeg, 0)
	}
	strings.write_string(&jpeg, "\xff\xc0\x00\x11\x08\x00\x10\x00\x20\x03\x01\x22\x00\x02\x11\x01\x03\x11\x01\xff\xd9")
	jpeg_sz := i64(strings.builder_len(jpeg))
	md_image_fixture(t, dir5, "d.jpg", strings.to_string(jpeg))
	testing.expect(t, 7072 * 7072 > MD_EMBED_SOURCE_PIXELS_MAX && 7071 * 7071 <= MD_EMBED_SOURCE_PIXELS_MAX, "boundary")
	v5, e5 := md_view_of(tab5), editor_of(tab5)
	md_embeds_check_disk(v5, e5)
	md_layout_now(t, tab5)
	if !testing.expect_value(t, len(v5.embeds), 4) do return
	testing.expect(t, v5.embeds[0].w == 0 && v5.embeds[1].w == 7071 && strings.contains(md_shown_text(), "huge"), "huge refused, large allowed")
	testing.expect(t, v5.embeds[2].w == 1600 && v5.embeds[2].bytes == MD_EMBED_HEAD_BYTES, "BMP read head bytes only")
	testing.expect(t, v5.embeds[3].w == 32 && v5.embeds[3].h == 16 && v5.embeds[3].bytes == jpeg_sz, "deep EXIF JPEG read whole")
	md_view_check(t, v5)
	md_image_fixture(t, dir5, "a.png", TINY_PNG)
	md_embeds_check_disk(v5, e5)
	md_layout_now(t, tab5)
	testing.expect(t, v5.embeds[0].w == 2 && !strings.contains(md_shown_text(), "🖼"), "over-budget recovers")
	md_view_check(t, v5)
}

// 3b. Absolute local paths (metamorphic): one image named by a relative path, its absolute path,
//     an absolute path through a symlinked folder and (macOS) the /private-less path is one file
//     and draws the same; schemes, protocol-relative, control characters, backslashes, credentials
//     and secrets named by absolute paths stay refused, unread.
@(test)
markdown_image_absolute_paths :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir, tab := md_setup(t, "a.md", "")
	img := md_image_fixture(t, dir, "img/a.png", TINY_PNG)
	testing.expect_value(t, os.symlink(fmt.tprintf("%s/img", dir), fmt.tprintf("%s/alias", dir)), nil)
	config := fmt.tprintf("%s/pi", dir)
	core.tk_env(t, "PI_CODING_AGENT_DIR", config)
	auth := md_image_fixture(t, config, "auth.json", TINY_PNG)
	key := md_image_fixture(t, dir, "synthetic/id_ed25519", TINY_PNG)
	testing.expect_value(t, os.symlink(auth, fmt.tprintf("%s/cred.png", dir)), nil)
	testing.expect_value(t, os.symlink(key, fmt.tprintf("%s/key.png", dir)), nil)
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, "![rel](img/a.png) ![abs](%s) ![sym](%s/alias/a.png?v=1#x)", img, dir)
	shown := 3
	// tk_dir is resolved: /private/tmp/... or /private/var/...; /tmp and /var are symlinks to them
	if strings.has_prefix(dir, "/private/") {
		fmt.sbprintf(&b, " ![tmp](%s)", img[len("/private"):])
		shown += 1
	}
	fmt.sbprintf(&b, "\n\n![scheme](file://%s) ![proto](/%s) ![nul](%s/img/a%%00.png) ![bs](%s/img%%5Ca.png) ![cred](%s/cred.png) ![secret](%s/key.png)\n", img, img, dir, dir, dir, dir)
	_ = os.write_entire_file(fmt.tprintf("%s/a.md", dir), b.buf[:])
	v, e := md_view_of(tab), editor_of(tab)
	editor_reopen(e)
	md_layout_now(t, tab)

	pics: [dynamic]Md_Piece
	pics.allocator = context.temp_allocator
	for p in v.lay.pieces do if p.kind == .Image do append(&pics, p)
	if !testing.expectf(t, len(pics) == shown, "images shown %d, want %d", len(pics), shown) do return
	for p in pics do testing.expect(t, p.w == pics[0].w && p.h == pics[0].h && p.w > 0, "every path draws the same")
	same := 0
	for m in v.embeds do if m.path == img do same += 1
	testing.expect_value(t, same, 1) // the relative and the absolute path are one embed
	for m in v.embeds do if filepath.base(m.path) == "cred.png" || filepath.base(m.path) == "key.png" {
		testing.expectf(t, m.bytes == 0 && m.pic.pixels == nil, "unexpected read: %s", m.path)
	}
	for alt in ([]string{"scheme", "proto", "nul", "bs", "cred", "secret"}) {
		found := false
		for p in v.lay.pieces do if p.kind == .Text && p.ink == .Muted && p.text == alt do found = true
		testing.expect(t, found, alt)
	}
	md_settle(v, 0, v.lay.height + 1)
	for m in v.embeds do if m.w > 0 do testing.expectf(t, m.pic.pixels != nil, "decoded: %s", m.path)
	md_view_check(t, v)
}

// 4. Resize & scale contracts: linear-light/alpha exact fit, shown-size downscale, Retina 2x
//    never-upscale, wider re-decode keeping old texture until adopt & narrower reuse, 3x3 table.
@(test)
markdown_image_resize_and_scale_contract :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	testing.cleanup(t, proc(_: rawptr) { free_all(context.temp_allocator) }, nil)

	// Linear-light and alpha-weighted image_decode fit
	make_png :: proc(w, h: int, px: []u8) -> []u8 {
		out := make([dynamic]u8, context.temp_allocator)
		sink :: proc "c" (ctx: rawptr, data: rawptr, size: c.int) {
			context = runtime.default_context()
			context.allocator = context.temp_allocator
			append((^[dynamic]u8)(ctx), ..([^]u8)(data)[:size])
		}
		stbi.write_png_to_func(sink, &out, c.int(w), c.int(h), 4, raw_data(px), c.int(w * 4))
		return out[:]
	}
	near :: proc(t: ^testing.T, got: []u8, want: [4]int, what: string) {
		ok := len(got) == 4
		if ok do for k in 0 ..< 4 do if abs(int(got[k]) - want[k]) > 2 do ok = false
		testing.expectf(t, ok, "%s: got %v want %v", what, got, want)
	}
	v1, w1, _ := image_decode(make_png(2, 2, {255, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255}), .PNG, fit_w = 1, fit_h = 1)
	defer delete(v1.pixels)
	testing.expect(t, w1 == "" && v1.w == 2 && v1.h == 2 && v1.tw == 1 && v1.th == 1, "2x2->1x1")
	near(t, v1.pixels, {188, 137, 137, 255}, "linear light")
	v2, w2, _ := image_decode(make_png(2, 1, {255, 0, 0, 255, 0, 0, 255, 85}), .PNG, fit_w = 1, fit_h = 1)
	defer delete(v2.pixels)
	testing.expect_value(t, w2, "")
	near(t, v2.pixels, {225, 0, 137, 170}, "alpha weighted")

	// Exact shown-size downscale (2400x1800) & Retina 2x never-upscale (TINY_PNG 2x1)
	dir, tab := md_setup(t, "s.md", "![photo](a.png) ![tiny](b.png)\n")
	md_big_bmp(t, dir, "a.png", 2400, 1800)
	md_image_fixture(t, dir, "b.png", TINY_PNG)
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	app.dpi = 2
	defer app.dpi = 1
	md_ensure_layout(v, e, 900)
	pa, pb: Md_Piece
	for q in v.lay.pieces do if q.kind == .Image {
		if q.text == "photo" do pa = q
		if q.text == "tiny" do pb = q
	}
	if !testing.expect(t, pa.w > 0 && pb.w == 4 && pb.h == 2 && len(v.embeds) == 2, "laid out at dpi=2") do return
	md_settle(v, 0, 1200)
	testing.expectf(t, v.embeds[0].pic.w == 2400 && v.embeds[0].pic.tw == int(math.ceil(pa.w)) && v.embeds[0].pic.th == int(math.ceil(pa.h)), "downscaled to shown")
	testing.expect(t, v.embeds[1].pic.tw == 2 && v.embeds[1].pic.th == 1, "tiny never upscaled")
	md_view_check(t, v)
	app.dpi = 1

	// Wider window re-decodes keeping old texture until adopt; narrower reuses pixels
	N :: 3
	dir2, tab2 := md_setup(t, "w.md", "![a](0.png)\n\n![b](1.png)\n\n![c](2.png)\n")
	for i in 0 ..< N do md_big_bmp(t, dir2, fmt.tprintf("%d.png", i), 1800, 300)
	testing.expect(t, N > MD_EMBED_QUEUE_MAX, "spans >1 frame")
	vw, ew := md_view_of(tab2), editor_of(tab2)
	md_embeds_check_disk(vw, ew)
	shown_w :: proc(v: ^Md_View) -> int {
		for p in v.lay.pieces do if p.kind == .Image do return int(math.ceil(p.w))
		return 0
	}
	md_ensure_layout(vw, ew, 300)
	md_settle(vw, 0, vw.lay.height + 1)
	small := vw.embeds[0].pic.tw
	testing.expect_value(t, small, shown_w(vw))
	md_ensure_layout(vw, ew, 900)
	for _ in 0 ..< 16 {
		md_embeds_prepare(vw, 0, vw.lay.height + 1)
		for m in vw.embeds do testing.expect_value(t, m.pic.w, 1800)
		md_images_wait()
		for m in vw.embeds do testing.expect(t, m.pic.w == 1800 && (m.job == 0 || m.pic.tw == small), "keeps old texture until adopt")
		arrived := md_images_tick()
		md_view_check(t, vw)
		if !arrived do break
	}
	for m in vw.embeds do testing.expect(t, m.pic.tw >= shown_w(vw) && 2 * m.pic.tw >= 3 * small, "re-decoded larger")
	before := raw_data(vw.embeds[0].pic.pixels)
	md_ensure_layout(vw, ew, 300)
	md_settle(vw, 0, vw.lay.height + 1)
	testing.expect_value(t, raw_data(vw.embeds[0].pic.pixels), before) // narrower keeps larger texture
	md_view_check(t, vw)

	// 3x3 table of 1800x1500 photos (> budget raw) all decode as thumbnails within budget
	tb_md := strings.builder_make(context.temp_allocator)
	strings.write_string(&tb_md, "| a | b | c |\n|---|---|---|\n")
	for r in 0 ..< 3 {
		for col in 0 ..< 3 do fmt.sbprintf(&tb_md, "| ![p%d](%d.png) ", r * 3 + col, r * 3 + col)
		strings.write_string(&tb_md, "|\n")
	}
	dir3, tab3 := md_setup(t, "tbl.md", strings.to_string(tb_md))
	for i in 0 ..< 9 do md_big_bmp(t, dir3, fmt.tprintf("%d.png", i), 1800, 1500)
	testing.expect(t, i64(9) * 1800 * 1500 > MD_EMBED_PIXELS_MAX, "over budget raw")
	vt, et := md_view_of(tab3), editor_of(tab3)
	md_embeds_check_disk(vt, et)
	md_layout_now(t, tab3)
	md_settle(vt, 0, vt.lay.height + 1)
	for m in vt.embeds do testing.expect_value(t, m.pic.w, 1800)
	testing.expect(t, vt.embed_pixels <= MD_EMBED_PIXELS_MAX, "table within budget")
	md_view_check(t, vt)
}

// 5. Viewport budget, scroll eviction/re-decode, all-on-screen override + steady-state idempotence,
//    large-image prefetch gate, per-frame read cap, and reserved-pixel prefetch budgeting.
@(test)
markdown_image_budget_scroll_and_prefetch :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	N :: 40
	SIDE :: 820
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< N do fmt.sbprintf(&b, "![image %d](%d.png)\n\n", i, i)
	dir, tab := md_setup(t, "scroll.md", strings.to_string(b))
	for i in 0 ..< N do md_big_bmp(t, dir, fmt.tprintf("%d.png", i), SIDE, SIDE)
	testing.expect(t, i64(N) * SIDE * SIDE > MD_EMBED_PIXELS_MAX, "fixture > budget")
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	if !testing.expect(t, len(v.embeds) == N && md_image_piece_count(v) == N, "all laid out") do return
	for m in v.embeds do testing.expect(t, m.w == SIDE && m.pic.w == 0, "sizes only after layout")

	pane: f32 = 600
	md_settle(v, 0, pane)
	testing.expect(t, v.embeds[0].pic.tw == SIDE && v.embeds[N - 1].pic.w == 0, "first decoded, last deferred")
	evicted := false
	for top: f32 = 0; top < v.lay.height; top += pane / 2 {
		md_settle(v, top, top + pane)
		testing.expect(t, v.embed_pixels <= MD_EMBED_PIXELS_MAX, "budget always holds while scrolling")
		md_view_check(t, v)
		if v.embeds[0].pic.w == 0 do evicted = true
	}
	testing.expect(t, evicted && v.embeds[N - 1].pic.w == SIDE && v.embeds[0].pic.pixels == nil, "witness: evicted top, decoded bottom")
	md_settle(v, 0, pane)
	testing.expect(t, v.embeds[0].pic.w == SIDE, "witness: re-decoded top")
	md_view_check(t, v)

	// All 40 on-screen together: all decode even > MD_EMBED_PIXELS_MAX, and next prepare is idempotent
	bottom := v.lay.height + 1
	md_settle(v, 0, bottom)
	for m in v.embeds do testing.expect_value(t, m.pic.tw, SIDE)
	testing.expect(t, v.embed_pixels > MD_EMBED_PIXELS_MAX, "witness: on-screen exceeds budget")
	md_view_check(t, v)
	held: [N]rawptr
	for m, i in v.embeds do held[i] = raw_data(m.pic.pixels)
	testing.expect(t, !md_embeds_prepare(v, 0, bottom) && md_queued() == 0 && v.embed_reserved == 0, "steady state idempotent")
	for m, i in v.embeds do testing.expect(t, raw_data(m.pic.pixels) == held[i] && m.job == 0, "no redundant decode")

	// Large image (> MD_EMBED_PREFETCH_SOURCE_MAX) skipped while near, decoded once on-screen
	dir2, tab2 := md_setup(t, "pre.md", "![first](a.png)\n\n![large](b.png)\n")
	md_big_bmp(t, dir2, "a.png", 1000, 1000)
	md_big_bmp(t, dir2, "b.png", 3000, 3000)
	testing.expect(t, 3000 * 3000 > MD_EMBED_PREFETCH_SOURCE_MAX, "over prefetch limit")
	v2, e2 := md_view_of(tab2), editor_of(tab2)
	md_embeds_check_disk(v2, e2)
	md_layout_now(t, tab2)
	large: Md_Piece
	for p in v2.lay.pieces do if p.kind == .Image && p.text == "large" do large = p
	testing.expect(t, large.y > pane && large.y < 2 * pane, "near, not on screen")
	md_settle(v2, 0, pane)
	testing.expect(t, v2.embeds[0].pic.w == 1000 && v2.embeds[1].near == v2.draws && v2.embeds[1].pic.w == 0, "large not prefetched")
	md_settle(v2, large.y, large.y + pane)
	testing.expect_value(t, v2.embeds[1].pic.w, 3000)
	md_view_check(t, v2)

	// Per-frame read cap (MD_EMBED_READ_BYTES_PER_FRAME): 2 tall 4.4MB BMPs pace over 2 frames
	dir3, tab3 := md_setup(t, "pace.md", "![a](a.png) ![b](b.png)\n")
	for nm in ([]string{"a.png", "b.png"}) do md_big_bmp(t, dir3, nm, 820, 5400)
	v3, e3 := md_view_of(tab3), editor_of(tab3)
	md_embeds_check_disk(v3, e3)
	md_layout_now(t, tab3)
	testing.expect(t, v3.embeds[0].stamp.size > MD_EMBED_READ_BYTES_PER_FRAME / 2 + 1, "pair > frame read cap")
	md_images_pause(true)
	testing.expect(t, md_embeds_prepare(v3, 0, v3.lay.height + 1) && md_queued() == 1 && v3.embeds[0].job != 0 && v3.embeds[1].job == 0, "frame 1 reads one")
	testing.expect(t, !md_embeds_prepare(v3, 0, v3.lay.height + 1) && md_queued() == 2 && v3.embeds[1].job != 0, "frame 2 reads second")
	md_images_pause(false)
	md_settle(v3, 0, v3.lay.height + 1)
	testing.expect(t, v3.embeds[0].pic.w == 820 && v3.embeds[1].pic.w == 820, "both decoded")
	md_view_check(t, v3)

	// Prefetch counts embed_reserved: 35x820^2 on screen + two 600^2 near -> room for only one
	SHOWN :: 35
	rb := strings.builder_make(context.temp_allocator)
	for i in 0 ..< SHOWN + 2 do fmt.sbprintf(&rb, "![image %d](%d.png)\n\n", i, i)
	dir4, tab4 := md_setup(t, "res.md", strings.to_string(rb))
	for i in 0 ..< SHOWN do md_big_bmp(t, dir4, fmt.tprintf("%d.png", i), 820, 820)
	v4, e4 := md_view_of(tab4), editor_of(tab4)
	md_embeds_check_disk(v4, e4)
	md_layout_now(t, tab4)
	bot4: f32
	for p in v4.lay.pieces do if p.kind == .Image && p.image == SHOWN - 1 do bot4 = p.y + p.h
	md_settle(v4, 0, bot4)
	for i in SHOWN ..< SHOWN + 2 do md_big_bmp(t, dir4, fmt.tprintf("%d.png", i), 600, 600)
	md_embeds_check_disk(v4, e4)
	md_layout_now(t, tab4)
	testing.expect(t, v4.embed_pixels + 600 * 600 <= MD_EMBED_PIXELS_MAX && v4.embed_pixels + 2 * 600 * 600 > MD_EMBED_PIXELS_MAX, "room for 1")
	md_images_pause(true)
	md_embeds_prepare(v4, 0, bot4)
	testing.expect(t, v4.embeds[SHOWN].job != 0 && v4.embeds[SHOWN + 1].job == 0 && v4.embed_pixels + v4.embed_reserved <= MD_EMBED_PIXELS_MAX, "reserved counted")
	md_view_check(t, v4)
	md_images_pause(false)
	md_settle(v4, 0, bot4)
	testing.expect(t, v4.embeds[SHOWN].pic.w == 600 && v4.embeds[SHOWN + 1].pic.w == 0, "only one prefetched")
	md_view_check(t, v4)
}

// 6. Relative path/disk lifecycle, unpaintable & corrupt fallback, stale result release,
//    async worker queueing/cancellation (queued/finished/running/far-scroll/doc-change/tab-drop),
//    multi-tab queue preemption, shutdown/restart, and main-thread spawn fallback.
@(test)
markdown_image_worker_lifecycle_and_cancellation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	// Relative images, deduped linked image, resize reuse, delete/restore, doc reload
	rel_doc := "![diagram](shot.png) ![sub](./sub/a.png) ![space](a%20b.png?x#y) ![sibling](../sibling.png)\n\n[![linked](./sub/../shot.png#again)](https://example.com/) ![wide](wide.png)"
	dir, tab := md_setup(t, "docs/a.md", rel_doc)
	shot := md_image_fixture(t, dir, "docs/shot.png", TINY_PNG)
	for nm in ([]string{"docs/sub/a.png", "docs/a b.png", "sibling.png"}) do md_image_fixture(t, dir, nm, TINY_PNG)
	md_image_fixture(t, dir, "docs/wide.png", WIDE_PNG)
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	testing.expect(t, len(v.embeds) == 5 && len(v.lay.links) == 1 && md_image_piece_count(v) == 6, "5 cached, 6 pieces, 1 link")
	v.area = {0, 0, 900, 600}
	col := min(900 - 2 * px(MD_PAD_X), px(MD_MAX_W))
	shot_slot: i32 = -1
	for p in v.lay.pieces do if p.kind == .Image {
		if p.text == "wide" do testing.expect(t, p.w == col && p.w == p.h * 8193, "wide aspect")
		else do testing.expect(t, p.w == 2 * app.dpi && p.h == app.dpi, "tiny size")
		testing.expect(t, strings.contains(strings.to_string(v.lay.plain), p.text), p.text)
		if p.text == "diagram" do shot_slot = p.image
		if p.text == "linked" {
			testing.expect_value(t, p.image, shot_slot)
			md_click(p.x + p.w / 2, p.y + p.h / 2)
			testing.expect(t, len(opened) == 1 && opened[0] == "https://example.com/", "linked image click")
		}
	}
	md_prepare_now(v, 0, 600)
	pix0 := raw_data(v.embeds[shot_slot].pic.pixels)
	testing.expect(t, pix0 != nil, "decoded")
	md_ensure_layout(v, e, 400)
	md_prepare_now(v, 0, 600)
	testing.expect_value(t, raw_data(v.embeds[shot_slot].pic.pixels), pix0)
	os.remove(shot)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	testing.expect(t, v.embeds[shot_slot].pic.pixels == nil && strings.contains(md_shown_text(), "🖼"), "deleted -> alt")
	md_image_fixture(t, dir, "docs/shot.png", TINY_PNG)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	testing.expect(t, !strings.contains(md_shown_text(), "🖼"), "restored")
	md_view_check(t, v)
	md_image_fixture(t, dir, "docs/a.md", "No more images\n")
	editor_check_disk(e)
	md_layout_now(t, tab)
	testing.expect_value(t, len(v.embeds), 0)
	md_view_check(t, v)

	// Unpaintable, disk change before decode, corrupt IDAT, and stale result release
	dir2, tab2 := md_setup(t, "u.md", "![a](a.png) ![b](b.png)\n")
	md_image_fixture(t, dir2, "a.png", TINY_PNG)
	md_image_fixture(t, dir2, "b.png", TINY_PNG + "\x00")
	vu, eu := md_view_of(tab2), editor_of(tab2)
	md_embeds_check_disk(vu, eu)
	md_layout_now(t, tab2)
	md_settle(vu, 0, 600)
	md_texture_redraw = false
	md_embed_unpaintable(vu, &vu.embeds[0])
	testing.expect(t, vu.embeds[0].failed && vu.embeds[0].pic.pixels == nil && vu.embeds_changed && md_texture_redraw, "unpaintable clears & redraws")
	md_texture_redraw = false
	md_view_check(t, vu)
	md_layout_now(t, tab2)
	md_settle(vu, 0, 600)
	testing.expect(t, vu.embeds[0].pic.w == 0 && strings.contains(md_shown_text(), "🖼"), "unpaintable stays alt")
	// Changed before decode (size changes to WIDE_PNG) -> re-laid out & decoded; then corrupt IDAT -> failed
	md_image_fixture(t, dir2, "a.png", TINY_PNG + "\x00\x00")
	md_embeds_check_disk(vu, eu)
	md_layout_now(t, tab2)
	md_image_fixture(t, dir2, "a.png", string(WIDE_PNG))
	md_embeds_prepare(vu, 0, 600)
	testing.expect(t, vu.embeds[0].pic.w == 0 && !vu.embeds[0].tried && vu.embeds_changed, "changed before decode")
	md_layout_now(t, tab2)
	md_prepare_now(vu, 0, 600)
	testing.expect_value(t, vu.embeds[0].pic.w, 8193)
	bad := strings.concatenate({TINY_PNG[:37], "JUNK", TINY_PNG[41:]}, context.temp_allocator)
	md_image_fixture(t, dir2, "a.png", bad)
	md_embeds_check_disk(vu, eu)
	md_layout_now(t, tab2)
	md_prepare_now(vu, 0, 600)
	md_layout_now(t, tab2)
	testing.expect(t, vu.embeds[0].failed && strings.contains(md_shown_text(), "🖼"), "corrupt IDAT fails to alt")
	md_view_check(t, vu)

	// Stale result release: mtime changed & failed set while finished decode waits in done queue
	md_big_bmp(t, dir2, "a.png", 400, 300)
	md_big_bmp(t, dir2, "b.png", 200, 100)
	md_embeds_check_disk(vu, eu)
	md_layout_now(t, tab2)
	md_embeds_prepare(vu, 0, 600)
	md_images_wait()
	testing.expect_value(t, vu.embed_reserved, i64(400 * 300 + 200 * 100))
	vu.embeds[0].stamp.mtime += 1
	vu.embeds[1].failed = true
	testing.expect(t, md_images_tick(), "stale results processed")
	testing.expect(t, vu.embed_reserved == 0 && vu.embeds[0].pic.w == 0 && vu.embeds[1].pic.w == 0, "stale results not adopted")
	md_view_check(t, vu)

	// Queued-once (on-screen first), far-scroll drop, doc-change/tab-drop cancel (queued, finished, running)
	sb := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 8 do fmt.sbprintf(&sb, "![image %d](%d.png)\n\n", i, i)
	dir3, tab3 := md_setup(t, "q.md", strings.to_string(sb))
	for i in 0 ..< 8 do md_big_bmp(t, dir3, fmt.tprintf("%d.png", i), 820, 820)
	vq, eq := md_view_of(tab3), editor_of(tab3)
	md_embeds_check_disk(vq, eq)
	md_layout_now(t, tab3)
	md_images_pause(true)
	for _ in 0 ..< 5 do md_embeds_prepare(vq, 0, 600) // idempotent queueing
	testing.expect_value(t, md_queued(), 2)
	sync.lock(&md_images.mu)
	on0, on1 := md_images.queue[0].on_screen, md_images.queue[1].on_screen
	sync.unlock(&md_images.mu)
	testing.expect(t, on0 && !on1, "on-screen queued before near")
	// Scroll far away -> drops queued top jobs, queues bottom
	end := vq.lay.height
	md_embeds_prepare(vq, end - 600, end)
	testing.expect(t, vq.embeds[0].job == 0 && vq.embeds[1].job == 0 && vq.embeds[7].job != 0 && md_queued() == MD_EMBED_QUEUE_MAX, "far jobs dropped")
	md_view_check(t, vq)
	// Doc change drops queued jobs
	md_image_fixture(t, dir3, "q.md", "![a](0.png) ![b](1.png)\n")
	editor_check_disk(eq)
	md_layout_now(t, tab3)
	testing.expect(t, md_queued() == 0 && vq.embed_reserved == 0, "doc change clears queued")
	md_images_pause(false)
	testing.expect(t, !md_images_drain(), "no stale delivery")
	// Finished-not-adopted dropped on doc change; then file change drops waiting embed
	md_embeds_prepare(vq, 0, 600)
	md_images_wait()
	testing.expect_value(t, md_done_count(), 2)
	md_image_fixture(t, dir3, "q.md", "![a](0.png)\n\nchanged\n")
	editor_check_disk(eq)
	md_layout_now(t, tab3)
	testing.expect(t, md_done_count() == 0 && !md_images_tick() && vq.embeds[0].pic.w == 0, "doc change frees finished")
	// Finished for a file that changed since: md_embeds_check_disk unqueues the waiting embed
	md_embeds_prepare(vq, 0, 600)
	md_images_wait()
	testing.expect(t, vq.embeds[0].job != 0 && vq.embed_reserved > 0, "waiting embed reserved")
	md_big_bmp(t, dir3, "0.png", 320, 240)
	md_embeds_check_disk(vq, eq)
	testing.expect(t, vq.embeds[0].job == 0 && vq.embed_reserved == 0, "disk change unqueues waiting embed")
	testing.expect(t, md_images_tick() && md_done_count() == 0 && vq.embeds[0].pic.w == 0 && vq.embed_pixels == 0, "stale result dropped")
	md_layout_now(t, tab3)
	// Running decode dropped on doc change, then on tab drop
	md_images_hold(true)
	md_embeds_prepare(vq, 0, 600)
	testing.expect(t, md_images_wait_running() && vq.embed_reserved > 0, "worker running")
	md_image_fixture(t, dir3, "q.md", "![a](0.png)\n\nchanged2\n")
	editor_check_disk(eq)
	md_layout_now(t, tab3)
	testing.expect_value(t, vq.embed_reserved, i64(0))
	md_images_hold(false)
	md_images_wait()
	testing.expect(t, md_images_tick() && md_done_count() == 0 && vq.embeds[0].pic.w == 0, "running result freed")
	md_images_hold(true)
	md_embeds_prepare(vq, 0, 600)
	testing.expect(t, md_images_wait_running(), "running before drop")
	md_drop(tab3)
	md_images_hold(false)
	md_images_wait()
	testing.expect(t, md_images_tick() && md_done_count() == 0, "running for closed tab freed")

	// Multi-tab shared queue preemption + frame_done demotion + shutdown/restart + spawn fallback
	dir4, tab_a := md_setup(t, "a.md", "![a1](a1.png)\n\n![a2](a2.png)\n")
	for nm in ([]string{"a1.png", "a2.png", "b1.png", "b2.png", "b3.png"}) do md_big_bmp(t, dir4, nm, 400, 300)
	va, ea := md_view_of(tab_a), editor_of(tab_a)
	md_embeds_check_disk(va, ea)
	md_layout_now(t, tab_a)
	rb := core.run_command(core.Markdown_Open{path = md_image_fixture(t, dir4, "b.md", "![b1](b1.png) ![b2](b2.png) ![b3](b3.png)\n")}, {kind = .Script})
	testing.expect(t, rb.ok, rb.error)
	md_layout_now(t, rb.created_id)
	vb := md_view_of(rb.created_id)
	above_top, above_bot: f32
	for p in va.lay.pieces do if p.kind == .Image { above_top, above_bot = p.y - 700, p.y - 100; break }
	md_images_pause(true)
	md_embeds_prepare(va, above_top, above_bot) // A prefetch fills queue
	md_images_frame_done()
	md_embeds_prepare(vb, 0, 600) // B on-screen preempts A prefetch
	testing.expect(t, vb.embeds[0].job != 0 && vb.embeds[1].job != 0 && vb.embeds[2].job == 0 && va.embed_reserved == 0, "B preempts A")
	md_images_frame_done()
	md_embeds_prepare(va, 0, 600) // B still counts on-screen this frame
	testing.expect_value(t, va.embeds[0].job, u64(0))
	md_images_frame_done() // B not drawn -> demoted
	md_embeds_prepare(va, 0, 600) // A preempts B
	testing.expect(t, va.embeds[0].job != 0 && va.embeds[1].job != 0 && vb.embed_reserved == 0, "A preempts demoted B")
	md_images_pause(false)
	md_images_wait() // 2 finished
	md_images_pause(true)
	md_embeds_prepare(vb, 0, 600) // queued + finished + worker alive
	testing.expect(t, md_queued() == 2 && md_done_count() == 2 && md_images.worker != nil, "worker active before shutdown")
	md_images_shutdown()
	testing.expect(t, md_images.worker == nil && md_images.queue == nil && md_images.done == nil && !md_images.paused, "shutdown cleans all")
	// Spawn failure falls back to main thread, then recovers when spawn returns
	spawn_orig := md_images_spawn
	defer md_images_spawn = spawn_orig
	md_images_spawn = proc() -> ^thread.Thread { return nil }
	md_image_fixture(t, dir4, "b.md", "![b1](b1.png) ![b2](b2.png) ![b3](b3.png)\n\nreload\n")
	editor_check_disk(editor_of(rb.created_id))
	md_layout_now(t, rb.created_id)
	md_embeds_prepare(vb, 0, 600)
	testing.expect(t, md_images.worker == nil && md_queued() == 0 && vb.embeds[0].pic.w == 400 && vb.embeds[2].pic.w == 400, "main-thread fallback")
	md_view_check(t, vb)
	md_images_spawn = spawn_orig
	md_big_bmp(t, dir4, "b1.png", 200, 100)
	md_embeds_check_disk(vb, editor_of(rb.created_id))
	md_layout_now(t, rb.created_id)
	md_prepare_now(vb, 0, 600)
	testing.expect(t, md_images.worker != nil && vb.embeds[0].pic.w == 200, "worker restarted")
	md_view_check(t, vb)
}

// The markdown layout tests' setup (they lay out with the real fonts): text size, dpi and fonts
// back to the defaults afterwards.
@(private = "file")
md_audit_begin :: proc(t: ^testing.T) -> (alloc: runtime.Allocator, ok: bool) {
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
	heap := runtime.heap_allocator()
	context.allocator = heap
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return heap, false
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		state.settings.text_size = .Default
		app.dpi = 1
		fonts_apply(theme_font_config(theme()), 1)
	}, nil)
	return heap, true
}

@(private = "file")
MD_AUDIT_DOC :: "# A heading long enough to wrap across more than one line at the narrowest widths we lay out\n\n" +
	"Body text with *emphasis*, **strong**, ~~struck~~, `code spans`, a [link](https://example.com), an autolink www.example.com and an ![image of a bowl of soup](soup.png). " +
	"A very long word: Averyveryverylongwordwithoutanyspacesthatmustbecutbetweencharacters. Glued runs: a built-in assistant, **Atlas**, in a drawer; [x](#y), `z`; (**bold**).\n\n" +
	"- [ ] an open task\n- [x] a done task\n  1. nested ordered with a long line of text that wraps at narrow widths and keeps going\n  2. second\n     - deeper\n       - deeper still with `code`\n\n" +
	"> A quote with a [link inside](#a-heading) and enough text to wrap onto a second line at most widths.\n>\n> > A nested quote.\n\n" +
	"| Name | Minutes | A long header for a column that has long notes | Right |\n|:-----|:-:|---|--:|\n| Soup | 30 | *hot*, with a long note that wraps inside its cell at narrow widths | 1 |\n| Salad | 5 | `cold` | 22 |\n| Averyveryverylongcellwithoutspaces | 1 | x | 333 |\n\n" +
	"```go\nfunc main() {\n\tfmt.Println(\"a long line of code that goes on and on past the right edge of the pane at narrow widths\")\n}\n```\n\n" +
	"```mermaid\ngraph TD\n  A --> B\n```\n\n    indented code\n\n<div>an html block</div>\n\n---\n\n###### A small heading\n\nThe end.\n"

@(private = "file")
MD_GUIDE :: #load("../docs/GUIDE.md", string)

// Preview layout (md_draw, not Clay): across pane widths, text sizes & 1x/2x, no overlaps, stays
// inside pane, shaped run widths match, and glued punctuation never starts a line alone.
@(test)
markdown_preview_audit :: proc(t: ^testing.T) {
	alloc, ok := md_audit_begin(t)
	if !ok do return
	context.allocator = alloc
	problems := 0
	bad :: proc(t: ^testing.T, problems: ^int, format: string, args: ..any) {
		problems^ += 1
		if problems^ <= 60 do testing.expectf(t, false, format, ..args)
	}
	for text in ([]string{MD_AUDIT_DOC, MD_GUIDE}) {
		v := new(Md_View)
		v.doc = md_parse(text)
		defer { md_free(v.doc); lay_free(&v.lay); free(v) }
		for size in core.Text_Size do for dpi in ([]f32{1, 2}) {
			state.settings.text_size = size
			app.dpi = dpi
			fonts_apply(theme_font_config(theme()), dpi)
			for pane in ([]f32{320, 480, 700, 1000, 1400}) {
				w := pane * dpi
				md_layout(v, w)
				where_ := fmt.tprintf("%v %vx pane=%v", size, dpi, pane)
				ps := v.lay.pieces[:]
				line_x0: map[f32]f32
				defer delete(line_x0)
				for p in ps do if p.kind == .Text {
					if p.x < -0.5 || p.x + p.w > w + 0.5 do bad(t, &problems, "%s: %q outside pane (%.1f..%.1f of %.1f)", where_, p.text, p.x, p.x + p.w, w)
					if !(p.font == .Mono && p.scale == 1 && !p.code) {
						real := md_measure(p.text, {font = p.font, bold = p.bold, italic = p.italic, scale = p.scale})
						if abs(real - p.w) > 0.5 && p.find >= 0 do bad(t, &problems, "%s: %q is %.1f wide, run %.1f", where_, p.text, p.w, real)
					}
					if x, has := line_x0[p.y]; !has || p.x < x do line_x0[p.y] = p.x
				}
				for p, i in ps do if p.kind == .Text && p.find >= 0 && !p.code && p.font != .Mono && len(p.text) > 0 && strings.index_byte(",.;)", p.text[0]) >= 0 {
					if line_x0[p.y] != p.x || p.x <= 0 do continue
					k := i - 1
					for k >= 0 && (ps[k].kind != .Text || ps[k].y >= p.y) do k -= 1
					if k >= 0 && line_x0[ps[k].y] == ps[k].x do continue
					bad(t, &problems, "%s: line starts with %q (after %q)", where_, p.text, k >= 0 ? ps[k].text : "")
				}
				for a, i in ps do if a.kind == .Text {
					for j := i + 1; j < len(ps) && ps[j].y < a.y + a.h - 0.5; j += 1 {
						b := ps[j]
						if b.kind != .Text do continue
						if b.x < a.x + a.w - 0.5 && a.x < b.x + b.w - 0.5 && b.y < a.y + a.h - 0.5 && a.y < b.y + b.h - 0.5 {
							bad(t, &problems, "%s: %q overlaps %q", where_, a.text, b.text)
						}
					}
				}
			}
		}
	}
}

// TIMING: linear-time layout on pathological 16 KB and 200 KB words, code spans, URLs, links.
@(test)
markdown_layout_pathological :: proc(t: ^testing.T) {
	alloc, ok := md_audit_begin(t)
	if !ok do return
	context.allocator = alloc
	rep :: proc(s: string, n: int) -> string {return strings.repeat(s, n, context.temp_allocator)}
	cases :: proc(k: int) -> [4][2]string {
		return {
			{"a word", rep("abcdefghij", k)},
			{"a code span", strings.concatenate({"`", rep("x=1;", k * 10 / 4), "`"}, context.temp_allocator)},
			{"a URL", strings.concatenate({"https://example.com/", rep("a1b2c3d4e5", k)}, context.temp_allocator)},
			{"link text", strings.concatenate({"[", rep("q", k * 10), "](x.md)"}, context.temp_allocator)},
		}
	}
	run :: proc(t: ^testing.T, name, text: string, limit: time.Duration) -> (gate_ok, budget_ok: bool) {
		v := new(Md_View)
		v.doc = md_parse(text)
		t0 := core.thread_cpu_now()
		for w in ([]f32{700, 1300}) do md_layout(v, w)
		d := core.thread_cpu_since(t0)
		fmt.printfln("markdown layout: %s (%d KB) in %.1f ms", name, len(text) / 1000, f64(d) / f64(time.Millisecond))
		md_free(v.doc); lay_free(&v.lay); free(v)
		free_all(context.temp_allocator)
		return core.perf_expect(t, fmt.tprintf("markdown layout: %s (%d KB)", name, len(text) / 1000), d, limit), d <= limit
	}
	small_gate, small_budget := true, true
	for c in cases(1_600) {
		g, b := run(t, c[0], c[1], 50 * time.Millisecond)
		small_gate &= g; small_budget &= b
	}
	if !small_gate do return
	big := cases(20_000)
	n := len(big)
	if !small_budget {
		fmt.printfln("PERF OVER BUDGET markdown layout: a 16 KB case was over budget: only one 200 KB case runs")
		n = 1
	}
	for c in big[:n] do run(t, c[0], c[1], time.Second)
}

// TIMING: linear-time layout on 1 MB HTML block with unclosed '<'.
@(test)
markdown_html_pathological :: proc(t: ^testing.T) {
	alloc, ok := md_audit_begin(t)
	if !ok do return
	context.allocator = alloc
	v := new(Md_View)
	v.doc = md_parse(strings.concatenate({"<div>\n", strings.repeat("<a ", 350_000, context.temp_allocator), "\n"}, context.temp_allocator))
	t0 := core.thread_cpu_now()
	md_layout(v, 700)
	d := core.thread_cpu_since(t0)
	fmt.printfln("markdown layout: an unclosed '<' in HTML, 1 MB, in %.1f ms", f64(d) / f64(time.Millisecond))
	core.perf_expect(t, "markdown_html_pathological: an unclosed '<' in HTML, 1 MB", d, time.Second)
	md_free(v.doc); lay_free(&v.lay); free(v)
}
