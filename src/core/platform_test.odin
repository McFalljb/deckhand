package core

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

// A release build's data dir (and so the runtime socket, tokens.json and the holder's files) comes
// from the account's home in the user database, never from $HOME: an environment can't move it.
@(test)
account_home_ignores_env :: proc(t: ^testing.T) {
	tk_env_keep(t, "HOME")
	a := account_home(context.temp_allocator)
	testing.expect(t, strings.has_prefix(a, "/") && len(a) > 1, a)
	os.set_env("HOME", "/tmp/not-the-home")
	testing.expect_value(t, account_home(context.temp_allocator), a)
	testing.expect_value(t, data_home(false, context.temp_allocator), a) // release: the account's
	testing.expect_value(t, data_home(true, context.temp_allocator), "/tmp/not-the-home") // test builds: HOME (scenes set it)
}

// getpwuid_r's buffer is grown on ERANGE; no entry (or a relative home) never gives a relative
// data dir: data_dir_under says "" and the launch refuses to start (main.odin).
@(test)
account_home_failures :: proc(t: ^testing.T) {
	@(static) calls: int
	calls = 0
	big := proc(buf: []u8) -> (dir: string, err: posix.Errno) {
		calls += 1
		if len(buf) < 20000 do return "", .ERANGE
		return "/Users/big", .NONE
	}
	testing.expect_value(t, account_home_with(big, context.temp_allocator), "/Users/big")
	testing.expect(t, calls > 1, "not retried")
	none := proc(buf: []u8) -> (dir: string, err: posix.Errno) {return "", .NONE}
	testing.expect_value(t, account_home_with(none, context.temp_allocator), "")
	erange := proc(buf: []u8) -> (dir: string, err: posix.Errno) {return "", .ERANGE}
	testing.expect_value(t, account_home_with(erange, context.temp_allocator), "") // gives up at a cap
	testing.expect_value(t, data_dir_under("", context.temp_allocator), "")
	testing.expect_value(t, data_dir_under("relative/home", context.temp_allocator), "")
	d := data_dir_under("/Users/x", context.temp_allocator)
	testing.expect(t, strings.has_prefix(d, "/Users/x/"), d)
}

// A fresh home under /tmp (short: a socket path under it must fit in sun_path).
@(private = "file")
pt_home :: proc(tag: string) -> string {
	return fmt.tprintf("/tmp/dh%s-%d-%d", tag, posix.getpid(), time.now()._nsec % 1_000_000)
}

// The flip's link (old -> new) is the new folder: picked even while a holder answers there (before
// the link counted, "both there with a live holder" picked old).
@(test)
data_dir_pick_link :: proc(t: ^testing.T) {
	home := pt_home("pl")
	defer os.remove_all(home)
	new, old := data_dir_names(home)
	testing.expect(t, os.make_directory_all(fmt.tprintf("%s/run", new)) == nil)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(new, context.temp_allocator), strings.clone_to_cstring(old, context.temp_allocator)) == .OK)
	testing.expect_value(t, data_dir_pick(new, old), new)
	sp := fmt.tprintf("%s/run/holder-abcd1234.sock", new)
	fd, ok := sock_listen(sp)
	testing.expect(t, ok, sp)
	defer {sock_close(fd); sock_unlink(sp)}
	testing.expect(t, data_dir_holder_alive(old), "the holder answers through the link")
	testing.expect_value(t, data_dir_pick(new, old), new)
	// a link elsewhere is not the move's: the old rules (a folder with a live holder: old)
	other := fmt.tprintf("%s/other", home)
	testing.expect(t, os.make_directory_all(fmt.tprintf("%s/run", other)) == nil)
	os.remove(old)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(other, context.temp_allocator), strings.clone_to_cstring(old, context.temp_allocator)) == .OK)
	op := fmt.tprintf("%s/run/holder-abcd1234.sock", other)
	ofd, ook := sock_listen(op)
	testing.expect(t, ook, op)
	defer {sock_close(ofd); sock_unlink(op)}
	testing.expect_value(t, data_dir_pick(new, old), old)
}

// The move with a live (fake) holder in the old folder: renamed, linked back, the holder's socket
// still answers at its old path, the pick is the new folder, and a second start does nothing.
// Refusals leave everything as it was: the new folder there, the old one a link, neither there.
@(test)
data_dir_move_live :: proc(t: ^testing.T) {
	home := pt_home("mv")
	defer os.remove_all(home)
	new, old := data_dir_names(home)
	testing.expect(t, !data_dir_move(home), "neither there: nothing to move")
	testing.expect(t, !os.exists(new) && !os.exists(old))
	testing.expect(t, os.make_directory_all(fmt.tprintf("%s/run", old)) == nil)
	_ = os.write_entire_file(fmt.tprintf("%s/workspace.json", old), transmute([]byte)string("{}"))
	sp := fmt.tprintf("%s/run/holder-abcd1234.sock", old)
	fd, ok := sock_listen(sp)
	testing.expect(t, ok, sp)
	defer {sock_close(fd); posix.unlink(strings.clone_to_cstring(fmt.tprintf("%s/run/holder-abcd1234.sock", new), context.temp_allocator))}
	testing.expect_value(t, data_dir_under(home, context.temp_allocator), old) // before: the old folder
	moved := data_dir_move(home)
	when ODIN_OS != .Darwin {
		testing.expect(t, !moved, "Linux never moves")
		testing.expect(t, os.is_dir(old) && !os.exists(new))
		return
	} else {
		testing.expect(t, moved, "moved")
		st: posix.stat_t
		testing.expect(t, posix.lstat(strings.clone_to_cstring(old, context.temp_allocator), &st) == .OK && posix.S_ISLNK(st.st_mode), "old is a link")
		testing.expect(t, posix.lstat(strings.clone_to_cstring(new, context.temp_allocator), &st) == .OK && posix.S_ISDIR(st.st_mode), "new is a folder")
		c, cok := sock_connect(sp) // the old path, through the link: the socket survived the rename
		testing.expect(t, cok, "the holder answers at its old path")
		if cok do sock_close(c)
		testing.expect(t, data_dir_holder_alive(new), "and at the new one")
		testing.expect_value(t, data_dir_under(home, context.temp_allocator), new)
		testing.expect(t, !data_dir_move(home), "a second start: nothing to move")
		testing.expect(t, posix.lstat(strings.clone_to_cstring(old, context.temp_allocator), &st) == .OK && posix.S_ISLNK(st.st_mode), "still the link")
		// refused: the new folder already there next to a real old one (both kept as they are)
		os.remove(old)
		testing.expect(t, os.make_directory_all(old) == nil)
		_ = os.write_entire_file(fmt.tprintf("%s/mine.txt", old), transmute([]byte)string("old"))
		testing.expect(t, !data_dir_move(home), "both there: nothing moved")
		testing.expect(t, os.exists(fmt.tprintf("%s/mine.txt", old)) && os.exists(fmt.tprintf("%s/workspace.json", new)))
	}
}

// A downgrade (a pre-flip build: data_dir_under's rules then had no link case, and picked old when
// only old "is a folder") reads and writes the moved data through the link.
@(test)
data_dir_move_downgrade :: proc(t: ^testing.T) {
	when ODIN_OS != .Darwin do return
	else {
		home := pt_home("dg")
		defer os.remove_all(home)
		new, old := data_dir_names(home)
		testing.expect(t, os.make_directory_all(old) == nil)
		_ = os.write_entire_file(fmt.tprintf("%s/workspace.json", old), transmute([]byte)string(`{"v":1}`))
		testing.expect(t, data_dir_move(home))
		// the pre-flip pick: old when it is a folder (a link counts as what it points to) and new is not
		// there; the downgraded app finds "both" there and the data either way
		testing.expect(t, os.is_dir(old), "the link reads as a folder")
		got, err := os.read_entire_file(fmt.tprintf("%s/workspace.json", old), context.temp_allocator)
		testing.expect(t, err == nil && string(got) == `{"v":1}`, "the downgrade reads through the link")
		_ = os.write_entire_file(fmt.tprintf("%s/workspace.json", old), transmute([]byte)string(`{"v":2}`))
		got, err = os.read_entire_file(fmt.tprintf("%s/workspace.json", new), context.temp_allocator)
		testing.expect(t, err == nil && string(got) == `{"v":2}`, "and what it writes is in the new folder")
		testing.expect_value(t, data_dir_pick(new, old), new) // an upgrade again: the new folder
	}
}

// A test build running a script (DECKHAND_SCRIPT, or autotest) with no DECKHAND_DATA_DIR keeps
// its data in build/test-data: the move never touches the real HOME's pi-desk folder then. With
// neither set (a developer's plain run), the move happens as at a release's start.
@(test)
data_dir_migrate_not_in_script_mode :: proc(t: ^testing.T) {
	tk_env_keep(t, "HOME", "DECKHAND_SCRIPT", "DECKHAND_DATA_DIR", "PI_DESK_SCRIPT", "PI_DESK_DATA_DIR")
	was := autotest_active
	defer autotest_active = was
	home := pt_home("mg")
	defer os.remove_all(home)
	new, old := data_dir_names(home)
	testing.expect(t, os.make_directory_all(old) == nil)
	os.set_env("HOME", home)
	os.unset_env("DECKHAND_DATA_DIR")
	os.unset_env("PI_DESK_DATA_DIR")
	os.unset_env("PI_DESK_SCRIPT")
	os.set_env("DECKHAND_SCRIPT", "/tmp/a-script.txt")
	autotest_active = false
	testing.expect(t, !data_dir_migrate(), "a script's run moved the data dir")
	os.unset_env("DECKHAND_SCRIPT")
	autotest_active = true
	testing.expect(t, !data_dir_migrate(), "an autotest run moved the data dir")
	st: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(old, context.temp_allocator), &st) == .OK && posix.S_ISDIR(st.st_mode), "old is still a folder")
	testing.expect(t, !os.exists(new), "and new is not there")
	autotest_active = false
	os.set_env("DECKHAND_DATA_DIR", fmt.tprintf("%s/elsewhere", home))
	testing.expect(t, !data_dir_migrate(), "a given data dir moved the default one")
	os.unset_env("DECKHAND_DATA_DIR")
	moved := data_dir_migrate()
	when ODIN_OS == .Darwin {
		testing.expect(t, moved, "no script, no data dir: moved")
		testing.expect(t, strings.contains(data_dir_migrate_note, "moved") && strings.contains(data_dir_migrate_note, new), data_dir_migrate_note)
	} else do testing.expect(t, !moved, "Linux never moves")
}
