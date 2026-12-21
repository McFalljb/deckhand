package core

// The view stream (view_stream.odin; docs/PROTOCOL.md "View stream"), played from the client's
// side of an attached link: view.full once, then only what moved as view.delta, always before the
// result of the command that moved it; the views the client holds equal an uncached projection
// of State now (the reference twin); redaction follows the link (window, browser, hub) and a mod's
// stream never holds a bundled_only selector; mods.ui_bundle carries only approved bytes.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import cw "../corewire"

@(private = "file")
vst_frames: [dynamic]string
@(private = "file")
vst_end: cw.Mem_End

@(private = "file")
vst_on_frames :: proc() {
	for {
		f, err := cw.mem_recv(vst_end, context.temp_allocator)
		if err != .None do return
		append(&vst_frames, strings.clone(string(f.payload), runtime.heap_allocator()))
	}
}

@(private = "file")
vst_begin :: proc(t: ^testing.T) -> bool {
	state = State{layout = {left_width = LEFT_WIDTH_DEFAULT, right_width = RIGHT_WIDTH_DEFAULT}}
	vst_frames = make([dynamic]string, runtime.heap_allocator())
	ok: bool
	vst_end, ok = core_attach_window(vst_on_frames)
	return testing.expect(t, ok, "a window attaches")
}

@(private = "file")
vst_finish :: proc(t: ^testing.T) {
	core_detach_window()
	testing.expect(t, view_stream.serial == 0, "the stream goes with its link")
	vst_clear()
	delete(vst_frames)
	inbox_drain()
	state = State{}
}

@(private = "file")
vst_clear :: proc() {
	for f in vst_frames do delete(f, runtime.heap_allocator())
	clear(&vst_frames)
}

@(private = "file")
vst_send :: proc(text: string) {
	assert(cw.mem_send(vst_end, cw.JSON_CHANNEL, .Data, transmute([]u8)text) == .None)
	window_link_pump()
}

// The frames' types, in order.
@(private = "file")
vst_types :: proc() -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for f in vst_frames do append(&out, json_path(f, "type"))
	return out[:]
}

@(private = "file")
vst_index :: proc(type: string) -> int {
	for f, i in vst_frames do if json_path(f, "type") == type do return i
	return -1
}

// A view message's views, raw, into the client's copy (what a client keeps).
@(private = "file")
vst_apply :: proc(views: ^map[string]string, frame: string) -> (names: []string) {
	out := make([dynamic]string, context.temp_allocator)
	members, ok := json_members_raw(strings.trim_space(frame))
	assert(ok)
	for m in members do if m.key == "views" {
		inner, iok := json_members_raw(m.raw)
		assert(iok)
		for x in inner {
			views[strings.clone(x.key, context.temp_allocator)] = strings.clone(x.raw, context.temp_allocator)
			append(&out, x.key)
		}
	}
	return out[:]
}

// The reference twin: what the client holds is, selector by selector, an uncached projection of
// State now with the stream's own scope and control plane.
@(private = "file")
vst_twin :: proc(t: ^testing.T, views: map[string]string, loc := #caller_location) {
	vs := &view_stream
	scope := view_stream_scope(vs, cached = false)
	cp := view_stream_cp(vs)
	n := 0
	for sel in UI_VIEW_SELECTORS {
		if !ui_view_selector_for(sel, vs.caller) {
			testing.expectf(t, sel not_in views, "%s is not this caller's, yet the client holds it", sel, loc = loc)
			continue
		}
		want, _ := ui_view_json(&state, sel, scope, &cp)
		testing.expectf(t, views[sel] == want, "%s: the client holds %s, State projects %s", sel, views[sel], want, loc = loc)
		n += 1
	}
	answers := strings.builder_make(context.temp_allocator)
	ui_queued_answers(&answers, &state, !vs.web && !vs.hub)
	testing.expect_value(t, views["queued_answers"], strings.to_string(answers), loc = loc)
	testing.expect(t, n > 10, "the twin compared the selectors", loc = loc)
}

// view.full once (every selector, then the mods' bundle, then the subscribe's result); a command's
// view.delta before its result, carrying only what moved; nothing when nothing moved; what the
// client holds after each step equals an uncached projection. A refused subscribe changes nothing;
// view.unsubscribe ends the deltas.
@(test)
view_stream_full_then_deltas_before_results :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !vst_begin(t) do return
	defer vst_finish(t)
	views := make(map[string]string, context.temp_allocator)

	vst_send(`{"v":1,"type":"view.subscribe","id":"s1","profile":"desktop","platform":"macos"}`)
	types := vst_types()
	if !testing.expectf(t, len(types) == 3 && types[0] == "view.full" && types[1] == "mods.ui_bundle" && types[2] == "result", "%v", types) do return
	full := vst_frames[0]
	testing.expect_value(t, json_path(vst_frames[2], "result.ok"), "true")
	testing.expect_value(t, json_path(full, "profile"), "desktop")
	testing.expect_value(t, json_path(full, "platform"), "macos")
	testing.expect_value(t, json_path(full, "v"), "1")
	names := vst_apply(&views, full)
	testing.expect_value(t, len(names), len(UI_VIEW_SELECTORS) + 1)
	for sel in UI_VIEW_SELECTORS do testing.expectf(t, sel in views, "view.full has %s", sel)
	v, _ := json.parse_string(full, allocator = context.temp_allocator)
	bundled := v.(json.Object)["bundled_only"].(json.Array)
	testing.expect(t, len(bundled) == 1 && bundled[0].(json.String) == "library", "view.full names the bundled_only selectors")
	vst_twin(t, views)

	// a command (queued, then at once): its view.delta first, with only what moved
	for now in ([]bool{false, true}) {
		vst_clear()
		by := now ? Sort_By.Name : Sort_By.Created
		vst_send(window_msg_command(Set_Sort{section = .Projects, by = by}, "c1", now = now))
		if !now do inbox_drain()
		d, r := vst_index("view.delta"), vst_index("result")
		if !testing.expectf(t, d >= 0 && r > d, "now=%v: the delta before the result: %v", now, vst_types()) do continue
		testing.expect_value(t, json_path(vst_frames[r], "id"), "c1")
		moved := vst_apply(&views, vst_frames[d])
		testing.expectf(t, len(moved) > 0 && len(moved) < len(UI_VIEW_SELECTORS), "now=%v: only what moved: %v", now, moved)
		has_workspaces := false
		for m in moved do has_workspaces ||= m == "workspaces"
		testing.expectf(t, has_workspaces, "the sort moved the workspaces: %v", moved)
		testing.expect(t, vst_index("view.full") < 0 && vst_index("mods.ui_bundle") < 0, "no second full, no bundle: nothing of it moved")
		vst_twin(t, views)
	}
	// nothing moved: the result alone
	vst_clear()
	vst_send(window_msg_command(Set_Sort{section = .Projects, by = .Name}, "c2", now = true))
	testing.expectf(t, len(vst_frames) == 1 && vst_types()[0] == "result", "nothing moved: %v", vst_types())
	testing.expect_value(t, view_stream.fulls, 1)

	// a refused subscribe: refused, the stream as it was
	vst_clear()
	vst_send(`{"v":1,"type":"view.subscribe","id":"s2","profile":"tablet"}`)
	testing.expectf(t, len(vst_frames) == 1 && json_path(vst_frames[0], "result.ok") == "false", "%v", vst_types())
	vst_clear()
	vst_send(`{"v":1,"type":"view.subscribe","id":"s3","platform":"amiga"}`)
	testing.expectf(t, len(vst_frames) == 1 && json_path(vst_frames[0], "result.ok") == "false", "%v", vst_types())
	testing.expect(t, view_stream.serial != 0 && view_stream.fulls == 1, "the stream goes on")

	// a second subscribe: a full again (a client that lost its copy)
	vst_clear()
	vst_send(`{"v":1,"type":"view.subscribe","profile":"compact","platform":"linux"}`)
	testing.expectf(t, vst_index("view.full") == 0 && json_path(vst_frames[0], "profile") == "compact", "%v", vst_types())
	testing.expect(t, view_stream_compact(), "a compact stream")

	// unsubscribed: a command's result only
	vst_clear()
	vst_send(`{"v":1,"type":"view.unsubscribe","id":"u"}`)
	testing.expect_value(t, view_stream.serial, u64(0))
	vst_clear()
	vst_send(window_msg_command(Set_Sort{section = .Projects, by = .Recent}, "c3", now = true))
	testing.expectf(t, len(vst_frames) == 1 && vst_types()[0] == "result", "unsubscribed: %v", vst_types())
}

// Redaction follows the link, never the client's word: the window's full has a project's path, a
// browser's (whatever platform it names) and a hub's do not and get no mods bundle; a mod's stream
// holds no bundled_only selector. Each matches its own uncached twin.
@(test)
view_stream_redaction_follows_the_link :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !vst_begin(t) do return
	defer vst_finish(t)
	SECRET :: "/h/code/vst-secret-api"
	append(&state.projects, Project{id = 7, group = .Projects, name = strings.clone("api"), cwd = strings.clone(SECRET), label = strings.clone("~/code/vst-secret-api")})
	state.selected_project = 7
	l := window_link_for_test()
	Case :: struct {
		web, hub: bool,
		subscribe: string,
		paths, bundle, library: bool,
		platform: string,
	}
	cases := []Case{
		{false, false, `{"type":"view.subscribe","platform":"macos"}`, true, true, true, "macos"},
		{true, false, `{"type":"view.subscribe","platform":"macos"}`, false, false, true, "web"},
		{false, true, `{"type":"view.subscribe","platform":"linux"}`, false, false, true, "linux"},
		{false, false, `{"type":"view.subscribe","platform":"macos","trust":"mod"}`, true, false, false, "macos"},
		{true, false, `{"type":"view.subscribe","trust":"mod"}`, false, false, false, "web"},
	}
	for c in cases {
		l.web, l.hub = c.web, c.hub
		vst_clear()
		vst_send(c.subscribe)
		full := vst_index("view.full")
		if !testing.expectf(t, full == 0, "%v: %v", c, vst_types()) do continue
		text := vst_frames[full]
		testing.expectf(t, strings.contains(text, SECRET) == c.paths, "%v: the project's path shown: %v", c, !c.paths)
		testing.expectf(t, (vst_index("mods.ui_bundle") >= 0) == c.bundle, "%v: a mods bundle", c)
		testing.expect_value(t, json_path(text, "platform"), c.platform)
		views := make(map[string]string, context.temp_allocator)
		vst_apply(&views, text)
		testing.expectf(t, ("library" in views) == c.library, "%v: the library selector", c)
		testing.expectf(t, view_stream.caller.kind == (c.library ? .UI : .Mod), "%v: the stream's caller", c)
		vst_twin(t, views)
	}
	l.web, l.hub = false, false
	// the rule itself: a mod never reads a bundled_only selector; the user does; unknown: nobody
	testing.expect(t, !ui_view_selector_for("library", {kind = .Mod}) && ui_view_selector_for("library", {kind = .UI}))
	testing.expect(t, ui_view_selector_for("jobs", {kind = .Mod}) && !ui_view_selector_for("nope", {kind = .UI}))
}

// mods.ui_bundle: only what mods_running_ui gives (the approved bytes, hashed), sent after the
// subscribe's full and again only when it could have moved: an edit on disk never reaches the
// window (not before the drift check, which then leaves the mod out), the approved bytes come back
// once the folder matches again, a disabled mod goes.
@(test)
view_stream_mods_bundle_is_approved_bytes_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := tk_dir(t, "vs-mods")
	data, home := fmt.tprintf("%s/data", root), fmt.tprintf("%s/home", root)
	for d in ([]string{data, home}) do os.make_directory_all(d)
	tk_env(t, "DECKHAND_DATA_DIR", data)
	tk_env(t, "HOME", home)
	tk_home(t, data)
	if !vst_begin(t) do return
	defer vst_finish(t)
	ledger_reset(data)
	mod_host_reset(data, no_spawn = true)
	defer {
		mod_host_reset()
		ledger_reset()
		for &n in state.notices.items do notice_free(&n)
		delete(state.notices.items)
		state.notices = {}
	}
	state.settings.mods_enabled = true
	state.settings.dial_mods = .Strict
	PANEL :: `return ui.component{id="vsmod.panel",render=function() return ui.text{"approved"} end}`
	EVIL :: `deck.act('send_text', {text = 'vst-unapproved'})`
	dir := fmt.tprintf("%s/mods/vsmod", data)
	os.make_directory_all(fmt.tprintf("%s/ui", dir))
	testing.expect(t, tk_write(fmt.tprintf("%s/%s", dir, MOD_MANIFEST_FILE), "id = \"vsmod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/%s", dir, MOD_ENTRY_FILE), "deck.log('hi')\n"))
	panel_path := fmt.tprintf("%s/ui/panel.lua", dir)
	testing.expect(t, tk_write(panel_path, PANEL))
	mod_host_on_startup()
	r := mod_host.mods["vsmod"]
	if !testing.expect(t, r != nil && r.has_candidate && !r.has_approved, "Strict: it waits for approval") do return

	bundle :: proc() -> (text: string, n: int) {
		for f in vst_frames do if json_path(f, "type") == "mods.ui_bundle" {
			text = f
			n += 1
		}
		return
	}
	no_unapproved :: proc(t: ^testing.T, loc := #caller_location) {
		for f in vst_frames do testing.expect(t, !strings.contains(f, "vst-unapproved"), "unapproved bytes never go to the window", loc = loc)
	}
	vst_send(`{"type":"view.subscribe"}`)
	b, n := bundle()
	testing.expectf(t, n == 1 && json_path(b, "mods.#") == "0", "pending, not approved: no mod (%s)", b)

	vst_clear()
	vst_send(window_msg_command(Mod_Approve{id = "vsmod"}, "a", now = true))
	b, n = bundle()
	if !testing.expectf(t, n == 1, "the approval moves the bundle: %v", vst_types()) do return
	testing.expect(t, vst_index("mods.ui_bundle") < vst_index("result"), "before the result")
	testing.expect_value(t, json_path(b, "mods.0.id"), "vsmod")
	testing.expect_value(t, json_path(b, "mods.0.hash"), r.approved.hash)
	testing.expect_value(t, json_path(b, "mods.0.caps.0"), "display")
	testing.expect_value(t, json_path(b, "mods.0.files.0.path"), "panel.lua")
	testing.expect_value(t, json_path(b, "mods.0.files.0.source"), PANEL)
	sum := mod_snapshot_hash("", "") // any sha256 hex: the length and alphabet
	testing.expect_value(t, len(json_path(b, "mods.0.files.0.sha256")), len(sum))

	// an edit on disk: nothing of it goes; the drift check leaves the mod out
	testing.expect(t, tk_write(panel_path, EVIL))
	vst_clear()
	vst_send(window_msg_command(Set_Sort{section = .Projects, by = .Name}, "x", now = true))
	_, n = bundle()
	testing.expect_value(t, n, 0)
	vst_send(window_msg_command(Mod_Check{}, "k", now = true))
	b, n = bundle()
	testing.expectf(t, n == 1 && json_path(b, "mods.#") == "0", "drift: the mod is left out (%s)", b)
	no_unapproved(t)
	// the approved bytes again
	testing.expect(t, tk_write(panel_path, PANEL))
	vst_clear()
	vst_send(window_msg_command(Mod_Check{}, "k2", now = true))
	b, n = bundle()
	testing.expectf(t, n == 1 && json_path(b, "mods.0.files.0.source") == PANEL, "back to the approved bytes: %s", b)
	// disabled: it goes
	vst_clear()
	vst_send(window_msg_command(Mod_Disable{id = "vsmod"}, "d", now = true))
	b, n = bundle()
	testing.expectf(t, n == 1 && json_path(b, "mods.#") == "0", "disabled: left out (%s)", b)
	no_unapproved(t)
}
