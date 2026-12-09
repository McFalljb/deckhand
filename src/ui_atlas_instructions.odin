package main

// Atlas Instructions section: Global AGENTS.md, per-harness overrides, effective preview,
// discovered native instruction files, and native instruction adoption.

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core"
import clay "../build/clay-odin"

ATLAS_HARNESS_COUNT :: 5
ATLAS_HARNESS_KEYS := [ATLAS_HARNESS_COUNT]string{"pi", "claude", "codex", "agy", "copilot"}

Atlas_Inst_Adopt_Op :: enum u8 {
	None,
	Preview,
	Confirm,
}

atlas_inst_harness :: proc(hi: int) -> ^core.Atlas_Wire_Harness_Instructions {
	hs := &atlas_page.instructions.harnesses
	switch hi {
	case 0: return &hs.pi
	case 1: return &hs.claude
	case 2: return &hs.codex
	case 3: return &hs.agy
	case 4: return &hs.copilot
	}
	return &hs.pi
}

atlas_inst_harness_by_key :: proc(key: string) -> ^core.Atlas_Wire_Harness_Instructions {
	for hk, hi in ATLAS_HARNESS_KEYS {
		if hk == key do return atlas_inst_harness(hi)
	}
	return nil
}

atlas_instructions_refresh :: proc(force := false) {
	atlas_res_refresh(.Instructions, force)
}

atlas_instructions_apply :: proc(r: core.Result) {
	wire: core.Atlas_Wire_Instructions
	ok, a := atlas_res_decode(.Instructions, r, &wire, "instructions")
	if !ok do return
	atlas_page.instructions = wire
	all := make([dynamic]core.Atlas_Wire_Native_Instruction_File, 0, 8, a)
	for hi in 0 ..< ATLAS_HARNESS_COUNT {
		h := atlas_inst_harness(hi)
		if h.mode == "" do h.mode = "inherit"
		for nf in h.native_files do append(&all, nf)
	}
	atlas_page.inst_all_native_files = all
}

// ---- Native instructions adoption (Client_Async + Atlas_Drawer_Inst_Adopt) ----

atlas_inst_adopt_op_clear :: proc(abandon := false) {
	client_async_drop(&atlas_page.inst_adopt_async, abandon = abandon)
	atlas_page.inst_adopt_op = .None
	atlas_load_str_set(&atlas_page.inst_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.inst_adopt_req_target, "")
}

atlas_inst_adopt_preview :: proc(source_path, target: string) {
	if source_path == "" do return
	if atlas_page.inst_adopt_async.active && atlas_page.inst_adopt_op == .Confirm do return
	if !atlas_drawer_can_replace(Atlas_Drawer_Inst_Adopt) do atlas_drawer_clear()
	tgt := target != "" ? target : "global"
	atlas_page.inst_adopt_op = .Preview
	atlas_load_str_set(&atlas_page.inst_adopt_req_source, source_path)
	atlas_load_str_set(&atlas_page.inst_adopt_req_target, "")
	r, ready, err := client_async_start(&atlas_page.inst_adopt_async, core.Instructions_Adopt{
		source_path     = source_path,
		target          = tgt,
		archive_source  = false,
		expected_digest = "",
	})
	if err != "" {
		atlas_inst_adopt_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_inst_adopt_op_clear(abandon = false)
		atlas_inst_adopt_preview_apply(r)
	}
}

atlas_inst_adopt_preview_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not preview adoption", err = true)
		return
	}
	if r.pending || r.data == "" {
		toast_show("Could not preview adoption — background core reply did not finish", err = true)
		return
	}
	wire: core.Atlas_Wire_Instructions_Adopt_Preview
	if !atlas_decode_temp(r.data, &wire) {
		toast_show("Could not parse adoption preview", err = true)
		return
	}
	if !atlas_drawer_can_replace(Atlas_Drawer_Inst_Adopt) do return
	heap := runtime.heap_allocator()
	atlas_drawer_set(Atlas_Drawer_Inst_Adopt{
		source_path          = strings.clone(wire.source_path, heap),
		dest_path            = strings.clone(wire.dest_path, heap),
		target               = strings.clone(wire.target, heap),
		harness              = strings.clone(wire.harness, heap),
		account              = strings.clone(wire.account, heap),
		digest               = strings.clone(wire.digest, heap),
		bytes                = wire.bytes,
		conflict             = wire.conflict,
		has_symlink_ancestor = wire.has_symlink_ancestor,
		can_archive          = wire.can_archive,
		archive_source       = wire.can_archive,
	})
	app.redraw = true
}

atlas_inst_adopt_confirm :: proc() {
	ia, active := atlas_page.drawer.(Atlas_Drawer_Inst_Adopt)
	if !active || atlas_page.inst_adopt_async.active do return
	mode_arg := ""
	if ia.target != "global" {
		if hh := atlas_inst_harness_by_key(ia.target); hh == nil || hh.mode == "" || hh.mode == "inherit" {
			mode_arg = "append"
		}
	}
	arch := ia.can_archive && ia.archive_source
	target := strings.clone(ia.target, context.temp_allocator)
	atlas_page.inst_adopt_op = .Confirm
	atlas_load_str_set(&atlas_page.inst_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.inst_adopt_req_target, target)
	r, ready, err := client_async_start(&atlas_page.inst_adopt_async, core.Instructions_Adopt{
		source_path      = ia.source_path,
		target           = ia.target,
		mode             = mode_arg,
		archive_source   = arch,
		cleanup_symlinks = arch,
		expected_digest  = ia.digest,
	})
	if err != "" {
		atlas_inst_adopt_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_inst_adopt_op_clear(abandon = false)
		atlas_inst_adopt_confirm_apply(r, target)
	}
}

@(private = "file")
atlas_inst_adopt_confirm_apply :: proc(r: core.Result, target: string) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not adopt instructions", err = true)
		return
	}
	if r.pending {
		toast_show("Could not adopt instructions — background core reply did not finish", err = true)
		return
	}
	toast_show(fmt.tprintf("Adopted instructions into %s", target))
	atlas_drawer_clear_if(Atlas_Drawer_Inst_Adopt)
	atlas_res_invalidate({.Instructions, .Adoptions})
	atlas_refresh_all()
}

atlas_inst_adopt_poll :: proc() -> bool {
	status, r := client_async_poll(&atlas_page.inst_adopt_async, ATLAS_ACTION_TIMEOUT)
	if status == .Idle || status == .Pending do return false
	op := atlas_page.inst_adopt_op
	target := strings.clone(atlas_page.inst_adopt_req_target, context.temp_allocator)
	atlas_inst_adopt_op_clear(abandon = false)
	#partial switch status {
	case .Done:
		switch op {
		case .Preview: atlas_inst_adopt_preview_apply(r)
		case .Confirm: atlas_inst_adopt_confirm_apply(r, target)
		case .None:
		}
	case .Lost:
		toast_show(LOST_NOTE, err = true)
	case .Timed_Out:
		if op == .Confirm {
			atlas_drawer_clear_if(Atlas_Drawer_Inst_Adopt)
			toast_show("Still running in the background — refreshing")
			atlas_refresh_all()
		} else {
			toast_show("Timed out loading preview", err = true)
		}
	}
	return true
}

// ---- Edit / create / set mode ----

atlas_inst_edit_target :: proc(target, existing_path, label: string, exists: bool) {
	if exists && existing_path != "" {
		atlas_open_file_path(existing_path, label)
		return
	}
	if atlas_op_in_flight(.Inst_Edit_Refresh, target) || atlas_op_in_flight(.Inst_Edit_Create, target) do return
	_ = atlas_op_start(.Inst_Edit_Refresh, core.Instructions_Get{}, key = target, arg1 = label)
}

atlas_inst_edit_refresh_raw :: proc(r: core.Result, target, label, _: string, _: u64, _: bool) -> bool {
	atlas_instructions_apply(r)
	slot := &atlas_page.res[.Instructions]
	if slot.load.err != "" || !slot.loaded {
		toast_show(fmt.tprintf("Could not check %s — click Refresh and try again", label), err = true)
		return false
	}
	path := ""
	now_exists := false
	if target == "global" {
		path = atlas_page.instructions.global.path
		now_exists = atlas_page.instructions.global.exists
	} else if h := atlas_inst_harness_by_key(target); h != nil {
		path = h.override_path
		now_exists = h.override_exists
	}
	if path != "" && os.exists(path) do now_exists = true
	if now_exists {
		if path != "" do atlas_open_file_path(path, label)
		return true
	}
	_ = atlas_op_start(.Inst_Edit_Create, core.Instructions_Set{target = target, text = ""}, key = target, arg1 = label, arg2 = path)
	return true
}

atlas_inst_edit_create_fail :: proc(_: Atlas_Op_Kind, r: core.Result, _, label, _: string, _: u64, _: bool) -> bool {
	if !r.ok {
		toast_show(r.error != "" ? r.error : fmt.tprintf("Could not create %s", label), err = true)
	} else {
		toast_show(fmt.tprintf("Could not create %s — background core reply did not finish", label), err = true)
	}
	return true
}

atlas_inst_edit_create_done :: proc(_: Atlas_Op_Kind, r: core.Result, target, label, existing_path: string, _: u64, _: bool) -> bool {
	path := existing_path
	if path == "" && r.data != "" {
		path = core.json_path(r.data, "path")
	}
	if target == "global" {
		atlas_page.instructions.global.exists = true
	} else if h := atlas_inst_harness_by_key(target); h != nil {
		h.override_exists = true
	}
	if path != "" {
		atlas_open_file_path(path, label)
	}
	return true
}

atlas_inst_set_mode_done :: proc(_: Atlas_Op_Kind, _: core.Result, key, mode, _: string, _: u64, _: bool) -> bool {
	if h := atlas_inst_harness_by_key(key); h != nil && atlas_page.res[.Instructions].arena_init {
		h.mode = strings.clone(mode, virtual.arena_allocator(&atlas_page.res[.Instructions].arena))
	}
	toast_show(fmt.tprintf("%s instructions → %s", key, mode))
	return true
}

// ---- Instructions section layout ----

atlas_instructions_section :: proc(w: f32, q: string) {
	th := theme()
	inst := &atlas_page.instructions
	slot := &atlas_page.res[.Instructions]
	inner_w := max(px(80), w - px(2 * SP_2))

	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Instructions", txt(th.text, WEIGHT_BOLD))
		if slot.loaded && atlas_load_show_header(slot.load) do clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		spacer()
		atlas_pill_btn(clay.ID("atlas_inst_prev_tog"), atlas_page.inst_preview_open ? "Hide Effective Preview" : "Effective Preview", {what = .Inst_Preview_Toggle}, active = atlas_page.inst_preview_open)
	}
	atlas_res_err(.Instructions, "instructions", inner_w)
	if !slot.loaded && (slot.load.async.active || slot.load.err != "") {
		if slot.load.async.active do clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		return
	}

	// Global Instructions (AGENTS.md) card
	if clay.UI(clay.ID("atlas_inst_global"))(atlas_card_cfg(SP_2, SP_1)) {
		g := &inst.global
		meta := g.exists ? fmt.tprintf("%d lines · %s · ~%s tokens", g.lines, atlas_fmt_bytes(i64(g.bytes)), atlas_fmt_tokens(g.estimated_tokens)) : "Not created yet"
		title_s := clip("Global Instructions (AGENTS.md)", inner_w, WEIGHT_BOLD)
		meta_s := clip(meta, inner_w, FONT_UI_SMALL)
		gws := [4]f32{text_w(title_s, WEIGHT_BOLD), ui_badge_w("All harnesses"), text_w(meta_s, FONT_UI_SMALL), atlas_pill_w("Edit AGENTS.md")}
		grows := ui_flow_rows(gws[:], inner_w, px(SP_2))
		for r in grows {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					if idx == 2 && len(grows) == 1 do spacer()
					switch idx {
					case 0: clay.TextDynamic(title_s, txt_single(th.text, WEIGHT_BOLD))
					case 1: ui_badge("All harnesses", th.accent)
					case 2: clay.TextDynamic(meta_s, txt_single(th.text_muted, FONT_UI_SMALL))
					case 3: atlas_pill_btn(clay.ID("atlas_inst_edit_global"), "Edit AGENTS.md", {what = .Inst_Edit_Global}, active = true)
					}
				}
			}
		}
		atlas_wrap_text("Shared baseline instructions sent to pi, Claude Code, and Codex. Repo AGENTS.md / CLAUDE.md files layer on top.", inner_w, th.text_muted, 3)
	}

	// Per-Harness Override rows
	if clay.UI(clay.ID("atlas_inst_overrides"))(atlas_card_cfg(SP_2, SP_2)) {
		clay.Text("Per-Harness Overrides", txt(th.text, WEIGHT_BOLD))
		h_labels := [ATLAS_HARNESS_COUNT]string{"pi", "Claude Code", "Codex", "Antigravity", "Copilot"}
		h_files := [ATLAS_HARNESS_COUNT]string{"pi.md", "CLAUDE.md", "codex.md", "agy.md", "copilot.md"}
		mode_keys := [3]string{"inherit", "append", "replace"}
		mode_lbls := [3]string{"Inherit", "Append", "Replace"}

		for hi in 0 ..< ATLAS_HARNESS_COUNT {
			h := atlas_inst_harness(hi)
			mutating := atlas_row_mutating(.Inst_Set_Mode, ATLAS_HARNESS_KEYS[hi])
			cur_mode := h.mode != "" ? h.mode : "inherit"
			show_edit := cur_mode == "append" || cur_mode == "replace"
			edit_lbl := fmt.tprintf("Edit %s", h_files[hi])

			Ov_Kind :: enum { Label, Badge_Replace, Badge_Hook, Badge_Dup, Updating, Mode0, Mode1, Mode2, Edit }
			kinds := make([dynamic]Ov_Kind, 0, 9, context.temp_allocator)
			ws := make([dynamic]f32, 0, 9, context.temp_allocator)
			append(&kinds, Ov_Kind.Label); append(&ws, text_w(h_labels[hi], WEIGHT_BOLD))
			if cur_mode == "replace" {
				append(&kinds, Ov_Kind.Badge_Replace); append(&ws, ui_badge_w("Replaces Global"))
			}
			if h.hook_cap_warning {
				append(&kinds, Ov_Kind.Badge_Hook); append(&ws, ui_badge_w("Near hook cap"))
			}
			if h.duplicate_warning {
				append(&kinds, Ov_Kind.Badge_Dup); append(&ws, ui_badge_w("Native file also loaded"))
			}
			ctrl_start := len(kinds)
			if mutating {
				append(&kinds, Ov_Kind.Updating); append(&ws, atlas_pill_w("Updating…"))
			} else {
				append(&kinds, Ov_Kind.Mode0); append(&ws, atlas_pill_w(mode_lbls[0]))
				append(&kinds, Ov_Kind.Mode1); append(&ws, atlas_pill_w(mode_lbls[1]))
				append(&kinds, Ov_Kind.Mode2); append(&ws, atlas_pill_w(mode_lbls[2]))
			}
			if show_edit {
				append(&kinds, Ov_Kind.Edit); append(&ws, atlas_pill_w(edit_lbl))
			}
			ov_rows := ui_flow_rows(ws[:], inner_w, px(SP_1))
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
				for r in ov_rows {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
						for idx in r[0] ..< r[1] {
							if idx == ctrl_start && len(ov_rows) == 1 do spacer()
							switch kinds[idx] {
							case .Label:         clay.TextDynamic(h_labels[hi], txt_single(th.text, WEIGHT_BOLD))
							case .Badge_Replace: ui_badge("Replaces Global", th.accent)
							case .Badge_Hook:    ui_badge("Near hook cap", th.waiting)
							case .Badge_Dup:     ui_badge("Native file also loaded", th.waiting)
							case .Updating:      atlas_updating_label()
							case .Mode0:         atlas_pill_btn(clay.ID("atlas_inst_mode", u32(hi * 4 + 0)), mode_lbls[0], {what = .Inst_Set_Mode, idx = hi * 4 + 0}, active = cur_mode == mode_keys[0])
							case .Mode1:         atlas_pill_btn(clay.ID("atlas_inst_mode", u32(hi * 4 + 1)), mode_lbls[1], {what = .Inst_Set_Mode, idx = hi * 4 + 1}, active = cur_mode == mode_keys[1])
							case .Mode2:         atlas_pill_btn(clay.ID("atlas_inst_mode", u32(hi * 4 + 2)), mode_lbls[2], {what = .Inst_Set_Mode, idx = hi * 4 + 2}, active = cur_mode == mode_keys[2])
							case .Edit:          atlas_pill_btn(clay.ID("atlas_inst_edit_h", u32(hi)), edit_lbl, {what = .Inst_Edit_Harness, idx = hi})
							}
						}
					}
				}
			}
		}
	}

	// Effective Preview panel
	if atlas_page.inst_preview_open {
		pi_idx := clamp(atlas_page.inst_preview_harness, 0, ATLAS_HARNESS_COUNT - 1)
		ph := atlas_inst_harness(pi_idx)
		if clay.UI(clay.ID("atlas_inst_preview"))(atlas_card_cfg(SP_2, SP_1, border_col = ph.hook_cap_warning ? with_alpha(th.waiting, 0.7) : th.border)) {
			p_lbls := [ATLAS_HARNESS_COUNT]string{"pi", "Claude", "Codex", "Antigravity", "Copilot"}
			stat_s := fmt.tprintf("%s · ~%s tokens", atlas_fmt_bytes(i64(ph.effective_bytes)), atlas_fmt_tokens(ph.estimated_tokens))
			pws := [ATLAS_HARNESS_COUNT + 2]f32{
				text_w("Effective Preview", WEIGHT_BOLD),
				atlas_pill_w(p_lbls[0]), atlas_pill_w(p_lbls[1]), atlas_pill_w(p_lbls[2]), atlas_pill_w(p_lbls[3]), atlas_pill_w(p_lbls[4]),
				text_w(stat_s, FONT_UI_SMALL),
			}
			prows := ui_flow_rows(pws[:], inner_w, px(SP_1))
			for r in prows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							clay.Text("Effective Preview", txt_single(th.text, WEIGHT_BOLD))
						} else if idx == ATLAS_HARNESS_COUNT + 1 {
							if len(prows) == 1 do spacer()
							clay.TextDynamic(stat_s, txt_single(ph.hook_cap_warning ? th.waiting : th.text_muted, FONT_UI_SMALL))
						} else {
							hi := idx - 1
							atlas_pill_btn(clay.ID("atlas_inst_prev_h", u32(hi)), p_lbls[hi], {what = .Inst_Preview_Harness, idx = hi}, active = pi_idx == hi)
						}
					}
				}
			}
			atlas_wrap_text("Applies: Next turn in pi · Next start/resume in Claude, Codex, Antigravity & Copilot", inner_w, th.text_muted, 2)
			if ph.hook_cap_warning {
				wmsg := ph.truncated ? "Effective instructions exceed the harness hook budget and will be trimmed at SessionStart." : "Effective instructions are nearing the harness hook budget — consider shortening."
				atlas_wrap_text(wmsg, inner_w, th.waiting, 2)
			}
			if ph.effective_text == "" {
				atlas_wrap_text("No effective Deckhand instructions for this harness yet.", inner_w, th.text_muted, 2)
			} else {
				preview_cut := core.cut_utf8(ph.effective_text, 1200)
				if len(ph.effective_text) > len(preview_cut) {
					preview_cut = fmt.tprintf("%s\n… (%s total)", preview_cut, atlas_fmt_bytes(i64(len(ph.effective_text))))
				}
				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
					backgroundColor = cc(th.bg_field),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					atlas_wrap_text(preview_cut, max(px(60), inner_w - px(2 * SP_2)), th.text_secondary, 14, FONT_MONO)
				}
			}
		}
	}

	// Discovered Native Instruction Files
	if len(atlas_page.inst_all_native_files) > 0 {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.Text("Discovered Native Instruction Files", txt(th.text_secondary, WEIGHT_BOLD))
			ui_badge(fmt.tprintf("%d", len(atlas_page.inst_all_native_files)), th.text_muted)
		}
		for nf, ni in atlas_page.inst_all_native_files {
			if !atlas_search_matches(q, nf.harness, nf.account, nf.source_path, nf.filename) do continue
			h := atlas_inst_harness_by_key(nf.harness)
			dup := h != nil && h.duplicate_warning
			if clay.UI(clay.ID("atlas_inst_nat", u32(ni)))(atlas_card_cfg(SP_2, SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					ui_badge(fmt.tprintf("%s · %s", nf.harness, nf.account), th.text_secondary)
					clay.TextDynamic(clip(nf.source_path, max(px(60), w - px(340)), FONT_UI_SMALL), txt(th.text, FONT_UI_SMALL))
					if nf.has_symlink_ancestor do ui_badge("Symlink", th.waiting)
					if dup do ui_badge("Duplicate", th.waiting)
					spacer()
					clay.TextDynamic(atlas_fmt_bytes(i64(nf.bytes)), txt_single(th.text_muted, FONT_UI_SMALL))
					atlas_pill_btn(clay.ID("atlas_inst_nat_open", u32(ni)), "Open", {what = .Inst_Native_Open, idx = ni})
					prev_this := atlas_page.inst_adopt_async.active && atlas_page.inst_adopt_op == .Preview && atlas_page.inst_adopt_req_source == nf.source_path
					atlas_pill_btn(clay.ID("atlas_inst_nat_adopt", u32(ni)), prev_this ? "Previewing…" : "Adopt…", {what = .Inst_Adopt_Start, idx = ni}, active = !prev_this)
				}
				if linked := atlas_join_csv(nf.linked_paths); linked != "" {
					clay.TextDynamic(clip(fmt.tprintf("also symlinked at %s", linked), inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
				}
			}
		}
	}

	// Inline Instruction Adopt confirmation banner
	if ia, ok := atlas_page.drawer.(Atlas_Drawer_Inst_Adopt); ok {
		if clay.UI(clay.ID("atlas_inst_adopt_card"))(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.65))) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.Text("Adopt Native Instructions into Deckhand", txt(th.text, WEIGHT_BOLD))
				spacer()
				clay.TextDynamic(atlas_fmt_bytes(i64(ia.bytes)), txt_single(th.text_muted, FONT_UI_SMALL))
			}
			clay.TextDynamic(clip(fmt.tprintf("From: %s (%s · %s)", ia.source_path, ia.harness, ia.account), inner_w, FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
			clay.TextDynamic(clip(fmt.tprintf("Into: %s", ia.dest_path), inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				clay.Text("Target:", txt(th.text_muted, FONT_UI_SMALL))
				atlas_pill_btn(clay.ID("atlas_inst_adopt_tgt", 0), "Global (AGENTS.md)", {what = .Inst_Adopt_Set_Target, idx = 0}, active = ia.target == "global")
				if atlas_inst_harness_by_key(ia.harness) != nil {
					atlas_pill_btn(clay.ID("atlas_inst_adopt_tgt", 1), fmt.tprintf("%s override", ia.harness), {what = .Inst_Adopt_Set_Target, idx = 1}, active = ia.target == ia.harness)
				}
			}
			if ia.conflict {
				atlas_wrap_text("Target file already has content — confirming will overwrite it (undoable in History & Safety).", inner_w, th.waiting, 2)
			}
			busy_conf := atlas_page.inst_adopt_async.active && atlas_page.inst_adopt_op == .Confirm
			busy_prev := atlas_page.inst_adopt_async.active && atlas_page.inst_adopt_op == .Preview
			ok_lbl := busy_conf ? "Adopting…" : (busy_prev ? "Previewing…" : "Confirm Adopt")
			if !ia.can_archive {
				why := ia.has_symlink_ancestor ? "Archive disabled: inside a symlinked folder (copy-only)" : "Archive disabled: source is read-only (copy-only)"
				atlas_wrap_text(why, inner_w, th.text_muted, 2)
			}
			arch_lbl := ia.archive_source ? "☑ Archive native copy (recommended)" : "☐ Archive native copy"
			ws := make([dynamic]f32, 0, 3, context.temp_allocator)
			if ia.can_archive do append(&ws, atlas_pill_w(arch_lbl))
			btn_start := len(ws)
			append(&ws, atlas_pill_w("Cancel"), atlas_pill_w(ok_lbl))
			rows := ui_flow_rows(ws[:], inner_w, px(SP_2))
			for r in rows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == btn_start && len(rows) == 1 do spacer()
						if ia.can_archive && idx == 0 {
							atlas_pill_btn(clay.ID("atlas_inst_adopt_arch"), arch_lbl, {what = .Inst_Adopt_Toggle_Archive}, active = ia.archive_source)
						} else if idx == btn_start {
							atlas_pill_btn(clay.ID("atlas_inst_adopt_no"), "Cancel", {what = .Inst_Adopt_Cancel})
						} else {
							atlas_pill_btn(clay.ID("atlas_inst_adopt_ok"), ok_lbl, {what = .Inst_Adopt_Confirm}, active = !busy_conf && !busy_prev)
						}
					}
				}
			}
		}
	}
}

atlas_instructions_click :: proc(h: Hit_Atlas) -> bool {
	#partial switch h.what {
	case .Inst_Edit_Global:
		g := &atlas_page.instructions.global
		atlas_inst_edit_target("global", g.path, "AGENTS.md", g.exists)
	case .Inst_Edit_Harness:
		if h.idx >= 0 && h.idx < ATLAS_HARNESS_COUNT {
			labels := [ATLAS_HARNESS_COUNT]string{"pi.md", "CLAUDE.md", "codex.md", "agy.md", "copilot.md"}
			hh := atlas_inst_harness(h.idx)
			atlas_inst_edit_target(ATLAS_HARNESS_KEYS[h.idx], hh.override_path, labels[h.idx], hh.override_exists)
		}
	case .Inst_Set_Mode:
		hi := h.idx / 4
		mi := h.idx % 4
		if hi >= 0 && hi < ATLAS_HARNESS_COUNT && mi >= 0 && mi < 3 {
			modes := [3]string{"inherit", "append", "replace"}
			tk := ATLAS_HARNESS_KEYS[hi]
			hh := atlas_inst_harness(hi)
			if atlas_row_mutating(.Inst_Set_Mode, tk) || hh.mode == modes[mi] do break
			_ = atlas_op_start(.Inst_Set_Mode, core.Instructions_Set{target = tk, mode = modes[mi]}, key = tk, arg1 = modes[mi])
		}
	case .Inst_Preview_Toggle:
		atlas_page.inst_preview_open = !atlas_page.inst_preview_open
	case .Inst_Preview_Harness:
		if h.idx >= 0 && h.idx < ATLAS_HARNESS_COUNT {
			atlas_page.inst_preview_harness = h.idx
		}
	case .Inst_Native_Open:
		if h.idx >= 0 && h.idx < len(atlas_page.inst_all_native_files) {
			nf := atlas_page.inst_all_native_files[h.idx]
			atlas_open_file_path(nf.source_path, nf.filename != "" ? nf.filename : filepath.base(nf.source_path))
		}
	case .Inst_Adopt_Start:
		if h.idx >= 0 && h.idx < len(atlas_page.inst_all_native_files) {
			atlas_inst_adopt_preview(atlas_page.inst_all_native_files[h.idx].source_path, "global")
		}
	case .Inst_Adopt_Set_Target:
		if ia, ok := atlas_page.drawer.(Atlas_Drawer_Inst_Adopt); ok && !(atlas_page.inst_adopt_async.active && atlas_page.inst_adopt_op == .Confirm) {
			src := strings.clone(ia.source_path, context.temp_allocator)
			tgt := h.idx == 0 ? "global" : strings.clone(ia.harness, context.temp_allocator)
			if tgt == "global" || atlas_inst_harness_by_key(tgt) != nil {
				atlas_inst_adopt_preview(src, tgt)
			}
		}
	case .Inst_Adopt_Toggle_Archive:
		if ia, ok := &atlas_page.drawer.(Atlas_Drawer_Inst_Adopt); ok && ia.can_archive && !(atlas_page.inst_adopt_async.active && atlas_page.inst_adopt_op == .Confirm) {
			ia.archive_source = !ia.archive_source
		}
	case .Inst_Adopt_Confirm:
		atlas_inst_adopt_confirm()
	case .Inst_Adopt_Cancel:
		if atlas_page.inst_adopt_async.active && atlas_page.inst_adopt_op == .Confirm do break
		if atlas_page.inst_adopt_op == .Preview do atlas_inst_adopt_op_clear(abandon = true)
		atlas_drawer_clear_if(Atlas_Drawer_Inst_Adopt)
	case:
		return false
	}
	return true
}
