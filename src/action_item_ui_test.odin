package main

// Action items UI (ui_action_item.odin): sidebar ordering/folding/clipping, inert Markdown context,
// keyboard/IME/byte-cap contracts, submission & draft state machine against a reference twin,
// revision/replica resync, multiline wrap/stress bounds, and Clay caret-line oracle.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core:time"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
ai_ui_stub_ok: bool
@(private = "file")
ai_ui_stub_req: u64
@(private = "file")
ai_ui_stub_body: string

@(private = "file")
ai_ui_bridge_stub :: proc(tab_id, request_id: u64, body: string) -> bool {
	ai_ui_stub_req = request_id
	delete(ai_ui_stub_body, runtime.heap_allocator())
	ai_ui_stub_body = strings.clone(body, runtime.heap_allocator())
	return ai_ui_stub_ok
}

@(private = "file")
ai_ui_free_sessions :: proc(s: ^core.State) {
	heap := runtime.heap_allocator()
	for &os_s in s.open_sessions {
		delete(os_s.pi_session_id, heap)
		delete(os_s.cwd, heap)
		for &tb in os_s.tabs {
			delete(tb.title, heap)
			core.tab_clear_panels(&tb); delete(tb.panels)
			core.tab_clear_action_items(&tb); delete(tb.action_items)
		}
		delete(os_s.tabs); delete(os_s.panes); delete(os_s.nodes)
	}
	delete(s.open_sessions)
	s.open_sessions = nil
}

@(private = "file")
ai_ui_clear_state :: proc(free_sessions := true) {
	heap := runtime.heap_allocator()
	context.allocator = heap
	if action_item_open() do action_item_close(save_draft = false)
	for d in action_item_ui.drafts {
		delete(d.item_id, heap)
		delete(d.text, heap)
	}
	clear(&action_item_ui.drafts)
	action_item_ui.pending_req = 0
	action_item_ui.pending_tab_id = 0
	action_item_ui.done_ready = false
	action_item_ui.submitting = false
	delete(action_item_ui.pending_item_id, heap); action_item_ui.pending_item_id = ""
	delete(action_item_ui.done_err, heap); action_item_ui.done_err = ""
	delete(action_item_ui.prev_focus, heap); action_item_ui.prev_focus = ""
	delete(action_item_ui.err, heap); action_item_ui.err = ""
	delete(ai_ui_stub_body, heap); ai_ui_stub_body = ""
	ai_ui_stub_req = 0
	toast = {}
	core.inbox_drain()
	if free_sessions do ai_ui_free_sessions(state)
	state^ = core.State{
		layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, right_open = true},
	}
	menu = {}
	ui_hover = nil
	if clay.GetCurrentContext() != nil {
		if sc := clay.GetScrollContainerData(clay.ID("act_body")); sc.found && sc.scrollPosition != nil do sc.scrollPosition^ = {}
	}
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}}
}

@(private = "file")
Ai_Ui_Saved :: struct {
	state:      core.State,
	has_bridge: bool,
	bridge:     type_of(core.action_item_bridge_send),
}

@(private = "file")
ai_ui_setup :: proc(t: ^testing.T, with_stub := false) -> runtime.Allocator {
	testing.cleanup(t, proc(_: rawptr) { free_all(context.temp_allocator) }, nil)
	saved := new(Ai_Ui_Saved, runtime.heap_allocator())
	saved.state = state^
	saved.has_bridge = with_stub
	if with_stub {
		saved.bridge = core.action_item_bridge_send
		core.action_item_bridge_send = ai_ui_bridge_stub
	}
	ai_ui_clear_state(free_sessions = false)
	testing.cleanup(t, proc(p: rawptr) {
		saved := (^Ai_Ui_Saved)(p)
		if saved.has_bridge do core.action_item_bridge_send = saved.bridge
		ai_ui_clear_state(free_sessions = true)
		state^ = saved.state
		free(saved, runtime.heap_allocator())
	}, saved)
	return runtime.heap_allocator()
}

@(private = "file")
ai_ui_make_session :: proc(sid, tid: u64) -> ^core.Tab {
	s := core.Open_Session{id = sid, agent = .Pi, pi_session_id = strings.clone(fmt.tprintf("pi-ai-%d", sid)), cwd = strings.clone("/tmp/ai-ui-test"), active_tab = tid}
	append(&s.tabs, core.Tab{id = tid, kind = core.Pi_Tab{}, title = strings.clone("pi"), status = .Running, agent = .Idle})
	append(&state.open_sessions, s)
	state.current_session = sid
	return &state.open_sessions[len(state.open_sessions) - 1].tabs[0]
}

@(private = "file")
ai_ui_texts :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> [dynamic]string {
	out := make([dynamic]string, 0, 64, context.temp_allocator)
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType == .Text do append(&out, string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length]))
	}
	return out
}

@(private = "file")
ai_ui_has_text :: proc(texts: []string, needle: string) -> bool {
	for s in texts do if strings.contains(s, needle) do return true
	return false
}

// Read-only structural invariant over Action_Item_UI state.
@(private = "file")
ai_ui_state_check :: proc(t: ^testing.T, loc := #caller_location) {
	u := &action_item_ui
	if u.open do testing.expect(t, u.tab_id != 0 && u.item_id != "", "open overlay has tab & item", loc = loc)
	if u.submitting do testing.expect(t, u.pending_req != 0 && u.pending_item_id != "", "submitting has pending_req", loc = loc)
	testing.expect(t, len(u.field.buf) <= core.ACTION_ITEM_ANSWER_TEXT_MAX, "field within max bytes", loc = loc)
	testing.expect(t, utf8.valid_string(tf_text(&u.field)), "field valid UTF-8", loc = loc)
	testing.expect(t, len(u.drafts) <= core.ACTION_ITEMS_MAX * 2, "drafts bounded", loc = loc)
}

@(private = "file")
ai_ui_card_bounds_check :: proc(t: ^testing.T, vp: [2]f32, cmds: clay.ClayArray(clay.RenderCommand), want: string, loc := #caller_location) -> bool {
	box := clay.GetElementData(clay.ID("act_box")).boundingBox
	body := clay.GetElementData(clay.ID("act_body")).boundingBox
	foot := clay.GetElementData(clay.ID("act_foot")).boundingBox
	ctx := clay.GetElementData(clay.ID("act_context")).boundingBox
	bx0, bx1 := box.x, box.x + box.width
	inside :: proc(b: clay.BoundingBox, x0, x1: f32) -> bool { return b.x >= x0 - 0.5 && b.x + b.width <= x1 + 0.5 }
	seen := false
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.zIndex < Z_MODAL || c.commandType != .Text do continue
		b := c.boundingBox
		s := string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length])
		testing.expectf(t, inside(b, bx0, bx1), "%v: %q outside act_box", vp, s, loc = loc)
		if b.y >= body.y - 0.5 && b.y + b.height <= foot.y + 0.5 {
			testing.expectf(t, inside(b, body.x, body.x + body.width), "%v: %q outside act_body", vp, s, loc = loc)
			if want != "" && strings.contains(s, want) do seen = true
		}
		if b.y >= max(ctx.y, body.y) && b.y + b.height <= min(ctx.y + ctx.height, foot.y) {
			testing.expectf(t, inside(b, ctx.x + px(SP_2), ctx.x + ctx.width - px(SP_2)), "%v: %q outside act_context", vp, s, loc = loc)
		}
	}
	return seen
}

// 1. Sidebar ordering/clipping/folding/no-default_plan, overlay draw order & attribution,
//    hostile Markdown inertness (zero hidden runes, zero clickable hits), and remote-session refusal.
@(test)
action_item_sidebar_and_overlay_contract :: proc(t: ^testing.T) {
	context.allocator = ai_ui_setup(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	_ = ai_ui_make_session(1, 101)
	bridge := core.Caller{kind = .Panel, tab_id = 101}
	hostile_md := strings.join({
		"# Review details", "",
		"See [open secret](file:///etc/passwd) and ![tracker](https://evil.example/pixel.png).", "",
		"Inline raw HTML: <script>alert(1)</script><b>raw</b>", "",
		"Entity hidden chars: safe&#x202E;text&zwj;here&shy;end", "",
		"<iframe src=\"https://evil.example/embed\"></iframe>",
	}, "\n", context.temp_allocator)
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 101,
		items  = []core.Action_Item_In{
			{id = "ai-1", title = "Already queued item", mode = .Open, default_plan = "HIDDEN_PLAN_ONE", status = .Answered_Pending, answer_text = "queued"},
			{id = "ai-2", title = "A very long open action item title that definitely overflows the right sidebar column width and must be clipped", body = hostile_md, mode = .Open, default_plan = "Staging only", status = .Open},
		},
	}, bridge).ok)

	// Sidebar contract
	cmds := ui_layout(1400, 860)
	texts := ai_ui_texts(cmds)
	testing.expect(t, ai_ui_has_text(texts[:], "Action items · 1") && ai_ui_has_text(texts[:], "…"), "count & ellipsis")
	testing.expect(t, !ai_ui_has_text(texts[:], "HIDDEN_PLAN_ONE") && !ai_ui_has_text(texts[:], "Staging only"), "default_plan hidden in sidebar")
	d0, d1, dh := clay.GetElementData(clay.ID("actitem", 0)), clay.GetElementData(clay.ID("actitem", 1)), clay.GetElementData(clay.ID("acthead"))
	testing.expect(t, d0.found && d1.found && dh.found, "sidebar elements laid out")
	clay.SetPointerState({d0.boundingBox.x + d0.boundingBox.width / 2, d0.boundingBox.y + d0.boundingBox.height / 2}, false)
	h0, ok0 := ui_hit().(Hit_Action_Item)
	clay.SetPointerState({d1.boundingBox.x + d1.boundingBox.width / 2, d1.boundingBox.y + d1.boundingBox.height / 2}, false)
	h1, ok1 := ui_hit().(Hit_Action_Item)
	clay.SetPointerState({dh.boundingBox.x + dh.boundingBox.width / 2, dh.boundingBox.y + dh.boundingBox.height / 2}, false)
	testing.expect(t, ok0 && h0.item_id == "ai-2" && ok1 && h1.item_id == "ai-1" && ui_hit() == Hit(Hit_Panel_Head(ACTION_ITEMS_FOLD_ID)), "open-first hit order & fold header")
	append(&state.layout.collapsed, strings.clone(ACTION_ITEMS_FOLD_ID))
	_ = ui_layout(1400, 860)
	testing.expect(t, !clay.GetElementData(clay.ID("actitem", 0)).found, "folded hides rows")
	clear(&state.layout.collapsed)

	// Hostile Markdown parsing & inertness
	blocks := ai_cached_md_blocks(hostile_md)
	jb := strings.builder_make(context.temp_allocator)
	for b in blocks { strings.write_string(&jb, b.text); strings.write_byte(&jb, '\n') }
	flat := strings.to_string(jb)
	testing.expect(t, len(blocks) >= 3 && strings.contains(flat, "open secret (file:///etc/passwd)") && strings.contains(flat, "[image: tracker]") && !strings.contains(flat, "pixel.png") && strings.contains(flat, "<script>alert(1)</script>") && strings.contains(flat, "<iframe") && strings.contains(flat, "safetext" + "hereend"), "inert markdown blocks")
	for r in flat do testing.expect(t, !core.rune_hidden(r), "no hidden/bidi rune survives")

	// Palette open, draw order above terminals, attribution, zero clickable hits in act_context
	testing.expect(t, action_ok("answer_action_item"))
	action_run("answer_action_item"); core.inbox_drain()
	testing.expect(t, action_item_open() && action_item_ui.item_id == "ai-2" && state.focus_widget == "action_item" && over_overlay(), "opened first open item")
	cmds = ui_layout(1280, 820)
	joined := strings.join(ai_ui_texts(cmds)[:], " ", context.temp_allocator)
	testing.expect(t, strings.contains(joined, "Agent's plan if you don't answer: Staging only") && strings.contains(joined, "From pi in pi"), "plan & attribution")
	act_idx, ov_idx := ui_overlay_start(cmds, "act_scrim"), frame_overlay_start(cmds)
	testing.expect(t, act_idx < cmds.length && ov_idx <= act_idx, "overlay draws above terminals")
	ctx_box := clay.GetElementData(clay.ID("act_context"))
	testing.expect(t, ctx_box.found, "act_context laid out")
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType != .Text do continue
		b := c.boundingBox
		cx, cy := b.x + b.width / 2, b.y + b.height / 2
		if cx >= ctx_box.boundingBox.x && cx <= ctx_box.boundingBox.x + ctx_box.boundingBox.width && cy >= ctx_box.boundingBox.y && cy <= ctx_box.boundingBox.y + ctx_box.boundingBox.height {
			clay.SetPointerState({cx, cy}, false)
			testing.expect(t, ui_hit() == nil, "context text never clickable")
		}
	}
	action_item_close(save_draft = false)
	// Remote machine session refused
	state.open_sessions[0].machine = 42
	testing.expect(t, action_item_active_tab() == nil && !action_item_open_for(101, "ai-2"), "remote session blocked")
	ai_ui_state_check(t)
}

// 2. Keyboard/mouse navigation, digit/field isolation, 12th-option wrap, Cmd+Q pass-through,
//    scrim click ignored, focus restore, 4096B + multi-byte IME cap, and held-answer footer copy.
@(test)
action_item_keyboard_input_and_ime_caps :: proc(t: ^testing.T) {
	context.allocator = ai_ui_setup(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	tab := ai_ui_make_session(2, 201)
	opts: [core.ACTION_ITEM_OPTIONS_MAX]core.Action_Item_Option_In
	for i in 0 ..< core.ACTION_ITEM_OPTIONS_MAX do opts[i] = {label = fmt.tprintf("Choice_%02d", i + 1)}
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 201,
		items  = []core.Action_Item_In{
			{id = "ai-held", rev = 1, title = "Held", mode = .Open, status = .Answered_Pending, answer_text = "held"},
			{id = "ai-1", rev = 1, title = "Pick", mode = .Multi, options = opts[:], allow_free_text = true, status = .Open},
		},
	}, {kind = .Panel, tab_id = 201}).ok)

	state.focus_widget = strings.clone("sidebar_filter")
	testing.expect(t, action_item_open_for(201, "ai-1"))
	core.inbox_drain()
	testing.expect(t, state.focus_widget == "action_item" && action_item_ui.focus == .Options, "modal took focus")

	send :: proc(e: sapp.Event) -> bool { ev := e; return action_item_event(&ev) }
	// UP wraps 0 -> 11 + Space toggles 12th option; digit 2 toggles option 1; scrim click ignored; Cmd+Q passes through
	testing.expect(t, send({type = .KEY_DOWN, key_code = .UP}) && action_item_ui.opt_cursor == 11, "UP wrap")
	testing.expect(t, send({type = .KEY_DOWN, key_code = .SPACE}) && action_item_ui.selected[11], "Space 12th")
	testing.expect(t, send({type = .KEY_DOWN, key_code = ._2}) && action_item_ui.selected[1], "digit 2")
	_ = ui_layout(1280, 820)
	clay.SetPointerState({4, 4}, false)
	_ = send({type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = 4, mouse_y = 4})
	testing.expect(t, action_item_open() && !send({type = .KEY_DOWN, key_code = .Q, modifiers = sapp.MODIFIER_SUPER}), "scrim ignored & Cmd+Q passes")

	// Tab to Field: typing '1' + Enter + 'x' writes field without touching option 0
	_ = send({type = .KEY_DOWN, key_code = .TAB})
	testing.expect_value(t, action_item_ui.focus, Action_Item_Focus.Field)
	_ = send({type = .KEY_DOWN, key_code = ._1}); _ = send({type = .CHAR, char_code = '1'})
	_ = send({type = .KEY_DOWN, key_code = .ENTER}); _ = send({type = .CHAR, char_code = 'x'})
	testing.expect(t, tf_text(&action_item_ui.field) == "1\nx" && !action_item_ui.selected[0] && action_item_ui.selected[1], "field digits isolated")

	// Field byte cap (4096B) + multi-byte IME commit at cap preserves UTF-8 & suffix
	ai_field_insert(&action_item_ui.field, strings.repeat("a", core.ACTION_ITEM_ANSWER_TEXT_MAX + 500, context.temp_allocator))
	testing.expect_value(t, len(action_item_ui.field.buf), core.ACTION_ITEM_ANSWER_TEXT_MAX)
	prefix := strings.repeat("a", core.ACTION_ITEM_ANSWER_TEXT_MAX - 9, context.temp_allocator)
	tf_set(&action_item_ui.field, strings.concatenate({prefix, "XYZ"}, context.temp_allocator))
	action_item_ui.field.cursor, action_item_ui.field.anchor = 0, 0
	ime_commit("日本語") // 9B into 6B room -> "日本", keeps "XYZ"
	after := tf_text(&action_item_ui.field)
	testing.expect(t, len(after) == core.ACTION_ITEM_ANSWER_TEXT_MAX && utf8.valid_string(after) && strings.has_prefix(after, "日本") && strings.has_suffix(after, "XYZ") && action_item_ui.field.cursor == len("日本"), "IME cap preserves UTF-8 & suffix")
	action_item_ui.field.cursor, action_item_ui.field.anchor = 0, 0
	ime_commit("漢")
	testing.expect_value(t, tf_text(&action_item_ui.field), after)

	// Held-answer footer copy when idle
	tab.agent = .Idle
	joined := strings.join(ai_ui_texts(ui_layout(1280, 820))[:], " ", context.temp_allocator)
	testing.expect(t, !strings.contains(joined, "or now if idle") && strings.contains(joined, "next run"), "held footer copy")

	// Esc saves draft and restores prev_focus ("sidebar_filter")
	tf_set(&action_item_ui.field, "draft text")
	_ = send({type = .KEY_DOWN, key_code = .ESCAPE}); core.inbox_drain()
	testing.expect(t, !action_item_open() && state.focus_widget == "sidebar_filter", "Esc restores focus")
	testing.expect(t, action_item_open_for(201, "ai-1") && action_item_ui.selected[11] && tf_text(&action_item_ui.field) == "draft text", "reopen restores draft")
	ai_ui_state_check(t)
}

// 3. Submission, async-tick, single-in-flight, pre-fill, gone-item, and draft-grace state machine
//    verified against a tiny reference twin + paired `sometimes` witnesses after every transition.
@(test)
action_item_state_machine_and_draft_lifecycle :: proc(t: ^testing.T) {
	context.allocator = ai_ui_setup(t, with_stub = true)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	tab := ai_ui_make_session(3, 301)
	bridge := core.Caller{kind = .Panel, tab_id = 301}
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 301,
		items  = []core.Action_Item_In{
			{id = "ai-1", rev = 1, title = "First", mode = .Open, status = .Open},
			{id = "ai-2", rev = 1, title = "Second", mode = .Open, status = .Open},
			{id = "ai-q", rev = 1, title = "Queued", mode = .Multi, options = {{label = "A"}, {label = "B"}, {label = "C"}}, allow_free_text = true, status = .Answered_Pending, answer_selected = {0, 2}, answer_text = "prior note"},
		},
	}, bridge).ok)

	Model :: struct { open, submitting: bool, item: string, has_pending: bool }
	m := Model{}
	check_twin :: proc(t: ^testing.T, m: Model, loc := #caller_location) {
		ai_ui_state_check(t, loc = loc)
		testing.expectf(t, action_item_open() == m.open && action_item_ui.submitting == m.submitting && (action_item_ui.pending_req != 0) == m.has_pending && (!m.open || action_item_ui.item_id == m.item), "twin mismatch: got open=%v sub=%v pend=%d item=%q; want %v", action_item_open(), action_item_ui.submitting, action_item_ui.pending_req, action_item_ui.item_id, m, loc = loc)
	}
	w_empty, w_sync_fail, w_async_fail, w_async_ok, w_esc_inflight, w_blocked_b, w_late_toast, w_prefill, w_gone, w_grace_kept, w_grace_exp, w_explicit_prune := 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0

	// Empty submit -> inline error, stays open
	testing.expect(t, action_item_open_for(301, "ai-1"))
	m = {open = true, item = "ai-1"}
	action_item_submit()
	if action_item_ui.err != "" do w_empty += 1
	check_twin(t, m)

	// Sync refusal -> stays open, retains text
	tf_set(&action_item_ui.field, "answer A")
	ai_ui_stub_ok = false
	ksub := sapp.Event{type = .KEY_DOWN, key_code = .ENTER, modifiers = sapp.MODIFIER_SUPER}
	_ = action_item_event(&ksub)
	if strings.contains(action_item_ui.err, "no bridge") && tf_text(&action_item_ui.field) == "answer A" do w_sync_fail += 1
	check_twin(t, m)

	// Async refusal -> deferred to tick, stays open, retains text
	ai_ui_stub_ok = true
	_ = action_item_event(&ksub)
	m.submitting, m.has_pending = true, true
	check_twin(t, m)
	action_item_on_event(core.Finished_Event{request_id = action_item_ui.pending_req, result = {ok = false, error = "bridge rejected"}})
	testing.expect(t, action_item_ui.submitting && action_item_ui.done_ready && action_item_tick(), "deferred failure tick")
	m.submitting, m.has_pending = false, false
	if action_item_ui.err == "bridge rejected" && tf_text(&action_item_ui.field) == "answer A" do w_async_fail += 1
	check_twin(t, m)

	// Esc while sending A -> open B -> B refused while A in flight -> A late failure surfaces toast & unblocks B
	_ = action_item_event(&ksub)
	req_a := action_item_ui.pending_req
	kesc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	_ = action_item_event(&kesc)
	m = {open = false, submitting = false, has_pending = true}
	if !action_item_open() && action_item_ui.pending_req == req_a do w_esc_inflight += 1
	check_twin(t, m)

	testing.expect(t, action_item_open_for(301, "ai-2"))
	m = {open = true, item = "ai-2", has_pending = true}
	tf_set(&action_item_ui.field, "answer B")
	testing.expect(t, ai_ui_has_text(ai_ui_texts(ui_layout(1280, 820))[:], ACTION_ITEM_PREV_PENDING_MSG), "footer notes in-flight submit")
	prev_req := ai_ui_stub_req
	action_item_submit()
	if action_item_ui.pending_req == req_a && ai_ui_stub_req == prev_req && action_item_ui.err == ACTION_ITEM_PREV_PENDING_MSG do w_blocked_b += 1
	check_twin(t, m)

	action_item_on_event(core.Finished_Event{request_id = req_a, result = {ok = false, error = "A failed on bridge"}})
	testing.expect(t, action_item_tick(), "late A failure tick")
	m.has_pending = false
	if toast.err && strings.contains(toast.text, "A failed on bridge") && action_item_ui.err == "" do w_late_toast += 1
	check_twin(t, m)

	// Async success on B closes overlay on tick & releases focus
	_ = action_item_event(&ksub)
	action_item_on_event(core.Finished_Event{request_id = action_item_ui.pending_req, result = {ok = true}})
	testing.expect(t, action_item_open() && action_item_tick(), "deferred success tick")
	core.inbox_drain()
	m = {}
	if !action_item_open() && state.focus_widget == "" do w_async_ok += 1
	check_twin(t, m)

	// Reopen Answered_Pending pre-fills multi selections + note; gone item refuses submit
	testing.expect(t, action_item_open_for(301, "ai-q"))
	if action_item_ui.selected[0] && !action_item_ui.selected[1] && action_item_ui.selected[2] && tf_text(&action_item_ui.field) == "prior note" do w_prefill += 1
	core.tab_clear_action_items(tab)
	_ = ui_layout(1200, 800)
	action_item_submit()
	if action_item_open() && strings.contains(action_item_ui.err, "no longer open") do w_gone += 1
	action_item_close(save_draft = false)

	// Draft grace lifecycle: transient empty kept -> expiry prunes -> explicit withdrawal prunes immediately
	t0 := time.now()
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 301, items = {{id = "ai-2", rev = 1, title = "Two", mode = .Open, status = .Open}, {id = "ai-3", rev = 1, title = "Three", mode = .Open, status = .Open}}}, bridge).ok)
	testing.expect(t, action_item_open_for(301, "ai-2"))
	tf_set(&action_item_ui.field, "survives reload")
	action_item_close(save_draft = true)
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 301, items = nil}, bridge).ok)
	ai_drafts_prune(t0); ai_drafts_prune(time.time_add(t0, ACTION_ITEM_DRAFT_GRACE - time.Second))
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 301, items = {{id = "ai-2", rev = 1, title = "Two", mode = .Open, status = .Open}}}, bridge).ok)
	if action_item_open_for(301, "ai-2") && tf_text(&action_item_ui.field) == "survives reload" do w_grace_kept += 1
	action_item_close(save_draft = true)
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 301, items = nil}, bridge).ok)
	ai_drafts_prune(t0); ai_drafts_prune(time.time_add(t0, ACTION_ITEM_DRAFT_GRACE + time.Second))
	if len(action_item_ui.drafts) == 0 do w_grace_exp += 1
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 301, items = {{id = "ai-2", rev = 1, title = "Two", mode = .Open, status = .Open}, {id = "ai-3", rev = 1, title = "Three", mode = .Open, status = .Open}}}, bridge).ok)
	testing.expect(t, action_item_open_for(301, "ai-2"))
	tf_set(&action_item_ui.field, "dropped")
	action_item_close(save_draft = true)
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 301, items = {{id = "ai-3", rev = 1, title = "Three", mode = .Open, status = .Open}}}, bridge).ok)
	ai_drafts_prune(t0)
	if len(action_item_ui.drafts) == 0 do w_explicit_prune += 1

	testing.expect(t, w_empty > 0 && w_sync_fail > 0 && w_async_fail > 0 && w_async_ok > 0 && w_esc_inflight > 0 && w_blocked_b > 0 && w_late_toast > 0 && w_prefill > 0 && w_gone > 0 && w_grace_kept > 0 && w_grace_exp > 0 && w_explicit_prune > 0, "all 12 sometimes witnesses reached")
}

// 4. Stale question resync (local rev bump + real client_attach window/core replica race):
//    stale ticks cleared, typed note kept, act_changed banner drawn, submit echoes new rev.
@(test)
action_item_revision_change_and_replica_resync :: proc(t: ^testing.T) {
	context.allocator = ai_ui_setup(t, with_stub = true)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return

	// Direct rev 1 -> rev 2 resync
	_ = ai_ui_make_session(6, 601)
	bridge := core.Caller{kind = .Panel, tab_id = 601}
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 601, items = {{id = "ai-1", rev = 1, title = "Choose DB", mode = .Single, options = {{label = "Postgres"}, {label = "SQLite"}}, allow_free_text = true, status = .Open}}}, bridge).ok)
	testing.expect(t, action_item_open_for(601, "ai-1"))
	k1 := sapp.Event{type = .KEY_DOWN, key_code = ._1}
	_ = action_item_event(&k1)
	tf_set(&action_item_ui.field, "prefer pg")
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 601, items = {{id = "ai-1", rev = 2, title = "Choose DB (updated)", mode = .Open, allow_free_text = true, status = .Open}}}, bridge).ok)
	cmds := ui_layout(1280, 820)
	testing.expect(t, !action_item_ui.selected[0] && tf_text(&action_item_ui.field) == "prefer pg" && action_item_ui.changed_notice && clay.GetElementData(clay.ID("act_changed")).found && ai_ui_has_text(ai_ui_texts(cmds)[:], "The agent changed this question"), "local rev bump resync")
	ai_ui_stub_ok = true
	action_item_submit()
	testing.expect(t, action_item_ui.submitting && strings.contains(ai_ui_stub_body, `"selected":[]`) && strings.contains(ai_ui_stub_body, `"rev":2`), "echoed rev 2 without stale ticks")
	action_item_on_event(core.Finished_Event{request_id = action_item_ui.pending_req, result = {ok = true}})
	_ = action_item_tick()
	core.inbox_drain()

	// Window/core replica race via client_attach
	ai_ui_free_sessions(state)
	tl_host_off()
	defer tl_host_on()
	saved_state, saved_client := state, client
	core.state = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, right_open = true}}
	client = {}
	client_attach()
	defer {
		if action_item_open() do action_item_close(save_draft = false)
		if client.attached do core.core_detach_window()
		core.replica_free(&client.replica, deferred_allocator(&client.deferred))
		deferred_release(&client.deferred); deferred_release(&client.deferred)
		for r in client.deferred.retired do delete(r)
		delete(client.results); delete(client.tab_facts_sent)
		client, state = saved_client, saved_state
		ai_ui_free_sessions(&core.state)
		core.state = core.State{}
	}
	if !testing.expect(t, client.attached, "attached via window link") do return
	s := core.Open_Session{id = 9, agent = .Pi, pi_session_id = strings.clone("pi-ai-9"), cwd = strings.clone("/tmp/ai-race"), active_tab = 901}
	append(&s.tabs, core.Tab{id = 901, kind = core.Pi_Tab{}, title = strings.clone("pi"), status = .Running, agent = .Idle})
	append(&core.state.open_sessions, s)
	core.state.current_session = 9
	b9 := core.Caller{kind = .Panel, tab_id = 901}
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 901, items = {{id = "ai-1", rev = 1, title = "Choose DB", mode = .Single, options = {{label = "Postgres"}, {label = "SQLite"}}, allow_free_text = true, status = .Open}}}, b9).ok)
	core.inbox_drain(); for core.window_link_pump() {}; client_drain()
	testing.expect(t, action_item_open_for(901, "ai-1"))
	_ = action_item_event(&k1); tf_set(&action_item_ui.field, "keep my note")
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 901, items = {{id = "ai-1", rev = 2, title = "Reordered", mode = .Single, options = {{label = "SQLite"}, {label = "Postgres"}}, allow_free_text = true, status = .Open}}}, b9).ok)
	_, _, wb := action_item_current()
	testing.expect(t, wb != nil && wb.rev == 1, "replica still at rev 1")
	action_item_submit()
	testing.expect(t, action_item_open() && strings.contains(action_item_ui.err, "The agent changed this question") && !action_item_ui.submitting && action_item_ui.pending_req == 0, "stale rev refused by core")
	for core.window_link_pump() {}; client_drain()
	cmds = ui_layout(1280, 820)
	testing.expect(t, action_item_ui.item_rev == 2 && !action_item_ui.selected[0] && tf_text(&action_item_ui.field) == "keep my note" && action_item_ui.changed_notice && clay.GetElementData(clay.ID("act_changed")).found && ai_ui_has_text(ai_ui_texts(cmds)[:], "The agent changed this question"), "replica resynced")
}

// 5. Multiline wrapping line counts, unbroken 120B title/ID close-button bounds, 8KB stress across
//    3 viewports (subsuming long-content footer checks), scroll-to-field triggers, and off-screen caret scroll.
@(test)
action_item_layout_wrap_bounds_and_scroll :: proc(t: ^testing.T) {
	context.allocator = ai_ui_setup(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	win_os.get_clipboard = proc() -> string { return "pasted-line-with-an-unbroken-token-0123456789abcdefghijklmnopqrstuvwxyz" }
	_ = ai_ui_make_session(20, 2001)
	bridge := core.Caller{kind = .Panel, tab_id = 2001}

	// Multiline wrapping & close-button containment with 32-char ID & 120B unbroken title
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 2001,
		items  = {{
			id = "action-item-long-id-32-chars-001", rev = 1, title = strings.repeat("T", 120, context.temp_allocator),
			body = "This action item asks whether we should migrate the database connection pool to a new pooled driver before deploying the release candidate across all staging and production clusters.",
			default_plan = "Proceed with the standard blue-green rollout strategy while keeping the legacy pool configuration intact until health checks pass on every cluster.",
			mode = .Single, options = {{label = "Migrate the connection pool driver immediately and verify every read replica under full synthetic load before cutover", description = "Includes automated rollback triggers if p99 latency increases by more than fifteen milliseconds over the baseline measurement window."}},
			allow_free_text = true, status = .Open,
		}},
	}, bridge).ok)
	testing.expect(t, action_item_open_for(2001, "action-item-long-id-32-chars-001"))
	action_item_ui.focus = .Field
	tf_set(&action_item_ui.field, "Please run the staging canary first and wait for thirty minutes of green metrics before touching any production database replica or primary node.")
	cmds := ui_layout(900, 820)
	count_lines :: proc(cmds: clay.ClayArray(clay.RenderCommand), bb: clay.BoundingBox) -> int {
		ys := make([dynamic]f32, context.temp_allocator)
		for i in 0 ..< cmds.length {
			c := &cmds.internalArray[i]
			if c.commandType != .Text do continue
			b := c.boundingBox
			if b.x >= bb.x - 1 && b.x < bb.x + bb.width + 1 && b.y >= bb.y - 1 && b.y + b.height <= bb.y + bb.height + 2 {
				seen := false
				for y in ys do if abs(y - b.y) < 2 { seen = true; break }
				if !seen do append(&ys, b.y)
			}
		}
		return len(ys)
	}
	box, close_b := clay.GetElementData(clay.ID("act_box")), clay.GetElementData(clay.ID("actbtn", u32(Action_Item_Hit_Kind.Close)))
	ctx_b, plan_b, opt_b, fld_b := clay.GetElementData(clay.ID("act_context")), clay.GetElementData(clay.ID("act_plan")), clay.GetElementData(clay.ID("actopt", 0)), clay.GetElementData(clay.ID("actfield"))
	testing.expect(t, close_b.boundingBox.x + close_b.boundingBox.width <= box.boundingBox.x + box.boundingBox.width + 1, "close stays in card")
	testing.expect(t, count_lines(cmds, ctx_b.boundingBox) >= 3 && count_lines(cmds, plan_b.boundingBox) >= 2 && count_lines(cmds, opt_b.boundingBox) >= 3 && count_lines(cmds, fld_b.boundingBox) >= 2, "all containers wrap")
	_ = ai_ui_card_bounds_check(t, {900, 820}, cmds, "")
	action_item_close(save_draft = false)

	// ~8KB Markdown + 12 long options + 16-line answer + 220B error across 3 viewports
	url := strings.concatenate({"https://example.com/", strings.repeat("x", 141, context.temp_allocator)}, context.temp_allocator)
	md := strings.builder_make(context.temp_allocator)
	for i := 0; strings.builder_len(md) < core.ACTION_ITEM_CONTEXT_MAX - 700; i += 1 {
		fmt.sbprintf(&md, "## Section %d heading_unbroken_%d\n\n123456789. Ordinal: %s\n\n> Quoted %d.\n>\n> > Nested: keep_%s\n\n100. Item: verify_%s\n101. Next\n    > quoted: %s\n\n```\ncurl %s\n```\n\n| c1 | c2 | c3 | c4 | c5 |\n|---|---|---|---|---|\n| long_cell_%d | b | c | d | e |\n\n", i, i, strings.repeat("o", 150, context.temp_allocator), i, strings.repeat("q", 150, context.temp_allocator), strings.repeat("v", 150, context.temp_allocator), strings.repeat("n", 150, context.temp_allocator), url, i)
	}
	opts: [core.ACTION_ITEM_OPTIONS_MAX]core.Action_Item_Option_In
	for i in 0 ..< core.ACTION_ITEM_OPTIONS_MAX {
		opts[i] = {label = fmt.tprintf("Option %d %s", i + 1, strings.repeat("L", 100, context.temp_allocator)), description = fmt.tprintf("%s words", strings.repeat("d", 300, context.temp_allocator))}
	}
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 2001, items = {{id = "ai-stress", title = "Stress", body = strings.to_string(md), mode = .Multi, options = opts[:], allow_free_text = true, default_plan = "Wait", status = .Open}}}, bridge).ok)
	ans := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 16 do fmt.sbprintf(&ans, "Line %d: %s\n", i + 1, strings.repeat("w", 90, context.temp_allocator))
	long60 := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 60 do fmt.sbprintf(&long60, "Line %d: %s\n", i + 1, strings.repeat("w", 40, context.temp_allocator))

	for vp in ([3][2]f32{{WINDOW_MIN_W, WINDOW_MIN_H}, {800, 600}, {1280, 800}}) {
		if !testing.expect(t, action_item_open_for(2001, "ai-stress")) do return
		u := &action_item_ui
		tf_set(&u.field, strings.to_string(ans))
		delete(u.err, runtime.heap_allocator())
		u.err = strings.clone(fmt.tprintf("Could not deliver: %s", strings.repeat("E", 220, context.temp_allocator)), runtime.heap_allocator())
		_ = ui_layout(vp.x, vp.y); cmds = ui_layout(vp.x, vp.y)
		b_box, b_body, b_foot := clay.GetElementData(clay.ID("act_box")).boundingBox, clay.GetElementData(clay.ID("act_body")).boundingBox, clay.GetElementData(clay.ID("act_foot")).boundingBox
		testing.expect(t, ai_ui_card_bounds_check(t, vp, cmds, "Section 0"), "top context checked")
		sc := clay.GetScrollContainerData(clay.ID("act_body"))
		testing.expect(t, sc.found && sc.contentDimensions.height > b_body.height + 100 && b_foot.y >= b_body.y + b_body.height - 1 && b_foot.y + b_foot.height <= b_box.y + b_box.height + 1 && b_box.y + b_box.height <= vp.y + 1, "scroll & footer inside card/window")
		for k in ([2]Action_Item_Hit_Kind{.Cancel, .Submit}) {
			bb := clay.GetElementData(clay.ID("actbtn", u32(k))).boundingBox
			testing.expect(t, bb.y >= b_foot.y - 0.5 && bb.y + bb.height <= vp.y + 1, "footer buttons visible")
		}
		// Scrolled to last option & to answer field
		scroll_keep_visible(clay.ID("act_body"), clay.ID("actopt", u32(core.ACTION_ITEM_OPTIONS_MAX - 1)))
		_ = ui_layout(vp.x, vp.y)
		testing.expect(t, ai_ui_card_bounds_check(t, vp, ui_layout(vp.x, vp.y), "dddd"), "options checked")
		scroll_keep_visible(clay.ID("act_body"), clay.ID("actfield"))
		_ = ui_layout(vp.x, vp.y)
		testing.expect(t, ai_ui_card_bounds_check(t, vp, ui_layout(vp.x, vp.y), "Line 16:"), "answer checked")

		// All 5 scroll-to-field triggers + all 11 caret/delete keys
		field_end_vis :: proc() -> bool {
			b, f := clay.GetElementData(clay.ID("act_body")).boundingBox, clay.GetElementData(clay.ID("actfield")).boundingBox
			return f.y + f.height <= b.y + b.height + 1 && f.y + f.height >= b.y + 40
		}
		for how in ([5]string{"tab", "enter", "char", "paste", "ime"}) {
			u.focus = how == "tab" ? .Options : .Field
			clay.GetScrollContainerData(clay.ID("act_body")).scrollPosition.y = 0
			_ = ui_layout(vp.x, vp.y)
			testing.expectf(t, !field_end_vis(), "%v %s starts offscreen", vp, how)
			ev: sapp.Event
			switch how {
			case "tab":   ev = {type = .KEY_DOWN, key_code = .TAB}; _ = action_item_event(&ev)
			case "enter": ev = {type = .KEY_DOWN, key_code = .ENTER}; _ = action_item_event(&ev)
			case "char":  ev = {type = .CHAR, char_code = 'z'}; _ = action_item_event(&ev)
			case "paste": ev = {type = .CLIPBOARD_PASTED}; _ = action_item_event(&ev)
			case "ime":   action_item_on_ime_commit()
			}
			testing.expect(t, u.focus == .Field && u.scroll_to_field, how)
			for _ in 0 ..< 4 do _ = ui_layout(vp.x, vp.y)
			testing.expectf(t, field_end_vis() && !u.scroll_to_field, "%v %s scrolled & settled", vp, how)
		}
		testing.expect(t, strings.contains(tf_text(&u.field), "pasted-line-with-an-unbroken-token"), "paste landed")
		keys := [?]sapp.Event{
			{type = .KEY_DOWN, key_code = .UP}, {type = .KEY_DOWN, key_code = .DOWN}, {type = .KEY_DOWN, key_code = .HOME},
			{type = .KEY_DOWN, key_code = .END}, {type = .KEY_DOWN, key_code = .LEFT}, {type = .KEY_DOWN, key_code = .RIGHT},
			{type = .KEY_DOWN, key_code = .BACKSPACE}, {type = .KEY_DOWN, key_code = .DELETE},
			{type = .KEY_DOWN, key_code = .LEFT, modifiers = sapp.MODIFIER_SUPER}, {type = .KEY_DOWN, key_code = .RIGHT, modifiers = sapp.MODIFIER_SUPER},
			{type = .KEY_DOWN, key_code = .BACKSPACE, modifiers = sapp.MODIFIER_SUPER},
		}
		for &k in keys {
			u.scroll_to_field = false
			_ = action_item_event(&k)
			testing.expect(t, u.scroll_to_field, "caret/delete key requests scroll")
			for _ in 0 ..< 4 do _ = ui_layout(vp.x, vp.y)
		}

		// 60-line answer: caret jumps to off-screen line 3 -> scrolls line 3 into view
		tf_set(&u.field, strings.to_string(long60))
		u.focus = .Field; ai_want_field_scroll()
		for _ in 0 ..< 4 do _ = ui_layout(vp.x, vp.y)
		line_vis :: proc(cmds: clay.ClayArray(clay.RenderCommand), want: string) -> bool {
			body := clay.GetElementData(clay.ID("act_body")).boundingBox
			for i in 0 ..< cmds.length {
				c := &cmds.internalArray[i]
				if c.commandType == .Text && strings.contains(string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length]), want) && c.boundingBox.y >= body.y - 0.5 && c.boundingBox.y + c.boundingBox.height <= body.y + body.height + 0.5 do return true
			}
			return false
		}
		testing.expect(t, field_end_vis() && !line_vis(ui_layout(vp.x, vp.y), "Line 3:"), "line 3 offscreen")
		u.field.cursor = strings.index(tf_text(&u.field), "Line 3:") + len("Line 3: w")
		u.field.anchor = u.field.cursor
		kr := sapp.Event{type = .KEY_DOWN, key_code = .RIGHT}
		_ = action_item_event(&kr)
		for _ in 0 ..< 5 do cmds = ui_layout(vp.x, vp.y)
		testing.expect(t, line_vis(cmds, "Line 3:") && !u.scroll_to_field, "line 3 scrolled into view")
		action_item_close(save_draft = false)
	}
}

// 6. Differential oracle: ai_caret_line agrees with Clay's rendered multiline_caret_rect across
//    word-wrapped text and a long unbroken token.
@(test)
action_item_caret_line_matches_clay_word_wrap :: proc(t: ^testing.T) {
	context.allocator = ai_ui_setup(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	_ = ai_ui_make_session(21, 2101)
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 2101, items = {{id = "ai-wrap", title = "Wrap", mode = .Open, status = .Open}}}, {kind = .Panel, tab_id = 2101}).ok)
	if !testing.expect(t, action_item_open_for(2101, "ai-wrap")) do return
	u := &action_item_ui
	b := strings.builder_make(context.temp_allocator)
	words := [?]string{"alpha", "be", "gamma-delta", "e", "zeta", "theta_iota", "kappa", "lambda", "mu", "omicron"}
	for i in 0 ..< 120 {
		if i > 0 do strings.write_byte(&b, ' ')
		strings.write_string(&b, words[i % len(words)])
		if i == 60 do strings.write_string(&b, strings.repeat("x0123456789", 30, context.temp_allocator))
	}
	text := strings.to_string(b)
	tf_set(&u.field, text)
	u.focus = .Field
	lines_seen := 0
	for at := 0; at < len(text); at += 37 {
		u.field.cursor, u.field.anchor = at, at
		ai_want_field_scroll()
		cmds: clay.ClayArray(clay.RenderCommand)
		for _ in 0 ..< 4 do cmds = ui_layout(1280, 800)
		txt := clay.GetElementData(clay.ID("acttext"))
		if !testing.expect(t, txt.found && u.caret_shown != "", "focused field drawn") do continue
		c, ok := multiline_caret_rect(cmds, u.caret_shown, u.caret_at)
		if !testing.expect(t, ok, "Clay drew caret line") do continue
		clay_line := int((c[1] - txt.boundingBox.y) / c[3] + 0.5)
		testing.expect_value(t, ai_caret_line(u.caret_shown, u.caret_at, txt.boundingBox.width), clay_line)
		lines_seen = max(lines_seen, clay_line)
	}
	testing.expect(t, lines_seen >= 8 && !strings.contains(text, "\n"), "word wrapping produced >=9 lines")
}
