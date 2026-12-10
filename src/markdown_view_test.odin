package main

// Markdown tabs through the command layer: who may follow which links, and
// what the tab does when its file changes, moves or goes away. No processes:
// the session is made by hand, the layout runs with system fonts.

import "base:runtime"
import "core:fmt"
import "core:math"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
opened: [dynamic]string

// A clean State with one open session in a fresh temp folder (also a
// project), and a Markdown tab of `name` holding `text`, laid out.
@(private = "file")
md_setup :: proc(t: ^testing.T, name, text: string) -> (dir: string, tab_id: u64) {
	context.allocator = runtime.heap_allocator()
	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids {
		md_drop(id)
		editor_drop(id)
	}
	core.inbox_drain()
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT}}
	clear(&opened)
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}, open_url = proc(url: string) -> bool {append(&opened, strings.clone(url, runtime.heap_allocator())); return true}}
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	made := fmt.tprintf("%s/deckhand-md-test-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	os.make_directory_all(made)
	dir = core.fs_real(made, context.allocator)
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
	md_layout_now(t, tab_id)
	return
}

// Lays the tab's document out as a frame would (links, anchors).
@(private = "file")
md_layout_now :: proc(t: ^testing.T, tab_id: u64) {
	testing.expect(t, audit_ui(), "fonts")
	v, e := md_view_of(tab_id), editor_of(tab_id)
	if v != nil && e != nil do md_ensure_layout(v, e, 900)
}

@(test)
markdown_links_by_caller :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, tab := md_setup(t, "a.md", "# Top\n\n[site](https://example.com/x) [mail](mailto:a@example.invalid) [up](#top) [b](b.md)\n")
	ctl := core.Caller{kind = .Control}
	// another program's call: a web or mail link waits for the user
	for url in ([]string{"https://example.com/x", "mailto:a@example.invalid"}) {
		r := core.run_command(core.Markdown_Follow{tab_id = tab, url = url}, ctl)
		testing.expect_value(t, r.error, "needs_confirmation")
		testing.expect(t, r.confirm_by_user && r.confirm_token == "", "only the user confirms")
	}
	testing.expect_value(t, len(opened), 0)
	testing.expect_value(t, state.pending_confirmations[0].class, core.Command_Class.Open_Link)
	// asked again: the same entry
	_ = core.run_command(core.Markdown_Follow{tab_id = tab, url = "https://example.com/x"}, ctl)
	testing.expect_value(t, len(state.pending_confirmations), 2)
	// the user confirms the bar: it opens
	p := state.pending_confirmations[0]
	r := core.run_command(core.Markdown_Follow{tab_id = tab, url = "https://example.com/x", confirm = p.token}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, len(opened) == 1 && opened[0] == "https://example.com/x", "opened after the user confirmed")
	// the user's click: no question
	r = core.run_command(core.Markdown_Follow{tab_id = tab, url = "mailto:a@example.invalid"}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, len(opened), 2)
	// anchors and relative files stay open to every caller
	testing.expect(t, core.run_command(core.Markdown_Follow{tab_id = tab, url = "#top"}, ctl).ok)
	r = core.run_command(core.Markdown_Follow{tab_id = tab, url = "b.md"}, ctl)
	testing.expect_value(t, r.error, "no such file") // followed (not asked): b.md does not exist
}

// A web link with user:pass@ that another program asks to follow: the question (the bar's, the
// event's and the log's summary, the snapshot's pending confirmation) shows the address
// without them, and so the real host of https://good.example@evil.example.
@(test)
markdown_link_question_redacted :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, tab := md_setup(t, "a.md", "[a](https://user:pass@host.example/p?q=1) [b](https://good.example@evil.example/x)\n")
	ctl := core.Caller{kind = .Control}
	cmd := core.Markdown_Follow{tab_id = tab, url = "https://user:pass@host.example/p?q=1"}
	r := core.run_command(cmd, ctl)
	testing.expect_value(t, r.error, "needs_confirmation")
	testing.expectf(t, strings.has_suffix(r.confirm_summary, ": open https://host.example/p?q=1?"), "%q", r.confirm_summary)
	ev := core.event_json(core.Command_Event{caller = ctl, command = cmd, result = r})
	testing.expectf(t, !strings.contains(ev, "user:pass"), "event holds user:pass: %s", ev)
	snap := core.state_json()
	testing.expectf(t, !strings.contains(snap, "user:pass"), "snapshot holds user:pass")
	r = core.run_command(core.Markdown_Follow{tab_id = tab, url = "https://good.example@evil.example/x"}, ctl)
	testing.expectf(t, strings.has_suffix(r.confirm_summary, ": open https://evil.example/x?"), "%q", r.confirm_summary)
	testing.expect_value(t, len(opened), 0)
}

@(private = "file")
md_events: [dynamic]string

// What Atlas's desk_run sees of a web or mail link it asks to follow (the pi bridge's
// confirmation wait, integrations/pi/lib/commands.ts parkedFor and confirmedBy): the command it
// sends, Deckhand's needs_confirmation reply, get_state's pending_confirmations and the event of
// the user's confirmed run, as the core writes them, for links that the redacted encoding
// changes (user:pass@, a query and a fragment, a mail address). Written to
// build/pi-confirmations.json; integrations/pi/test/fixtures/confirmations.json must be the same
// (the pi tests drive the bridge with it).
@(test)
markdown_link_confirmations_for_pi :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	URLS :: [?]string{"https://user:pass@host.example/p?code=abc123&state=xyz#frag", "https://docs.example/a?q=1#sec", "mailto:alice@example.com?subject=hi"}
	doc := strings.builder_make(context.temp_allocator)
	for u in URLS do fmt.sbprintf(&doc, "[x](%s)\n\n", u)
	_, tab := md_setup(t, "a.md", strings.to_string(doc))
	core.events_reset()
	saved := core.window.test_event
	defer core.window.test_event = saved
	core.window.test_event = proc(ev: core.Event) {
		if e, ok := ev.(core.Command_Event); ok && e.caller.kind == .UI do append(&md_events, strings.clone(core.event_json(ev), runtime.heap_allocator()))
	}
	out := strings.builder_make(context.temp_allocator)
	strings.write_string(&out, "{\"cases\":[")
	for u, i in URLS {
		clear(&md_events)
		cmd := core.Markdown_Follow{tab_id = tab, url = u}
		r := core.run_command(cmd, {kind = .Control})
		testing.expect_value(t, r.error, "needs_confirmation")
		pend := strings.builder_make(context.temp_allocator)
		core.write_pending_confirmations(&pend, state.pending_confirmations[:])
		reply := strings.builder_make(context.temp_allocator)
		core.write_result(&reply, r)
		token := state.pending_confirmations[len(state.pending_confirmations) - 1].token
		ok := core.run_command(core.Markdown_Follow{tab_id = tab, url = u, confirm = token}, {kind = .UI})
		testing.expect(t, ok.ok, ok.error)
		testing.expect_value(t, len(md_events), 1)
		// the confirmation's id, in all three: the reply, the snapshot's entry, the confirmed run's event
		id := fmt.tprintf("%d", r.confirm_id)
		testing.expect(t, r.confirm_id != 0, "the reply has an id")
		testing.expectf(t, strings.contains(strings.to_string(reply), fmt.tprintf(`"id":%s`, id)), "reply: %s", strings.to_string(reply))
		testing.expectf(t, strings.contains(strings.to_string(pend), fmt.tprintf(`"id":%s`, id)), "pending: %s", strings.to_string(pend))
		testing.expectf(t, len(md_events) > 0 && strings.contains(md_events[0], fmt.tprintf(`"confirmation":%s`, id)), "event: %v", md_events)
		if i > 0 do strings.write_byte(&out, ',')
		fmt.sbprintf(&out, "\n{{\"sent\":%s,\n\"reply\":%s,\n\"state\":{{\"pending_confirmations\":%s}},\n\"event\":%s}}", core.command_json(cmd), strings.to_string(reply), strings.to_string(pend), len(md_events) > 0 ? md_events[0] : "null")
	}
	strings.write_string(&out, "]}\n")
	for e in md_events do delete(e)
	clear(&md_events)
	got := strings.to_string(out)
	root := strings.trim_suffix(strings.trim_right(#directory, "/"), "/src")
	_ = os.write_entire_file(fmt.tprintf("%s/build/pi-confirmations.json", root), transmute([]u8)got)
	want, err := os.read_entire_file(fmt.tprintf("%s/integrations/pi/test/fixtures/confirmations.json", root), context.temp_allocator)
	testing.expectf(t, err == nil && string(want) == got, "integrations/pi/test/fixtures/confirmations.json differs from what the core writes (build/pi-confirmations.json)")
}

@(private = "file")
md_tab_of :: proc(id: u64) -> core.Markdown_Tab {
	_, tab, _ := core.find_tab(id)
	if tab == nil do return {}
	return tab.kind.(core.Markdown_Tab) or_else {}
}

// Files renames the file: the tab follows it (path, title, its editor).
@(test)
markdown_tab_follows_rename :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir, tab := md_setup(t, "a.md", "# A\n")
	to := fmt.tprintf("%s/c.md", dir)
	r := core.run_command(core.Rename_Path{from = fmt.tprintf("%s/a.md", dir), to = to}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, md_tab_of(tab).path, to)
	_, tb, _ := core.find_tab(tab)
	testing.expect(t, tb != nil && tb.title == "c.md", tb != nil ? tb.title : "no tab")
	e := editor_of(tab)
	testing.expect(t, e != nil && e.path == to, e != nil ? e.path : "no editor")
}

// The file goes away or turns into something that cannot be shown: the
// preview says so (it keeps the last text).
@(test)
markdown_preview_says_when_the_file_is_gone :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir, tab := md_setup(t, "a.md", "# Kept text\n")
	e := editor_of(tab)
	path := fmt.tprintf("%s/a.md", dir)
	os.remove(path)
	editor_check_disk(e)
	md_layout_now(t, tab)
	shown := md_shown_text()
	testing.expect(t, strings.contains(shown, "Kept text") && strings.contains(shown, "Deleted on disk"), shown)
	_ = os.write_entire_file(path, transmute([]u8)string("\x7fELF\x00\x00\x01"))
	editor_check_disk(e)
	md_layout_now(t, tab)
	shown = md_shown_text()
	testing.expect(t, strings.contains(shown, "Kept text") && strings.contains(shown, "cannot be shown"), shown)
}

// Code blocks are highlighted once per document, not on every layout.
@(test)
markdown_code_highlighted_once :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, tab := md_setup(t, "a.md", "```go\nfunc main() {}\n```\n")
	v, e := md_view_of(tab), editor_of(tab)
	n := md_highlights
	for w in ([]f32{500, 700, 900}) do md_ensure_layout(v, e, w)
	testing.expect_value(t, md_highlights - n, 0) // md_setup laid it out (and highlighted) already
}

// ⇧⌘V is the Markdown tab's only while it (or its find bar) has the keyboard.
@(test)
markdown_shortcut_needs_the_keyboard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, tab := md_setup(t, "a.md", "# A\n")
	ev := sapp.Event{type = .KEY_DOWN, key_code = .V, modifiers = sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT}
	state.focus_widget = "agent_input" // typing in Atlas's terminal
	testing.expect(t, !markdown_event(core.focused_pane(), &ev), "Atlas keeps ⇧⌘V")
	testing.expect(t, !md_takes_keys(), "nor does the menu shortcut path take it")
	core.inbox_drain()
	testing.expect(t, !md_tab_of(tab).source, "still the preview")
	state.focus_widget = ""
	testing.expect(t, markdown_event(core.focused_pane(), &ev), "the tab's own shortcut")
	core.inbox_drain()
	testing.expect(t, md_tab_of(tab).source, "the source now")
}

// A link follows when the button comes up over it; ⌃-click (the context
// menu's click) does not follow.
@(test)
markdown_links_follow_on_mouse_up :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, tab := md_setup(t, "a.md", "[site](https://example.com/)\n")
	v := md_view_of(tab)
	v.area = {0, 0, 900, 600}
	x, y: f32 = -1, -1
	for p in v.lay.pieces do if p.kind == .Text && p.link >= 0 {
		x, y = p.x + p.w / 2, p.y + p.h / 2
		break
	}
	testing.expect(t, x >= 0, "a link piece")
	click :: proc(x, y: f32, mods: u32) {
		down := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = x, mouse_y = y, modifiers = mods}
		markdown_event(core.focused_pane(), &down)
		core.inbox_drain()
	}
	click(x, y, 0)
	testing.expect_value(t, len(opened), 0) // the button is still down
	up := sapp.Event{type = .MOUSE_UP, mouse_button = .LEFT, mouse_x = x, mouse_y = y}
	markdown_event(core.focused_pane(), &up)
	core.inbox_drain()
	testing.expect_value(t, len(opened), 1)
	click(x, y, sapp.MODIFIER_CTRL)
	up.modifiers = sapp.MODIFIER_CTRL
	markdown_event(core.focused_pane(), &up)
	core.inbox_drain()
	testing.expect_value(t, len(opened), 1)
	// pressed on the link, released elsewhere: nothing
	click(x, y, 0)
	off := sapp.Event{type = .MOUSE_UP, mouse_button = .LEFT, mouse_x = 899, mouse_y = 599}
	markdown_event(core.focused_pane(), &off)
	core.inbox_drain()
	testing.expect_value(t, len(opened), 1)
}

// Find's highlight inside a code block counts wide characters as two cells,
// as the block draws them; in inline code it follows the shaped text.
@(test)
markdown_match_offsets :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, tab := md_setup(t, "a.md", "```\n日本語 x\n```\n\nSee `日本語 y`.\n")
	v := md_view_of(tab)
	block, inline: Md_Piece
	for p in v.lay.pieces do if p.kind == .Text && strings.has_prefix(p.text, "日本語") {
		if p.ink == .Syntax do block = p
		else if p.code do inline = p
	}
	testing.expect(t, block.text != "" && inline.text != "", "both pieces")
	testing.expect_value(t, md_piece_x(block, len("日本語")), 6 * font.cell_w)
	want := md_measure(inline.text[:len("日本語")], {font = inline.font, bold = inline.bold, italic = inline.italic, scale = inline.scale})
	testing.expect_value(t, md_piece_x(inline, len("日本語")), want)
}

// The source stays read-only when its file is opened again (a reload of a
// file that could not be shown).
@(test)
markdown_source_stays_read_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, tab := md_setup(t, "a.md", "# A\n")
	e := editor_of(tab)
	editor_reopen(e)
	testing.expect(t, e.readonly, "read-only after editor_reopen")
}

@(private = "file")
md_image_fixture :: proc(t: ^testing.T, dir, name, data: string) -> string {
	path := fmt.tprintf("%s/%s", dir, name)
	os.make_directory_all(filepath.dir(path))
	testing.expect_value(t, os.write_entire_file(path, transmute([]u8)data), nil)
	return path
}

@(test)
markdown_relative_images :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	text := `![diagram](shot.png) ![sub](./sub/a.png) ![space](a%20b.png?x#y) ![sibling](../sibling.png)

[![linked](./sub/../shot.png#again)](https://example.com/) ![wide](wide.png)`
	dir, tab := md_setup(t, "docs/a.md", text)
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	shot := md_image_fixture(t, dir, "docs/shot.png", TINY_PNG)
	for name in ([]string{"docs/sub/a.png", "docs/a b.png", "sibling.png"}) do md_image_fixture(t, dir, name, TINY_PNG)
	md_image_fixture(t, dir, "docs/wide.png", WIDE_PNG)
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e) // all five files have appeared, without changing the Markdown
	md_layout_now(t, tab)
	testing.expect_value(t, len(v.embeds), 5)
	testing.expect_value(t, len(v.lay.links), 1)
	if len(v.lay.links) > 0 do testing.expect_value(t, v.lay.links[0], "https://example.com/")
	v.area = {0, 0, 900, 600}
	images := 0
	shot_slot: i32 = -1
	col := min(900 - 2 * px(MD_PAD_X), px(MD_MAX_W))
	for p in v.lay.pieces do if p.kind == .Image {
		images += 1
		decorated := p.text == "wide"
		testing.expect_value(t, p.w, decorated ? col : 2 * app.dpi)
		if decorated do testing.expect_value(t, p.w, p.h * 8193)
		else do testing.expect_value(t, p.h, app.dpi)
		testing.expect(t, strings.contains(strings.to_string(v.lay.plain), p.text), p.text)
		if p.text == "diagram" do shot_slot = p.image
		if p.text == "linked" {
			testing.expect_value(t, p.image, shot_slot)
			x, y := p.x + p.w / 2, p.y + p.h / 2
			ev := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = x, mouse_y = y}
			markdown_event(core.focused_pane(), &ev)
			ev.type = .MOUSE_UP
			markdown_event(core.focused_pane(), &ev)
			core.inbox_drain()
			testing.expect(t, len(opened) == 1 && opened[0] == "https://example.com/", "the linked image follows its enclosing link")
		}
	}
	testing.expect_value(t, images, 6)
	testing.expect_value(t, image_textures, 0) // layout and offscreen images need no GPU
	if !testing.expect(t, shot_slot >= 0 && int(shot_slot) < len(v.embeds), "shot cached") do return
	testing.expect(t, v.embeds[shot_slot].pic.pixels == nil, "the layout reads sizes, it decodes nothing")
	md_embeds_prepare(v, 0, 600)
	before := raw_data(v.embeds[shot_slot].pic.pixels)
	testing.expect(t, before != nil, "decoded on the screen")
	md_ensure_layout(v, e, 400)
	md_embeds_prepare(v, 0, 600)
	testing.expect_value(t, raw_data(v.embeds[shot_slot].pic.pixels), before) // reused on resize
	testing.expect_value(t, image_textures, 0) // decoding needs no GPU either
	os.remove(shot)
	md_embeds_check_disk(v, e)
	testing.expect(t, v.embeds[shot_slot].pic.pixels == nil, "deleted file's decoded pixels freed")
	md_layout_now(t, tab)
	testing.expect(t, strings.contains(md_shown_text(), "🖼"), "deleted image falls back to alt without reloading the Markdown")
	md_image_fixture(t, dir, "docs/shot.png", TINY_PNG)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	testing.expect(t, !strings.contains(md_shown_text(), "🖼"), "restored image displays again")
	md_image_fixture(t, dir, "docs/a.md", "No more images\n")
	editor_check_disk(e)
	md_layout_now(t, tab)
	testing.expect_value(t, len(v.embeds), 0) // document reload releases the whole cache
	md_drop(tab)
	images_frame_done()
	testing.expect(t, md_view_of(tab) == nil && image_textures == 0, "the view has no remaining textures")
}

@(test)
markdown_image_refusals :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	text := `![missing](missing.png) ![unsupported](a.svg) ![webp](a.webp) ![invalid](bad.png)
![credential](alias.png) ![secret](key.png) ![fifo](fifo.png) ![oversized](big.png) ![dir](folder.png)
![remote](https://example.com/x.png) ![data](data:image/png;base64,x.png) ![file](file:///a.png)
![absolute](/a.png) ![protocol](//host/a.png) ![encoded](%2F%2Fhost/a.png) ![scheme](a%3ax.png)
![nul](x%00.png) ![empty](?v#x) ![[not a link](https://example.com/)](missing.png)`
	dir, tab := md_setup(t, "a.md", text)
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	config := fmt.tprintf("%s/pi", dir)
	old, had := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	defer {if had do os.set_env("PI_CODING_AGENT_DIR", old); else do os.unset_env("PI_CODING_AGENT_DIR")}
	os.set_env("PI_CODING_AGENT_DIR", config)
	// Synthetic credential fixture with actual PNG bytes: success would prove it had been read.
	auth := md_image_fixture(t, config, "auth.json", TINY_PNG)
	testing.expect_value(t, os.symlink(auth, fmt.tprintf("%s/alias.png", dir)), nil)
	key := md_image_fixture(t, dir, "synthetic/id_ed25519", TINY_PNG)
	testing.expect_value(t, os.symlink(key, fmt.tprintf("%s/key.png", dir)), nil)
	md_image_fixture(t, dir, "a.svg", TINY_PNG)
	md_image_fixture(t, dir, "a.webp", TINY_PNG)
	md_image_fixture(t, dir, "bad.png", "\x89PNG\r\n\x1a\nnot an image")
	os.make_directory_all(fmt.tprintf("%s/folder.png", dir))
	fifo := strings.clone_to_cstring(fmt.tprintf("%s/fifo.png", dir), context.temp_allocator)
	testing.expect(t, posix.mkfifo(fifo, {.IRUSR, .IWUSR}) == .OK, "created FIFO fixture")
	big := md_image_fixture(t, dir, "big.png", TINY_PNG)
	testing.expect(t, posix.truncate(strings.clone_to_cstring(big, context.temp_allocator), core.IMAGE_FILE_MAX + 1) == .OK, "created oversized fixture")
	v, e := md_view_of(tab), editor_of(tab)
	editor_reopen(e)
	md_layout_now(t, tab)
	for p in v.lay.pieces do testing.expect(t, p.kind != .Image, "no refused image is rendered")
	for m in v.embeds do if filepath.base(m.path) != "bad.png" {
		testing.expectf(t, m.bytes == 0 && m.pic.pixels == nil, "unexpected read: %s", m.path)
	}
	testing.expect_value(t, len(v.embeds), 7) // only the supported relative names reach the disk cache
	testing.expect_value(t, len(v.lay.links), 0)
	for alt in ([]string{"missing", "unsupported", "credential", "remote", "data", "file", "absolute", "not a link"}) {
		found := false
		for p in v.lay.pieces do if p.kind == .Text && p.ink == .Muted && p.text == alt do found = true
		testing.expect(t, found, alt)
	}
}

@(test)
markdown_image_budget :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	text := strings.builder_make(context.temp_allocator)
	for i in 0 ..= MD_EMBEDS_MAX do fmt.sbprintf(&text, "![image %d](%d.png)\n\n", i, i)
	dir, tab := md_setup(t, "a.md", strings.to_string(text))
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	for i in 0 ..= MD_EMBEDS_MAX do md_image_fixture(t, dir, fmt.tprintf("%d.png", i), TINY_PNG)
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	images := 0
	for p in v.lay.pieces do if p.kind == .Image do images += 1
	testing.expect_value(t, len(v.embeds), MD_EMBEDS_MAX)
	testing.expect_value(t, images, MD_EMBEDS_MAX)
	testing.expect(t, strings.contains(md_shown_text(), "🖼"), "the excess image shows alt text")
}

@(test)
markdown_repeated_images_are_bounded :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	text := strings.repeat("![thumb](shot.png) ", 300, context.temp_allocator)
	dir, tab := md_setup(t, "a.md", text)
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	md_image_fixture(t, dir, "shot.png", TINY_PNG)
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	images := 0
	for p in v.lay.pieces do if p.kind == .Image do images += 1
	testing.expect_value(t, len(v.embeds), 1)
	testing.expect_value(t, images, 256)
	testing.expect(t, strings.contains(md_shown_text(), "🖼"), "excess references fall back to alt")
}

@(test)
markdown_link_beside_tall_image :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir, tab := md_setup(t, "a.md", "![tall](tall.png) [site](https://example.com/)\n")
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	md_image_fixture(t, dir, "tall.png", TALL_PNG)
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	v.area = {0, 0, 900, 2500}
	pic, link: Md_Piece
	for p in v.lay.pieces {
		if p.kind == .Image do pic = p
		if p.kind == .Text && p.link >= 0 do link = p
	}
	if !testing.expect(t, pic.h > 100 && link.w > 0, "laid out a tall image next to a link") do return
	click :: proc(x, y: f32) {
		ev := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = x, mouse_y = y}
		markdown_event(core.focused_pane(), &ev)
		ev.type = .MOUSE_UP
		markdown_event(core.focused_pane(), &ev)
		core.inbox_drain()
	}
	x := link.x + link.w / 2
	click(x, pic.y + pic.h / 2)
	testing.expect_value(t, len(opened), 0)
	click(x, link.y + link.base - 1)
	testing.expect_value(t, len(opened), 1)
}

// A sparse 8 bpp BMP of w x h pixels (zero palette and pixels) with a .png name: as in image tabs
// the sniffed content determines the format. Its rows are padded to 4 bytes, as BMP's are.
@(private = "file")
md_big_bmp :: proc(t: ^testing.T, dir, name: string, w: int, h: int) {
	bmp := [54]u8{0 = 'B', 1 = 'M', 10 = 0x36, 11 = 0x04, 14 = 40, 26 = 1, 28 = 8} // pixels at 54 + 1024
	(^u32le)(&bmp[18])^ = u32le(w)
	(^u32le)(&bmp[22])^ = u32le(h)
	p := md_image_fixture(t, dir, name, string(bmp[:]))
	testing.expect(t, posix.truncate(strings.clone_to_cstring(p, context.temp_allocator), posix.off_t(54 + 1024 + (w + 3) / 4 * 4 * h)) == .OK)
}

// md_embeds_prepare until it has nothing more to decode (a few frames).
@(private = "file")
md_settle :: proc(v: ^Md_View, top, bottom: f32) {
	for _ in 0 ..< 64 do if !md_embeds_prepare(v, top, bottom) do break
}

// The texture pixels the view holds, image by image: what embed_pixels should say.
@(private = "file")
md_held :: proc(v: ^Md_View) -> (sum: i64) {
	for m in v.embeds do sum += i64(m.pic.tw) * i64(m.pic.th)
	return
}

// More images than MD_EMBED_PIXELS_MAX held at once (a long document of screenshots): every one is
// laid out at its size, those near the screen are decoded, and scrolling to the end lets go of
// the first ones, never holding more than the budget.
@(test)
markdown_images_decode_near_the_screen :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	N :: 12
	SIDE :: 1600 // shown 836 px wide: held whole (2.56 megapixels)
	text := strings.builder_make(context.temp_allocator)
	for i in 0 ..< N do fmt.sbprintf(&text, "![image %d](%d.png)\n\n", i, i)
	dir, tab := md_setup(t, "a.md", strings.to_string(text))
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	for i in 0 ..< N do md_big_bmp(t, dir, fmt.tprintf("%d.png", i), SIDE, SIDE)
	testing.expect(t, i64(N) * SIDE * SIDE > MD_EMBED_PIXELS_MAX, "the fixture is over the budget")
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	images := 0
	for p in v.lay.pieces do if p.kind == .Image do images += 1
	testing.expect_value(t, images, N)
	testing.expect(t, !strings.contains(md_shown_text(), "🖼"), "every image is laid out, none falls back to alt")
	if !testing.expect_value(t, len(v.embeds), N) do return
	for m in v.embeds do testing.expect(t, m.w == SIDE && m.pic.w == 0, "sizes only after layout")
	pane: f32 = 600
	md_settle(v, 0, pane)
	testing.expect(t, v.embeds[0].pic.w == SIDE && v.embeds[0].pic.tw == SIDE, "the first image is decoded, whole")
	testing.expect(t, v.embeds[N - 1].pic.w == 0, "the last image waits until it is near")
	// scroll to the end a half screen at a time, as a reader would
	for top: f32 = 0; top < v.lay.height; top += pane / 2 {
		md_settle(v, top, top + pane)
		testing.expect(t, v.embed_pixels <= MD_EMBED_PIXELS_MAX, "never more than the budget held")
	}
	testing.expect(t, v.embeds[N - 1].pic.w == SIDE, "the last image is decoded at the end")
	testing.expect(t, v.embeds[0].pic.w == 0 && v.embeds[0].pic.pixels == nil, "the first image was let go")
	testing.expect_value(t, v.embed_pixels, md_held(v))
	// back to the top: it is decoded again
	md_settle(v, 0, pane)
	testing.expect(t, v.embeds[0].pic.w == SIDE, "the first image is decoded again")
	testing.expect_value(t, image_textures, 0)
}

// A large image shown small holds a texture about the size it is shown, not its own.
@(test)
markdown_image_decoded_at_its_shown_size :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir, tab := md_setup(t, "a.md", "![photo](a.png)\n")
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	md_big_bmp(t, dir, "a.png", 2400, 1800)
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	p: Md_Piece
	for q in v.lay.pieces do if q.kind == .Image do p = q
	if !testing.expect(t, p.w > 0 && len(v.embeds) == 1, "laid out") do return
	md_settle(v, 0, 600)
	m := v.embeds[0]
	want_w, want_h := int(math.ceil(p.w)), int(math.ceil(p.h))
	testing.expectf(t, m.pic.w == 2400 && m.pic.tw >= want_w && m.pic.tw < 2 * want_w && m.pic.th >= want_h && m.pic.th < 2 * want_h,
		"shown %d x %d: held %d x %d", want_w, want_h, m.pic.tw, m.pic.th)
	testing.expect_value(t, v.embed_pixels, i64(m.pic.tw) * i64(m.pic.th))
	testing.expect_value(t, v.embed_pixels, md_held(v))
}

// A table of large photos on the screen at once, more than the budget at their own size: shown
// as thumbnails, every one is decoded, within the budget.
@(test)
markdown_table_of_large_images_all_decode :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ROWS :: 3
	COLS :: 3
	W :: 1800
	H :: 1500
	text := strings.builder_make(context.temp_allocator)
	strings.write_string(&text, "| a | b | c |\n|---|---|---|\n")
	for r in 0 ..< ROWS {
		for c in 0 ..< COLS do fmt.sbprintf(&text, "| ![photo %d](%d.png) ", r * COLS + c, r * COLS + c)
		strings.write_string(&text, "|\n")
	}
	dir, tab := md_setup(t, "a.md", strings.to_string(text))
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	for i in 0 ..< ROWS * COLS do md_big_bmp(t, dir, fmt.tprintf("%d.png", i), W, H)
	testing.expect(t, i64(ROWS * COLS) * W * H > MD_EMBED_PIXELS_MAX, "the photos are over the budget at their own size")
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	if !testing.expect_value(t, len(v.embeds), ROWS * COLS) do return
	md_settle(v, 0, v.lay.height + 1) // all of it on the screen
	for m, i in v.embeds do testing.expectf(t, m.pic.w == W, "photo %d decoded", i)
	testing.expect(t, v.embed_pixels <= MD_EMBED_PIXELS_MAX, "within the budget")
	testing.expect_value(t, v.embed_pixels, md_held(v))
}

// A window made wider shows images much larger than they were decoded: each is decoded again at
// the new size, one a frame (the per-frame cap), drawing its old texture meanwhile. Narrower
// again, the larger textures are kept.
@(test)
markdown_image_decoded_again_when_shown_larger :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	N :: 3
	dir, tab := md_setup(t, "a.md", "![a](0.png)\n\n![b](1.png)\n\n![c](2.png)\n")
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	for i in 0 ..< N do md_big_bmp(t, dir, fmt.tprintf("%d.png", i), 1800, 1350)
	testing.expect(t, 1800 * 1350 > MD_EMBED_DECODE_PIXELS_PER_FRAME, "one decode a frame")
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	testing.expect(t, audit_ui(), "fonts")
	shown :: proc(v: ^Md_View) -> int {
		for p in v.lay.pieces do if p.kind == .Image do return int(math.ceil(p.w))
		return 0
	}
	md_ensure_layout(v, e, 300)
	md_settle(v, 0, v.lay.height + 1)
	if !testing.expect_value(t, len(v.embeds), N) do return
	small := v.embeds[0].pic.tw
	testing.expect(t, small >= shown(v) && small < 2 * shown(v), "decoded at the narrow size")
	md_ensure_layout(v, e, 900)
	for frame in 0 ..< 16 {
		more := md_embeds_prepare(v, 0, v.lay.height + 1)
		for m, i in v.embeds do testing.expectf(t, m.pic.w == 1800, "frame %d: image %d still drawn", frame, i)
		testing.expect_value(t, v.embed_pixels, md_held(v))
		if !more do break
	}
	for m, i in v.embeds do testing.expectf(t, m.pic.tw >= shown(v) && 2 * m.pic.tw >= 3 * small, "image %d decoded again: %d, was %d", i, m.pic.tw, small)
	before := raw_data(v.embeds[0].pic.pixels)
	md_ensure_layout(v, e, 300)
	md_settle(v, 0, v.lay.height + 1)
	testing.expect_value(t, raw_data(v.embeds[0].pic.pixels), before)
}

// Images on the screen together are all decoded, even past MD_EMBED_PIXELS_MAX, and once they
// are, a draw decodes nothing more.
@(test)
markdown_images_on_the_screen_all_decode :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	N :: 10
	SIDE :: 1671 // shown 836 px wide: held whole (2.8 megapixels)
	text := strings.builder_make(context.temp_allocator)
	for i in 0 ..< N do fmt.sbprintf(&text, "![image %d](%d.png)\n\n", i, i)
	dir, tab := md_setup(t, "a.md", strings.to_string(text))
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	for i in 0 ..< N do md_big_bmp(t, dir, fmt.tprintf("%d.png", i), SIDE, SIDE)
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	if !testing.expect_value(t, len(v.embeds), N) do return
	bottom := v.lay.height + 1 // a pane tall enough for all of them
	md_settle(v, 0, bottom)
	for m, i in v.embeds do testing.expectf(t, m.pic.tw == SIDE, "image %d decoded whole", i)
	testing.expect(t, v.embed_pixels > MD_EMBED_PIXELS_MAX, "the screen's images are over the budget")
	testing.expect_value(t, v.embed_pixels, md_held(v))
	held: [N]rawptr
	for m, i in v.embeds do held[i] = raw_data(m.pic.pixels)
	testing.expect(t, !md_embeds_prepare(v, 0, bottom), "nothing more to do")
	for m, i in v.embeds do testing.expectf(t, raw_data(m.pic.pixels) == held[i], "image %d not decoded again", i)
}

// An image over MD_EMBED_PREFETCH_SOURCE_MAX is not decoded while it is only near the screen;
// once on the screen it is.
@(test)
markdown_large_image_not_prefetched :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir, tab := md_setup(t, "a.md", "![first](a.png)\n\n![large](b.png)\n")
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	md_big_bmp(t, dir, "a.png", 1000, 1000) // shown 836 x 836: fills the pane
	md_big_bmp(t, dir, "b.png", 3000, 3000) // 9 megapixels
	testing.expect(t, 3000 * 3000 > MD_EMBED_PREFETCH_SOURCE_MAX, "the fixture is over the prefetch limit")
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	if !testing.expect_value(t, len(v.embeds), 2) do return
	large: Md_Piece
	for p in v.lay.pieces do if p.kind == .Image && p.text == "large" do large = p
	pane: f32 = 600
	testing.expect(t, large.y > pane && large.y < 2 * pane, "near the first screen, not on it")
	md_settle(v, 0, pane)
	testing.expect(t, v.embeds[0].pic.w == 1000, "the first is decoded")
	testing.expect(t, v.embeds[1].near == v.draws && v.embeds[1].pic.w == 0, "the large one is near and not decoded")
	md_settle(v, large.y, large.y + pane)
	testing.expect(t, v.embeds[1].pic.w == 3000, "the large one is decoded once on the screen")
	testing.expect_value(t, v.embed_pixels, md_held(v))
}

// A texture that cannot be made when drawn (md_embed_unpaintable: image_paint needs a GPU, so the
// failure is called directly): its pixels go, the next layout shows its alt, until the file changes.
@(test)
markdown_unpaintable_image_shows_alt :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir, tab := md_setup(t, "a.md", "![pic](a.png) ![other](b.png)\n")
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	md_image_fixture(t, dir, "a.png", TINY_PNG)
	md_image_fixture(t, dir, "b.png", TINY_PNG + "\x00") // another file, the same picture
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	md_settle(v, 0, 600)
	if !testing.expect(t, len(v.embeds) == 2 && v.embeds[0].pic.w == 2 && v.embeds[1].pic.w == 2, "both decoded") do return
	md_texture_redraw = false
	md_embed_unpaintable(v, &v.embeds[0])
	testing.expect(t, v.embeds[0].failed && v.embeds[0].pic.w == 0 && v.embeds[0].pic.pixels == nil, "its pixels go")
	testing.expect(t, v.embeds_changed && md_texture_redraw, "laid out again at the next frame")
	md_texture_redraw = false
	testing.expect_value(t, v.embed_pixels, md_held(v))
	testing.expect_value(t, v.embed_pixels, 2)
	md_layout_now(t, tab)
	testing.expect(t, strings.contains(md_shown_text(), "🖼"), "its alt shows")
	md_settle(v, 0, 600)
	testing.expect(t, v.embeds[0].pic.w == 0, "not decoded again")
	md_image_fixture(t, dir, "a.png", TINY_PNG + "\x00\x00") // changed
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	md_settle(v, 0, 600)
	testing.expect(t, v.embeds[0].pic.w == 2 && !strings.contains(md_shown_text(), "🖼"), "shown again once the file changes")
}

// embed_pixels is what the view holds after a file changes at the poll, and after one changes
// between the layout and its decode, while the others stay decoded.
@(test)
markdown_embed_pixels_add_up :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir, tab := md_setup(t, "a.md", "![a](a.png)\n\n![b](b.png)\n\n![c](c.png)\n")
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	for name in ([]string{"a.png", "b.png", "c.png"}) do md_big_bmp(t, dir, name, 400, 300)
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	md_settle(v, 0, 2000)
	if !testing.expect_value(t, len(v.embeds), 3) do return
	testing.expect_value(t, v.embed_pixels, 3 * 400 * 300)
	// b changes on disk: let go at the poll, a and c kept
	md_big_bmp(t, dir, "b.png", 200, 100)
	md_embeds_check_disk(v, e)
	testing.expect(t, v.embeds[1].pic.w == 0 && v.embeds[0].pic.w == 400 && v.embeds[2].pic.w == 400, "b let go")
	testing.expect_value(t, v.embed_pixels, md_held(v))
	testing.expect_value(t, v.embed_pixels, 2 * 400 * 300)
	md_layout_now(t, tab)
	// b changes again before it is decoded: read again at the next layout
	md_big_bmp(t, dir, "b.png", 240, 100)
	md_embeds_prepare(v, 0, 2000)
	testing.expect(t, v.embeds[1].pic.w == 0 && !v.embeds[1].tried, "b read again at the next layout")
	testing.expect_value(t, v.embed_pixels, md_held(v))
	testing.expect_value(t, v.embed_pixels, 2 * 400 * 300)
	md_layout_now(t, tab)
	md_settle(v, 0, 2000)
	testing.expect_value(t, v.embeds[1].pic.w, 240)
	testing.expect_value(t, v.embed_pixels, md_held(v))
}

// The layout reads an image's first MD_EMBED_HEAD_BYTES for its size and charges only those; a
// JPEG whose frame header is further in (a large EXIF block) is read whole.
@(test)
markdown_image_sizes_from_their_first_bytes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir, tab := md_setup(t, "a.md", "![bmp](a.png) ![jpeg](b.jpg)\n")
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	md_big_bmp(t, dir, "a.png", 1600, 1600) // 2.5 MB
	// SOI, two 64 KB APP1 blocks, then a 32 x 16 frame header (SOF0, 3 components) and EOI
	jpeg := strings.builder_make(context.temp_allocator)
	strings.write_string(&jpeg, "\xff\xd8")
	for _ in 0 ..< 2 {
		strings.write_string(&jpeg, "\xff\xe1\xff\xff")
		for _ in 0 ..< 0xffff - 2 do strings.write_byte(&jpeg, 0)
	}
	strings.write_string(&jpeg, "\xff\xc0\x00\x11\x08\x00\x10\x00\x20\x03\x01\x22\x00\x02\x11\x01\x03\x11\x01\xff\xd9")
	jpeg_size := strings.builder_len(jpeg)
	md_image_fixture(t, dir, "b.jpg", strings.to_string(jpeg))
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	if !testing.expect_value(t, len(v.embeds), 2) do return
	testing.expect(t, v.embeds[0].w == 1600 && v.embeds[1].w == 32 && v.embeds[1].h == 16, "both laid out at their sizes")
	testing.expect_value(t, v.embeds[0].bytes, MD_EMBED_HEAD_BYTES)
	testing.expect_value(t, v.embeds[1].bytes, i64(jpeg_size))
	testing.expect_value(t, v.embed_bytes, MD_EMBED_HEAD_BYTES + i64(jpeg_size))
}

// An image over MD_EMBED_SOURCE_PIXELS_MAX shows its alt (one just under it is laid out); once the
// file is replaced by a smaller one it shows.
@(test)
markdown_embed_over_budget_recovers :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir, tab := md_setup(t, "a.md", "![huge](a.png) ![large](b.png)\n")
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	md_big_bmp(t, dir, "a.png", 7072, 7072) // 50.01 megapixels
	md_big_bmp(t, dir, "b.png", 7071, 7071) // 49.998
	testing.expect(t, 7072 * 7072 > MD_EMBED_SOURCE_PIXELS_MAX && 7071 * 7071 <= MD_EMBED_SOURCE_PIXELS_MAX, "either side of the ceiling")
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	if !testing.expect(t, len(v.embeds) == 2 && v.embeds[0].w == 0 && v.embeds[1].w == 7071, "the huge one is refused, the large one laid out") do return
	testing.expect(t, strings.contains(md_shown_text(), "huge"), "the huge one shows its alt")
	md_image_fixture(t, dir, "a.png", TINY_PNG)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	testing.expect_value(t, v.embeds[0].w, 2)
	testing.expect(t, !strings.contains(md_shown_text(), "🖼"), "both show")
}

// A file that changes between the layout and its decode is laid out again; one that only fails to
// decode shows its alt.
@(test)
markdown_embed_changed_before_decode :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir, tab := md_setup(t, "a.md", "![pic](a.png)\n")
	defer os.remove_all(dir)
	defer editor_drop(tab)
	defer md_drop(tab)
	md_image_fixture(t, dir, "a.png", TINY_PNG)
	v, e := md_view_of(tab), editor_of(tab)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	if !testing.expect_value(t, len(v.embeds), 1) do return
	md_image_fixture(t, dir, "a.png", string(WIDE_PNG)) // another size, before the poll sees it
	md_embeds_prepare(v, 0, 600)
	testing.expect(t, v.embeds[0].pic.w == 0 && !v.embeds[0].tried && v.embeds_changed, "read again at the next layout")
	md_layout_now(t, tab)
	testing.expect_value(t, v.embeds[0].w, 8193)
	md_embeds_prepare(v, 0, 600)
	testing.expect_value(t, v.embeds[0].pic.w, 8193)
	// a valid header over a corrupt body: laid out by its header, then its alt once it fails
	bad := strings.concatenate({TINY_PNG[:37], "JUNK", TINY_PNG[41:]}, context.temp_allocator) // the IDAT chunk's type
	md_image_fixture(t, dir, "a.png", bad)
	md_embeds_check_disk(v, e)
	md_layout_now(t, tab)
	testing.expect_value(t, v.embeds[0].w, 2)
	md_embeds_prepare(v, 0, 600)
	testing.expect(t, v.embeds[0].failed, "the decode failed")
	md_layout_now(t, tab)
	testing.expect(t, strings.contains(md_shown_text(), "🖼"), "its alt shows")
}

// The preview's safety rules, over tests/markdown/corpus/safety.md: raw HTML is never shown as
// markup (an HTML block shows its text, inline tags are dropped), an image is never fetched nor
// followed (it is not a link), and following a link opens only http, https and mailto outside
// Deckhand: javascript:, data:, file:, vbscript: and other schemes are refused however they are
// spelled (case, entities, escapes, angle brackets, references, autolinks).
@(test)
markdown_safety_rules :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, tab := md_setup(t, "safety.md", #load("../tests/markdown/corpus/safety.md", string))
	v := md_view_of(tab)
	testing.expect(t, v != nil && v.laid, "laid out")
	shown := md_shown_text()
	for tag in ([]string{"<a ", "<img", "<iframe", "<script", "<style", "<div", "onerror", "onclick", "<title", "<textarea"}) {
		testing.expectf(t, !strings.contains(strings.to_lower(shown, context.temp_allocator), tag), "the preview shows %q:\n%s", tag, shown)
	}
	testing.expect(t, strings.contains(shown, "markdown inside an html block"), "an HTML block's text is shown")
	// images are not links: not in the link list, and not followable
	for u in v.lay.links {
		testing.expectf(t, !strings.has_prefix(u, "https://tracker.") && u != "data:image/png;base64,iVBORw0KGgo=", "an image's source is a link: %q", u)
	}
	r := core.run_command(core.Markdown_Follow{tab_id = tab, url = "https://tracker.example.com/pixel.gif"}, {kind = .UI})
	testing.expect_value(t, r.error, "not a link of this document")
	r = core.run_command(core.Markdown_Follow{tab_id = tab, url = "javascript:alert(2)"}, {kind = .UI})
	testing.expect_value(t, r.error, "not a link of this document")
	// every link of the document, clicked by the user: only web and mail links leave Deckhand
	links := make([dynamic]string, context.temp_allocator)
	for u in v.lay.links do append(&links, strings.clone(u, context.temp_allocator))
	testing.expect(t, len(links) >= 25, fmt.tprintf("%d links", len(links)))
	refused := 0
	for u in links {
		before := len(opened)
		r = core.run_command(core.Markdown_Follow{tab_id = tab, url = u}, {kind = .UI})
		core.inbox_drain()
		scheme := ""
		for c, i in u {
			if c == ':' {
				if i > 1 do scheme = strings.to_lower(u[:i], context.temp_allocator)
				break
			}
			if !(c < 128 && is_ascii_alnum(u8(c)) || c == '+' || c == '-' || c == '.') do break
		}
		web := scheme == "http" || scheme == "https" || scheme == "mailto"
		if len(opened) > before do testing.expectf(t, web, "opened %q", u)
		if scheme != "" && !web {
			testing.expectf(t, !r.ok && len(opened) == before, "followed %q (%v)", u, r)
			refused += 1
		}
	}
	testing.expect(t, refused >= 15, fmt.tprintf("%d dangerous links refused", refused))
	testing.expect(t, len(opened) >= 4, fmt.tprintf("%d web links opened", len(opened)))
}
