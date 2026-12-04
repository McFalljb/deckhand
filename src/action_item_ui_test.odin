package main

// Window UI unit tests for action items (ui_action_item.odin):
// sidebar ordering/folding/clipping/no-default_plan, overlay keyboard & mouse flows,
// error-retention on sync/async failures, reopening queued answers, inert Markdown
// rendering (no clickable links, no image loads, no HTML execution), and layout bounds.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
ai_ui_test_reset :: proc() -> runtime.Allocator {
	context.allocator = runtime.heap_allocator()
	if action_item_open() do action_item_close()
	for &os_s in state.open_sessions {
		delete(os_s.pi_session_id)
		delete(os_s.cwd)
		for &tb in os_s.tabs {
			delete(tb.title)
			core.tab_clear_panels(&tb)
			delete(tb.panels)
			core.tab_clear_action_items(&tb)
			delete(tb.action_items)
		}
		delete(os_s.tabs)
		delete(os_s.panes)
		delete(os_s.nodes)
	}
	delete(state.open_sessions)
	state^ = core.State {
		layout = {
			left_width  = core.LEFT_WIDTH_DEFAULT,
			right_width = core.RIGHT_WIDTH_DEFAULT,
			left_open   = true,
			right_open  = true,
		},
	}
	menu = {}
	ui_hover = nil
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}}
	return runtime.heap_allocator()
}

@(private = "file")
ai_ui_fonts :: proc() -> bool {
	@(static) ready: bool
	if ready do return true
	app.dpi = 1
	font.size = ATLAS_MIN
	font.pixels = make([]u8, ATLAS_MIN * ATLAS_MIN * 4)
	if !fonts_apply(theme_font_config(theme()), 1) do return false
	ui_init()
	ready = true
	return true
}

@(private = "file")
ai_ui_make_session :: proc(sid, tid: u64) -> ^core.Tab {
	s := core.Open_Session {
		id            = sid,
		agent         = .Pi,
		pi_session_id = strings.clone(fmt.tprintf("pi-ai-%d", sid)),
		cwd           = strings.clone("/tmp/ai-ui-test"),
		active_tab    = tid,
	}
	append(&s.tabs, core.Tab{
		id     = tid,
		kind   = core.Pi_Tab{},
		title  = strings.clone("pi"),
		status = .Running,
		agent  = .Idle,
	})
	append(&state.open_sessions, s)
	state.current_session = sid
	return &state.open_sessions[len(state.open_sessions) - 1].tabs[0]
}

@(private = "file")
ai_ui_texts :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> [dynamic]string {
	out := make([dynamic]string, 0, 64, context.temp_allocator)
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType != .Text do continue
		td := c.renderData.text
		append(&out, string(td.stringContents.chars[:td.stringContents.length]))
	}
	return out
}

@(private = "file")
ai_ui_has_text :: proc(texts: []string, needle: string) -> bool {
	for s in texts do if strings.contains(s, needle) do return true
	return false
}

@(private = "file")
ai_ui_stub_ok: bool
@(private = "file")
ai_ui_stub_req: u64
@(private = "file")
ai_ui_stub_body: string

@(private = "file")
ai_ui_bridge_stub :: proc(tab_id: u64, request_id: u64, body: string) -> bool {
	ai_ui_stub_req = request_id
	delete(ai_ui_stub_body, runtime.heap_allocator())
	ai_ui_stub_body = strings.clone(body, runtime.heap_allocator())
	return ai_ui_stub_ok
}

@(test)
action_item_sidebar_ordering_folding_and_clipping :: proc(t: ^testing.T) {
	context.allocator = ai_ui_test_reset()
	defer ai_ui_test_reset()
	if !testing.expect(t, ai_ui_fonts(), "fonts") do return

	_ = ai_ui_make_session(1, 101)
	bridge := core.Caller{kind = .Panel, tab_id = 101}
	r := core.run_command(core.Action_Items_Set{
		tab_id = 101,
		items  = []core.Action_Item_In{
			{
				id              = "ai-1",
				title           = "Already queued item",
				mode            = .Open,
				default_plan    = "HIDDEN_PLAN_ONE",
				status          = .Answered_Pending,
				answer_text     = "queued answer",
			},
			{
				id              = "ai-2",
				title           = "A very long open action item title that definitely overflows the right sidebar column width and must be clipped",
				mode            = .Open,
				default_plan    = "HIDDEN_PLAN_TWO",
				status          = .Open,
			},
		},
	}, bridge)
	testing.expect(t, r.ok, r.error)

	cmds := ui_layout(1400, 860)
	texts := ai_ui_texts(cmds)
	testing.expect(t, ai_ui_has_text(texts[:], "Action items · 1"), "header shows open item count")
	testing.expect(t, !ai_ui_has_text(texts[:], "HIDDEN_PLAN_ONE"), "default_plan never shown in sidebar")
	testing.expect(t, !ai_ui_has_text(texts[:], "HIDDEN_PLAN_TWO"), "default_plan never shown in sidebar")
	testing.expect(t, ai_ui_has_text(texts[:], "…"), "long title clipped with ellipsis")

	// Open item ai-2 comes before answered_pending item ai-1.
	d0 := clay.GetElementData(clay.ID("actitem", 0))
	d1 := clay.GetElementData(clay.ID("actitem", 1))
	testing.expect(t, d0.found && d1.found, "both action item rows laid out")
	clay.SetPointerState({d0.boundingBox.x + d0.boundingBox.width / 2, d0.boundingBox.y + d0.boundingBox.height / 2}, false)
	h0, ok0 := ui_hit().(Hit_Action_Item)
	testing.expect(t, ok0 && h0.tab_id == 101 && h0.item_id == "ai-2", "row 0 hits open item ai-2")

	clay.SetPointerState({d1.boundingBox.x + d1.boundingBox.width / 2, d1.boundingBox.y + d1.boundingBox.height / 2}, false)
	h1, ok1 := ui_hit().(Hit_Action_Item)
	testing.expect(t, ok1 && h1.tab_id == 101 && h1.item_id == "ai-1", "row 1 hits queued item ai-1")

	// Header hits Hit_Panel_Head("action_items") and folding hides rows.
	dh := clay.GetElementData(clay.ID("acthead"))
	testing.expect(t, dh.found, "action items header laid out")
	clay.SetPointerState({dh.boundingBox.x + dh.boundingBox.width / 2, dh.boundingBox.y + dh.boundingBox.height / 2}, false)
	testing.expect(t, ui_hit() == Hit(Hit_Panel_Head("action_items")), "header folds action_items section")

	append(&state.layout.collapsed, strings.clone("action_items"))
	_ = ui_layout(1400, 860)
	testing.expect(t, !clay.GetElementData(clay.ID("actitem", 0)).found, "folded section hides rows")
}

@(test)
action_item_overlay_interactions_and_error_retention :: proc(t: ^testing.T) {
	context.allocator = ai_ui_test_reset()
	old_send := core.action_item_bridge_send
	core.action_item_bridge_send = ai_ui_bridge_stub
	defer {
		core.action_item_bridge_send = old_send
		delete(ai_ui_stub_body, runtime.heap_allocator())
		ai_ui_stub_body = ""
		ai_ui_test_reset()
	}
	if !testing.expect(t, ai_ui_fonts(), "fonts") do return

	tab := ai_ui_make_session(2, 201)
	bridge := core.Caller{kind = .Panel, tab_id = 201}
	r := core.run_command(core.Action_Items_Set{
		tab_id = 201,
		items  = []core.Action_Item_In{
			{
				id              = "ai-1",
				title           = "Queued multi choice",
				mode            = .Multi,
				options         = []core.Action_Item_Option_In{{label = "Alpha"}, {label = "Beta"}, {label = "Gamma"}},
				allow_free_text = true,
				status          = .Answered_Pending,
				answer_selected = []int{0, 2},
				answer_text     = "prior note",
			},
			{
				id              = "ai-2",
				title           = "Choose rollout",
				body            = "Pick a rollout mode.",
				mode            = .Single,
				options         = []core.Action_Item_Option_In{{label = "Canary", description = "10% first"}, {label = "Full"}},
				allow_free_text = true,
				default_plan    = "Staging only",
				status          = .Open,
			},
		},
	}, bridge)
	testing.expect(t, r.ok, r.error)

	// Palette action opens the first open item (ai-2) and takes modal focus.
	testing.expect(t, action_ok("answer_action_item"), "palette action available")
	action_run("answer_action_item")
	testing.expect(t, action_item_open(), "overlay opened")
	testing.expect_value(t, action_item_ui.item_id, "ai-2")
	testing.expect_value(t, state.focus_widget, "action_item")
	testing.expect_value(t, action_item_ui.focus, Action_Item_Focus.Options)
	{
		cmds := ui_layout(1280, 820)
		texts := ai_ui_texts(cmds)
		joined := strings.join(texts[:], " ", context.temp_allocator)
		testing.expect(t, strings.contains(joined, "Staging only"), "default_plan shown inside overlay")
	}

	// Submitting empty shows inline validation error without closing.
	action_item_submit()
	testing.expect(t, action_item_open(), "empty submit keeps overlay open")
	testing.expect(t, action_item_ui.err != "", "empty submit sets inline error")

	// Digit key 2 while focus == .Options selects option index 1 (radio).
	k2 := sapp.Event{type = .KEY_DOWN, key_code = ._2}
	testing.expect(t, action_item_event(&k2), "digit 2 handled")
	testing.expect(t, !action_item_ui.selected[0] && action_item_ui.selected[1], "option 2 selected")

	// Tab cycles Options -> Field -> Cancel -> Submit -> Options.
	ktab := sapp.Event{type = .KEY_DOWN, key_code = .TAB}
	_ = action_item_event(&ktab)
	testing.expect_value(t, action_item_ui.focus, Action_Item_Focus.Field)

	// While focus == .Field, pressing '1' types '1' into the text box and does NOT toggle option 0!
	k1 := sapp.Event{type = .KEY_DOWN, key_code = ._1}
	c1 := sapp.Event{type = .CHAR, char_code = '1'}
	_ = action_item_event(&k1)
	_ = action_item_event(&c1)
	kenter := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	_ = action_item_event(&kenter)
	c2 := sapp.Event{type = .CHAR, char_code = 'x'}
	_ = action_item_event(&c2)
	testing.expect_value(t, tf_text(&action_item_ui.field), "1\nx")
	testing.expect(t, !action_item_ui.selected[0] && action_item_ui.selected[1], "typing digit in field did not change option selection")

	// Sync refusal (bridge disconnected): keeps overlay open AND preserves typed text & selection!
	ai_ui_stub_ok = false
	ksub := sapp.Event{type = .KEY_DOWN, key_code = .ENTER, modifiers = sapp.MODIFIER_SUPER}
	_ = action_item_event(&ksub)
	testing.expect(t, action_item_open(), "overlay stays open on bridge refusal")
	testing.expect(t, strings.contains(action_item_ui.err, "no bridge"), "bridge error displayed")
	testing.expect_value(t, tf_text(&action_item_ui.field), "1\nx")
	testing.expect(t, action_item_ui.selected[1], "selection retained after sync error")

	// Async refusal (Finished_Event ok=false): keeps overlay open AND preserves user text & selection!
	ai_ui_stub_ok = true
	_ = action_item_event(&ksub)
	testing.expect(t, action_item_ui.submitting && action_item_ui.pending_req != 0, "waiting for async bridge result")
	action_item_on_event(core.Finished_Event{request_id = action_item_ui.pending_req, result = {ok = false, error = "bridge rejected"}})
	testing.expect(t, action_item_open() && !action_item_ui.submitting, "overlay stays open on async failure")
	testing.expect_value(t, action_item_ui.err, "bridge rejected")
	testing.expect_value(t, tf_text(&action_item_ui.field), "1\nx")
	testing.expect(t, action_item_ui.selected[1], "selection retained after async error")

	// Async success closes overlay and releases focus.
	_ = action_item_event(&ksub)
	req := action_item_ui.pending_req
	action_item_on_event(core.Finished_Event{request_id = req, result = {ok = true}})
	testing.expect(t, !action_item_open(), "overlay closes on success")
	testing.expect_value(t, state.focus_widget, "")

	// Reopening answered_pending item ai-1 pre-fills prior selections and note.
	testing.expect(t, action_item_open_for(201, "ai-1"), "reopen queued item")
	testing.expect(t, action_item_ui.selected[0] && !action_item_ui.selected[1] && action_item_ui.selected[2], "multi selections pre-filled")
	testing.expect_value(t, tf_text(&action_item_ui.field), "prior note")

	// ⌘Q passes through (returns false).
	kq := sapp.Event{type = .KEY_DOWN, key_code = .Q, modifiers = sapp.MODIFIER_SUPER}
	testing.expect(t, !action_item_event(&kq), "Cmd+Q passes through modal")

	// If item disappears while overlay is open, submit refuses safely without crashing.
	core.tab_clear_action_items(tab)
	_ = ui_layout(1200, 800)
	action_item_submit()
	testing.expect(t, action_item_open(), "gone item does not silently succeed")
	testing.expect(t, strings.contains(action_item_ui.err, "no longer open"), "gone notice shown")

	// Esc closes overlay cleanly.
	kesc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	_ = action_item_event(&kesc)
	testing.expect(t, !action_item_open(), "Esc closes overlay")
}

@(test)
action_item_markdown_context_is_inert_data :: proc(t: ^testing.T) {
	context.allocator = ai_ui_test_reset()
	defer ai_ui_test_reset()
	if !testing.expect(t, ai_ui_fonts(), "fonts") do return

	hostile_md := strings.join({
		"# Review details",
		"",
		"See [open secret](file:///etc/passwd) and ![tracker](https://evil.example/pixel.png).",
		"",
		"Inline raw HTML: <script>alert(1)</script><b>raw</b>",
		"",
		"<iframe src=\"https://evil.example/embed\"></iframe>",
	}, "\n", context.temp_allocator)

	blocks := action_item_markdown_blocks(hostile_md)
	testing.expect(t, len(blocks) >= 3, "parsed markdown blocks")
	joined := strings.builder_make(context.temp_allocator)
	for b in blocks {
		strings.write_string(&joined, b.text)
		strings.write_byte(&joined, '\n')
	}
	flat := strings.to_string(joined)
	testing.expect(t, strings.contains(flat, "open secret (file:///etc/passwd)"), "file:// link rendered as plain text")
	testing.expect(t, strings.contains(flat, "[image: tracker]"), "remote image rendered as inert alt text")
	testing.expect(t, !strings.contains(flat, "pixel.png"), "image URL not exposed as active image")
	testing.expect(t, strings.contains(flat, "<script>alert(1)</script>"), "inline HTML kept as literal inert text")
	testing.expect(t, strings.contains(flat, "<iframe"), "HTML block kept as literal inert text")

	// Lay out the overlay and verify zero clickable hit targets exist anywhere in the context box.
	_ = ai_ui_make_session(3, 301)
	bridge := core.Caller{kind = .Panel, tab_id = 301}
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 301,
		items  = []core.Action_Item_In{{id = "ai-sec", title = "Check context", body = hostile_md, mode = .Open, status = .Open}},
	}, bridge).ok)
	testing.expect(t, action_item_open_for(301, "ai-sec"), "open hostile context item")

	cmds := ui_layout(1280, 820)
	ctx_box := clay.GetElementData(clay.ID("act_context"))
	testing.expect(t, ctx_box.found, "context box laid out")
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType != .Text do continue
		b := c.boundingBox
		cx, cy := b.x + b.width / 2, b.y + b.height / 2
		if cx >= ctx_box.boundingBox.x && cx <= ctx_box.boundingBox.x + ctx_box.boundingBox.width &&
		   cy >= ctx_box.boundingBox.y && cy <= ctx_box.boundingBox.y + ctx_box.boundingBox.height {
			clay.SetPointerState({cx, cy}, false)
			testing.expectf(t, ui_hit() == nil, "context text must never be clickable, got %v", ui_hit())
		}
	}
}

@(test)
action_item_overlay_layout_long_content_keeps_footer_visible :: proc(t: ^testing.T) {
	context.allocator = ai_ui_test_reset()
	defer ai_ui_test_reset()
	if !testing.expect(t, ai_ui_fonts(), "fonts") do return

	_ = ai_ui_make_session(4, 401)
	bridge := core.Caller{kind = .Panel, tab_id = 401}

	long_ctx := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 25 {
		fmt.sbprintf(&long_ctx, "Paragraph %d explaining detailed tradeoffs for the migration and rollback plan.\n\n", i + 1)
	}
	opts: [core.ACTION_ITEM_OPTIONS_MAX]core.Action_Item_Option_In
	for i in 0 ..< core.ACTION_ITEM_OPTIONS_MAX {
		opts[i] = {label = fmt.tprintf("Option %d", i + 1), description = fmt.tprintf("Detailed description for option %d", i + 1)}
	}
	r := core.run_command(core.Action_Items_Set{
		tab_id = 401,
		items  = []core.Action_Item_In{{
			id              = "ai-long",
			title           = "Long context and 12 options",
			body            = strings.to_string(long_ctx),
			mode            = .Multi,
			options         = opts[:],
			allow_free_text = true,
			default_plan    = "Keep current behavior until answered",
			status          = .Open,
		}},
	}, bridge)
	testing.expect(t, r.ok, r.error)
	testing.expect(t, action_item_open_for(401, "ai-long"), "open long item")

	win_w, win_h: f32 = 1024, 680
	_ = ui_layout(win_w, win_h)
	testing.expect(t, clay.GetElementData(clay.ID("act_plan")).found, "default_plan element laid out inside scrollable body")

	box := clay.GetElementData(clay.ID("act_box"))
	head := clay.GetElementData(clay.ID("act_head"))
	body := clay.GetElementData(clay.ID("act_body"))
	foot := clay.GetElementData(clay.ID("act_foot"))
	cancel_b := clay.GetElementData(clay.ID("actbtn", u32(Action_Item_Hit_Kind.Cancel)))
	submit_b := clay.GetElementData(clay.ID("actbtn", u32(Action_Item_Hit_Kind.Submit)))

	testing.expect(t, box.found && head.found && body.found && foot.found && cancel_b.found && submit_b.found, "card, header, body, footer, buttons all laid out")
	testing.expect(t, foot.boundingBox.y >= body.boundingBox.y + body.boundingBox.height - 1, "footer sits below scrollable body")
	testing.expect(t, foot.boundingBox.y + foot.boundingBox.height <= box.boundingBox.y + box.boundingBox.height + 1, "footer stays inside card")
	testing.expect(t, box.boundingBox.y + box.boundingBox.height <= win_h + 1, "card stays within window height")
	testing.expect(t, submit_b.boundingBox.y + submit_b.boundingBox.height <= win_h + 1, "submit button stays visible")
}
