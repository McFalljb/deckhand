package main

// Pending comments at the window (ui_comments.odin): the strip, the bar's message, a browser tab
// opened for its own session, an app box's crop. The commands are tests/cmd/comments.cmd; crops,
// caps and images src/core/comments_crop_test.odin.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core"

// A session per name (10, 20, ...), each with a pi tab (its bridge reported idle), a browser tab
// with no page and an app tab with no process (101, 102, 103 for the first); the first is on
// screen. The bridge stubs take every line.
@(private = "file")
c_reset :: proc(t: ^testing.T, names: ..string) -> []u64 {
	context.allocator = core.tk_state(t)
	core.inbox_drain()
	core.platform, win_os = {}, {}
	core.comments_connected = proc(_: u64) -> bool {return true}
	core.comments_push = proc(_: u64, _: string) -> bool {return true}
	ids := make([]u64, len(names), context.temp_allocator)
	for name, i in names {
		ids[i] = u64(10 * (i + 1))
		core.tr_session(ids[i], name, fmt.tprintf("%d:pi.idle", ids[i] * 10 + 1), fmt.tprintf("%d:browser", ids[i] * 10 + 2), fmt.tprintf("%d:app", ids[i] * 10 + 3))
	}
	if len(names) > 0 do state.current_session = ids[0]
	return ids
}

@(private = "file")
c_done :: proc() {
	core.comments_push = core.socket_bridge_notify
	core.comments_prompt = core.socket_bridge_send
	core.comments_connected = core.socket_bridge_connected
}

@(private = "file")
c_sess :: proc(id: u64) -> ^core.Open_Session {return core.find_session(id)}

@(private = "file")
c_crop :: proc(n: int) -> string {
	p := core.comments_crop_path()
	data := make([]u8, n, context.temp_allocator)
	for i in 0 ..< n do data[i] = u8(i)
	_ = os.write_entire_file(p, data)
	return p
}

// The strip shows a session's own comments, on its pi tab and its browser tab, never another
// session's; the bar says they wait while no bridge is connected; a browser tab opens in the
// session it is for (Home too), never the one on screen.
@(test)
comments_at_the_window :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ids := c_reset(t, "alpha", "beta")
	defer c_done()
	a, b := ids[0], ids[1]
	state.current_session = b
	r := core.run_command(core.Comment_Add{source = .Browser, tab_id = 102, what = "x", text = "on alpha's page"}, {kind = .Internal})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, comments_strip_session() == nil, "beta's strip: nothing")
	state.current_session = a
	testing.expect(t, comments_strip_session() == c_sess(a), "alpha's pi tab shows them")
	core.run_command(core.Focus_Tab{tab_id = 102}, {kind = .UI})
	testing.expect(t, comments_strip_session() == c_sess(a), "and its browser tab")
	c_sess(a).tabs[0].agent = .Unknown
	msg, can, _ := comments_message(c_sess(a))
	testing.expectf(t, !can && strings.contains(msg, "wait"), "no bridge: %q", msg)
	open :: proc(session: u64) -> (u64, string) {
		r := core.run_command(core.Browser_Open{session = session, url = "file:///y.html"}, {kind = .Internal})
		return r.created_id, r.error
	}
	id, err := open(b)
	testing.expect(t, id != 0, err)
	defer core.drop_term(id)
	s, _, _ := core.find_tab(id)
	testing.expect(t, s != nil && s.id == b, "opened in beta, not in alpha on screen")
	testing.expect_value(t, state.current_session, a)
	testing.expect_value(t, c_sess(b).active_tab, id)
	core.tr_session(30, "home", "301:pi.idle")
	c_sess(30).home = true
	id, err = open(30)
	testing.expect(t, id != 0, err)
	if id != 0 {
		defer core.drop_term(id)
		hs, _, _ := core.find_tab(id)
		testing.expect(t, hs != nil && hs.id == 30, "opened in Home")
	}
}

// An app box's crop is taken at the click (the comment bar then moves the content); Cancel drops it.
@(test)
comments_app_box_crop_at_click :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	c_reset(t, "alpha")
	defer c_done()
	_, app_tab, _ := core.find_tab(103)
	box := core.App_Box{id = "e:3:1", label = "coin", rect = {300, 200, 16, 16}}
	testing.expect_value(t, app_box_crop(app_tab.id, box.rect), "") // no app process: no frame to crop
	crop := c_crop(32)
	crop_path := strings.clone(crop, context.temp_allocator) // comments_draft_box takes ownership and comments_draft_end frees crop
	testing.expect(t, os.exists(crop_path), "crop exists before cancel")
	comments_draft_box(app_tab.id, box, crop)
	testing.expect_value(t, comments_ui.draft.crop, crop_path)
	comments_draft_end()
	testing.expect(t, !os.exists(crop_path), "Cancel removes the crop")
	// Add: the comment keeps the crop taken at the click
	crop = c_crop(32)
	id, err := app_comment_add(app_tab.id, box.id, box.label, box.rect, "collect it", crop)
	testing.expect_value(t, err, "")
	_, cm, _ := core.comment_find(id)
	testing.expect(t, cm != nil && cm.crop == core.fs_real(crop)) // kept by its resolved path
	testing.expect(t, os.exists(crop))
	// refused (not an app tab): its crop goes
	crop2 := c_crop(32)
	_, err = app_comment_add(102, box.id, box.label, box.rect, "x", crop2)
	testing.expect(t, err != "")
	testing.expect(t, !os.exists(crop2))
	comments_draft_end()
}
