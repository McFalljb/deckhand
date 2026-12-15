package main

// The window's part of the shared test kit; the rest is the core's (src/core/testkit_test.odin):
// core.tk_dir, core.tk_env, core.tk_env_keep, core.tk_reset.

import "base:runtime"
import "core:log"
import "core:math"
import "core:mem"
import "core:os"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core"
import cw "corewire"
import clay "../build/clay-odin"

// The core's globals (core.tk_reset) and the window's OS hooks as a new process has them; no
// clipboard. Returns the heap allocator: `context.allocator = tk_window_reset()`.
tk_window_reset :: proc() -> runtime.Allocator {
	core.tk_reset()
	win_os = {set_clipboard = proc(s: string) {}}
	return runtime.heap_allocator()
}

// The window attached to a stand-in core over a socketpair: the window's end is client.sock (win),
// the test reads what it sent and answers on core. `fc: Tk_Fake_Client; tk_fake_client(t, &fc);
// defer tk_fake_client_done(&fc)`: done closes both ends, frees what the client kept and puts the
// client back as it was (restore = false: the test does, in a defer of its own).
Tk_Fake_Client :: struct {
	win, core: cw.Sock_Transport,
	saved:     Client,
}

tk_fake_client :: proc(t: ^testing.T, fc: ^Tk_Fake_Client) {
	heap := runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	fc.saved = client
	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	cw.sock_open(&fc.win, fds[0])
	cw.sock_open(&fc.core, fds[1])
	client.sock = &fc.win
}

tk_fake_client_done :: proc(fc: ^Tk_Fake_Client, restore := true) {
	heap := runtime.heap_allocator()
	cw.sock_destroy(&fc.win)
	cw.sock_destroy(&fc.core)
	for k, r in client.results {
		delete(k, heap)
		core.result_free(r)
	}
	delete(client.results)
	for k in client.abandoned do delete(k, heap)
	delete(client.abandoned)
	for _, v in client.tab_facts_sent do delete(v, heap)
	delete(client.tab_facts_sent)
	delete(client.facts_sent, heap)
	delete(client.focus_wait, heap)
	if restore do client = fc.saved
}

// Fonts and Clay once, at 1x, without a window (layout only, no drawing); false if the fonts fail.
tk_ui_fonts :: proc() -> bool {
	@(static) ready: bool
	if ready do return true
	// text measuring (Clay's callback) runs in it, in later tests too: never a test's own allocator
	core.app_context = context
	core.app_context.allocator = runtime.heap_allocator()
	// The first text_run may be outside Clay's callback. Don't let these
	// process-wide caches capture that test's tracking allocator on first use.
	context.allocator = core.app_context.allocator
	font.runs_by_key = make(map[u64]u32)
	font.runs = make([dynamic]Run)
	font.run_glyphs = make([dynamic]Run_Glyph)
	app.dpi = 1
	font.size = ATLAS_MIN
	font.pixels = make([]u8, ATLAS_MIN * ATLAS_MIN * 4)
	if !fonts_apply(theme_font_config(theme()), 1) do return false
	ui_init()
	ready = true
	return true
}

// Lays the window out until it stops changing, as the app's frames would: at least twice, at most
// max_passes times, and stops at the first pass that draws the frame before it (ui_frame_fp) and
// asks for no other frame (app.redraw: the layout's own "draw again", such as a selected row still
// being scrolled into view). A call that used to lay out a fixed max_passes times gets the same
// frame for less: a layout feeds the next (scroll offsets, the boxes a popover anchors to) until
// nothing moves. DECKHAND_SETTLE_VERIFY=1 runs the passes left and fails, at the caller, naming the
// pass, if any of them drew another frame or asked for one.
ui_settle :: proc(w, h: f32, max_passes: int, loc := #caller_location) -> clay.ClayArray(clay.RenderCommand) {
	@(static) verify := -1
	if verify < 0 do verify = os.get_env("DECKHAND_SETTLE_VERIFY", context.temp_allocator) == "1" ? 1 : 0
	asked := app.redraw
	defer app.redraw = asked
	prev: u64
	cmds: clay.ClayArray(clay.RenderCommand)
	for i in 0 ..< max_passes {
		app.redraw = false
		cmds = ui_layout(w, h)
		again := app.redraw
		asked ||= again
		fp := ui_frame_fp(cmds)
		if i == 0 || fp != prev || again {
			prev = fp
			continue
		}
		if verify == 1 {
			for k in i + 1 ..< max_passes {
				app.redraw = false
				cmds = ui_layout(w, h)
				asked ||= app.redraw
				if app.redraw do log.errorf("ui_settle: settled after %d of %d passes, but pass %d asked for another frame", i + 1, max_passes, k + 1, location = loc)
				if ui_frame_fp(cmds) != fp do log.errorf("ui_settle: settled after %d of %d passes, but pass %d drew another frame", i + 1, max_passes, k + 1, location = loc)
			}
		}
		break
	}
	return cmds
}

// A frame's fingerprint: every render command's kind, id, box (to half a pixel), text and look.
ui_frame_fp :: proc(frame: clay.ClayArray(clay.RenderCommand)) -> u64 {
	mix :: proc(h: ^u64, b: []u8) {for x in b do h^ = (h^ ~ u64(x)) * 0x100000001b3}
	cmds := frame
	h: u64 = 0xcbf29ce484222325
	for i in 0 ..< int(cmds.length) {
		c := clay.RenderCommandArray_Get(&cmds, i32(i))
		b := c.boundingBox
		key := [6]i32{i32(c.commandType), i32(c.id), i32(math.round(b.x * 2)), i32(math.round(b.y * 2)), i32(math.round(b.width * 2)), i32(math.round(b.height * 2))}
		mix(&h, mem.slice_to_bytes(key[:]))
		#partial switch c.commandType {
		case .Text:
			td := c.renderData.text
			if td.stringContents.length > 0 do mix(&h, ([^]u8)(td.stringContents.chars)[:td.stringContents.length])
			td.stringContents = {}
			mix(&h, mem.ptr_to_bytes(&td))
		case .Rectangle:
			mix(&h, mem.ptr_to_bytes(&c.renderData.rectangle))
		case .Border:
			mix(&h, mem.ptr_to_bytes(&c.renderData.border))
		case .Image:
			im := c.renderData.image
			im.imageData = nil
			mix(&h, mem.ptr_to_bytes(&im))
		case .ScissorStart, .ScissorEnd:
			mix(&h, mem.ptr_to_bytes(&c.renderData.clip))
		case .OverlayColorStart, .OverlayColorEnd:
			mix(&h, mem.ptr_to_bytes(&c.renderData.overlayColor))
		}
	}
	return h
}
