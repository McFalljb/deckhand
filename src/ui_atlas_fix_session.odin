package main

// Open Fix Session for a core-stamped Case: an inline drawer on the Case's
// card (Atlas_Drawer_Fix_Session) that shows the full text atlas_fix_session_preview builds and
// "Fix in: [registered project ▾]" (its projects, the remembered one first). Open sends
// atlas_fix_session_open with the preview's hash and reads the direct reply (never broadcast): the
// new pi tab is focused with the text in its input, never submitted. A refused open (the Case
// changed since its preview, one still opening...) shows the core's reason and previews again, so
// the drawer always holds the text Open would send; nothing depends on the reason's wording.
// Changing the project previews again too.

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:strconv"
import "core:strings"
import "core"
import clay "../build/clay-odin"

// Page-scoped tracker for an in-flight confirmed isolated worktree preparation.
// Lives on atlas_page so closing the drawer or navigating to another Atlas view never drops
// Finished_Event or loses failure errors.
Atlas_Fix_Prep :: struct {
	active:  bool, // confirmed isolated worktree creation in flight
	async:   Client_Async, // separate-core initial reply for confirmed isolated open
	req_id:  u64, // core request_id whose Finished_Event finishes the isolated open
	link:    rawptr, // client.sock when queued (detects core link loss)
	case_id: string, // heap: Case whose isolated worktree is preparing
}

Atlas_Fix_State :: struct {
	arena:       virtual.Arena,
	arena_init:  bool,
	preview:     core.Atlas_Wire_Fix_Session_Preview, // in arena
	has_preview: bool,
	project_id:  u64, // Fix in: the picked project (0 = none yet)
	isolate:     bool, // opt-in: open in a new isolated sibling worktree (default false)
	seq:         u64, // the newest preview asked for (older replies go nowhere)
	note:        string, // heap: why it was previewed again, still opening, or an error
	note_err:    bool,
}

// True while any confirmed isolated worktree preparation is in flight (even if the drawer closed).
atlas_fix_prep_in_flight :: proc() -> bool {
	p := &atlas_page.fix_prep
	return p.active || p.async.active
}

// True while an isolated worktree preparation is specifically in flight for case_id.
atlas_fix_prep_for :: proc(case_id: string) -> bool {
	return atlas_fix_prep_in_flight() && case_id != "" && atlas_page.fix_prep.case_id == case_id
}

// True while a Fix Session open is in flight for case_id (or the currently open Fix Session drawer).
atlas_fix_opening :: proc(case_id := "") -> bool {
	if case_id != "" {
		return atlas_op_in_flight(.Fix_Session_Open, case_id) || atlas_fix_prep_for(case_id)
	}
	return atlas_op_in_flight(.Fix_Session_Open) || atlas_fix_prep_for(atlas_fix_drawer_case())
}

// Frees page-scoped isolated worktree tracker (atlas_page_cleanup / atlas_cases_cleanup ONLY —
// never called by atlas_drawer_clear / atlas_fix_reset).
atlas_fix_prep_cleanup :: proc() {
	p := &atlas_page.fix_prep
	client_async_drop(&p.async, abandon = false)
	atlas_load_str_set(&p.case_id, "")
	p^ = {}
}

// Frees the drawer's preview state (atlas_drawer_clear, atlas_cases_cleanup).
// Preserves page-scoped atlas_page.fix_prep so drawer/view navigation never drops Finished_Event.
atlas_fix_reset :: proc() {
	f := &atlas_cases.fix
	if f.arena_init do virtual.arena_destroy(&f.arena)
	atlas_load_str_set(&f.note, "")
	seq := f.seq
	f^ = {seq = seq + 1}
}

atlas_fix_drawer_open :: proc() -> bool {
	_, is := atlas_page.drawer.(Atlas_Drawer_Fix_Session)
	return is
}

atlas_fix_drawer_case :: proc() -> string {
	if d, is := atlas_page.drawer.(Atlas_Drawer_Fix_Session); is do return d.case_id
	return ""
}

// A note in the open drawer of this Case (nothing when it is closed or another Case's).
atlas_fix_set_note :: proc(case_id, msg: string, err := false) {
	if case_id == "" || atlas_fix_drawer_case() != case_id do return
	atlas_load_str_set(&atlas_cases.fix.note, msg)
	atlas_cases.fix.note_err = err
	app.redraw = true
}

@(private = "file")
atlas_fix_preview :: proc(case_id: string, project_id: u64, isolate := false) {
	f := &atlas_cases.fix
	f.seq += 1
	f.has_preview = false
	cid := strings.clone(case_id, context.temp_allocator)
	_ = atlas_op_start(.Fix_Session_Preview, core.Atlas_Fix_Session_Preview{case_id = cid, project_id = project_id, isolate = isolate}, key = cid, uval = f.seq)
}

atlas_fix_op_spec :: proc(kind: Atlas_Op_Kind) -> Atlas_Op_Spec {
	#partial switch kind {
	case .Fix_Session_Preview:
		return {on_done = atlas_fix_preview_done, on_fail = atlas_fix_preview_fail}
	case .Fix_Session_Open:
		return {invalidates = {.Cases}, on_done = atlas_fix_open_done, on_fail = atlas_fix_open_fail}
	}
	return {}
}

@(private = "file")
atlas_fix_preview_done :: proc(_: Atlas_Op_Kind, r: core.Result, key, _, _: string, seq: u64, _: bool) -> bool {
	f := &atlas_cases.fix
	if seq != f.seq || atlas_fix_drawer_case() != key do return true // closed, or asked again since
	next: virtual.Arena
	_ = virtual.arena_init_growing(&next)
	w: core.Atlas_Wire_Fix_Session_Preview
	if ok, _ := core.atlas_wire_decode(r.data, &w, virtual.arena_allocator(&next)); !ok {
		virtual.arena_destroy(&next)
		atlas_fix_set_note(key, "Could not read the preview", err = true)
		return true
	}
	if f.arena_init do virtual.arena_destroy(&f.arena)
	f.arena, f.arena_init = next, true
	f.preview, f.has_preview = w, true
	if f.project_id == 0 {
		picked := w.project_id != 0 ? w.project_id : w.suggested_project_id
		if picked != 0 {
			f.project_id = picked
			if f.isolate && !w.isolate.ready && w.project_id == 0 {
				atlas_fix_preview(key, f.project_id, true)
				app.redraw = true
				return true
			}
		}
	}
	app.redraw = true
	return true
}

@(private = "file")
atlas_fix_preview_fail :: proc(_: Atlas_Op_Kind, r: core.Result, key, _, _: string, seq: u64, _: bool) -> bool {
	if seq != atlas_cases.fix.seq || atlas_fix_drawer_case() != key do return true
	atlas_fix_set_note(key, r.error != "" ? r.error : "Could not build the Fix Session text", err = true)
	return true
}

@(private = "file")
atlas_fix_open_done :: proc(_: Atlas_Op_Kind, r: core.Result, key, _, _: string, _: u64, _: bool) -> bool {
	w: core.Atlas_Wire_Fix_Session_Open
	_ = atlas_decode_temp(r.data, &w)
	if w.tab_id != 0 do ui_do(core.Focus_Tab{w.tab_id}) // its text is pasted, never submitted (w.submits is false)
	if atlas_fix_drawer_case() == key do atlas_drawer_clear()
	toast_show("Fix Session opened. Its text is in the pi input, not sent: read it, then press Enter.")
	return true
}

@(private = "file")
atlas_fix_open_fail :: proc(_: Atlas_Op_Kind, r: core.Result, key, _, _: string, _: u64, _: bool) -> bool {
	if !r.ok && r.error == "needs_confirmation" {
		atlas_fix_set_note(key, "Confirm in the bar above to create the isolated worktree.")
		return true
	}
	msg := r.error != "" ? r.error : "The Fix Session did not open"
	if atlas_fix_drawer_case() != key {
		toast_show(msg, err = true)
		return true
	}
	atlas_fix_set_note(key, fmt.tprintf("Not opened: %s. The text below is current: read it, then open again.", strings.trim_right(msg, ".")), err = true)
	atlas_fix_preview(key, atlas_cases.fix.project_id, atlas_cases.fix.isolate) // a preview only reads: safe after any refusal
	return true
}

// Called from main.odin:confirm_pending when the user confirms an isolated Fix Session open.
atlas_fix_confirm_open :: proc(cmd: core.Atlas_Fix_Session_Open) {
	p := &atlas_page.fix_prep
	if atlas_fix_prep_in_flight() {
		toast_show("Another isolated worktree is already preparing; wait for it to finish.", err = true)
		return
	}
	p.active = true
	p.req_id = 0
	p.link = nil
	atlas_load_str_set(&p.case_id, cmd.case_id)
	atlas_fix_set_note(cmd.case_id, "Preparing worktree…")
	app.redraw = true
	if client_separate() {
		_, _, err := client_async_start(&p.async, cmd)
		if err != "" {
			atlas_fix_prep_finish(core.fail(err))
		}
		return
	}
	r, rid := ui_send_user_cmd(cmd, PANEL_ACTION_WAIT)
	atlas_fix_prep_first(r, rid)
}

@(private = "file")
atlas_fix_prep_first :: proc(r: core.Result, rid: u64) {
	p := &atlas_page.fix_prep
	if !r.ok || !r.pending {
		atlas_fix_prep_finish(r)
		return
	}
	if rid == 0 {
		atlas_fix_prep_finish(core.fail("could not track isolated worktree preparation (missing request id)"))
		return
	}
	p.req_id = rid
	p.link = client_separate() ? rawptr(client.sock) : nil
	app.redraw = true
}

// Finishes an isolated Fix Session open (either from Finished_Event or immediate error/result).
atlas_fix_prep_finish :: proc(r: core.Result) {
	p := &atlas_page.fix_prep
	f := &atlas_cases.fix
	cid := strings.clone(p.case_id, context.temp_allocator)
	client_async_drop(&p.async)
	p.active = false
	p.req_id = 0
	p.link = nil
	atlas_load_str_set(&p.case_id, "")
	if r.ok && !r.pending {
		w: core.Atlas_Wire_Fix_Session_Open
		_ = atlas_decode_temp(r.data, &w)
		// Never steal focus if the user switched away from Atlas, switched to another Atlas view,
		// focused another widget (e.g. command palette/filter), or closed this Fix Session drawer:
		// typing Enter elsewhere must never accidentally submit the Fix Session prompt.
		same_drawer := cid != "" && atlas_fix_drawer_case() == cid
		av, has_av := atlas_active_view()
		still_viewing := same_drawer && has_av && av == .Insights && state.focus_widget == ""
		if same_drawer do atlas_drawer_clear()
		if still_viewing {
			if w.tab_id != 0 do ui_do(core.Focus_Tab{w.tab_id}) // pasted text is never submitted
			toast_show("Isolated Fix Session opened. Its text is in the pi input, not sent: read it, then press Enter.")
		} else {
			toast_show("Isolated Fix Session ready in the sidebar (not focused while you work here). Its text is in its pi input, not sent.")
		}
		atlas_res_refresh(.Cases)
		app.redraw = true
		return
	}
	raw := r.error != "" ? strings.trim_right(r.error, ".") : "Isolated worktree preparation failed"
	msg := fmt.tprintf("Worktree preparation failed: %s. Any partial files were kept (not deleted); inspect or remove them via Worktree Cleanup before retrying.", raw)
	if cid != "" && atlas_fix_drawer_case() == cid {
		atlas_fix_set_note(cid, msg, err = true)
		atlas_fix_preview(cid, f.project_id, f.isolate)
	} else {
		toast_show(msg, err = true)
	}
	app.redraw = true
}

// Per-frame poll for separate-core isolated worktree preparation (called from atlas_cases_tick).
atlas_fix_tick :: proc() -> bool {
	p := &atlas_page.fix_prep
	changed := false
	if p.async.active {
		rid := client.pending[p.async.req_id] or_else 0
		status, r := client_async_poll(&p.async, ATLAS_ACTION_TIMEOUT)
		#partial switch status {
		case .Done:
			atlas_fix_prep_first(r, rid)
			changed = true
		case .Lost:
			atlas_fix_prep_finish(core.fail(LOST_NOTE))
			changed = true
		case .Timed_Out:
			atlas_fix_prep_finish(core.fail("timed out waiting for Deckhand's background core"))
			changed = true
		}
	}
	if p.active && p.req_id != 0 && p.link != nil {
		if rawptr(client.sock) != p.link || client.lost {
			atlas_fix_prep_finish(core.fail("connection to Deckhand core was lost while preparing the worktree"))
			changed = true
		}
	}
	return changed
}

@(private = "file")
atlas_fix_project_label :: proc(id: u64) -> string {
	if id == 0 do return "Choose a project"
	for p in atlas_cases.fix.preview.projects do if p.project_id == id do return p.remembered ? fmt.tprintf("%s (remembered)", p.label) : p.label
	if p := core.find_project(id); p != nil do return core.project_display(p^)
	return "Selected project"
}

@(private = "file")
atlas_fix_open_project_picker :: proc(anchor: [4]f32) {
	f := &atlas_cases.fix
	opts := make([dynamic]Picker_Option, 0, len(f.preview.projects), context.temp_allocator)
	for p in f.preview.projects {
		append(&opts, Picker_Option{
			id      = fmt.tprintf("%d", p.project_id),
			label   = p.label,
			detail  = p.remembered ? "Remembered for this target" : "",
			checked = f.project_id == p.project_id,
		})
	}
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		id, ok := strconv.parse_u64(val)
		cid := atlas_fix_drawer_case()
		if !ok || id == 0 || cid == "" || atlas_cases.invalidated do return
		known := false
		for p in atlas_cases.fix.preview.projects do if p.project_id == id do known = true
		if !known do return
		atlas_cases.fix.project_id = id
		atlas_fix_set_note(cid, "")
		atlas_fix_preview(cid, id, atlas_cases.fix.isolate)
		app.redraw = true
	}
	picker_open_with({
		mode        = .Single,
		kind        = .Custom,
		cb          = {on_pick = on_pick},
		anchor      = anchor,
		searchable  = true,
		placeholder = "Filter projects…",
		empty_text  = "No registered projects",
		min_w       = 260,
		max_w       = 420,
	}, opts[:])
}

// The drawer, under its Case's buttons.
atlas_fix_drawer :: proc(d: Atlas_Drawer_Fix_Session, w: f32) {
	th := theme()
	f := &atlas_cases.fix
	iw := max(px(60), w - px(2 * SP_2))
	opening := atlas_fix_opening(d.case_id)
	if clay.UI(clay.ID("atlas_fix_drawer"))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_panel, border_col = with_alpha(th.accent, 0.55))) {
		clay.Text("Open Fix Session", txt_single(th.text, WEIGHT_BOLD))
		atlas_wrap_text("Opens a new pi tab in the project you pick, with this text in its input. Nothing is sent until you press Enter there.", iw, th.text_muted, 3)
		proj_lbl := fmt.tprintf("Fix in: %s ▾", atlas_fix_project_label(f.project_id))
		proj_lbl = clip(proj_lbl, max(px(40), iw - px(2 * SP_2 + 4)), FONT_UI_SMALL) // the pill pads it
		atlas_cases_btn(clay.ID("atlas_fix_project"), proj_lbl, {what = .Case_Fix_Project_Pick}, disabled = !f.has_preview || len(f.preview.projects) == 0 || opening)
		if f.has_preview && len(f.preview.projects) == 0 {
			atlas_wrap_text("No registered projects to open it in. Add the project in the sidebar first.", iw, th.waiting, 2)
		}
		iso_lbl := f.isolate ? "[x] Open in a new isolated worktree" : "[ ] Open in a new isolated worktree"
		iso_lbl = clip(iso_lbl, max(px(40), iw - px(2 * SP_2 + 4)), FONT_UI_SMALL)
		atlas_cases_btn(clay.ID("atlas_fix_isolate"), iso_lbl, {what = .Case_Fix_Isolate_Toggle}, active = f.isolate, disabled = !f.has_preview || opening)
		if f.isolate && f.has_preview {
			iso := f.preview.isolate
			if iso.ready {
				short_sha := len(iso.base_sha) >= 12 ? iso.base_sha[:12] : iso.base_sha
				atlas_wrap_text(fmt.tprintf("Destination: %s", iso.destination), iw, th.text_secondary, 3)
				atlas_wrap_text(fmt.tprintf("Branch: %s  (base %s @ %s)", iso.branch, iso.base_branch, short_sha), iw, th.text_secondary, 3)
				if iso.prior_state == "failed" {
					perr := iso.prior_error != "" ? iso.prior_error : "previous preparation did not finish"
					atlas_wrap_text(fmt.tprintf("Prior worktree attempt failed (partial files were not deleted): %s", perr), iw, th.waiting, 3)
				}
			} else {
				why := iso.reason != "" ? iso.reason : "Isolated worktree is not available for this project"
				ui_err_line(why, iw, max_lines = 4)
				if (iso.prior_state == "failed" || iso.prior_state == "preparing") && iso.prior_error != "" {
					atlas_wrap_text(fmt.tprintf("Partial recovery note (files were kept, never auto-deleted): %s", iso.prior_error), iw, th.waiting, 3)
				}
			}
		}
		if f.note != "" {
			if f.note_err do ui_err_line(f.note, iw, max_lines = 4)
			else do atlas_wrap_text(f.note, iw, th.waiting, 3)
		}
		atlas_wrap_text("The text a new pi session's input is pre-filled with:", iw, th.text_secondary, 2)
		if clay.UI(clay.ID("atlas_fix_prompt"))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))}, backgroundColor = cc(th.bg_app), cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM))}) {
			if f.has_preview {
				atlas_wrap_block(f.preview.prompt, iw - px(2 * SP_2), th.text_secondary, FONT_MONO)
			} else if !f.note_err || atlas_op_in_flight(.Fix_Session_Preview, d.case_id) {
				clay.Text("Building the text…", txt_single(th.text_muted, FONT_UI_SMALL))
			}
		}
		can_open := f.has_preview && f.project_id != 0 && !opening && (!f.isolate || f.preview.isolate.ready)
		open_lbl := f.isolate ? (opening ? "Preparing worktree…" : "Open in a new isolated worktree") : (opening ? "Opening…" : "Open Fix Session")
		acts := [2]Atlas_Case_Action{
			{id = clay.ID("atlas_fix_open"), label = open_lbl, hit = {what = .Case_Fix_Open}, active = can_open, disabled = !can_open},
			{id = clay.ID("atlas_fix_cancel"), label = "Cancel", hit = {what = .Case_Drawer_Close}, disabled = opening},
		}
		atlas_cases_actions(acts[:], iw)
	}
}

atlas_fix_click :: proc(h: Hit_Atlas) -> bool {
	f := &atlas_cases.fix
	#partial switch h.what {
	case .Case_Fix_Preview:
		c := atlas_case_at(h.idx)
		if c == nil || !c.core_stamped || c.unverified_source do break // Unverified source: no Fix Session
		if atlas_fix_drawer_case() == c.case_id {
			if !atlas_fix_opening(c.case_id) do atlas_drawer_clear() // its button again: closed
			break
		}
		if atlas_fix_opening(atlas_fix_drawer_case()) do break // its reply decides first
		if !atlas_cases_drawer_mine() {
			toast_show(ATLAS_CASES_OTHER_FORM, err = true) // another view's form stays (closed with Esc or its Cancel)
			break
		}
		cid := strings.clone(c.case_id, context.temp_allocator)
		atlas_drawer_set(Atlas_Drawer_Fix_Session{case_id = strings.clone(cid, runtime.heap_allocator())})
		atlas_fix_preview(cid, 0, false)
	case .Case_Fix_Project_Pick:
		if f.has_preview && len(f.preview.projects) > 0 && !atlas_fix_opening(atlas_fix_drawer_case()) {
			atlas_fix_open_project_picker(anchor_of(clay.ID("atlas_fix_project"), app.pointer))
		}
	case .Case_Fix_Isolate_Toggle:
		cid := atlas_fix_drawer_case()
		if cid == "" || !f.has_preview || atlas_fix_opening(cid) do break
		f.isolate = !f.isolate
		atlas_fix_set_note(cid, "")
		atlas_fix_preview(cid, f.project_id, f.isolate)
	case .Case_Fix_Open:
		cid := atlas_fix_drawer_case()
		if cid == "" || !f.has_preview || f.project_id == 0 || atlas_fix_opening(cid) do break
		if f.isolate && !f.preview.isolate.ready do break
		cid = strings.clone(cid, context.temp_allocator)
		hash := strings.clone(f.preview.prompt_hash, context.temp_allocator)
		atlas_fix_set_note(cid, "")
		_ = atlas_op_start(.Fix_Session_Open, core.Atlas_Fix_Session_Open{case_id = cid, project_id = f.project_id, expected_prompt_hash = hash, isolate = f.isolate}, key = cid)
	case:
		return false
	}
	app.redraw = true
	return true
}
