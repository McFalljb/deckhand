package core

// Comment_Add's crop comes from the window: the core reads, copies and removes it, so it must
// be one of the crops Deckhand writes (comments_crop_dir), never a path the sender chose.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"

@(test)
comments_crop_forged_path_refused :: proc(t: ^testing.T) {
	tk_home_keep(t)
	d := fmt.tprintf("%s/crop-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), os.get_pid())
	os.make_directory_all(d)
	home_root = d
	defer os.remove_all(d)
	victim := fmt.tprintf("%s/victim.png", d)
	_ = os.write_entire_file(victim, transmute([]u8)string("keep me"))
	ours := comments_crop_path()
	defer delete(ours)
	_ = os.write_entire_file(ours, transmute([]u8)string("png"))
	real, ok := comments_crop_ok(ours)
	testing.expect(t, ok && real != "", "a crop of ours")
	_, ok = comments_crop_ok("")
	testing.expect(t, ok, "no crop")
	// round 2, finding 3: a link is refused even when it points at one of ours
	sib := fmt.tprintf("%s/comments/c-1-2.png", d)
	posix.symlink(strings.clone_to_cstring(ours, context.temp_allocator), strings.clone_to_cstring(sib, context.temp_allocator))
	_, ok = comments_crop_ok(sib)
	testing.expect(t, !ok, "a link to a crop of ours is refused")
	testing.expect(t, os.exists(ours), "and what it points at stays")
	link := fmt.tprintf("%s/comments/c-1-1.png", d)
	posix.symlink(strings.clone_to_cstring(victim, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator))
	for bad in ([]string{victim, "/etc/hosts", fmt.tprintf("%s/comments/../victim.png", d), link, fmt.tprintf("%s/comments/other.png", d)}) {
		_, bad_ok := comments_crop_ok(bad)
		testing.expectf(t, !bad_ok, "%s accepted", bad)
		// refused, and never removed (a failing Comment_Add removes its crop)
		r := run_command(Comment_Add{source = .Browser, tab_id = 999, what = "x", text = "y", crop = bad}, {kind = .Internal})
		testing.expect(t, !r.ok && strings.contains(r.error, "crop"), r.error)
	}
	testing.expect(t, os.exists(victim), "the forged path's file is still there")
}

// What a script cannot hold (tests/cmd/comments.cmd has the rest): a crop file is removed when its
// comment is refused, deleted, sent or the app quits; the caps; Send now's images; the image check.
@(test)
comments_crops_caps_and_images :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	tk_home(t, tk_dir(t, "crops"))
	@(static) prompt: struct {
		images: int,
		mime:   string,
		text:   string,
	}
	comments_connected = proc(_: u64) -> bool {return true}
	comments_push = proc(_: u64, _: string) -> bool {return true}
	comments_prompt = proc(_, _: u64, cmd: Command) -> bool {
		p := cmd.(Pi_Prompt)
		prompt.images, prompt.mime, prompt.text = len(p.images), len(p.images) > 0 ? p.images[0].mime : "", strings.clone(p.text, context.temp_allocator)
		return true
	}
	defer comments_push, comments_prompt, comments_connected = socket_bridge_notify, socket_bridge_send, socket_bridge_connected
	tr_session(10, "alpha", "101:pi.idle", "102:browser")
	s := find_session(10)
	crop :: proc() -> string {
		p := comments_crop_path()
		os.make_directory_all(comments_crop_dir()) // made only by a process's first crop
		_ = os.write_entire_file(p, []u8{0x89, 'P', 'N', 'G'})
		return p
	}
	add :: proc(text: string, crop := "") -> Result {return run_command(Comment_Add{source = .Browser, tab_id = 102, what = "x", text = text, crop = crop}, {kind = .Internal})}
	for i in 0 ..< COMMENTS_MAX do testing.expect(t, add(fmt.tprintf("c%d", i)).ok)
	c := crop()
	r := add("one too many", c)
	testing.expectf(t, !r.ok && strings.contains(r.error, "too many comments") && !os.exists(c), "past the cap: refused, its crop removed: %v", r)
	run_command(Comments_Clear{session = 10}, {kind = .Script})
	add(strings.repeat("x", COMMENT_TEXT_MAX + 50, context.temp_allocator))
	testing.expect_value(t, len(s.comments[0].text), COMMENT_TEXT_MAX)
	run_command(Comments_Clear{session = 10}, {kind = .Script})
	c = crop()
	r = add("deleted", c)
	testing.expect(t, os.exists(c))
	run_command(Comment_Delete{comment_id = r.created_id}, {kind = .Script})
	testing.expect(t, !os.exists(c), "a deleted comment's crop goes")
	// Send now: the crop is the message's image; sent, it goes
	c = crop()
	add("with an image", c)
	add("text only")
	r = run_command(Comments_Send_Now{session = 10}, {kind = .UI}, 77)
	testing.expect(t, r.ok && r.pending, r.error)
	testing.expect(t, prompt.images == 1 && prompt.mime == "image/png", "one image")
	testing.expect(t, strings.contains(prompt.text, " · image 1\n   Comment: with an image\n"), prompt.text)
	run_command(Bridge_Done{request_id = 77, ok = true}, {kind = .Internal})
	testing.expect(t, len(s.comments) == 0 && !os.exists(c), "sent: cleared, the crop gone")
	// at most COMMENT_IMAGES_MAX images; the rest go as text and say so
	for i in 0 ..< COMMENT_IMAGES_MAX + 1 do add(fmt.tprintf("c%d", i), crop())
	imgs, nos := comments_images(s.comments[:])
	if testing.expect_value(t, len(imgs), COMMENT_IMAGES_MAX) do testing.expect_value(t, nos[COMMENT_IMAGES_MAX], -1)
	c = s.comments[0].crop
	comments_shutdown()
	testing.expect(t, !os.exists(c), "this run's crops go at quit")
	// a caller's pi_prompt images are checked
	many := make([]Prompt_Image, COMMENT_IMAGES_MAX + 1, context.temp_allocator)
	for &m in many do m = {mime = "image/png", data = "AAAA"}
	testing.expect_value(t, prompt_images_check({{mime = "image/png", data = "iVBORw=="}}), "")
	for bad in ([][]Prompt_Image{{{mime = "text/html", data = "AAAA"}}, {{mime = "image/png", data = "AA*A"}}, {{mime = "image/png", data = "AAA"}}, many}) {
		testing.expectf(t, prompt_images_check(bad) != "", "%v", bad)
	}
}
