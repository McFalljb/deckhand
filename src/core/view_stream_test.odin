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
import "core:time"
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
	if vs.caller.kind == .Mod {
		testing.expect(t, "queued_answers" not_in views, "a mod's stream never holds the user's drafted answers", loc = loc)
	} else {
		answers := strings.builder_make(context.temp_allocator)
		ui_queued_answers(&answers, &state, !vs.web && !vs.hub)
		testing.expect_value(t, views["queued_answers"], strings.to_string(answers), loc = loc)
	}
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
	testing.expectf(t, len(bundled) == 2 && bundled[0].(json.String) == "library" && bundled[1].(json.String) == "queued_answers", "view.full names the bundled_only selectors: %v", bundled)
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
		paths, bundle, library, local_window: bool,
		platform: string,
	}
	cases := []Case{
		{false, false, `{"type":"view.subscribe","platform":"macos"}`, true, true, true, true, "macos"},
		{true, false, `{"type":"view.subscribe","platform":"macos"}`, false, false, true, false, "web"},
		{false, true, `{"type":"view.subscribe","platform":"linux"}`, false, false, true, false, "linux"},
		{false, true, `{"type":"view.subscribe","platform":"macos"}`, false, false, true, false, "macos"},
		{false, false, `{"type":"view.subscribe","platform":"macos","trust":"mod"}`, true, false, false, true, "macos"},
		{true, false, `{"type":"view.subscribe","trust":"mod"}`, false, false, false, false, "web"},
		{false, true, `{"type":"view.subscribe","platform":"macos","trust":"mod"}`, false, false, false, false, "macos"},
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
		testing.expectf(t, ("queued_answers" in views) == c.library, "%v: the drafted answers (bundled_only)", c)
		testing.expectf(t, strings.contains(views["client"], fmt.tprintf(`"local_window":%t`, c.local_window)), "%v: %s", c, views["client"])
		testing.expectf(t, view_stream.caller.kind == (c.library ? .UI : .Mod), "%v: the stream's caller", c)
		vst_twin(t, views)
	}
	l.web, l.hub = false, false
	// the rule itself: a mod never reads a bundled_only selector; the user does; unknown: nobody
	testing.expect(t, !ui_view_selector_for("library", {kind = .Mod}) && ui_view_selector_for("library", {kind = .UI}))
	testing.expect(t, ui_view_selector_for("jobs", {kind = .Mod}) && !ui_view_selector_for("nope", {kind = .UI}))
	testing.expect(t, !ui_view_selector_for("queued_answers", {kind = .Mod}) && ui_view_selector_for("queued_answers", {kind = .UI}))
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

// A view.subscribe-only link (no state.subscribe): what moved without a command or a version bump
// (window_state_changed, as a worker's result or a notification does) goes out as a view.delta at
// the next flush, and its queued commands' delivered replies are freed (link_free_replies).
@(test)
view_stream_without_state_subscribe :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !vst_begin(t) do return
	defer vst_finish(t)
	views := make(map[string]string, context.temp_allocator)
	l := window_link_for_test()
	vst_send(`{"type":"view.subscribe"}`)
	vst_apply(&views, vst_frames[0])
	testing.expect(t, !l.subscribed, "no state stream")

	// queued commands: each replied, then freed at the next flush
	for by, i in ([]Sort_By{.Name, .Created, .Recent}) do vst_send(window_msg_command(Set_Sort{section = .Projects, by = by}, fmt.tprintf("q%d", i)))
	inbox_drain()
	window_link_flush()
	testing.expect_value(t, len(l.replies), 0)

	// settled: nothing more to send
	vst_clear()
	window_link_flush()
	testing.expectf(t, len(vst_frames) == 0, "settled: %v", vst_types())
	// a change with no version bump, told through window_state_changed
	vst_clear()
	version := state.version
	// (the left column: none of the control plane's keys)
	state.layout.left_open = !state.layout.left_open
	window_state_changed()
	testing.expect_value(t, state.version, version)
	window_link_flush()
	d := vst_index("view.delta")
	if !testing.expectf(t, d >= 0, "a delta for what moved: %v", vst_types()) do return
	moved := vst_apply(&views, vst_frames[d])
	testing.expectf(t, strings.contains(views["desk"], fmt.tprintf(`"left_open":%t`, state.layout.left_open)), "the desk moved: %v", moved)
	vst_twin(t, views)
	// told once: the next flush sends nothing
	vst_clear()
	window_link_flush()
	testing.expectf(t, len(vst_frames) == 0, "nothing moved since: %v", vst_types())
}

// The window's bundle is always what mods_ui_bundle_json gives after a mod command, also when no
// record's approved hash or drift moved: a folder edited before the subscribe and restored before
// a check, and a reload that parks a candidate (Strict) or keeps the last good after a load error
// (the syntax check needs the mod host binary: a manifest that does not parse here). A check that changes nothing sends no second bundle.
@(test)
view_stream_mods_bundle_follows_checks_and_reloads :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := tk_dir(t, "vs-mods2")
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
	dir := fmt.tprintf("%s/mods/vsmod", data)
	os.make_directory_all(fmt.tprintf("%s/ui", dir))
	manifest := fmt.tprintf("%s/%s", dir, MOD_MANIFEST_FILE)
	testing.expect(t, tk_write(manifest, "id = \"vsmod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"))
	entry := fmt.tprintf("%s/%s", dir, MOD_ENTRY_FILE)
	testing.expect(t, tk_write(entry, "deck.log('hi')\n"))
	panel_path := fmt.tprintf("%s/ui/panel.lua", dir)
	testing.expect(t, tk_write(panel_path, PANEL))
	mod_host_on_startup()
	testing.expect(t, run_command(Mod_Approve{id = "vsmod"}, {kind = .UI}).ok)
	r := mod_host.mods["vsmod"]
	if !testing.expect(t, r != nil && r.has_approved, "approved") do return

	held: string // the client's bundle: the last one sent
	bundles := 0
	step :: proc(t: ^testing.T, held: ^string, bundles: ^int, cmd: Command, what: string, loc := #caller_location) {
		vst_clear()
		vst_send(window_msg_command(cmd, "m", now = true))
		for f in vst_frames do if json_path(f, "type") == "mods.ui_bundle" {
			held^ = strings.clone(f, context.temp_allocator)
			bundles^ += 1
		}
		testing.expectf(t, held^ == mods_ui_bundle_json(), "%s: the window holds %s, the mods give %s", what, held^, mods_ui_bundle_json(), loc = loc)
	}
	// edited before the subscribe: the first bundle leaves it out
	testing.expect(t, tk_write(panel_path, `return nil`))
	vst_send(`{"type":"view.subscribe"}`)
	for f in vst_frames do if json_path(f, "type") == "mods.ui_bundle" do held, bundles = strings.clone(f, context.temp_allocator), 1
	testing.expectf(t, bundles == 1 && json_path(held, "mods.#") == "0", "edited on disk: left out (%s)", held)
	// restored, then a check that finds no drift: the approved bytes go
	testing.expect(t, tk_write(panel_path, PANEL))
	step(t, &held, &bundles, Mod_Check{}, "restored")
	testing.expect_value(t, json_path(held, "mods.0.files.0.source"), PANEL)
	testing.expect_value(t, bundles, 2)
	// nothing moved: no second bundle
	step(t, &held, &bundles, Mod_Check{}, "unchanged")
	testing.expect_value(t, bundles, 2)
	// a new version reloaded under Strict: parked as a candidate, the approved one unchanged
	approved := strings.clone(r.approved.hash, context.temp_allocator)
	testing.expect(t, tk_write(entry, "deck.log('v2')\n"))
	step(t, &held, &bundles, Mod_Reload{id = "vsmod"}, "candidate")
	testing.expectf(t, r.has_candidate && r.approved.hash == approved, "Strict parks it: candidate %v", r.has_candidate)
	testing.expect_value(t, json_path(held, "mods.#"), "0")
	// back, then a manifest that does not parse reloaded: the last good kept, the error recorded
	testing.expect(t, tk_write(entry, "deck.log('hi')\n"))
	step(t, &held, &bundles, Mod_Reload{id = "vsmod"}, "back")
	testing.expect_value(t, json_path(held, "mods.0.hash"), approved)
	testing.expect(t, tk_write(manifest, "not valid toml"))
	step(t, &held, &bundles, Mod_Reload{id = "vsmod"}, "load error")
	testing.expectf(t, r.disk_error != "" && r.approved.hash == approved, "the error recorded: %q", r.disk_error)
	testing.expect_value(t, json_path(held, "mods.#"), "0")
}

// Runs the core (its inbox, scans, slices and flushes) until ready says so, applying every
// view.delta to views as a client does.
@(private = "file")
vst_until :: proc(t: ^testing.T, views: ^map[string]string, what: string, ready: proc(files: string) -> bool, loc := #caller_location) -> bool {
	for _ in 0 ..< 1000 {
		changes_tick()
		inbox_drain()
		view_stream_tick()
		window_link_flush()
		for f in vst_frames do if json_path(f, "type") == "view.delta" do vst_apply(views, f)
		vst_clear()
		if ready(views["files"]) do return true
		time.sleep(5 * time.Millisecond)
	}
	return testing.expectf(t, false, "%s: %s", what, views["files"], loc = loc)
}

// A command as the link's client sends it: its result, after the view.delta of what it moved
// (moved: there must be one, and it carries the files selector).
@(private = "file")
vst_command :: proc(t: ^testing.T, views: ^map[string]string, command: string, moved := true, loc := #caller_location) -> (error: string) {
	vst_clear()
	vst_send(fmt.tprintf(`{{"v":1,"type":"command","id":"vc","now":true,"command":%s}}`, command))
	d, r := vst_index("view.delta"), vst_index("result")
	if !testing.expectf(t, r >= 0, "%s: no result: %v", command, vst_types(), loc = loc) do return "no result"
	error = json_path(vst_frames[r], "result.ok") == "true" ? "" : json_path(vst_frames[r], "result.error")
	files := false
	if d >= 0 do for name in vst_apply(views, vst_frames[d]) do files ||= name == "files"
	if moved do testing.expectf(t, error == "" && files && d < r, "%s: the files delta before the result: %v %s", command, vst_types(), error, loc = loc)
	return
}

@(private = "file")
vst_viewer :: proc(web: bool) {
	if web do viewport_test_device("A")
	state.layout.left_tab = .Files
}

// changes_select over the wire, for the window and a browser: the selection is in the view.delta
// before its result, the diff follows once read and again after the file moved, a refusal leaves
// the selection, and a browser's stream never holds the checkout's path or a credential's name.
@(test)
view_stream_changes_select :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	for web in ([]bool{false, true}) {
		root := fs_real(tk_dir(t, web ? "vs-changes-web" : "vs-changes"))
		assert(rd_git(root, "init", "-q"))
		assert(tk_write(fmt.tprintf("%s/new.txt", root), "first line\n") && tk_write(fmt.tprintf("%s/private.pem", root), "key\n"))
		if !vst_begin(t) do return
		defer vst_finish(t)
		tk_shell_session(root)
		vst_viewer(web)
		views := make(map[string]string, context.temp_allocator)
		vst_send(`{"type":"view.subscribe"}`)
		vst_apply(&views, vst_frames[vst_index("view.full")])
		testing.expect_value(t, vst_command(t, &views, `{"type":"changes_open"}`, moved = false), "")
		if !vst_until(t, &views, "the change is listed", proc(files: string) -> bool {return strings.contains(files, `"path":"new.txt"`)}) do return
		tab := json_path(views["files"], "changes.selected")
		testing.expect(t, !strings.contains(views["files"], `"diff"`), "nothing selected yet")

		pick :: proc(tab, path: string, status := "untracked") -> string {
			return fmt.tprintf(`{{"type":"changes_select","tab_id":%s,"path":%q,"scope":"uncommitted","status":%q}}`, tab, path, status)
		}
		vst_command(t, &views, pick(tab, "new.txt"))
		testing.expect(t, strings.contains(views["files"], `"selected":true`), views["files"])
		if !vst_until(t, &views, "the diff streams", proc(files: string) -> bool {return strings.contains(files, "+first line")}) do return
		vst_twin(t, views)

		// refused: not listed, another tab, no such status, and for a browser the credential
		for bad in ([]string{
			pick(tab, "gone.txt"), pick("11", "new.txt"), pick(tab, "new.txt", "X"),
		}) {
			testing.expectf(t, vst_command(t, &views, bad, moved = false) != "", "refused: %s", bad)
		}
		if web {
			testing.expect(t, vst_command(t, &views, pick(tab, "private.pem"), moved = false) != "", "a browser never selects a credential")
			testing.expect(t, !strings.contains(views["files"], root) && !strings.contains(views["files"], "private.pem"), views["files"])
		}
		testing.expect(t, strings.contains(views["files"], "+first line"), "a refusal leaves the selection")

		// the file moved: its diff is read again, still selected
		assert(tk_write(fmt.tprintf("%s/new.txt", root), "second line\n"))
		r := changes_repo(root)
		r.stale, r.now = true, true
		if !vst_until(t, &views, "the new diff", proc(files: string) -> bool {return strings.contains(files, "+second line")}) do return
		if !web { 	// the window may select a credential's row: listed, its content never read
			vst_command(t, &views, pick(tab, "private.pem"))
			for _ in 0 ..< 20 {
				inbox_drain()
				window_link_flush()
				time.sleep(5 * time.Millisecond)
			}
			for f in vst_frames do testing.expect(t, !strings.contains(f, "+key"), "a credential's content never streams")
		}
	}
}

// The explorer's page, its filter and the project search over the wire, for the window and a
// browser: each moves files before its result (or as its slices run), a changed filter shows its
// first page, a bad page is refused. A browser names files by the handles its view gave it.
@(test)
view_stream_explorer_controls :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	defer files_test_cleanup()
	for web in ([]bool{false, true}) {
		root := fs_real(tk_dir(t, web ? "vs-explorer-web" : "vs-explorer"))
		for i in 0 ..< 2 * UI_VIEW_EXPLORER_PAGE_MAX do assert(tk_write(fmt.tprintf("%s/row-%03d.txt", root, i), i == 7 ? "one\nneedle here" : "x"))
		assert(tk_write(fmt.tprintf("%s/adir/inner.txt", root)))
		if !vst_begin(t) do return
		defer vst_finish(t)
		tk_shell_session(root)
		vst_viewer(web)
		views := make(map[string]string, context.temp_allocator)
		vst_send(`{"type":"view.subscribe"}`)
		vst_apply(&views, vst_frames[vst_index("view.full")])
		if !vst_until(t, &views, "three pages", proc(files: string) -> bool {return json_path(files, "pages") == "3"}) do return
		testing.expect_value(t, json_path(views["files"], "page"), "0")
		first := json_path(views["files"], "visible.0.path")

		vst_command(t, &views, `{"type":"explorer_page","page":1}`)
		testing.expect_value(t, json_path(views["files"], "page"), "1")
		testing.expect(t, json_path(views["files"], "visible.0.path") != first, "other rows")
		for bad in ([]string{`{"type":"explorer_page","page":-1}`, `{"type":"explorer_page","page":1000000}`, `{"type":"explorer_page"}`}) {
			testing.expectf(t, vst_command(t, &views, bad, moved = false) != "", "refused: %s", bad)
		}
		testing.expect_value(t, json_path(views["files"], "page"), "1")

		// a folder by the path its view shows: a browser's is a handle
		dir := web ? fmt.tprintf("%s/adir", ui_web_root_id(root)) : fmt.tprintf("%s/adir", root)
		testing.expect_value(t, vst_command(t, &views, fmt.tprintf(`{{"type":"files_expand","path":%q,"expanded":true}}`, dir), moved = false), "")
		testing.expect_value(t, vst_command(t, &views, `{"type":"explorer_page","page":0}`, moved = false), "")
		if !vst_until(t, &views, "the folder opens", proc(files: string) -> bool {return strings.contains(files, "adir/inner.txt")}) do return
		if web {
			stale := fmt.tprintf(`{{"type":"files_expand","path":"@%s/adir","expanded":false}}`, strings.repeat("0", 32, context.temp_allocator))
			testing.expect(t, vst_command(t, &views, stale, moved = false) != "", "another checkout's handle is refused")
		}

		// the filter: its ranking goes on in the stream, from the first page
		testing.expect_value(t, vst_command(t, &views, `{"type":"explorer_page","page":1}`, moved = false), "")
		testing.expect_value(t, vst_command(t, &views, `{"type":"set_files_filter","text":"row-399"}`, moved = false), "")
		ranked := proc(files: string) -> bool {return json_path(files, "page") == "0" && json_path(files, "visible.#") == "1" && strings.contains(files, "row-399.txt")}
		if !vst_until(t, &views, "the filter ranks", ranked) do return
		testing.expect_value(t, vst_command(t, &views, `{"type":"set_files_filter","text":""}`, moved = false), "")
		if !vst_until(t, &views, "the tree again, from its first page", proc(files: string) -> bool {return json_path(files, "pages") == "3" && json_path(files, "page") == "0"}) do return

		// the project search: a browser's shows while its search has the focus
		SEARCH :: `{"type":"search_project","text":"needle"}`
		if web {
			testing.expect(t, vst_command(t, &views, SEARCH, moved = false) != "", "a browser opens project search first")
			testing.expect_value(t, vst_command(t, &views, `{"type":"set_focus","widget":"project_search"}`, moved = false), "")
		}
		testing.expect_value(t, vst_command(t, &views, SEARCH, moved = false), "")
		if !vst_until(t, &views, "the hit streams", proc(files: string) -> bool {return strings.contains(files, "needle here")}) do return
		testing.expect_value(t, json_path(views["files"], "search_results.#"), "1")
		testing.expect_value(t, json_path(views["files"], "search_results.0.line"), "2")
		testing.expect(t, !web || !strings.contains(views["files"], root), "no host path for a browser")
		vst_twin(t, views)
		vst_command(t, &views, `{"type":"search_project","text":""}`)
		testing.expect_value(t, json_path(views["files"], "search_results.#"), "0")
	}
}

// The viewer's commands are its own user's: every other caller is refused, whatever its link.
@(test)
view_stream_controls_are_the_viewers :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	if !vst_begin(t) do return
	defer vst_finish(t)
	for cmd in ([]Command{Changes_Select{tab_id = 11, path = "a", scope = "uncommitted", status = "M"}, Explorer_Page{page = 1}, Search_Project{text = "x"}}) {
		for c in ([]Caller{{kind = .Script}, {kind = .Control}, {kind = .Panel, tab_id = 11}, {kind = .Mod, mod_id = "m", mod_caps = MOD_CAPS_ALL}, {kind = .UI, hub = true}}) {
			testing.expectf(t, !caller_may(c, cmd), "%v may not run %v", c.kind, cmd)
		}
		testing.expect(t, caller_may({kind = .UI}, cmd) && caller_may({kind = .UI, web = true}, cmd), "the window and a browser may")
	}
	// another device's (one that went): refused where it applies
	testing.expect(t, !run_command(Explorer_Page{page = 1}, {kind = .UI, web = true, web_device = 99}).ok)
	testing.expect_value(t, viewer.explorer_page, 0)
}

// A stream asked for as a mod's after the user selected a change and searched the project (both
// outlive a subscribe): neither its full nor a later delta holds the selection, the diff or a hit,
// and the user's next stream has them again.
@(test)
view_stream_mod_never_gets_the_users_diff_or_search :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	defer files_test_cleanup()
	for web in ([]bool{false, true}) {
		root := fs_real(tk_dir(t, web ? "vs-mod-diff-web" : "vs-mod-diff"))
		assert(rd_git(root, "init", "-q"))
		assert(tk_write(fmt.tprintf("%s/new.txt", root), "vst-needle one\n"))
		if !vst_begin(t) do return
		defer vst_finish(t)
		tk_shell_session(root)
		vst_viewer(web)
		views := make(map[string]string, context.temp_allocator)
		subscribe :: proc(views: ^map[string]string, msg: string) {
			vst_clear()
			clear(views)
			vst_send(msg)
			vst_apply(views, vst_frames[vst_index("view.full")])
		}
		held :: proc(files: string) -> bool {
			return strings.contains(files, "+vst-needle one") && json_path(files, "search_results.#") == "1"
		}
		subscribe(&views, `{"type":"view.subscribe"}`)
		testing.expect_value(t, vst_command(t, &views, `{"type":"changes_open"}`, moved = false), "")
		if !vst_until(t, &views, "the change is listed", proc(files: string) -> bool {return strings.contains(files, `"path":"new.txt"`)}) do return
		vst_command(t, &views, fmt.tprintf(`{{"type":"changes_select","tab_id":%s,"path":"new.txt","scope":"uncommitted","status":"untracked"}}`, json_path(views["files"], "changes.selected")))
		testing.expect_value(t, vst_command(t, &views, `{"type":"set_focus","widget":"project_search"}`, moved = false), "")
		testing.expect_value(t, vst_command(t, &views, `{"type":"search_project","text":"vst-needle"}`, moved = false), "")
		if !vst_until(t, &views, "the diff and the hit stream", held) do return

		withheld :: proc(t: ^testing.T, files, what: string) {
			testing.expect_value(t, json_path(files, "search_results.#"), "0")
			testing.expectf(t, strings.contains(files, `"path":"new.txt"`), "%s: the change is still listed", what)
			for x in ([]string{"vst-needle", `"diff"`, `"diff_gen"`, `"diff_loading"`, `"selected":true`}) {
				testing.expectf(t, !strings.contains(files, x), "%s: a mod's stream holds %s: %s", what, x, files)
			}
		}
		subscribe(&views, `{"type":"view.subscribe","trust":"mod"}`)
		withheld(t, views["files"], "view.full")
		vst_twin(t, views)
		// the user goes on: searched again, the file's diff read again
		assert(tk_write(fmt.tprintf("%s/new.txt", root), "vst-needle one\nvst-needle two\n"))
		r := changes_repo(root)
		r.stale, r.now = true, true
		testing.expect_value(t, vst_command(t, &views, `{"type":"search_project","text":"vst-needle o"}`, moved = false), "")
		moved := proc(files: string) -> bool {
			return strings.contains(files, `"additions":2`) && strings.contains(viewer.changes.diff, "+vst-needle two") && len(viewer.search.hits) == 1
		}
		if !vst_until(t, &views, "the scan's new line count", moved) do return
		withheld(t, views["files"], "view.delta")

		subscribe(&views, `{"type":"view.subscribe"}`)
		testing.expectf(t, held(views["files"]), "the user's own stream again: %s", views["files"])
	}
}

// A browser's handle is resolved or refused, never read as a relative path: not by a command that
// takes none, not beside one it takes, not nested. The decoys are real files, so a fall-through
// would succeed. Text that looks like a handle is text.
@(test)
view_stream_handles_never_relative :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	defer files_test_cleanup()
	root := fs_real(tk_dir(t, "vs-handles"))
	FORGED :: "@0123456789abcdef0123456789abcdef"
	own := ui_web_root_id(root)
	for h in ([]string{FORGED, own}) do assert(tk_write(fmt.tprintf("%s/%s/file", root, h)))
	assert(tk_write(fmt.tprintf("%s/file", root)))
	if !vst_begin(t) do return
	defer vst_finish(t)
	tk_shell_session(root)
	vst_viewer(web = true)
	views := make(map[string]string, context.temp_allocator)
	vst_send(`{"type":"view.subscribe"}`)
	vst_apply(&views, vst_frames[vst_index("view.full")])
	testing.expect_value(t, vst_command(t, &views, `{"type":"files_reveal","path":"file"}`, moved = false), "") // it runs for a browser
	for h in ([]string{FORGED, own}) {
		for c in ([]string{
			fmt.tprintf(`{{"type":"files_reveal","path":"%s/file"}}`, h),
			fmt.tprintf(`{{"type":"files_reveal","path":"%s"}}`, h),
			fmt.tprintf(`{{"type":"list_dir","path":"%s"}}`, h),
			fmt.tprintf(`{{"type":"find_files","root":"%s","query":"file"}}`, h),
			fmt.tprintf(`{{"type":"files_expand","path":"%s/file","cwd":"%s","expanded":true}}`, own, h),
		}) {
			why := vst_command(t, &views, c, moved = false)
			testing.expectf(t, strings.contains(why, "takes no file handle"), "%s: %q", c, why)
		}
	}
	testing.expect_value(t, vst_command(t, &views, fmt.tprintf(`{{"type":"set_files_filter","text":"%s/file"}}`, FORGED), moved = false), "")
	testing.expect_value(t, state.files.filter, FORGED + "/file")

	obj :: proc(text: string) -> json.Value {
		v, err := json.parse_string(text, .JSON, true, context.temp_allocator)
		assert(err == nil)
		return v
	}
	for x in ([]string{`{"path":"H"}`, `{"cwds":["/a","H/b"]}`, `{"resources":[{"source_path":"H/b"}]}`, `{"project_cwd":"H"}`}) {
		s, _ := strings.replace_all(x, "H", FORGED, context.temp_allocator)
		testing.expectf(t, ui_web_names_handle(obj(s)), "a handle: %s", s)
	}
	for x in ([]string{`{"text":"H"}`, `{"path":"Hx"}`, `{"path":"./H"}`, `{"path":"@0123/file"}`, `{"path":"/a/H"}`, `{}`}) {
		s, _ := strings.replace_all(x, "H", FORGED, context.temp_allocator)
		testing.expectf(t, !ui_web_names_handle(obj(s)), "no handle: %s", s)
	}
}
