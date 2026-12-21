package main

// Left column tests (sidebar.odin and its commands): projects added by hand,
// new chats, Chats, pins, sort, filter, hidden items, the Open group and
// their persistence. Same rules as core_test.odin (one thread, harmless
// processes).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
sb_reset :: proc(data_dir := "") -> runtime.Allocator {
	context.allocator = tk_window_reset()
	core.home_root = data_dir
	win_os = {set_clipboard = proc(s: string) {sb_clip = strings.clone(s)}, reveal = proc(s: string) {sb_revealed = strings.clone(s)}}
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	return runtime.heap_allocator()
}

@(private = "file")
sb_clip, sb_revealed: string

// One session file: id, title, file-name minute (created) and mtime offset.
@(private = "file")
sb_session :: proc(dir, cwd, id, title: string, minute: int, age: time.Duration) {
	os.make_directory_all(dir)
	path := fmt.tprintf("%s/2026-10-30T10-%02d-00-000Z_%s.jsonl", dir, minute, id)
	text := fmt.tprintf(`{{"type":"session","version":3,"id":"%s","cwd":"%s"}}`+"\n"+`{{"type":"message","message":{{"role":"user","content":"%s"}}}}`+"\n", id, cwd, title)
	_ = os.write_entire_file(path, transmute([]u8)text)
	t := time.time_add(time.now(), -age)
	os.change_times(path, t, t)
}

@(private = "file")
store_dir :: proc(home, cwd: string) -> string {
	name, _ := strings.replace_all(strings.trim_prefix(cwd, "/"), "/", "-", context.temp_allocator)
	return fmt.tprintf("%s/.pi/agent/sessions/--%s--", home, name)
}

@(private = "file")
by_cwd :: proc(cwd: string) -> ^core.Project {
	for &p in state.projects do if p.group == .Projects && p.cwd == cwd do return &p
	return nil
}

// The texts the whole window draws, one per line.
@(private = "file")
sb_drawn :: proc() -> string {
	cmds := ui_layout(2000, 1400)
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType != .Text do continue
		tx := c.renderData.text
		strings.write_string(&b, string(tx.stringContents.chars[:tx.stringContents.length]))
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

// Open-session titles and ages are read at most once a second (animated
// frames would stat each session file several times per frame).
@(test)
open_session_title_cached :: proc(t: ^testing.T) {
	context.allocator = sb_reset()
	home := core.tk_dir(t, "pd-sb-home")
	os.set_env("HOME", home)
	a := core.tk_dir(t, "pd-sb-ca")
	sb_session(store_dir(home, a), a, "t-1", "cached title", 1, 0)
	core.rescan_now()
	r := core.run_command(core.Open_Session_Cmd{project_id = by_cwd(a).id, pi_session_id = "t-1"})
	s := core.find_session(r.created_id)
	core.run_command(core.Add_Project{cwd = core.tk_dir(t, "pd-sb-elsewhere")}) // t-1 is not listed any more: read from its file
	before := core.open_session_stats
	for _ in 0 ..< 10 {
		testing.expect_value(t, core.open_session_title(s), "cached title")
		_ = core.open_session_age(s)
	}
	testing.expect(t, core.open_session_stats - before <= 1, "at most one stat")
	// The core tick refreshes unlisted titles even without a browser attached.
	// The palette must show that title without doing its own stat, even if the
	// next interval has elapsed by the time the user opens it.
	sb_session(store_dir(home, a), a, "t-1", "the updated row title", 1, 0)
	s.checked = {}
	core.web_view_tick()
	s.checked = {}
	before = core.open_session_stats
	state.focus_widget = "palette"
	rows := ui_bridge_actions_json(state)
	testing.expect(t, strings.contains(rows, `"detail":"the updated row title"`), "numbered shortcut has the newly read title")
	testing.expect_value(t, core.open_session_stats, before)
}

// p with symlinks resolved (macOS: /tmp is /private/tmp), as add_project keeps it.
resolved :: proc(p: string) -> string {
	buf: [posix.PATH_MAX]u8
	r := posix.realpath(strings.clone_to_cstring(p, context.temp_allocator), raw_data(buf[:]))
	return r != nil ? strings.clone(string(r), context.temp_allocator) : p
}
