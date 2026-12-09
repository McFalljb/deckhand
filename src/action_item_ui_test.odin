package main

// Window UI unit tests for action items (ui_action_item.odin):
// sidebar ordering/folding/clipping/no-default_plan, overlay keyboard & mouse flows,
// error-retention on sync/async failures, reopening queued answers, inert Markdown
// rendering (no clickable links, no image loads, no HTML execution), and layout bounds.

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
ai_ui_test_reset :: proc() -> runtime.Allocator {
	context.allocator = runtime.heap_allocator()
	if action_item_open() do action_item_close(save_draft = false)
	// Clear any pending state and drafts between tests.
	heap := runtime.heap_allocator()
	for d in action_item_ui.drafts {
		delete(d.item_id, heap)
		delete(d.text, heap)
	}
	clear(&action_item_ui.drafts)
	action_item_ui.pending_req = 0
	action_item_ui.pending_tab_id = 0
	action_item_ui.done_ready = false
	action_item_ui.submitting = false
	delete(action_item_ui.pending_item_id, heap)
	action_item_ui.pending_item_id = ""
	delete(action_item_ui.done_err, heap)
	action_item_ui.done_err = ""
	delete(action_item_ui.prev_focus, heap)
	action_item_ui.prev_focus = ""
	toast = {}
	core.inbox_drain()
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

	// Header hits Hit_Panel_Head(ACTION_ITEMS_FOLD_ID) and folding hides rows.
	dh := clay.GetElementData(clay.ID("acthead"))
	testing.expect(t, dh.found, "action items header laid out")
	clay.SetPointerState({dh.boundingBox.x + dh.boundingBox.width / 2, dh.boundingBox.y + dh.boundingBox.height / 2}, false)
	testing.expect(t, ui_hit() == Hit(Hit_Panel_Head(ACTION_ITEMS_FOLD_ID)), "header folds action_items section")

	append(&state.layout.collapsed, strings.clone(ACTION_ITEMS_FOLD_ID))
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
	core.inbox_drain()
	testing.expect(t, action_item_open(), "overlay opened")
	testing.expect_value(t, action_item_ui.item_id, "ai-2")
	testing.expect_value(t, state.focus_widget, "action_item")
	testing.expect_value(t, action_item_ui.focus, Action_Item_Focus.Options)
	{
		cmds := ui_layout(1280, 820)
		texts := ai_ui_texts(cmds)
		joined := strings.join(texts[:], " ", context.temp_allocator)
		testing.expect(t, strings.contains(joined, "Agent's plan if you don't answer: Staging only"), "default_plan labelled as agent plan inside overlay")
		testing.expect(t, strings.contains(joined, "From pi in pi"), "source attribution shown in overlay")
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

	// Async refusal (Finished_Event ok=false): recorded in on_event and applied on next frame tick!
	ai_ui_stub_ok = true
	_ = action_item_event(&ksub)
	testing.expect(t, action_item_ui.submitting && action_item_ui.pending_req != 0, "waiting for async bridge result")
	action_item_on_event(core.Finished_Event{request_id = action_item_ui.pending_req, result = {ok = false, error = "bridge rejected"}})
	testing.expect(t, action_item_ui.submitting && action_item_ui.done_ready, "on_event defers completion to frame tick")
	testing.expect(t, action_item_tick(), "tick processes deferred completion")
	testing.expect(t, action_item_open() && !action_item_ui.submitting, "overlay stays open on async failure")
	testing.expect_value(t, action_item_ui.err, "bridge rejected")
	testing.expect_value(t, tf_text(&action_item_ui.field), "1\nx")
	testing.expect(t, action_item_ui.selected[1], "selection retained after async error")

	// Async success closes overlay on next frame tick and releases focus.
	_ = action_item_event(&ksub)
	req := action_item_ui.pending_req
	action_item_on_event(core.Finished_Event{request_id = req, result = {ok = true}})
	testing.expect(t, action_item_open(), "not closed inside core drain")
	testing.expect(t, action_item_tick(), "tick finishes success")
	core.inbox_drain()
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
		"Entity hidden chars: safe&#x202E;text&zwj;here&shy;end",
		"",
		"<iframe src=\"https://evil.example/embed\"></iframe>",
	}, "\n", context.temp_allocator)

	blocks := ai_cached_md_blocks(hostile_md)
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
	testing.expect(t, strings.contains(flat, "safetext"+"hereend"), "decoded HTML entity bidi/zwj/shy runes stripped")
	for r in flat {
		testing.expect(t, !core.rune_hidden(r), "no hidden/bidi rune survives markdown entity decoding")
	}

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

@(test)
action_item_draw_order_and_over_overlay :: proc(t: ^testing.T) {
	context.allocator = ai_ui_test_reset()
	defer ai_ui_test_reset()
	if !testing.expect(t, ai_ui_fonts(), "fonts") do return

	_ = ai_ui_make_session(5, 501)
	bridge := core.Caller{kind = .Panel, tab_id = 501}
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 501,
		items  = []core.Action_Item_In{{id = "ai-1", rev = 1, title = "Visible above terminal", mode = .Open, status = .Open}},
	}, bridge).ok)

	testing.expect(t, action_item_open_for(501, "ai-1"), "open overlay")
	testing.expect(t, over_overlay(), "drawer/global over_overlay() is true while action item overlay is open")

	cmds := ui_layout(1280, 820)
	act_idx := ui_overlay_start(cmds, "act_scrim")
	overlay_idx := frame_overlay_start(cmds)
	testing.expect(t, act_idx < cmds.length, "act_scrim present in render commands")
	testing.expectf(t, overlay_idx <= act_idx, "overlay split (%d) must be <= act_scrim index (%d) so card draws above terminals", overlay_idx, act_idx)
}

@(test)
action_item_stale_question_clears_ticks_keeps_text_and_notifies :: proc(t: ^testing.T) {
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

	_ = ai_ui_make_session(6, 601)
	bridge := core.Caller{kind = .Panel, tab_id = 601}
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 601,
		items  = []core.Action_Item_In{{
			id              = "ai-1",
			rev             = 1,
			title           = "Choose DB",
			mode            = .Single,
			options         = []core.Action_Item_Option_In{{label = "Postgres"}, {label = "SQLite"}},
			allow_free_text = true,
			status          = .Open,
		}},
	}, bridge).ok)

	testing.expect(t, action_item_open_for(601, "ai-1"), "open item")
	// User ticks option 0 (Postgres) and types a note.
	k1 := sapp.Event{type = .KEY_DOWN, key_code = ._1}
	_ = action_item_event(&k1)
	tf_set(&action_item_ui.field, "prefer pg")
	testing.expect(t, action_item_ui.selected[0], "option 0 ticked")

	// Agent updates the item to Open mode with rev=2 (options removed).
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 601,
		items  = []core.Action_Item_In{{
			id              = "ai-1",
			rev             = 2,
			title           = "Choose DB (updated)",
			mode            = .Open,
			allow_free_text = true,
			status          = .Open,
		}},
	}, bridge).ok)

	// Layout detects revision change: stale tick cleared, typed text kept, visible notice shown!
	cmds := ui_layout(1280, 820)
	testing.expect(t, !action_item_ui.selected[0], "stale option tick cleared when question changed")
	testing.expect_value(t, tf_text(&action_item_ui.field), "prefer pg")
	testing.expect(t, action_item_ui.changed_notice, "changed notice armed")
	testing.expect(t, clay.GetElementData(clay.ID("act_changed")).found, "changed-question banner laid out")
	texts := ai_ui_texts(cmds)
	testing.expect(t, ai_ui_has_text(texts[:], "The agent changed this question"), "banner text drawn")

	// Submitting now sends NO stale selection and echoes rev=2, succeeding cleanly.
	ai_ui_stub_ok = true
	action_item_submit()
	testing.expect(t, action_item_ui.submitting && action_item_ui.pending_req != 0, "submit succeeded without stale tick")
	testing.expect(t, strings.contains(ai_ui_stub_body, `"selected":[]`), "no stale selection sent")
	testing.expect(t, strings.contains(ai_ui_stub_body, `"rev":2`), "echoed updated rev 2")
}

@(test)
action_item_outside_click_drafts_esc_while_sending_and_long_unbroken :: proc(t: ^testing.T) {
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

	_ = ai_ui_make_session(7, 701)
	bridge := core.Caller{kind = .Panel, tab_id = 701}

	long_title := strings.repeat("T", 120, context.temp_allocator)
	long_url := fmt.tprintf("See [spec](https://example.com/%s)", strings.repeat("segment", 30, context.temp_allocator))
	opts: [core.ACTION_ITEM_OPTIONS_MAX]core.Action_Item_Option_In
	for i in 0 ..< core.ACTION_ITEM_OPTIONS_MAX {
		opts[i] = {label = fmt.tprintf("Choice_%02d", i + 1)}
	}
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 701,
		items  = []core.Action_Item_In{{
			id              = "ai-1",
			rev             = 1,
			title           = long_title,
			body            = long_url,
			mode            = .Multi,
			options         = opts[:],
			allow_free_text = true,
			status          = .Open,
		}},
	}, bridge).ok)

	// Focus was on sidebar_filter before opening -> must be restored on close.
	state.focus_widget = strings.clone("sidebar_filter")
	testing.expect(t, action_item_open_for(701, "ai-1"), "open item")
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "action_item")

	// W4: 120-byte unbroken title + long URL keep close button strictly inside card.
	_ = ui_layout(1024, 680)
	box := clay.GetElementData(clay.ID("act_box"))
	close_b := clay.GetElementData(clay.ID("actbtn", u32(Action_Item_Hit_Kind.Close)))
	ctx_b := clay.GetElementData(clay.ID("act_context"))
	testing.expect(t, box.found && close_b.found && ctx_b.found, "box, close, context laid out")
	testing.expect(t, close_b.boundingBox.x + close_b.boundingBox.width <= box.boundingBox.x + box.boundingBox.width + 1, "close button stays inside card with 120B unbroken title")
	testing.expect(t, ctx_b.boundingBox.x + ctx_b.boundingBox.width <= box.boundingBox.x + box.boundingBox.width + 1, "context stays inside card with long URL")

	// W2: clicking outside card (scrim) does NOT close the overlay.
	clay.SetPointerState({4, 4}, false)
	md := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = 4, mouse_y = 4}
	_ = action_item_event(&md)
	testing.expect(t, action_item_open(), "click outside card does nothing")

	// Choices past 9: navigate with UP from index 0 wraps to index 11 (12th option), Space selects it.
	kup := sapp.Event{type = .KEY_DOWN, key_code = .UP}
	kspace := sapp.Event{type = .KEY_DOWN, key_code = .SPACE}
	_ = action_item_event(&kup)
	testing.expect_value(t, action_item_ui.opt_cursor, 11)
	_ = action_item_event(&kspace)
	testing.expect(t, action_item_ui.selected[11], "12th choice selectable via arrow + Space")

	// Field byte cap (4096 bytes) clamps oversized input cleanly.
	action_item_ui.focus = .Field
	oversized := strings.repeat("a", core.ACTION_ITEM_ANSWER_TEXT_MAX + 500, context.temp_allocator)
	ai_field_insert(&action_item_ui.field, oversized)
	testing.expect_value(t, len(action_item_ui.field.buf), core.ACTION_ITEM_ANSWER_TEXT_MAX)

	// W2 + focus restore: Esc saves draft and restores previous focus ("sidebar_filter").
	tf_set(&action_item_ui.field, "draft text")
	kesc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	_ = action_item_event(&kesc)
	core.inbox_drain()
	testing.expect(t, !action_item_open(), "Esc closes overlay")
	testing.expect_value(t, state.focus_widget, "sidebar_filter")

	// Reopening restores both option 11 and "draft text".
	testing.expect(t, action_item_open_for(701, "ai-1"), "reopen item")
	testing.expect(t, action_item_ui.selected[11], "draft selection restored")
	testing.expect_value(t, tf_text(&action_item_ui.field), "draft text")

	// W3: Esc while "Sending answer..." is in flight -> late failure still surfaces a toast!
	ai_ui_stub_ok = true
	action_item_submit()
	req := action_item_ui.pending_req
	testing.expect(t, action_item_ui.submitting && req != 0, "submission in flight")
	_ = action_item_event(&kesc)
	testing.expect(t, !action_item_open(), "Esc allowed while sending")
	action_item_on_event(core.Finished_Event{request_id = req, result = {ok = false, error = "bridge dropped"}})
	testing.expect(t, action_item_tick(), "tick processes late failure after Esc")
	testing.expect(t, toast.err && strings.contains(toast.text, "bridge dropped"), "late failure surfaced via error toast")

	// Remote machine session (machine != 0): palette & sidebar do not offer answering.
	state.open_sessions[0].machine = 42
	testing.expect(t, action_item_active_tab() == nil, "remote session not offered to palette")
	testing.expect(t, !action_item_open_for(701, "ai-1"), "remote session cannot open answer overlay")
}

@(test)
action_item_one_pending_submit_ime_cap_footer_and_draft_grace :: proc(t: ^testing.T) {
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

	tab := ai_ui_make_session(8, 801)
	bridge := core.Caller{kind = .Panel, tab_id = 801}
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 801,
		items  = []core.Action_Item_In{
			{id = "ai-1", rev = 1, title = "First item", mode = .Open, status = .Open},
			{id = "ai-2", rev = 1, title = "Second item", mode = .Open, status = .Open},
		},
	}, bridge).ok)

	// N4: submit A, press Esc while sending, open B -> second submit refused ("Sending the previous answer...")
	// and A's pending request is preserved so A's failure still surfaces via toast!
	ai_ui_stub_ok = true
	testing.expect(t, action_item_open_for(801, "ai-1"), "open ai-1")
	tf_set(&action_item_ui.field, "answer A")
	action_item_submit()
	req_a := action_item_ui.pending_req
	testing.expect(t, action_item_ui.submitting && req_a != 0, "A submit in flight")

	kesc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	_ = action_item_event(&kesc)
	testing.expect(t, !action_item_open(), "Esc closes A while sending")

	testing.expect(t, action_item_open_for(801, "ai-2"), "open ai-2 while A is still in flight")
	tf_set(&action_item_ui.field, "answer B")
	{
		cmds := ui_layout(1280, 820)
		texts := ai_ui_texts(cmds)
		testing.expect(t, ai_ui_has_text(texts[:], "Sending the previous answer..."), "footer notes previous submit is in flight")
	}
	prev_stub_req := ai_ui_stub_req
	action_item_submit()
	testing.expect_value(t, action_item_ui.pending_req, req_a)
	testing.expect_value(t, ai_ui_stub_req, prev_stub_req)
	testing.expect_value(t, action_item_ui.err, "Sending the previous answer...")

	// Now A's failure arrives -> NOT dropped, surfaced via error toast, and pending_req clears so B can submit!
	action_item_on_event(core.Finished_Event{request_id = req_a, result = {ok = false, error = "A failed on bridge"}})
	testing.expect(t, action_item_tick(), "tick processes A's failure")
	testing.expect(t, toast.err && strings.contains(toast.text, "A failed on bridge"), "A's failure surfaced via error toast")
	testing.expect_value(t, action_item_ui.pending_req, u64(0))
	testing.expect_value(t, action_item_ui.err, "")

	// N5: IME commit with multi-byte text at the cap and caret at the start never cuts earlier typed text.
	action_item_ui.focus = .Field
	prefix := strings.repeat("a", core.ACTION_ITEM_ANSWER_TEXT_MAX - 9, context.temp_allocator)
	initial := strings.concatenate({prefix, "XYZ"}, context.temp_allocator) // 4090 bytes, 6 bytes room
	tf_set(&action_item_ui.field, initial)
	action_item_ui.field.cursor = 0
	action_item_ui.field.anchor = 0
	ime_commit("日本語") // 9 UTF-8 bytes; only 6 bytes fit -> inserts "日本", preserves trailing "XYZ"
	after_ime := tf_text(&action_item_ui.field)
	testing.expect_value(t, len(after_ime), core.ACTION_ITEM_ANSWER_TEXT_MAX)
	testing.expect(t, utf8.valid_string(after_ime), "IME insert at cap keeps valid UTF-8")
	testing.expect(t, strings.has_prefix(after_ime, "日本"), "fitted multi-byte prefix inserted at caret")
	testing.expect(t, strings.has_suffix(after_ime, "XYZ"), "earlier typed suffix at end of buffer must not be cut")
	testing.expect_value(t, action_item_ui.field.cursor, len("日本"))

	// Committing another multi-byte rune at the cap does not overwrite or truncate existing text.
	action_item_ui.field.cursor = 0
	action_item_ui.field.anchor = 0
	ime_commit("漢")
	testing.expect_value(t, tf_text(&action_item_ui.field), after_ime)

	// N6: footer must not say "or now if idle" while answers are held (answered_pending while agent idle).
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 801,
		items  = []core.Action_Item_In{
			{id = "ai-1", rev = 1, title = "Held item", mode = .Open, status = .Answered_Pending, answer_text = "held"},
			{id = "ai-2", rev = 1, title = "Open item", mode = .Open, status = .Open},
		},
	}, bridge).ok)
	tab.agent = .Idle
	{
		cmds := ui_layout(1280, 820)
		texts := ai_ui_texts(cmds)
		joined := strings.join(texts[:], " ", context.temp_allocator)
		testing.expect(t, !strings.contains(joined, "or now if idle"), "footer must not say 'or now if idle' while answers are held")
		testing.expect(t, strings.contains(joined, "next run"), "footer explains held answers go with next run")
	}

	// N7: drafts survive a transient empty item list (e.g. pi /reload bridge drop) and return intact.
	tf_set(&action_item_ui.field, "survives reload")
	action_item_close(save_draft = true)
	t0 := time.now()
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 801, items = nil}, bridge).ok)
	ai_drafts_prune(t0)
	ai_drafts_prune(time.time_add(t0, ACTION_ITEM_DRAFT_GRACE - time.Second))
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 801,
		items  = []core.Action_Item_In{
			{id = "ai-2", rev = 1, title = "Open item", mode = .Open, status = .Open},
		},
	}, bridge).ok)
	testing.expect(t, action_item_open_for(801, "ai-2"), "reopen after transient empty list")
	testing.expect_value(t, tf_text(&action_item_ui.field), "survives reload")

	// N7 grace expiry: if list stays empty past ACTION_ITEM_DRAFT_GRACE, draft is pruned.
	action_item_close(save_draft = true)
	testing.expect(t, core.run_command(core.Action_Items_Set{tab_id = 801, items = nil}, bridge).ok)
	ai_drafts_prune(t0)
	ai_drafts_prune(time.time_add(t0, ACTION_ITEM_DRAFT_GRACE + time.Second))
	testing.expect_value(t, len(action_item_ui.drafts), 0)

	// N7 explicit removal in a non-empty list prunes immediately.
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 801,
		items  = []core.Action_Item_In{
			{id = "ai-2", rev = 1, title = "Open item", mode = .Open, status = .Open},
			{id = "ai-3", rev = 1, title = "Other item", mode = .Open, status = .Open},
		},
	}, bridge).ok)
	testing.expect(t, action_item_open_for(801, "ai-2"), "open ai-2")
	tf_set(&action_item_ui.field, "dropped on withdraw")
	action_item_close(save_draft = true)
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 801,
		items  = []core.Action_Item_In{
			{id = "ai-3", rev = 1, title = "Other item", mode = .Open, status = .Open},
		},
	}, bridge).ok)
	ai_drafts_prune(t0)
	testing.expect_value(t, len(action_item_ui.drafts), 0)
}

@(test)
action_item_window_submit_before_new_state_refused_then_resyncs :: proc(t: ^testing.T) {
	context.allocator = ai_ui_test_reset()
	tl_host_off()
	defer tl_host_on()

	saved_state, saved_client := state, client
	old_send := core.action_item_bridge_send
	core.action_item_bridge_send = ai_ui_bridge_stub
	core.state = core.State{
		layout = {
			left_width  = core.LEFT_WIDTH_DEFAULT,
			right_width = core.RIGHT_WIDTH_DEFAULT,
			left_open   = true,
			right_open  = true,
		},
	}
	client = {}
	client_attach()
	defer {
		if action_item_open() do action_item_close(save_draft = false)
		core.action_item_bridge_send = old_send
		delete(ai_ui_stub_body, runtime.heap_allocator())
		ai_ui_stub_body = ""
		if client.attached do core.core_detach_window()
		core.replica_free(&client.replica, deferred_allocator(&client.deferred))
		deferred_release(&client.deferred)
		deferred_release(&client.deferred)
		for r in client.deferred.retired do delete(r)
		delete(client.results)
		delete(client.tab_facts_sent)
		client, state = saved_client, saved_state
		core.state = core.State{}
		ai_ui_test_reset()
	}
	if !testing.expect(t, client.attached, "attached to core via window link") do return
	if !testing.expect(t, ai_ui_fonts(), "fonts") do return

	// Seed session + pi tab + rev=1 item in core.state and sync to the window's replica.
	s := core.Open_Session{
		id            = 9,
		agent         = .Pi,
		pi_session_id = strings.clone("pi-ai-9"),
		cwd           = strings.clone("/tmp/ai-race"),
		active_tab    = 901,
	}
	append(&s.tabs, core.Tab{
		id     = 901,
		kind   = core.Pi_Tab{},
		title  = strings.clone("pi"),
		status = .Running,
		agent  = .Idle,
	})
	append(&core.state.open_sessions, s)
	core.state.current_session = 9
	bridge := core.Caller{kind = .Panel, tab_id = 901}
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 901,
		items  = []core.Action_Item_In{{
			id              = "ai-1",
			rev             = 1,
			title           = "Choose DB",
			mode            = .Single,
			options         = []core.Action_Item_Option_In{{label = "Postgres"}, {label = "SQLite"}},
			allow_free_text = true,
			status          = .Open,
		}},
	}, bridge).ok)
	core.inbox_drain()
	for core.window_link_pump() {}
	client_drain()

	// Window opens rev=1, ticks option 0, and types a note.
	testing.expect(t, action_item_open_for(901, "ai-1"), "open rev=1 item in window")
	k1 := sapp.Event{type = .KEY_DOWN, key_code = ._1}
	_ = action_item_event(&k1)
	tf_set(&action_item_ui.field, "keep my note")
	testing.expect(t, action_item_ui.selected[0], "option 0 ticked")

	// Core receives rev=2 BEFORE the window has pumped the delta (window replica still sees rev=1!).
	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 901,
		items  = []core.Action_Item_In{{
			id              = "ai-1",
			rev             = 2,
			title           = "Choose DB (reordered)",
			mode            = .Single,
			options         = []core.Action_Item_Option_In{{label = "SQLite"}, {label = "Postgres"}},
			allow_free_text = true,
			status          = .Open,
		}},
	}, bridge).ok)
	_, _, win_before := action_item_current()
	testing.expect(t, win_before != nil && win_before.rev == 1, "window still has stale rev=1 before submit")

	// Window submits rev=1 -> core refuses -> next frame drains state delta & resyncs -> notice shown!
	ai_ui_stub_ok = true
	action_item_submit()
	testing.expect(t, action_item_open(), "overlay stays open after core refusal")
	testing.expect(t, strings.contains(action_item_ui.err, "The agent changed this question"), "core refusal shown")
	testing.expect(t, !action_item_ui.submitting && action_item_ui.pending_req == 0, "no pending request after refusal")

	// Next frame receives the state update and resyncs the overlay: ticks cleared, typed text kept, notice drawn.
	for core.window_link_pump() {}
	client_drain()
	cmds := ui_layout(1280, 820)
	testing.expect_value(t, action_item_ui.item_rev, u64(2))
	testing.expect(t, !action_item_ui.selected[0], "stale tick cleared after resync")
	testing.expect_value(t, tf_text(&action_item_ui.field), "keep my note")
	testing.expect(t, action_item_ui.changed_notice, "changed notice armed")
	testing.expect(t, clay.GetElementData(clay.ID("act_changed")).found, "act_changed banner drawn")
	testing.expect(t, ai_ui_has_text(ai_ui_texts(cmds)[:], "The agent changed this question"), "notice text rendered")
}

@(test)
action_item_multiline_wraps_without_horizontal_clip :: proc(t: ^testing.T) {
	context.allocator = ai_ui_test_reset()
	defer ai_ui_test_reset()
	if !testing.expect(t, ai_ui_fonts(), "fonts") do return

	_ = ai_ui_make_session(10, 1001)
	bridge := core.Caller{kind = .Panel, tab_id = 1001}
	long_body := "This action item asks whether we should migrate the database connection pool to a new pooled driver before deploying the release candidate across all staging and production clusters."
	long_plan := "Proceed with the standard blue-green rollout strategy while keeping the legacy pool configuration intact until health checks pass on every cluster."
	long_opt_label := "Migrate the connection pool driver immediately and verify every read replica under full synthetic load before cutover"
	long_opt_desc := "Includes automated rollback triggers if p99 latency increases by more than fifteen milliseconds over the baseline measurement window."
	long_id := "action-item-long-id-32-chars-001"

	testing.expect(t, core.run_command(core.Action_Items_Set{
		tab_id = 1001,
		items  = []core.Action_Item_In{{
			id              = long_id,
			rev             = 1,
			title           = "Confirm database pool migration plan",
			body            = long_body,
			default_plan    = long_plan,
			mode            = .Single,
			options         = []core.Action_Item_Option_In{{label = long_opt_label, description = long_opt_desc}},
			allow_free_text = true,
			status          = .Open,
		}},
	}, bridge).ok)

	testing.expect(t, action_item_open_for(1001, long_id), "open multiline item")
	action_item_ui.focus = .Field
	tf_set(&action_item_ui.field, "Please run the staging canary first and wait for thirty minutes of green metrics before touching any production database replica or primary node.")

	cmds := ui_layout(900, 820)
	box := clay.GetElementData(clay.ID("act_box"))
	close_b := clay.GetElementData(clay.ID("actbtn", u32(Action_Item_Hit_Kind.Close)))
	ctx_b := clay.GetElementData(clay.ID("act_context"))
	plan_b := clay.GetElementData(clay.ID("act_plan"))
	opt_b := clay.GetElementData(clay.ID("actopt", 0))
	fld_b := clay.GetElementData(clay.ID("actfield"))
	testing.expect(t, box.found && close_b.found && ctx_b.found && plan_b.found && opt_b.found && fld_b.found, "all act elements found")

	// Close button stays inside act_box even with an 88-char item ID.
	testing.expect(t, close_b.boundingBox.x + close_b.boundingBox.width <= box.boundingBox.x + box.boundingBox.width + 1, "close button stays inside card with long id")

	// Count distinct Y lines inside each wrapping container.
	count_lines :: proc(cmds: clay.ClayArray(clay.RenderCommand), bb: clay.BoundingBox) -> int {
		ys: [dynamic]f32
		ys.allocator = context.temp_allocator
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

	// Each wrapping box must render > 1 line of text (and every text command inside act_box must stay within act_box.x..x+w).
	testing.expect(t, count_lines(cmds, ctx_b.boundingBox) >= 3, "act_context wraps into multiple lines (header + >=2 body lines)")
	testing.expect(t, count_lines(cmds, plan_b.boundingBox) >= 2, "act_plan wraps into >=2 lines")
	testing.expect(t, count_lines(cmds, opt_b.boundingBox) >= 3, "actopt label+description wrap into >=3 lines")
	testing.expect(t, count_lines(cmds, fld_b.boundingBox) >= 2, "actfield wraps typed answer into >=2 lines")

	box_x0, box_x1 := box.boundingBox.x, box.boundingBox.x + box.boundingBox.width
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType != .Text || c.zIndex < Z_MODAL do continue
		b := c.boundingBox
		testing.expectf(t, b.x >= box_x0 - 1 && b.x + b.width <= box_x1 + 1, "act text %q (%.0f..%.0f) stays inside act_box (%.0f..%.0f)", string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length]), b.x, b.x + b.width, box_x0, box_x1)
	}
}

// PR 6 stress: ~8 KB of Markdown (headings, nested quotes, "100." and 9-digit list items, a code block with a
// 160-char URL, a wide table), 12 options with unbroken tokens, a 16-line typed answer and an
// unbroken footer error, at the smallest window (WINDOW_MIN_W × WINDOW_MIN_H), 800×600 and
// 1280×800. Nothing escapes act_box or act_body sideways (checked at the top, scrolled to the options and scrolled to the answer), act_body
// really scrolls, the footer stays inside the card, Tab / Enter / typing / paste / IME into the answer
// field set scroll_to_field and scroll it back into view, so do the caret and delete keys, and a caret
// on a line far off the window (no caret rect drawn there) brings that line into view.
@(test)
action_item_stress_layout_wraps_and_scrolls_to_field :: proc(t: ^testing.T) {
	context.allocator = ai_ui_test_reset()
	defer ai_ui_test_reset()
	if !testing.expect(t, ai_ui_fonts(), "fonts") do return
	win_os.get_clipboard = proc() -> string {return "pasted-line-with-an-unbroken-token-0123456789abcdefghijklmnopqrstuvwxyz"}

	_ = ai_ui_make_session(20, 2001)
	bridge := core.Caller{kind = .Panel, tab_id = 2001}
	url := strings.concatenate({"https://example.com/", strings.repeat("x", 141, context.temp_allocator)}, context.temp_allocator)
	md := strings.builder_make(context.temp_allocator)
	for i := 0; strings.builder_len(md) < core.ACTION_ITEM_CONTEXT_MAX - 700; i += 1 {
		fmt.sbprintf(&md, "## Section %d with a heading_that_has_an_unbroken_identifier_%d\n\n", i, i)
		fmt.sbprintf(&md, "123456789. The widest ordinal: %s\n\n", strings.repeat("o", 150, context.temp_allocator))
		fmt.sbprintf(&md, "> Quoted rationale for step %d.\n>\n> > Nested quote: keep_%s\n\n", i, strings.repeat("q", 150, context.temp_allocator))
		fmt.sbprintf(&md, "100. Hundredth item: verify_%s\n101. Next item\n    > quoted in a list item: %s\n\n", strings.repeat("v", 150, context.temp_allocator), strings.repeat("n", 150, context.temp_allocator))
		fmt.sbprintf(&md, "```\ncurl %s\n```\n\n", url)
		fmt.sbprintf(&md, "| column_one_header | column_two_header | column_three_header | column_four_header | column_five |\n|---|---|---|---|---|\n| a_long_cell_value_%d | b | c | d | e |\n\n", i)
	}
	testing.expectf(t, strings.builder_len(md) > 7000, "context is ~8 KB (%d bytes)", strings.builder_len(md))
	opts: [core.ACTION_ITEM_OPTIONS_MAX]core.Action_Item_Option_In
	for i in 0 ..< core.ACTION_ITEM_OPTIONS_MAX {
		opts[i] = {
			label       = fmt.tprintf("Option %d %s", i + 1, strings.repeat("L", 100, context.temp_allocator)),
			description = fmt.tprintf("%s and some words after it", strings.repeat("d", 300, context.temp_allocator)),
		}
	}
	r := core.run_command(core.Action_Items_Set{
		tab_id = 2001,
		items  = []core.Action_Item_In{{
			id = "ai-stress", title = "Stress: long everything", body = strings.to_string(md), mode = .Multi,
			options = opts[:], allow_free_text = true, default_plan = "Wait", status = .Open,
		}},
	}, bridge)
	if !testing.expect(t, r.ok, r.error) do return
	answer := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 16 do fmt.sbprintf(&answer, "Line %d: %s\n", i + 1, strings.repeat("w", 90, context.temp_allocator))

	// The text the last layout drew inside the card stays inside act_box, act_body and act_context
	// sideways; reports whether text holding want was among the text checked inside act_body.
	check_text :: proc(t: ^testing.T, vp: [2]f32, cmds: clay.ClayArray(clay.RenderCommand), want: string) -> bool {
		box := clay.GetElementData(clay.ID("act_box")).boundingBox
		body := clay.GetElementData(clay.ID("act_body")).boundingBox
		foot := clay.GetElementData(clay.ID("act_foot")).boundingBox
		ctx := clay.GetElementData(clay.ID("act_context")).boundingBox
		bx0, bx1 := box.x, box.x + box.width
		inside :: proc(b: clay.BoundingBox, x0, x1: f32) -> bool {return b.x >= x0 - 0.5 && b.x + b.width <= x1 + 0.5}
		seen := false
		for i in 0 ..< cmds.length {
			c := &cmds.internalArray[i]
			if c.zIndex < Z_MODAL || c.commandType != .Text do continue
			b := c.boundingBox
			s := string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length])
			testing.expectf(t, inside(b, bx0, bx1), "%v: text %q (%.1f..%.1f) inside act_box (%.1f..%.1f)", vp, s, b.x, b.x + b.width, bx0, bx1)
			if b.y >= body.y - 0.5 && b.y + b.height <= foot.y + 0.5 {
				testing.expectf(t, inside(b, body.x, body.x + body.width), "%v: body text %q (%.1f..%.1f) inside act_body (%.1f..%.1f)", vp, s, b.x, b.x + b.width, body.x, body.x + body.width)
				if want != "" && strings.contains(s, want) do seen = true
			}
			if b.y >= max(ctx.y, body.y) && b.y + b.height <= min(ctx.y + ctx.height, foot.y) { // the Markdown keeps to act_context's padding
				testing.expectf(t, inside(b, ctx.x + px(SP_2), ctx.x + ctx.width - px(SP_2)), "%v: context text %q (%.1f..%.1f) inside act_context (%.1f..%.1f)", vp, s, b.x, b.x + b.width, ctx.x + px(SP_2), ctx.x + ctx.width - px(SP_2))
			}
		}
		return seen
	}

	for vp in ([3][2]f32{{WINDOW_MIN_W, WINDOW_MIN_H}, {800, 600}, {1280, 800}}) {
		if !testing.expect(t, action_item_open_for(2001, "ai-stress"), "open") do return
		u := &action_item_ui
		tf_set(&u.field, strings.to_string(answer))
		delete(u.err, runtime.heap_allocator())
		u.err = strings.clone(fmt.tprintf("Could not deliver: %s", strings.repeat("E", 220, context.temp_allocator)), runtime.heap_allocator())
		cmds := ui_layout(vp.x, vp.y)
		cmds = ui_layout(vp.x, vp.y) // the scroll thumb appears once Clay knows the content height

		box := clay.GetElementData(clay.ID("act_box")).boundingBox
		body := clay.GetElementData(clay.ID("act_body")).boundingBox
		foot := clay.GetElementData(clay.ID("act_foot")).boundingBox
		bx0, bx1 := box.x, box.x + box.width
		inside :: proc(b: clay.BoundingBox, x0, x1: f32) -> bool {return b.x >= x0 - 0.5 && b.x + b.width <= x1 + 0.5}
		testing.expectf(t, check_text(t, vp, cmds, "Section 0"), "%v: the top of the context is checked", vp)
		ids := make([dynamic]clay.ElementId, 0, 16, context.temp_allocator)
		append(&ids, clay.ID("act_context"), clay.ID("act_plan"), clay.ID("actfield"))
		for i in 0 ..< core.ACTION_ITEM_OPTIONS_MAX do append(&ids, clay.ID("actopt", u32(i)))
		for id in ids {
			d := clay.GetElementData(id)
			testing.expectf(t, d.found && inside(d.boundingBox, body.x, body.x + body.width), "%v: %v box inside act_body", vp, id.stringId)
		}
		sc := clay.GetScrollContainerData(clay.ID("act_body"))
		testing.expectf(t, sc.found && sc.contentDimensions.height > body.height + 100, "%v: act_body scrolls (%.0f > %.0f)", vp, sc.contentDimensions.height, body.height)
		testing.expectf(t, foot.x >= bx0 - 0.5 && foot.x + foot.width <= bx1 + 0.5 && foot.y >= box.y && foot.y + foot.height <= box.y + box.height + 0.5, "%v: act_foot inside act_box", vp)
		for k in ([2]Action_Item_Hit_Kind{.Cancel, .Submit}) {
			b := clay.GetElementData(clay.ID("actbtn", u32(k))).boundingBox
			testing.expectf(t, inside(b, bx0, bx1) && b.y >= foot.y - 0.5 && b.y + b.height <= box.y + box.height + 0.5, "%v: %v button inside act_box", vp, k)
		}

		// scrolled to the last option, then to the answer's end: their text is checked too
		scroll_keep_visible(clay.ID("act_body"), clay.ID("actopt", u32(core.ACTION_ITEM_OPTIONS_MAX - 1)))
		_ = ui_layout(vp.x, vp.y)
		testing.expectf(t, check_text(t, vp, ui_layout(vp.x, vp.y), "dddd"), "%v: option descriptions are checked", vp)
		scroll_keep_visible(clay.ID("act_body"), clay.ID("actfield"))
		_ = ui_layout(vp.x, vp.y)
		testing.expectf(t, check_text(t, vp, ui_layout(vp.x, vp.y), "Line 16:"), "%v: the answer's 16th line is checked", vp)

		// Each way into the field scrolls it (its last line, as the caret is at the end) into view.
		field_end_visible :: proc() -> bool {
			b := clay.GetElementData(clay.ID("act_body")).boundingBox
			f := clay.GetElementData(clay.ID("actfield")).boundingBox
			return f.y + f.height <= b.y + b.height + 1 && f.y + f.height >= b.y + 40
		}
		to_top :: proc() {sc := clay.GetScrollContainerData(clay.ID("act_body")); sc.scrollPosition.y = 0}
		ktab := sapp.Event{type = .KEY_DOWN, key_code = .TAB}
		kenter := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
		kchar := sapp.Event{type = .CHAR, char_code = 'z'}
		kpaste := sapp.Event{type = .CLIPBOARD_PASTED}
		for how in ([5]string{"tab", "enter", "char", "paste", "ime"}) {
			u.focus = how == "tab" ? .Options : .Field
			to_top()
			_ = ui_layout(vp.x, vp.y)
			testing.expectf(t, !field_end_visible(), "%v %s: the field's end starts out of view", vp, how)
			switch how {
			case "tab":   _ = action_item_event(&ktab)
			case "enter": _ = action_item_event(&kenter)
			case "char":  _ = action_item_event(&kchar)
			case "paste": _ = action_item_event(&kpaste)
			case "ime":   action_item_on_ime_commit()
			}
			testing.expectf(t, u.focus == .Field && u.scroll_to_field, "%v %s: scroll_to_field set", vp, how)
			for _ in 0 ..< 4 do _ = ui_layout(vp.x, vp.y)
			testing.expectf(t, field_end_visible(), "%v %s: the field's end scrolled into view", vp, how)
			testing.expectf(t, !u.scroll_to_field, "%v %s: scroll_to_field settles", vp, how)
		}
		testing.expect(t, strings.contains(tf_text(&u.field), "pasted-line-with-an-unbroken-token"), "the paste landed")

		// the caret and delete keys keep the caret in view too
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
			testing.expectf(t, u.scroll_to_field, "%v %v (mods %x): scroll_to_field set", vp, k.key_code, k.modifiers)
			for _ in 0 ..< 4 do _ = ui_layout(vp.x, vp.y)
		}

		// a 60-line answer scrolled to its end; the caret goes to line 3, far above (off the window,
		// so no caret rect is drawn for it): that line scrolls into view
		long := strings.builder_make(context.temp_allocator)
		for i in 0 ..< 60 do fmt.sbprintf(&long, "Line %d: %s\n", i + 1, strings.repeat("w", 40, context.temp_allocator))
		tf_set(&u.field, strings.to_string(long))
		u.focus = .Field
		ai_want_field_scroll()
		for _ in 0 ..< 4 do _ = ui_layout(vp.x, vp.y)
		testing.expectf(t, field_end_visible(), "%v: the 60-line answer's end in view", vp)
		testing.expectf(t, clay.GetElementData(clay.ID("actfield")).boundingBox.height > clay.GetElementData(clay.ID("act_body")).boundingBox.height, "%v: the answer is taller than the body", vp)
		line_in_view :: proc(cmds: clay.ClayArray(clay.RenderCommand), want: string) -> bool {
			body := clay.GetElementData(clay.ID("act_body")).boundingBox
			for i in 0 ..< cmds.length {
				c := &cmds.internalArray[i]
				if c.commandType != .Text do continue
				s := string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length])
				b := c.boundingBox
				if strings.contains(s, want) && b.y >= body.y - 0.5 && b.y + b.height <= body.y + body.height + 0.5 do return true
			}
			return false
		}
		testing.expectf(t, !line_in_view(ui_layout(vp.x, vp.y), "Line 3:"), "%v: line 3 starts out of view", vp)
		f := &u.field
		f.cursor = strings.index(tf_text(f), "Line 3:") + len("Line 3: w") // the caret marker after the label
		f.anchor = f.cursor
		kright := sapp.Event{type = .KEY_DOWN, key_code = .RIGHT}
		_ = action_item_event(&kright)
		cmds = ui_layout(vp.x, vp.y)
		for _ in 0 ..< 4 do cmds = ui_layout(vp.x, vp.y)
		testing.expectf(t, line_in_view(cmds, "Line 3:"), "%v: the caret's line 3 scrolled into view", vp)
		testing.expectf(t, !u.scroll_to_field, "%v: and it settles", vp)
		action_item_close(save_draft = false)
	}
}

// PR 6 review: ai_caret_line (which line of the answer holds the caret, counted from the text when
// Clay draws no text for that line) agrees with the line Clay draws the caret on, for a long answer
// with no newlines (only word wrapping) and a long unbroken token (wrap_long_tokens breaks it).
@(test)
action_item_caret_line_matches_clay_word_wrap :: proc(t: ^testing.T) {
	context.allocator = ai_ui_test_reset()
	defer ai_ui_test_reset()
	if !testing.expect(t, ai_ui_fonts(), "fonts") do return
	_ = ai_ui_make_session(21, 2101)
	r := core.run_command(core.Action_Items_Set{tab_id = 2101, items = []core.Action_Item_In{{id = "ai-wrap", title = "Wrap", mode = .Open, status = .Open}}}, core.Caller{kind = .Panel, tab_id = 2101})
	if !testing.expect(t, r.ok, r.error) do return
	if !testing.expect(t, action_item_open_for(2101, "ai-wrap"), "open") do return
	u := &action_item_ui
	b := strings.builder_make(context.temp_allocator)
	words := [?]string{"alpha", "be", "gamma-delta", "e", "zeta", "theta_iota", "kappa", "lambda", "mu", "omicron"}
	for i in 0 ..< 120 {
		if i > 0 do strings.write_byte(&b, ' ')
		strings.write_string(&b, words[i % len(words)])
		if i == 60 do strings.write_string(&b, strings.repeat("x0123456789", 30, context.temp_allocator)) // unbroken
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
		if !testing.expectf(t, txt.found && u.caret_shown != "", "at %d: the field is drawn focused", at) do continue
		c, ok := multiline_caret_rect(cmds, u.caret_shown, u.caret_at)
		if !testing.expectf(t, ok, "at %d: Clay drew the caret's line", at) do continue
		clay_line := int((c[1] - txt.boundingBox.y) / c[3] + 0.5)
		est := ai_caret_line(u.caret_shown, u.caret_at, txt.boundingBox.width)
		testing.expectf(t, est == clay_line, "at %d: ai_caret_line %d, Clay's line %d", at, est, clay_line)
		lines_seen = max(lines_seen, clay_line)
	}
	testing.expectf(t, lines_seen >= 8 && !strings.contains(text, "\n"), "word wrapping alone made %d lines", lines_seen + 1)
	action_item_close(save_draft = false)
}
