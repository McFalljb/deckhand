package main

// A local pointer mode, independent of the focused session and of Lua popup focus.
// Hover borrows the committed layout. Only a click snapshots strings across frames.
import "base:runtime"
import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core"
import lua "lua_sandbox"
import "uiir"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

inspect: struct {
	on, choosing, review, composing: bool,
	session, remembered, editing: u64,
	hover: uiir.Node_Id,
	box: [4]f32,
	label, bar, queue: [256]u8,
	label_len, offset: int,
	pick: core.Command,
	field: Text_Field,
	starting: bool,
	async: Client_Async,
	request: u64,
	sock: rawptr,
}

inspect_cancel :: proc() {
	if inspect.pick != nil do core.command_free(inspect.pick, runtime.heap_allocator())
	inspect.pick = nil
	inspect.composing, inspect.editing = false, 0
	delete(inspect.field.buf)
	inspect.field = {}
}

inspect_toggle :: proc() {
	app.redraw = true
	if inspect.on {
		client_async_drop(&inspect.async)
		inspect_cancel()
		inspect = {remembered = inspect.remembered}
		return
	}
	inspect.on = true
	if inspect.remembered == 0 do inspect.session = core.inspect_default(core.ui_host_ui_dir_find())
	else if find_session(inspect.remembered) != nil do inspect.session = inspect.remembered
	inspect.choosing = inspect.session == 0
}

inspect_new_session :: proc(p: ^core.Project) -> (core.Command, bool) {
	if p == nil || p.id == 0 || p.group != .Projects do return nil, false
	for choice in core.new_session_choices(p, "") {
		if h, ok := core.harness_of(choice.cmd); ok && h != .Copilot && h != .Agy do return choice.cmd, true
	}
	return nil, false
}

// The top painted layer wins (a popup over a button, for instance). Within
// it consider even disabled and non-actionable nodes, in reverse paint order.
inspect_hit :: proc(s: ^UI_Tree_State, x, y: f32) -> (u32, [4]f32) {
	if s == nil || s.tree == nil do return 0, {}
	_, layer := surface_hit_at(x, y, false)
	owner := uiir.Node_Id(0)
	if layer >= 2 do owner = surface_registry.layers[layer].owner
	for i := len(s.tree.nodes) - 1; i > 0; i -= 1 {
		it, ok := s.items[s.tree.nodes[i].id]
		if !ok || it.culled || it.owner != owner do continue
		r, found := uit_box(it.elem)
		if !found || !rect_has(r, x, y) do continue
		for k := it.clip; k >= 0; k = s.clips[k].parent {
			bounds, _ := uit_box(s.clips[k].elem)
			r = uit_meet(r, bounds)
		}
		if rect_has(r, x, y) do return u32(i), r
	}
	return 0, {}
}

inspect_point :: proc(s: ^UI_Tree_State, x, y: f32, pick: bool) {
	i, box := inspect_hit(s, x, y)
	inspect.box = box
	if i == 0 {inspect.hover = 0; return}
	t := s.tree
	n := &t.nodes[i]
	if !pick && inspect.hover == n.id do return
	inspect.hover = n.id
	component := "deckhand.root"
	if b := ui_bridge_live; b != nil && b.host.cur != nil && n.component > 0 && int(n.component) <= len(b.host.cur.components) {
		component = b.host.cur.components[n.component - 1].id
	}
	str := uiir.node_strs(t, n)
	key := str.key
	surface_name: [144]u8
	if n.kind == .Surface {
		// Never capture the contents (including a terminal's selection or editor draft).
		kind := uiir.SURFACE_KIND_NAMES[n.surface.kind]
		id, title := n.surface.view, ""
		if n.surface.view_kind == 2 {
			for &doc in state.docs do if u64(doc.id) == id {
				title = filepath.base(doc.path)
				if len(doc.tabs) > 0 do id = doc.tabs[0]
				break
			}
		} else if _, tab, _ := find_tab(id); tab != nil do title = tab.title
		key = fmt.bprintf(surface_name[:], "%s · #%d %s", kind, id, core.cut_utf8(title, 64))
		str.label, str.text = key, ""
	}
	inspect.label_len = len(fmt.bprintf(inspect.label[:], "%s › %s", core.cut_utf8(component, 80), core.cut_utf8(key, 140)))
	if !pick do return
	path := ""
	for at := i; at != 0; at = t.nodes[at].parent {
		k := core.cut_utf8(uiir.str_get(t, t.nodes[at].key), 104)
		path = path == "" ? k : fmt.tprintf("%s/%s", k, path)
	}
	role, tone := uiir.NODE_KIND_NAMES[n.kind], ""
	if n.sem.role > 0 && int(n.sem.role) < len(lua.UI_ROLE_NAMES) do role = lua.UI_ROLE_NAMES[n.sem.role]
	if int(n.style.tone) < len(lua.UI_TONE_NAMES) do tone = lua.UI_TONE_NAMES[n.style.tone]
	p := t.providers[n.provider]
	if n.kind == .Field || n.kind == .Native do str.text = ""
	c := core.Inspect_Comment{
		component = core.cut_utf8(component, 56), provider = fmt.tprintf("%s:%s", core.enum_wire_name(p.trust), core.cut_utf8(uiir.str_get(t, p.id), 32)),
		file = core.cut_utf8(str.file, 128), path = core.inspect_key_path(path), role = role,
		label = core.cut_utf8(str.label, 48), visible = core.cut_utf8(str.text, 56), client = "native",
		props = fmt.tprintf("tone=%s disabled=%v selected=%v", tone, .Disabled in n.flags, .Selected in n.flags),
		width = int(ui_win_w / max(app.dpi, 1)), height = int(ui_win_h / max(app.dpi, 1)),
	}
	inspect.pick = core.command_clone(c, runtime.heap_allocator())
	inspect.composing = true
}

inspect_save :: proc() {
	text := core.cut_utf8(tf_text(&inspect.field), core.COMMENT_TEXT_MAX)
	cmd: core.Command
	if inspect.editing != 0 {
		cmd = core.Comment_Edit{comment_id = inspect.editing, text = text}
	} else {
		if find_session(inspect.session) == nil {inspect.choosing = true; return}
		pick := inspect.pick.(core.Inspect_Comment)
		pick.session, pick.text = inspect.session, text
		cmd = pick
	}
	inspect_submit(cmd, false)
}

// Keep the draft until the core accepts it. A forwarded session creation
// returns the packed id only in its matching Finished event.
inspect_submit :: proc(cmd: core.Command, starting: bool) {
	inspect.starting, inspect.sock = starting, rawptr(client.sock)
	r, ready, err := client_async_start(&inspect.async, cmd, out_req_id = &inspect.request)
	if err != "" do inspect_result(core.fail(err))
	else if ready do inspect_result(r)
}

inspect_result :: proc(r: core.Result) {
	app.redraw = true
	if r.pending && inspect.request != 0 do return
	inspect.request = 0
	if !r.ok {toast_show(r.error, true); return}
	if inspect.starting {
		if r.created_id == 0 {toast_show("No session was created", true); return}
		inspect.session, inspect.remembered, inspect.choosing = r.created_id, r.created_id, false
	} else do inspect_cancel()
}

inspect_poll :: proc() {
	if inspect.async.active {
		id := client.pending[inspect.async.req_id] or_else 0
		status, r := client_async_poll(&inspect.async)
		if status == .Done {
			inspect.request = id
			inspect_result(r)
		} else if status == .Lost || status == .Timed_Out do inspect_result(core.fail("Could not reach Deckhand’s core"))
	}
	if inspect.request != 0 && (client.lost || inspect.sock != rawptr(client.sock)) do inspect_result(core.fail(LOST_NOTE))
}

// Include the machine bits: machines can both have a session numbered 9.
inspect_seed :: proc(id: u64) -> u32 {return u32(id) ~ u32(core.id_machine(id)) * 0x9e3779b9}

inspect_rows :: proc() -> int {return max(1, int((ui_win_h - px(112)) / px(42)))}

inspect_press :: proc(s: ^UI_Tree_State, x, y: f32) {
	hit :: proc(id: string, x, y: f32) -> bool {return inside(clay.ID(id), x, y)}
	sess := find_session(inspect.session)
	switch {
	case hit("inspect_exit", x, y): inspect_toggle()
	case hit("inspect_dest", x, y):
		if inspect.editing != 0 do return
		inspect.choosing, inspect.review, inspect.offset = !inspect.choosing, false, 0
	case hit("inspect_send", x, y):
		if sess != nil && (sess.machine != 0 || core.comments_open_count(sess) > 0) do ui_do_menu(core.Comments_Send_Now{session = sess.id}, "Send now")
	case hit("inspect_review", x, y):
		if inspect.composing || sess != nil && sess.machine != 0 do return
		inspect.review, inspect.choosing, inspect.offset = !inspect.review, false, 0
	case inspect.choosing || (inspect.review && !inspect.composing):
		if hit("inspect_prev", x, y) {inspect.offset = max(0, inspect.offset - inspect_rows()); return}
		if hit("inspect_next", x, y) {inspect.offset += inspect_rows(); return}
		if inspect.choosing {
			id: u64
			for &os in state.open_sessions do if os.agent != .Files && inside(clay.ID("inspect_session", inspect_seed(os.id)), x, y) do id = os.id
			for &p in state.projects do if p.group == .Projects && inside(clay.ID("inspect_new", inspect_seed(p.id)), x, y) {
				inspect.session = 0 // a refusal must not leave Save pointing at the previous choice
				cmd, ok := inspect_new_session(&p)
				if !ok {toast_show(core.NO_HARNESS, true); return}
				inspect_submit(cmd, true)
				return
			}
			if id != 0 do inspect.session, inspect.remembered = id, id
			inspect.choosing = false
		} else if sess != nil {
			for &c in sess.comments {
				if inside(clay.ID("inspect_delete", u32(c.id)), x, y) {ui_do_checked(core.Comment_Delete{comment_id = c.id}, "Delete comment"); return}
				if inside(clay.ID("inspect_edit", u32(c.id)), x, y) {
					inspect.editing, inspect.composing = c.id, true
					tf_set(&inspect.field, c.text)
					return
				}
			}
		}
	case inspect.composing:
		if hit("inspect_save", x, y) do inspect_save()
		else if hit("inspect_cancel", x, y) do inspect_cancel()
	case !hit("inspect_bar", x, y): inspect_point(s, x, y, true)
	}
}

inspect_event :: proc(s: ^UI_Tree_State, e: ^sapp.Event) -> bool {
	if !inspect.on do return false
	if e.type == .KEY_DOWN && e.key_code == .ESCAPE {inspect_toggle(); return true}
	if inspect.async.active || inspect.request != 0 {
		#partial switch e.type {
		case .MOUSE_MOVE, .MOUSE_DOWN, .MOUSE_UP, .MOUSE_SCROLL, .CHAR, .CLIPBOARD_PASTED, .KEY_DOWN: return true
		}
	}
	#partial switch e.type {
	case .KEY_DOWN:
		if !inspect.composing do return false
		if e.key_code == .ENTER || e.key_code == .KP_ENTER {inspect_save(); return true}
		return tf_edit_key(&inspect.field, e) || e.modifiers & sapp.MODIFIER_SUPER == 0 || e.key_code == .V
	case .CHAR:
		if !inspect.composing do return false
		if len(inspect.field.buf) < core.COMMENT_TEXT_MAX do tf_char(&inspect.field, e)
	case .CLIPBOARD_PASTED:
		if !inspect.composing do return false
		tf_insert(&inspect.field, core.cut_utf8(clipboard_text(), core.COMMENT_TEXT_MAX))
	case .MOUSE_MOVE, .MOUSE_DOWN:
		x, y := e.mouse_x, e.mouse_y
		app.pointer = {x, y}
		if e.type == .MOUSE_DOWN {
			if e.mouse_button == .LEFT do inspect_press(s, x, y)
		} else if !inspect.composing && !inspect.choosing && !inspect.review do inspect_point(s, x, y, false)
	case .MOUSE_UP, .MOUSE_SCROLL, .MOUSE_ENTER, .MOUSE_LEAVE, .FILES_DROPPED:
	case: return false
	}
	return true
}

inspect_title :: proc(s: ^core.Open_Session) -> string {
	if s == nil do return "Choose session"
	if s.home do return "Atlas"
	return fmt.tprintf("%s · #%d", s.title != "" ? s.title : "Session", s.id)
}

inspect_bar_height :: proc() -> f32 {return max(px(48), font.sets[.UI].line_h + px(24))}

inspect_layout :: proc(w, h: f32) {
	// Claim the layer for painting above native surfaces, without adding hit
	// regions that would obscure the tree we are inspecting.
	layer_open(.Tooltip, shadow_node(clay.ID("inspect_bar")), false, false)
	for id in ([]string{"inspect_box", "inspect_label", "inspect_composer", "inspect_list"}) do layer_claim(shadow_node(clay.ID(id)))
	layer_close()
	th := theme()
	sess := find_session(inspect.session)
	count := core.comments_open_count(sess)
	remote := sess != nil && sess.machine != 0
	review := fmt.bprintf(inspect.queue[:], "Review (%d)", count)
	if remote {
		review = "Review on other machine"
		for &m in state.machines do if m.no == sess.machine do review = fmt.bprintf(inspect.queue[:], "Review on %s", m.name[:text_fit(m.name, px(120), .UI)])
	}
	row := clay.LayoutConfig{sizing = {clay.SizingFit(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), childAlignment = {y = .Center}}
	box := inspect.box
	if inspect.hover != 0 && !inspect.choosing && !inspect.review {
		if clay.UI(clay.ID("inspect_box"))({layout = {sizing = {clay.SizingFixed(box.z), clay.SizingFixed(box.w)}},
			floating = {attachTo = .Root, offset = {box.x, box.y}, zIndex = Z_TOOLTIP},
			backgroundColor = cc(with_alpha(th.accent, 0.10)), border = {color = cc(th.accent), width = clay.BorderOutside(pu(2))}}) {}
		if !inspect.composing {
			label := string(inspect.label[:inspect.label_len])
			place := place_popover(box, text_w(label) + px(24), px(36), w, h)
			if clay.UI(clay.ID("inspect_label"))({layout = row, backgroundColor = cc(th.accent), floating = {attachTo = .Root, offset = {place.x, place.y}, zIndex = Z_TOOLTIP}}) {
				clay.TextDynamic(label, txt_single(th.text_on_accent))
			}
		}
	}
	if inspect.composing && !inspect.choosing {
		place := place_popover(box, px(420), px(122), w, h)
		card := row
		card.layoutDirection, card.sizing.width = .TopToBottom, clay.SizingFixed(place.w)
		if clay.UI(clay.ID("inspect_composer"))({layout = card, backgroundColor = cc(th.bg_elevated), floating = {attachTo = .Root, offset = {place.x, max(px(52), place.y)}, zIndex = Z_TOOLTIP}}) {
			clay.TextDynamic(clip(inspect.editing != 0 ? "Edit comment" : string(inspect.label[:inspect.label_len]), place.w - px(20)), txt_single(th.text))
			ui_text_input({box_id = clay.ID("inspect_input"), text_id = clay.ID("inspect_text"), field = &inspect.field, placeholder = "Comment for the agent…", width = place.w - px(20), focused = true})
			if clay.UI()({layout = {childGap = pu(SP_2)}}) {
				ui_button(clay.ID("inspect_cancel"), "Cancel")
				ui_button(clay.ID("inspect_save"), "Save", .Primary)
			}
		}
	}
	bar := row
	bar.sizing = {clay.SizingFixed(w), clay.SizingFixed(inspect_bar_height())}
	bar.childAlignment.x = .Right // keep the traffic lights clear
	if clay.UI(clay.ID("inspect_bar"))({layout = bar, backgroundColor = cc(th.bg_elevated), floating = {attachTo = .Root, zIndex = Z_TOOLTIP}}) {
		dest := "Choose session"
		if sess != nil {
			title := sess.title != "" ? core.cut_utf8(sess.title, 160) : "Session"
			dest = sess.home ? "Atlas" : title[:text_fit(title, px(180), .UI)]
		}
		caption := "Comments go to: Choose session ▾"
		if sess != nil do caption = fmt.bprintf(inspect.bar[:], "Comments go to: %s · #%d ▾", dest, core.id_local(sess.id))
		ui_button(clay.ID("inspect_dest"), caption)
		if remote do clay.TextDynamic(review, txt_single(th.text_muted))
		else do ui_button(clay.ID("inspect_review"), review)
		ui_button(clay.ID("inspect_send"), "Send now", remote || count > 0 ? .Primary : .Secondary)
		ui_button(clay.ID("inspect_exit"), "Done")
	}
	if !inspect.choosing && (!inspect.review || inspect.composing) do return
	list := row
	list.layoutDirection = .TopToBottom
	if clay.UI(clay.ID("inspect_list"))({layout = list, backgroundColor = cc(th.bg_elevated), floating = {attachTo = .Root, offset = {0, inspect_bar_height()}, zIndex = Z_TOOLTIP}}) {
		i, last := 0, inspect.offset + inspect_rows()
		if inspect.choosing {
			for &s in state.open_sessions do if s.agent != .Files {
				if i >= inspect.offset && i < last do ui_button(clay.ID("inspect_session", inspect_seed(s.id)), clip(inspect_title(&s), px(410)))
				i += 1
			}
			for &p in state.projects do if p.group == .Projects && p.id != 0 {
				if i >= inspect.offset && i < last do ui_button(clay.ID("inspect_new", inspect_seed(p.id)), clip(fmt.tprintf("New session in %s", core.project_name(p)), px(410)))
				i += 1
			}
		} else if sess != nil {
			for &c in sess.comments {
				if i >= inspect.offset && i < last {
					if clay.UI()({layout = {childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						clay.TextDynamic(clip(c.what, px(156)), txt_single(th.text_muted))
						clay.TextDynamic(clip(c.text, px(246)), txt_single(th.text))
						ui_button(clay.ID("inspect_edit", u32(c.id)), "Edit")
						ui_button(clay.ID("inspect_delete", u32(c.id)), "Delete")
					}
				}
				i += 1
			}
		}
		if i == 0 do clay.TextDynamic(inspect.choosing ? "No sessions or projects" : "No comments", txt_single(th.text_muted))
		if clay.UI()({layout = {childGap = pu(SP_2)}}) {
			if inspect.offset > 0 do ui_button(clay.ID("inspect_prev"), "Previous")
			if i > last do ui_button(clay.ID("inspect_next"), "Next")
		}
	}
}
