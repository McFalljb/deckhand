package core

// What a document's open and save do to the file on disk (doc_service.odin), as an editor tab asks:
// a save replaces the file whole (its permissions and links kept, nothing left next to it) and
// never a newer or read-only one; only a regular text file is opened.

import "base:intrinsics"
import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:thread"
import "core:time"

@(private = "file")
DR_UI :: Caller{kind = .UI}

@(private = "file")
dr_env :: proc(t: ^testing.T) -> (dir: string, a: runtime.Allocator) {
	a = tk_state(t)
	context.allocator = a
	testing.cleanup(t, proc(_: rawptr) {
		doc_service_reset()
		working_sets_reset()
		workspace_ids_reset()
	}, nil)
	dir = tk_dir(t, "docdisk")
	tk_env(t, "DECKHAND_DATA_DIR", fmt.tprintf("%s/data", dir))
	append(&state.projects, Project{id = 1, group = .Projects, cwd = strings.clone(dir)})
	return
}

// The document of path, with ins typed at its start.
@(private = "file")
dr_edited :: proc(t: ^testing.T, path, ins: string) -> u64 {
	r := run_command(Doc_Open{path = path, attach = true}, DR_UI)
	defer delete(r.data)
	testing.expect(t, r.ok, r.error)
	op := fmt.tprintf(`{{"at":0,"del":0,"ins":"%s"}}`, ins)
	d := doc_at(path)
	if !testing.expect(t, d != nil, "a document") do return 0
	e := run_command(Doc_Edit{doc_id = u64(d.id), base_rev = d.rev, ops = {op}}, DR_UI)
	defer delete(e.data)
	testing.expect(t, e.ok, e.error)
	return u64(d.id)
}

@(private = "file")
doc_at :: proc(path: string) -> ^Doc {
	for row in state.docs do if d := doc_find(row.id); d != nil && d.key.path == fs_real(path) do return d
	return nil
}

@(private = "file")
dr_read :: proc(path: string) -> string {
	b, _ := os.read_entire_file(path, context.temp_allocator)
	return string(b)
}

@(test)
doc_save_is_atomic :: proc(t: ^testing.T) {
	dir, a := dr_env(t)
	context.allocator = a
	sub := fmt.tprintf("%s/files", dir)
	p := fmt.tprintf("%s/run.sh", sub)
	tk_write(p, "echo hi\n")
	os.change_mode(p, os.perm_number(0o751))
	link := fmt.tprintf("%s/link.sh", sub)
	os.symlink(p, link)
	before, _ := os.stat(p, context.temp_allocator)
	id := dr_edited(t, link, "# mine ")
	r := run_command(Doc_Save{doc_id = id}, DR_UI)
	defer delete(r.data)
	testing.expect(t, r.ok, r.error)
	after, _ := os.stat(p, context.temp_allocator)
	testing.expect_value(t, dr_read(p), "# mine echo hi\n")
	testing.expect_value(t, after.mode & os.perm_number(0o777), os.perm_number(0o751)) // permissions kept
	testing.expect(t, after.inode != before.inode, "written to a new file and renamed over")
	lfi, _ := os.lstat(link, context.temp_allocator)
	testing.expect_value(t, lfi.type, os.File_Type.Symlink) // the link stays a link
	infos, _ := os.read_all_directory_by_path(sub, context.temp_allocator)
	testing.expect_value(t, len(infos), 2) // no temporary file left next to it
	testing.expect(t, !doc_dirty(doc_find(Doc_Id(id))))
}

@(test)
doc_save_refuses_newer_and_read_only_files :: proc(t: ^testing.T) {
	dir, a := dr_env(t)
	context.allocator = a
	p := fmt.tprintf("%s/n.txt", dir)
	tk_write(p, "one\n")
	id := dr_edited(t, p, "mine ")
	time.sleep(10 * time.Millisecond)
	tk_write(p, "theirs\n") // the watcher has not told us yet
	testing.expect(t, !run_command(Doc_Save{doc_id = id}, DR_UI).ok, "a newer write is never overwritten")
	testing.expect_value(t, dr_read(p), "theirs\n")
	q := fmt.tprintf("%s/ro.txt", dir)
	tk_write(q, "keep\n")
	os.change_mode(q, os.perm_number(0o444))
	defer os.change_mode(q, os.perm_number(0o644))
	id = dr_edited(t, q, "x")
	r := run_command(Doc_Save{doc_id = id}, DR_UI)
	testing.expect(t, !r.ok && strings.contains(r.error, "read-only"), r.error)
	testing.expect_value(t, dr_read(q), "keep\n")
	testing.expect(t, doc_dirty(doc_find(Doc_Id(id))), "the edit is kept")
}

@(test)
doc_open_only_regular_text_files :: proc(t: ^testing.T) {
	dir, a := dr_env(t)
	context.allocator = a
	fifo := fmt.tprintf("%s/pipe", dir)
	testing.expect(t, posix.mkfifo(strings.clone_to_cstring(fifo, context.temp_allocator), {.IRUSR, .IWUSR}) == .OK)
	// a writer that comes and goes, so a read that blocks still ends (and the test fails, not hangs)
	opened: bool
	th := thread.create_and_start_with_poly_data2(fifo, &opened, proc(path: string, opened: ^bool) {
		cpath := strings.clone_to_cstring(path, context.temp_allocator)
		for _ in 0 ..< 200 {
			if intrinsics.atomic_load(opened) do return
			time.sleep(10 * time.Millisecond)
			if fd := posix.open(cpath, {.WRONLY, .NONBLOCK}); fd >= 0 {
				posix.close(fd)
				return
			}
		}
	})
	r := run_command(Doc_Open{path = fifo, attach = true}, DR_UI)
	intrinsics.atomic_store(&opened, true)
	thread.join(th)
	thread.destroy(th)
	testing.expect(t, !r.ok, "a FIFO is not opened")
	testing.expect(t, !run_command(Doc_Open{path = "/dev/null", attach = true}, DR_UI).ok, "a device is not opened")
	bin := fmt.tprintf("%s/b.bin", dir)
	tk_write(bin, "\x7fELF\x00\x00\x01")
	testing.expect(t, !run_command(Doc_Open{path = bin, attach = true}, DR_UI).ok, "a binary file is not opened")
	testing.expect_value(t, len(state.docs), 0)
	// a restored editor tab on a file that is not regular is skipped
	run_command(Restore_Session{project_id = 1, pi_session_id = "s-r", tabs = {{kind = .Editor, cwd = fifo}}}, {kind = .Internal})
	if !testing.expect(t, len(state.open_sessions) > 0) do return
	testing.expect_value(t, len(state.open_sessions[len(state.open_sessions) - 1].tabs), 1) // only the pi tab
}
