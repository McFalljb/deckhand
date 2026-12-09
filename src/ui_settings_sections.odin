package main

// Extended Settings sections:
//   - .Sessions: Running, Folders (with Remove missing projects: projects_forget_missing, its
//     confirmation inline in the row), Safety Prompts (Set_Confirm_Policy + Set_Close_Confirm), Fix-ups
//   - .Agents: canonical 5-harness order (pi, Claude Code, Codex, Antigravity, Copilot), upgraded Add
//     Antigravity Account form (dir, name, method, GCP), and the Harness overlays card
//     (Harness_Overlay_List/Approve/Remove; Reject and Remove confirm inline under their row)
//   - .Atlas: Identity (agent_name), grouped searchable model pickers (review_model, investigator_model),
//     learning switches, 3 safety dials, 24h review token budget (presets + custom), transcript retention,
//     and Open Atlas Operations deep-link
//   - .Jobs: Pause all jobs switch, pi_path editor, all 10 Job_Limits with presets + custom numeric input

import "base:runtime"
import "core:fmt"
import "core:math"
import "core:mem/virtual"
import "core:strconv"
import "core:strings"
import "core:time"
import "core"
import clay "../build/clay-odin"

// ---- Wire structs for Harness Overlays ----

Sp_Wire_Overlay_Rule :: struct {
	match_text:    string `json:"match_text"`,
	target_status: string `json:"target_status"`,
}

Sp_Wire_Harness_Overlay :: struct {
	overlay_id:           string                 `json:"overlay_id"`,
	owner_kind:           string                 `json:"owner_kind"`,
	mod_id:               string                 `json:"mod_id"`,
	harness:              string                 `json:"harness"`,
	row_id:               string                 `json:"row_id"`,
	status:               string                 `json:"status"`,
	min_version:          string                 `json:"min_version"`,
	install_cmd:          string                 `json:"install_cmd"`,
	update_cmd:           string                 `json:"update_cmd"`,
	expanded_install_cmd: string                 `json:"expanded_install_cmd"`,
	expanded_update_cmd:  string                 `json:"expanded_update_cmd"`,
	why:                  string                 `json:"why"`,
	created_ts:           i64                    `json:"created_ts"`,
	status_rules:         []Sp_Wire_Overlay_Rule `json:"status_rules"`,
}

Sp_Wire_Harness_Overlay_List :: struct {
	overlays:      []Sp_Wire_Harness_Overlay `json:"overlays"`,
	active_count:  int                       `json:"active_count"`,
	pending_count: int                       `json:"pending_count"`,
	total:         int                       `json:"total"`,
}

// ---- Section state ----

Sp_Agy_Add_State :: struct {
	open:           bool,
	method_idx:     int, // index into core.AGY_METHODS
	dir_field:      Text_Field,
	name_field:     Text_Field,
	project_field:  Text_Field,
	location_field: Text_Field,
	err:            string, // heap
	op:             Client_Async,
}

Sp_Overlays_State :: struct {
	arena:      virtual.Arena,
	arena_init: bool,
	loaded:     bool,
	list:       Sp_Wire_Harness_Overlay_List,
	err:        string, // heap
	load_op:    Client_Async,
	mut_op:     Client_Async,
	mut_id:     string, // heap
}

Sp_Atlas_Budget_State :: struct {
	editing: bool,
	field:   Text_Field,
	err:     string, // heap
}

Sp_Job_Limit_Edit_State :: struct {
	open:  bool,
	row:   Job_Limit_Row,
	field: Text_Field,
	err:   string, // heap
}

Sp_Confirm_UI_State :: struct {
	caller_idx:         int, // 0=Script, 1=Control, 2=Panel
	auto_confirm_open:  bool,
	auto_confirm_cls:   int,
	auto_confirm_caller: int,
}

sp_agy_add: Sp_Agy_Add_State
sp_overlays: Sp_Overlays_State
sp_atlas_budget: Sp_Atlas_Budget_State
sp_job_limit_edit: Sp_Job_Limit_Edit_State
sp_confirm_ui: Sp_Confirm_UI_State

// ---- Safety prompts tables ----

SP_CONFIRM_CALLERS := [3]core.Caller_Kind{.Script, .Control, .Panel}
SP_CONFIRM_CALLER_LABELS := [3]string{"Scripts", "Home agent", "Tab panels"}

SP_CONFIRM_CLASSES := [8]core.Command_Class{
	.Tab_Close,
	.Session_Restart,
	.Settings_Write,
	.App_Quit,
	.Delete,
	.Fs_Write,
	.Open_Link,
	.Panel_Action,
}
SP_CONFIRM_CLASS_LABELS := [8]string{
	"Close tab",
	"Session restart",
	"Settings write",
	"App quit",
	"Delete / Trash",
	"External FS write",
	"Open link",
	"Panel action",
}
SP_CONFIRM_MODE_LABELS := [core.Confirm_Mode]string{
	.Ask     = "Ask",
	.Trusted = "Trusted",
	.Auto    = "Auto",
}

SP_CLOSE_TAB_KINDS := [7]core.Tab_Kind_Id{.Pi, .Claude, .Shell, .Editor, .Changes, .Markdown, .Browser}
SP_CLOSE_TAB_LABELS := [7]string{"pi", "Claude / Codex / Agy", "Shell", "Editor", "Changes", "Markdown", "Browser"}
SP_CLOSE_RULE_LABELS := [core.Close_Confirm]string{
	.Auto   = "Auto",
	.Always = "Always",
	.Never  = "Never",
}

// ---- Async lifecycle for extended sections ----

sp_sections_set_str :: proc(dst: ^string, val: string) {
	heap := runtime.heap_allocator()
	next := val != "" ? strings.clone(val, heap) : ""
	delete(dst^, heap)
	dst^ = next
}

sp_agy_add_open :: proc() {
	if !settings_page_shown() || spage.section != .Agents do settings_page_open(.Agents)
	sp_agy_add.open = true
	sp_agy_add.method_idx = 0
	tf_set(&sp_agy_add.dir_field, "")
	tf_set(&sp_agy_add.name_field, "")
	tf_set(&sp_agy_add.project_field, "")
	tf_set(&sp_agy_add.location_field, "")
	sp_sections_set_str(&sp_agy_add.err, "")
	sp_focus_field(&sp_agy_add.name_field, clay.ID("sp_agy_name_text"), clay.ID("sp_agy_name_box"))
	app.redraw = true
}

sp_agy_add_close :: proc() {
	if sp_agy_add.op.active do return
	sp_agy_add.open = false
	sp_sections_set_str(&sp_agy_add.err, "")
	if spage.active_field == &sp_agy_add.dir_field ||
	   spage.active_field == &sp_agy_add.name_field ||
	   spage.active_field == &sp_agy_add.project_field ||
	   spage.active_field == &sp_agy_add.location_field {
		sp_clear_active_field()
	}
	app.redraw = true
}

@(private = "file")
sp_agy_pick_folder_deferred :: proc() {
	if win_os.pick_folder == nil do return
	picked := win_os.pick_folder()
	if picked != "" {
		tf_set(&sp_agy_add.dir_field, picked)
		app.redraw = true
	}
}

sp_agy_add_submit :: proc() {
	if sp_agy_add.op.active do return
	sp_sections_set_str(&sp_agy_add.err, "")
	dir := strings.trim_space(tf_text(&sp_agy_add.dir_field))
	name := strings.trim_space(tf_text(&sp_agy_add.name_field))
	method := core.AGY_METHODS[clamp(sp_agy_add.method_idx, 0, len(core.AGY_METHODS) - 1)]
	proj := strings.trim_space(tf_text(&sp_agy_add.project_field))
	loc := strings.trim_space(tf_text(&sp_agy_add.location_field))
	cmd := core.Add_Antigravity_Account{
		dir          = dir,
		name         = name,
		method       = method,
		gcp_project  = proj,
		gcp_location = loc,
	}
	r, ready, err := client_async_start(&sp_agy_add.op, cmd)
	if err != "" {
		sp_sections_set_str(&sp_agy_add.err, err)
		app.redraw = true
		return
	}
	if ready {
		sp_agy_add_apply(r)
	}
	app.redraw = true
}

@(private = "file")
sp_agy_add_apply :: proc(r: core.Result) {
	if !r.ok {
		sp_sections_set_str(&sp_agy_add.err, r.error != "" ? r.error : "Could not add Antigravity account")
		app.redraw = true
		return
	}
	if r.pending {
		sp_sections_set_str(&sp_agy_add.err, "Background core reply did not finish")
		app.redraw = true
		return
	}
	sp_agy_add.open = false
	sp_sections_set_str(&sp_agy_add.err, "")
	sp_clear_active_field()
	toast_show("Antigravity account added")
	app.redraw = true
}

// ---- Harness Overlays loader & actions ----

sp_overlays_ensure :: proc() {
	if !sp_overlays.loaded && !sp_overlays.load_op.active && sp_overlays.err == "" {
		sp_overlays_refresh()
	}
}

sp_overlays_refresh :: proc() {
	if sp_overlays.load_op.active do return
	sp_sections_set_str(&sp_overlays.err, "")
	r, ready, err := client_async_start(&sp_overlays.load_op, core.Harness_Overlay_List{})
	if err != "" {
		sp_sections_set_str(&sp_overlays.err, err)
		return
	}
	if ready do sp_overlays_apply(r)
}

@(private = "file")
sp_overlays_apply :: proc(r: core.Result) {
	if !r.ok {
		sp_sections_set_str(&sp_overlays.err, r.error != "" ? r.error : "Could not load harness overlays")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		sp_sections_set_str(&sp_overlays.err, "Background core reply did not finish")
		app.redraw = true
		return
	}
	next_arena: virtual.Arena
	_ = virtual.arena_init_growing(&next_arena)
	na := virtual.arena_allocator(&next_arena)
	wire: Sp_Wire_Harness_Overlay_List
	ok, _ := core.atlas_wire_decode(r.data, &wire, na)
	if !ok {
		virtual.arena_destroy(&next_arena)
		sp_sections_set_str(&sp_overlays.err, "Could not parse harness overlays")
		app.redraw = true
		return
	}
	if sp_overlays.arena_init do virtual.arena_destroy(&sp_overlays.arena)
	sp_overlays.arena = next_arena
	sp_overlays.arena_init = true
	sp_overlays.list = wire
	sp_overlays.loaded = true
	sp_sections_set_str(&sp_overlays.err, "")
	app.redraw = true
}

@(private = "file")
sp_overlay_mutate :: proc(overlay_id: string, cmd: core.Command, ok_msg: string) {
	if sp_overlays.mut_op.active || overlay_id == "" do return
	sp_sections_set_str(&sp_overlays.mut_id, overlay_id)
	r, ready, err := client_async_start(&sp_overlays.mut_op, cmd)
	if err != "" {
		sp_sections_set_str(&sp_overlays.mut_id, "")
		toast_show(err, err = true)
		return
	}
	if ready {
		sp_sections_set_str(&sp_overlays.mut_id, "")
		if !r.ok {
			toast_show(r.error != "" ? r.error : "Overlay update failed", err = true)
		} else {
			toast_show(ok_msg)
			sp_overlays_refresh()
		}
	}
}

sp_sections_tick :: proc(timeout := CLIENT_ASYNC_DEFAULT_TIMEOUT) -> bool {
	changed := false
	if status, r := client_async_poll(&sp_agy_add.op, timeout); status != .Idle && status != .Pending {
		changed = true
		#partial switch status {
		case .Done:      sp_agy_add_apply(r)
		case .Lost:      sp_sections_set_str(&sp_agy_add.err, LOST_NOTE)
		case .Timed_Out: sp_sections_set_str(&sp_agy_add.err, "Timed out waiting for background core")
		}
	}
	if status, r := client_async_poll(&sp_overlays.load_op, timeout); status != .Idle && status != .Pending {
		changed = true
		#partial switch status {
		case .Done:      sp_overlays_apply(r)
		case .Lost:      sp_sections_set_str(&sp_overlays.err, LOST_NOTE)
		case .Timed_Out: sp_sections_set_str(&sp_overlays.err, "Timed out loading overlays")
		}
	}
	if status, r := client_async_poll(&sp_overlays.mut_op, timeout); status != .Idle && status != .Pending {
		changed = true
		sp_sections_set_str(&sp_overlays.mut_id, "")
		#partial switch status {
		case .Done:
			if !r.ok do toast_show(r.error != "" ? r.error : "Overlay update failed", err = true)
			else {
				toast_show("Harness overlay updated")
				sp_overlays_refresh()
			}
		case .Lost:      toast_show(LOST_NOTE, err = true)
		case .Timed_Out: toast_show("Timed out updating overlay", err = true)
		}
	}
	return changed
}

sp_sections_async_clear :: proc(abandon := false) {
	client_async_drop(&sp_agy_add.op, abandon = abandon)
	client_async_drop(&sp_overlays.load_op, abandon = abandon)
	client_async_drop(&sp_overlays.mut_op, abandon = abandon)
	sp_sections_set_str(&sp_overlays.mut_id, "")
}

// ---- Grouped searchable model picker for Atlas Review & Investigator models ----

sp_open_atlas_model_picker :: proc(is_review: bool, anchor: [4]f32) {
	core.pi_models_refresh()
	cur := is_review ? state.settings.review_model : state.settings.investigator_model
	top := [1]Picker_Option{{
		id      = "",
		label   = is_review ? "Not set (reviews paused)" : "Not set (unset)",
		checked = cur == "",
	}}
	opts := picker_build_pi_model_options(top = top[:], cur_model = cur, cur_in_top = cur == "")
	on_pick_review :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		ui_do_checked(core.Set_Review_Model{model = val}, "Review model")
	}
	on_pick_inv :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		ui_do_checked(core.Set_Investigator_Model{model = val}, "Investigator model")
	}
	picker_open_with({
		mode         = .Single,
		kind         = is_review ? .Review_Model : .Custom,
		cb           = {on_pick = is_review ? on_pick_review : on_pick_inv},
		anchor       = anchor,
		searchable   = true,
		allow_custom = true,
		placeholder  = "Search pi models (provider/id)…",
		empty_text   = "No matching models",
		min_w        = 300,
		max_w        = 460,
	}, opts)
}

sp_atlas_model_picker_row :: proc(label: string, s: ^core.Setting, is_review: bool) {
	_, hint := sp_button_text(s)
	cur := is_review ? state.settings.review_model : state.settings.investigator_model
	btn_lbl := cur != "" ? fmt.tprintf("%s ▾", clip(cur, px(180), FONT_UI_SMALL)) : "Choose model ▾"
	cw := text_w(btn_lbl, FONT_UI_SMALL) + px(2 * (SP_2 + 2))
	// Register in spage.items so review_model / investigator_model stay keyboard Tab/Space reachable.
	if sp_row(label, hint, nil, controls_w = cw) {
		sp_button(sp_item({do_ = .Edit_Setting, action = s.id}), btn_lbl)
	}
}

// ---- Section 1.2: Sessions, Folders & Safety ----

sp_section_sessions :: proc(rows: []core.Settings_File_Row) {
	th := theme()
	if sp_card("Running") {
		for id in ([]string{"keep_sessions", "separate_core", "tidy_projects"}) do sp_setting(core.setting_by_id(id), rows)
	}
	if sp_card("Folders") {
		sp_setting(core.setting_by_id("main_folder"), rows)
		sp_setting(core.setting_by_id("chats_dir"), rows)
		sp_setting(core.setting_by_id("subfolders"), rows)
		sp_missing_projects_row()
		sp_files(rows, .Sessions, "Folders")
	}
	if sp_card("Safety prompts") {
		room := max(spage.card_w - px(2 * SP_3), px(140))
		// 1) Caller x Command Class direct 3-way selector (Settings.confirm -> Set_Confirm_Policy)
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_2), pu(SP_1)}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
			clay.Text("Who asks before acting", txt_single(th.text, WEIGHT_BOLD))
			lines, _ := wrap_clip("For scripts, the Home agent and tab panels: whether each kind of action waits for you to confirm it here (Ask), lets the caller confirm it itself (Trusted), or runs with no confirmation (Auto). Choosing Auto asks you first.", room, 3, FONT_UI_SMALL)
			clay.TextDynamic(lines, txt_wrap(th.text_muted, FONT_UI_SMALL))
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {0, 0, pu(SP_1), 0}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for cl, ki in SP_CONFIRM_CALLER_LABELS {
					sp_ex_btn(clay.ID("sp_ccaller", u32(ki)), cl, {kind = .Confirm_Policy_Caller, idx = ki}, active = sp_confirm_ui.caller_idx == ki)
				}
			}
		}
		ki := clamp(sp_confirm_ui.caller_idx, 0, len(SP_CONFIRM_CALLERS) - 1)
		caller := SP_CONFIRM_CALLERS[ki]
		mw := sp_ex_btn_w("Ask") + sp_ex_btn_w("Trusted") + sp_ex_btn_w("Auto") + px(2 * SP_1)
		for cls, ci in SP_CONFIRM_CLASSES {
			cur := state.settings.confirm[caller][cls]
			if sp_row(SP_CONFIRM_CLASS_LABELS[ci], "", controls_w = mw) {
				for mode in core.Confirm_Mode {
					sp_ex_btn(
						clay.ID("sp_cpol", u32(ci * 4 + int(mode))),
						SP_CONFIRM_MODE_LABELS[mode],
						{kind = .Confirm_Policy_Set, idx = ci, idx2 = int(mode)},
						active = cur == mode,
						warn = mode == .Auto && cur == .Auto,
					)
				}
			}
			if sp_confirm_ui.auto_confirm_open && sp_confirm_ui.auto_confirm_cls == ci && sp_confirm_ui.auto_confirm_caller == ki {
				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_1), pu(SP_2)}, childGap = pu(SP_1), layoutDirection = .TopToBottom},
					backgroundColor = cc(with_alpha(th.waiting, 0.12)),
				}) {
					prompt := fmt.tprintf("Let %s run %s without asking you?", strings.to_lower(SP_CONFIRM_CALLER_LABELS[ki], context.temp_allocator), strings.to_lower(SP_CONFIRM_CLASS_LABELS[ci], context.temp_allocator))
					pl, _ := wrap_clip(prompt, room, 2, FONT_UI_SMALL)
					clay.TextDynamic(pl, txt_wrap(th.text, FONT_UI_SMALL))
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						sp_ex_btn(clay.ID("sp_cauto_ok"), "Allow Auto", {kind = .Confirm_Policy_Auto_Confirm}, warn = true)
						sp_ex_btn(clay.ID("sp_cauto_no"), "Cancel", {kind = .Confirm_Policy_Auto_Cancel})
					}
				}
			}
		}
		// 2) Close tab confirmation per tab kind (Settings.confirm_close -> Set_Close_Confirm)
		if clay.UI()({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_3), pu(SP_1)}, childGap = pu(SP_1), layoutDirection = .TopToBottom},
			border = {color = cc(th.border), width = {top = pu(core.BORDER_W)}},
		}) {
			clay.Text("Close tab confirmation", txt_single(th.text, WEIGHT_BOLD))
			lines, _ := wrap_clip("Whether closing a running tab asks first: Auto (when something is still running in it), Always or Never.", room, 2, FONT_UI_SMALL)
			clay.TextDynamic(lines, txt_wrap(th.text_muted, FONT_UI_SMALL))
		}
		for tk, ti in SP_CLOSE_TAB_KINDS {
			cur := state.settings.confirm_close[tk]
			bw := sp_ex_btn_w("Auto") + sp_ex_btn_w("Always") + sp_ex_btn_w("Never") + px(2 * SP_1)
			if sp_row(SP_CLOSE_TAB_LABELS[ti], "", controls_w = bw) {
				for rule in core.Close_Confirm {
					sp_ex_btn(
						clay.ID("sp_cclose", u32(ti * 4 + int(rule))),
						SP_CLOSE_RULE_LABELS[rule],
						{kind = .Close_Confirm_Cycle, idx = ti, idx2 = int(rule)},
						active = cur == rule,
					)
				}
			}
		}
	}
	if sp_card("Fix-ups") {
		for id in ([]string{"rescan", "refresh_shell_env", "reload_all_pi", "restart_all_claude"}) do sp_setting(core.setting_by_id(id), rows)
	}
}

// ---- Section 2.1: Harnesses & Accounts ----

sp_section_agents :: proc(rows: []core.Settings_File_Row) {
	sp_overlays_ensure()
	// Canonical 5-harness order: pi, Claude Code, Codex, Antigravity, Copilot
	for card in ([5]string{"pi", "Claude Code", "Codex", "Antigravity", "Copilot"}) {
		if card == "pi" && !core.pi_installed() && !sp_has_status(card, rows) do continue
		if sp_card(card) {
			for &s in core.SETTINGS do if s.section == .Agents && s.card == card do sp_setting(&s, rows)
			sp_files(rows, .Agents, card)
		}
	}
	// Harness overlays card (Harness_Overlay_List / Approve / Remove)
	sp_overlays_card()
}

// Upgraded inline Add Antigravity Account form (optional dir + Browse…, name, auth method, GCP project/location)
sp_agy_add_form :: proc() {
	if !sp_agy_add.open do return
	th := theme()
	room := max(spage.card_w - px(2 * SP_3), px(120))
	fw := clamp(room, px(120), px(420))
	if clay.UI(clay.ID("sp_agy_add_form"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_2), pu(SP_2)}, childGap = pu(SP_2), layoutDirection = .TopToBottom},
		border = {color = cc(th.border), width = {top = pu(core.BORDER_W)}},
	}) {
		clay.Text("Add Antigravity account", txt_single(th.text, WEIGHT_BOLD))
		if sp_agy_add.err != "" do ui_err_line(sp_agy_add.err, room, max_lines = 2)
		// Auth method selector
		clay.Text("Sign-in method", txt_single(th.text_muted, FONT_UI_SMALL))
		mws: [4]f32
		for ml, mi in core.AGY_METHOD_LABELS do mws[mi] = sp_ex_btn_w(ml)
		for r in ui_flow_rows(mws[:], room, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					sp_ex_btn(clay.ID("sp_agy_meth", u32(idx)), core.AGY_METHOD_LABELS[idx], {kind = .Agy_Add_Method, idx = idx}, active = sp_agy_add.method_idx == idx)
				}
			}
		}
		// Account slug / name (optional if dir is provided; required for new profile)
		clay.Text("Profile name (lowercase slug; required when creating a new profile)", txt_single(th.text_muted, FONT_UI_SMALL))
		nbox := clay.ID("sp_agy_name_box")
		ui_hit_reg(nbox, Hit_Spage_Ex{kind = .Agy_Add_Field_Name})
		ui_text_input({
			box_id      = nbox,
			text_id     = clay.ID("sp_agy_name_text"),
			field       = &sp_agy_add.name_field,
			placeholder = "e.g. work or enterprise",
			focused     = sp_field_focused(&sp_agy_add.name_field),
			width       = fw,
			height      = FIELD_H,
			radius      = RADIUS_MD,
		})
		// Profile folder (optional) + Browse…
		clay.Text("Existing agy profile folder (--gemini-dir, optional)", txt_single(th.text_muted, FONT_UI_SMALL))
		dbox := clay.ID("sp_agy_dir_box")
		ui_hit_reg(dbox, Hit_Spage_Ex{kind = .Agy_Add_Field_Dir})
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			ui_text_input({
				box_id      = dbox,
				text_id     = clay.ID("sp_agy_dir_text"),
				field       = &sp_agy_add.dir_field,
				placeholder = "Leave empty for a new managed profile, or pick folder",
				focused     = sp_field_focused(&sp_agy_add.dir_field),
				width       = max(px(80), fw - sp_ex_btn_w("Browse…") - px(SP_2)),
				height      = FIELD_H,
				radius      = RADIUS_MD,
			})
			sp_ex_btn(clay.ID("sp_agy_browse"), "Browse…", {kind = .Agy_Add_Browse}, disabled = sp_agy_add.op.active)
		}
		// GCP Project & Location (required for Gemini Enterprise / optional otherwise)
		is_ent := core.AGY_METHODS[clamp(sp_agy_add.method_idx, 0, len(core.AGY_METHODS) - 1)] == "oauth-business"
		clay.Text(is_ent ? "GCP project (required for Gemini Enterprise)" : "GCP project (optional)", txt_single(th.text_muted, FONT_UI_SMALL))
		pbox := clay.ID("sp_agy_proj_box")
		ui_hit_reg(pbox, Hit_Spage_Ex{kind = .Agy_Add_Field_Project})
		ui_text_input({
			box_id      = pbox,
			text_id     = clay.ID("sp_agy_proj_text"),
			field       = &sp_agy_add.project_field,
			placeholder = "my-gcp-project",
			focused     = sp_field_focused(&sp_agy_add.project_field),
			width       = fw,
			height      = FIELD_H,
			radius      = RADIUS_MD,
		})
		clay.Text(is_ent ? "GCP location (required for Gemini Enterprise)" : "GCP location (optional)", txt_single(th.text_muted, FONT_UI_SMALL))
		lbox := clay.ID("sp_agy_loc_box")
		ui_hit_reg(lbox, Hit_Spage_Ex{kind = .Agy_Add_Field_Location})
		ui_text_input({
			box_id      = lbox,
			text_id     = clay.ID("sp_agy_loc_text"),
			field       = &sp_agy_add.location_field,
			placeholder = "us-central1 or global",
			focused     = sp_field_focused(&sp_agy_add.location_field),
			width       = fw,
			height      = FIELD_H,
			radius      = RADIUS_MD,
		})
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			sp_ex_btn(clay.ID("sp_agy_save"), sp_agy_add.op.active ? "Adding…" : "Add account", {kind = .Agy_Add_Save}, primary = true, disabled = sp_agy_add.op.active)
			sp_ex_btn(clay.ID("sp_agy_cancel"), "Cancel", {kind = .Agy_Add_Cancel}, disabled = sp_agy_add.op.active)
		}
	}
}

@(private = "file")
sp_overlays_card :: proc() {
	th := theme()
	room := max(spage.card_w - px(2 * SP_3), px(120))
	badge := sp_overlays.list.pending_count > 0 ? fmt.tprintf("%d pending", sp_overlays.list.pending_count) : ""
	if sp_card("Harness overlays", badge) {
		if sp_row("Overlays", "What mods add to a coding agent's row: a minimum version, install and update commands, status rules.", controls_w = sp_ex_btn_w("Refresh")) {
			sp_ex_btn(clay.ID("sp_ov_refresh"), sp_overlays.load_op.active ? "Loading…" : "Refresh", {kind = .Overlay_Refresh}, disabled = sp_overlays.load_op.active)
		}
		if sp_overlays.err != "" {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_1), pu(SP_2)}}}) {
				ui_err_line(sp_overlays.err, room, max_lines = 2)
			}
		} else if len(sp_overlays.list.overlays) == 0 {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_1), pu(SP_2)}}}) {
				clay.Text("No active or pending harness overlays.", txt_single(th.text_muted, FONT_UI_SMALL))
			}
		} else {
			for ov, i in sp_overlays.list.overlays {
				is_pending := ov.status == "pending"
				busy := sp_overlays.mut_op.active && sp_overlays.mut_id == ov.overlay_id
				title := fmt.tprintf("%s · %s (%s)", ov.harness, ov.row_id, ov.mod_id != "" ? ov.mod_id : ov.owner_kind)
				detail_parts := make([dynamic]string, 0, 4, context.temp_allocator)
				if ov.min_version != "" do append(&detail_parts, fmt.tprintf("min %s", ov.min_version))
				// the commands as they run (placeholders filled in), when the core expanded them
				if c := ov.expanded_install_cmd != "" ? ov.expanded_install_cmd : ov.install_cmd; c != "" do append(&detail_parts, fmt.tprintf("install: %s", c))
				if c := ov.expanded_update_cmd != "" ? ov.expanded_update_cmd : ov.update_cmd; c != "" do append(&detail_parts, fmt.tprintf("update: %s", c))
				if len(ov.status_rules) > 0 do append(&detail_parts, fmt.tprintf("%d status rule(s)", len(ov.status_rules)))
				if ov.why != "" do append(&detail_parts, ov.why)
				detail := strings.join(detail_parts[:], " · ", context.temp_allocator)
				bw: f32
				rej_key, rm_key := sp_overlay_confirm_key(ov.overlay_id, false), sp_overlay_confirm_key(ov.overlay_id, true)
				asking_rej, asking_rm := sp_md_confirm_shown(rej_key), sp_md_confirm_shown(rm_key)
				bw = is_pending ? sp_ex_btn_w("Approve") + sp_ex_btn_w("Reject…") + px(SP_2) : sp_ex_btn_w("Remove…")
				if sp_row(title, detail, []string{ov.status}, stack = is_pending, controls_w = bw) {
					if is_pending {
						sp_ex_btn(clay.ID("sp_ov_ok", u32(i)), busy ? "Working…" : "Approve", {kind = .Overlay_Approve, idx = i}, primary = true, disabled = busy)
						sp_ex_btn(clay.ID("sp_ov_rej", u32(i)), "Reject…", {kind = .Overlay_Reject, idx = i}, warn = true, active = asking_rej, disabled = busy)
					} else {
						sp_ex_btn(clay.ID("sp_ov_rm", u32(i)), busy ? "Removing…" : "Remove…", {kind = .Overlay_Remove, idx = i}, warn = true, active = asking_rm, disabled = busy)
					}
				}
				if asking_rej || asking_rm {
					what := fmt.tprintf("%s · %s", ov.harness, ov.row_id)
					text := asking_rm ? fmt.tprintf("Remove the overlay for %s? Deckhand stops applying it. This can't be undone.", what) : fmt.tprintf("Reject the overlay for %s? It is deleted without being applied. This can't be undone.", what)
					sp_row_confirm(clay.ID("sp_ov_confirm"), text, asking_rm ? "Remove" : "Reject", {kind = .Overlay_Confirm, idx = i, idx2 = asking_rm ? 1 : 0}, busy, room)
				}
			}
		}
	}
}

// ---- Section 3.1: Atlas & Learning ----

sp_section_atlas :: proc(rows: []core.Settings_File_Row) {
	th := theme()
	if !core.atlas_offered() {
		sp_note("Atlas runs on pi: install pi under Harnesses & Accounts.")
		return
	}
	atlas_res_ensure(.Overview)

	if sp_card("Identity & Models") {
		sp_setting(core.setting_by_id("agent_name"), rows)
		sp_setting(core.setting_by_id("atlas_model"), rows)
		sp_files(rows, .Atlas, "")
		sp_setting(core.setting_by_id("review_model"), rows)
		sp_setting(core.setting_by_id("investigator_model"), rows)
	}

	if sp_card("Learning switches") {
		sp_setting(core.setting_by_id("atlas_learns"), rows)
		sp_setting(core.setting_by_id("review_enabled"), rows)
		sp_setting(core.setting_by_id("prompt_recall_enabled"), rows)
		sp_setting(core.setting_by_id("memory_cross_project"), rows)
		sp_setting(core.setting_by_id("atlas_auto_investigate"), rows)
	}

	if sp_card("Safety dials") {
		dials := [3]struct {
			area: core.Safety_Area,
			id:   string,
		}{
			{.Mods, "dial_mods"},
			{.Atlas_Memory, "dial_atlas_memory"},
			{.Atlas_Skills, "dial_atlas_skills"},
		}
		levels := [3]struct {
			lv:    core.Safety_Dial,
			label: string,
		}{
			{.Strict, "Strict"},
			{.Balanced, "Balanced"},
			{.Free, "Free"},
		}
		dw := sp_ex_btn_w("Strict") + sp_ex_btn_w("Balanced") + sp_ex_btn_w("Free") + px(2 * SP_1)
		for d in dials {
			s := core.setting_by_id(d.id)
			cur := core.safety_dial_of(d.area)
			if sp_row(core.setting_label(s), s.hint, nil, controls_w = dw) {
				for lv in levels {
					code := int(d.area) * 4 + int(lv.lv)
					sp_ex_btn(clay.ID("sp_dial", u32(code)), lv.label, {kind = .Atlas_Dial_Set, idx = int(d.area), idx2 = int(lv.lv)}, active = cur == lv.lv)
				}
			}
		}
	}

	if sp_card("Budgets & retention") {
		// 24h Review Token Budget (presets + custom numeric input)
		cur_bud := core.review_daily_budget()
		presets := [4]struct {
			val:   int,
			label: string,
		}{
			{25_000, "25k"},
			{50_000, "50k"},
			{100_000, "100k"},
			{250_000, "250k"},
		}
		bud_hint := fmt.tprintf("Current: %s tokens / 24h · Used: %s", atlas_fmt_tokens(cur_bud), atlas_fmt_tokens(atlas_page.overview.review_budget.used_24h))
		bw := sp_ex_btn_w("25k") + sp_ex_btn_w("50k") + sp_ex_btn_w("100k") + sp_ex_btn_w("250k") + sp_ex_btn_w("Custom…") + px(4 * SP_1)
		if sp_row("24h review token budget", bud_hint, nil, stack = true, controls_w = bw) {
			for pr, pi in presets {
				sp_ex_btn(clay.ID("sp_bud_pre", u32(pi)), pr.label, {kind = .Atlas_Budget_Preset, idx = pr.val}, active = cur_bud == pr.val)
			}
			sp_ex_btn(clay.ID("sp_bud_cust"), sp_atlas_budget.editing ? "Close" : "Custom…", {kind = .Atlas_Budget_Edit}, active = sp_atlas_budget.editing)
		}
		if sp_atlas_budget.editing {
			room := max(spage.card_w - px(2 * SP_3), px(120))
			if clay.UI()({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_1), pu(SP_2)}, childGap = pu(SP_2), layoutDirection = .TopToBottom},
			}) {
				if sp_atlas_budget.err != "" do ui_err_line(sp_atlas_budget.err, room, max_lines = 2)
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					bbox := clay.ID("sp_bud_box")
					ui_hit_reg(bbox, Hit_Spage_Ex{kind = .Atlas_Budget_Field})
					ui_text_input({
						box_id      = bbox,
						text_id     = clay.ID("sp_bud_text"),
						field       = &sp_atlas_budget.field,
						placeholder = "Tokens (e.g. 75000; 0 = default 50000)",
						focused     = sp_field_focused(&sp_atlas_budget.field),
						width       = clamp(room - px(160), px(90), px(240)),
						height      = FIELD_H,
						radius      = RADIUS_MD,
					})
					sp_ex_btn(clay.ID("sp_bud_save"), "Save", {kind = .Atlas_Budget_Save}, primary = true)
					sp_ex_btn(clay.ID("sp_bud_cancel"), "Cancel", {kind = .Atlas_Budget_Cancel})
				}
			}
		}

		// Transcript FTS retention (30d | 90d | 365d | Unlimited)
		cur_ret := state.settings.memory_fts_retention_chosen && state.settings.memory_fts_retention_days == 0 ? 0 : (state.settings.memory_fts_retention_days > 0 ? state.settings.memory_fts_retention_days : core.MEMORY_TRANSCRIPT_FTS_RETENTION_DAYS)
		ret_opts := [4]struct {
			days:  int,
			label: string,
		}{
			{30, "30d"},
			{90, "90d"},
			{365, "365d"},
			{0, "Unlimited"},
		}
		rw := sp_ex_btn_w("30d") + sp_ex_btn_w("90d") + sp_ex_btn_w("365d") + sp_ex_btn_w("Unlimited") + px(3 * SP_1)
		if sp_row("Transcript search retention", "Transcripts older than this drop out of Atlas's search; the files stay on disk.", nil, stack = true, controls_w = rw) {
			for ro, ri in ret_opts {
				sp_ex_btn(clay.ID("sp_ret_opt", u32(ri)), ro.label, {kind = .Atlas_Retention_Set, idx = ro.days}, active = cur_ret == ro.days)
			}
		}
	}

	if sp_card("Operations") {
		if sp_row("Atlas", "Chat, the Inbox, Memory search, Insights and the activity log.", controls_w = sp_ex_btn_w("Open Atlas Operations →")) {
			sp_ex_btn(clay.ID("sp_open_atlas_ops"), "Open Atlas Operations →", {kind = .Open_Atlas_Ops}, primary = true)
		}
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), 0, pu(SP_2)}}}) {
			clay.Text("All switches and dials here apply immediately.", txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
}

// ---- Section 3.3: Automation & Jobs ----

sp_section_jobs :: proc(rows: []core.Settings_File_Row) {
	th := theme()
	if sp_card("Execution") {
		sp_setting(core.setting_by_id("jobs_paused"), rows)
		sp_setting(core.setting_by_id("pi_path"), rows)
		sp_setting(core.setting_by_id("jobs"), rows)
		sp_files(rows, .Jobs, "Execution")
	}
	if sp_card("Limits & safety stops") {
		room := max(spage.card_w - px(2 * SP_3), px(120))
		for row in Job_Limit_Row {
			cur := sp_job_limit_val(row)
			steps := JOB_LIMIT_STEPS[row]
			editing_here := sp_job_limit_edit.open && sp_job_limit_edit.row == row
			hint := fmt.tprintf("Current: %s", limit_text(row, cur))
			bw: f32 = sp_ex_btn_w("Custom…")
			for v in steps do bw += sp_ex_btn_w(limit_text(row, v)) + px(SP_1)
			if sp_row(JOB_LIMIT_LABELS[row], hint, nil, stack = true, controls_w = bw) {
				for v, si in steps {
					sp_ex_btn(
						clay.ID("sp_jlim", u32(int(row) * 8 + si)),
						limit_text(row, v),
						{kind = .Job_Limit_Preset, idx = int(row), idx2 = si},
						active = abs(cur - v) < 0.0001,
					)
				}
				sp_ex_btn(clay.ID("sp_jlim_cust", u32(row)), editing_here ? "Close" : "Custom…", {kind = .Job_Limit_Edit_Toggle, idx = int(row)}, active = editing_here)
			}
			if editing_here {
				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_1), pu(SP_2)}, childGap = pu(SP_2), layoutDirection = .TopToBottom},
				}) {
					if sp_job_limit_edit.err != "" do ui_err_line(sp_job_limit_edit.err, room, max_lines = 2)
					ph := sp_job_limit_placeholder(row)
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						jbox := clay.ID("sp_jlim_box")
						ui_hit_reg(jbox, Hit_Spage_Ex{kind = .Job_Limit_Field})
						ui_text_input({
							box_id      = jbox,
							text_id     = clay.ID("sp_jlim_text"),
							field       = &sp_job_limit_edit.field,
							placeholder = ph,
							focused     = sp_field_focused(&sp_job_limit_edit.field),
							width       = clamp(room - px(160), px(90), px(220)),
							height      = FIELD_H,
							radius      = RADIUS_MD,
						})
						sp_ex_btn(clay.ID("sp_jlim_save"), "Apply", {kind = .Job_Limit_Save}, primary = true)
						sp_ex_btn(clay.ID("sp_jlim_cancel"), "Cancel", {kind = .Job_Limit_Cancel})
					}
					clay.Text(ph, txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
		}
	}
}

@(private = "file")
sp_job_limit_val :: proc(row: Job_Limit_Row) -> f64 {
	l := state.settings.job_limits
	switch row {
	case .Max_Cost:    return l.max_cost
	case .Timeout:     return f64(l.timeout)
	case .Max_Turns:   return f64(l.max_turns)
	case .Day:         return l.day
	case .Week:        return l.week
	case .Month:       return l.month
	case .Concurrency: return f64(l.concurrency)
	case .Loop_Calls:  return f64(core.limit_loop())
	case .Stall:       return f64(core.limit_stall())
	case .Fail_Pause:  return f64(core.limit_fail())
	}
	return 0
}

@(private = "file")
sp_job_limit_placeholder :: proc(row: Job_Limit_Row) -> string {
	switch row {
	case .Max_Cost, .Day, .Week, .Month: return "USD amount (e.g. 2.50; 0 = off)"
	case .Timeout:                       return "Seconds (e.g. 900; 0 = off)"
	case .Stall:                         return "Seconds >= 60 (e.g. 600)"
	case .Max_Turns, .Concurrency:       return "Integer (0 = off)"
	case .Loop_Calls, .Fail_Pause:       return "Positive integer (e.g. 5)"
	}
	return "Number"
}

@(private = "file")
sp_job_limit_cmd :: proc(row: Job_Limit_Row, val: f64) -> core.Set_Job_Limits {
	c: core.Set_Job_Limits
	switch row {
	case .Max_Cost:    c.max_cost = val
	case .Timeout:     c.timeout = i64(val)
	case .Max_Turns:   c.max_turns = int(val)
	case .Day:         c.day = val
	case .Week:        c.week = val
	case .Month:       c.month = val
	case .Concurrency: c.concurrency = int(val)
	case .Loop_Calls:  c.loop_calls = int(val)
	case .Stall:       c.stall = i64(val)
	case .Fail_Pause:  c.fail_pause = int(val)
	}
	return c
}

sp_job_limit_apply_custom :: proc() {
	if !sp_job_limit_edit.open do return
	row := sp_job_limit_edit.row
	raw := strings.trim_space(tf_text(&sp_job_limit_edit.field))
	val: f64
	#partial switch row {
	case .Max_Cost, .Day, .Week, .Month:
		v, ok := strconv.parse_f64(raw)
		if !ok || math.is_nan(v) || math.is_inf(v, 0) || v < 0 || v > 100_000 {
			sp_sections_set_str(&sp_job_limit_edit.err, "Enter a finite USD amount between 0 and 100,000")
			app.redraw = true
			return
		}
		val = v
	case:
		iv, ok := strconv.parse_i64(raw)
		lo, hi: i64 = 0, 86400
		#partial switch row {
		case .Timeout:     lo, hi = 0, 86400
		case .Max_Turns:   lo, hi = 0, 10000
		case .Concurrency: lo, hi = 0, 64
		case .Loop_Calls:  lo, hi = 2, 1000
		case .Stall:       lo, hi = 60, 86400
		case .Fail_Pause:  lo, hi = 1, 1000
		}
		if !ok || iv < lo || iv > hi {
			sp_sections_set_str(&sp_job_limit_edit.err, fmt.tprintf("Enter an integer between %d and %d", lo, hi))
			app.redraw = true
			return
		}
		val = f64(iv)
	}
	sp_sections_set_str(&sp_job_limit_edit.err, "")
	ui_do_checked(sp_job_limit_cmd(row, val), JOB_LIMIT_LABELS[row])
	sp_job_limit_edit.open = false
	sp_clear_active_field()
	app.redraw = true
}

sp_atlas_budget_apply_custom :: proc() {
	raw := strings.trim_space(tf_text(&sp_atlas_budget.field))
	v, ok := strconv.parse_int(raw)
	if !ok || v < 0 || v > 10_000_000 {
		sp_sections_set_str(&sp_atlas_budget.err, "Enter an integer between 0 and 10,000,000 (0 = default 50,000)")
		app.redraw = true
		return
	}
	sp_sections_set_str(&sp_atlas_budget.err, "")
	ui_do_checked(core.Set_Review_Budget{tokens = v}, "Review token budget")
	sp_atlas_budget.editing = false
	sp_clear_active_field()
	app.redraw = true
}

// ---- Click & Enter dispatch for extended sections ----

sp_sections_enter :: proc() -> bool {
	if sp_agy_add.open && (spage.active_field == &sp_agy_add.dir_field ||
	   spage.active_field == &sp_agy_add.name_field ||
	   spage.active_field == &sp_agy_add.project_field ||
	   spage.active_field == &sp_agy_add.location_field) {
		sp_agy_add_submit()
		return true
	}
	if sp_atlas_budget.editing && spage.active_field == &sp_atlas_budget.field {
		sp_atlas_budget_apply_custom()
		return true
	}
	if sp_job_limit_edit.open && spage.active_field == &sp_job_limit_edit.field {
		sp_job_limit_apply_custom()
		return true
	}
	return false
}

sp_sections_click :: proc(h: Hit_Spage_Ex) -> bool {
	#partial switch h.kind {
	case .Confirm_Policy_Caller:
		sp_confirm_ui.caller_idx = clamp(h.idx, 0, len(SP_CONFIRM_CALLERS) - 1)
		sp_confirm_ui.auto_confirm_open = false
	case .Confirm_Policy_Set:
		if h.idx >= 0 && h.idx < len(SP_CONFIRM_CLASSES) && h.idx2 >= 0 && h.idx2 < len(core.Confirm_Mode) {
			ki := clamp(sp_confirm_ui.caller_idx, 0, len(SP_CONFIRM_CALLERS) - 1)
			caller := SP_CONFIRM_CALLERS[ki]
			cls := SP_CONFIRM_CLASSES[h.idx]
			next := core.Confirm_Mode(h.idx2)
			cur := state.settings.confirm[caller][cls]
			if next == .Auto && cur != .Auto {
				sp_confirm_ui.auto_confirm_open = true
				sp_confirm_ui.auto_confirm_cls = h.idx
				sp_confirm_ui.auto_confirm_caller = ki
			} else {
				sp_confirm_ui.auto_confirm_open = false
				if next != cur {
					ui_do_checked(core.Set_Confirm_Policy{caller = caller, class = cls, mode = next}, "Confirmation policy")
				}
			}
		}
	case .Confirm_Policy_Auto_Confirm:
		if sp_confirm_ui.auto_confirm_open &&
		   sp_confirm_ui.auto_confirm_cls >= 0 && sp_confirm_ui.auto_confirm_cls < len(SP_CONFIRM_CLASSES) &&
		   sp_confirm_ui.auto_confirm_caller >= 0 && sp_confirm_ui.auto_confirm_caller < len(SP_CONFIRM_CALLERS) {
			caller := SP_CONFIRM_CALLERS[sp_confirm_ui.auto_confirm_caller]
			cls := SP_CONFIRM_CLASSES[sp_confirm_ui.auto_confirm_cls]
			sp_confirm_ui.auto_confirm_open = false
			ui_do_checked(core.Set_Confirm_Policy{caller = caller, class = cls, mode = .Auto}, "Confirmation policy")
		}
	case .Confirm_Policy_Auto_Cancel:
		sp_confirm_ui.auto_confirm_open = false
	case .Close_Confirm_Cycle:
		if h.idx >= 0 && h.idx < len(SP_CLOSE_TAB_KINDS) && h.idx2 >= 0 && h.idx2 < len(core.Close_Confirm) {
			ui_do_checked(core.Set_Close_Confirm{tab_kind = SP_CLOSE_TAB_KINDS[h.idx], rule = core.Close_Confirm(h.idx2)}, "Close tab prompt")
		}
	case .Agy_Add_Open:
		sp_agy_add_open()
	case .Agy_Add_Browse:
		if core.platform.run_later != nil do core.platform.run_later(sp_agy_pick_folder_deferred)
		else do sp_agy_pick_folder_deferred()
	case .Agy_Add_Field_Dir:
		sp_focus_field(&sp_agy_add.dir_field, clay.ID("sp_agy_dir_text"), clay.ID("sp_agy_dir_box"))
	case .Agy_Add_Field_Name:
		sp_focus_field(&sp_agy_add.name_field, clay.ID("sp_agy_name_text"), clay.ID("sp_agy_name_box"))
	case .Agy_Add_Field_Project:
		sp_focus_field(&sp_agy_add.project_field, clay.ID("sp_agy_proj_text"), clay.ID("sp_agy_proj_box"))
	case .Agy_Add_Field_Location:
		sp_focus_field(&sp_agy_add.location_field, clay.ID("sp_agy_loc_text"), clay.ID("sp_agy_loc_box"))
	case .Agy_Add_Method:
		sp_agy_add.method_idx = clamp(h.idx, 0, len(core.AGY_METHODS) - 1)
	case .Agy_Add_Save:
		sp_agy_add_submit()
	case .Agy_Add_Cancel:
		sp_agy_add_close()
	case .Overlay_Refresh:
		sp_overlays_refresh()
	case .Overlay_Approve:
		if h.idx >= 0 && h.idx < len(sp_overlays.list.overlays) {
			ov := sp_overlays.list.overlays[h.idx]
			sp_overlay_mutate(ov.overlay_id, core.Harness_Overlay_Approve{overlay_id = ov.overlay_id, reject = false}, "Harness overlay approved")
		}
	case .Overlay_Reject, .Overlay_Remove: // they ask first, inline under their row
		if h.idx >= 0 && h.idx < len(sp_overlays.list.overlays) && !sp_overlays.mut_op.active {
			sp_md_confirm_open(sp_overlay_confirm_key(sp_overlays.list.overlays[h.idx].overlay_id, h.kind == .Overlay_Remove))
		}
	case .Overlay_Confirm:
		if h.idx < 0 || h.idx >= len(sp_overlays.list.overlays) do break
		ov := sp_overlays.list.overlays[h.idx]
		remove := h.idx2 == 1
		if !sp_md_confirm_shown(sp_overlay_confirm_key(ov.overlay_id, remove)) do break
		sp_md_confirm_close()
		if remove do sp_overlay_mutate(ov.overlay_id, core.Harness_Overlay_Remove{overlay_id = ov.overlay_id}, "Harness overlay removed")
		else do sp_overlay_mutate(ov.overlay_id, core.Harness_Overlay_Approve{overlay_id = ov.overlay_id, reject = true}, "Harness overlay rejected")
	case .Folders_Forget_Start:
		if sp_missing_project_count() > 0 && !atlas_op_in_flight(.Projects_Forget_Missing) do sp_md_confirm_open(SP_FORGET_CONFIRM)
	case .Folders_Forget_Confirm:
		if !sp_md_confirm_shown(SP_FORGET_CONFIRM) || atlas_op_in_flight(.Projects_Forget_Missing) || sp_missing_project_count() == 0 do break // no cwds: the core takes every one
		sp_md_confirm_close()
		_ = atlas_op_start(.Projects_Forget_Missing, sp_forget_missing_cmd()) // the listed folders only
	case .Atlas_Dial_Set:
		ui_do_checked(core.Set_Safety_Dial{area = core.Safety_Area(h.idx), level = core.Safety_Dial(h.idx2)}, "Safety dial")
	case .Atlas_Budget_Preset:
		ui_do_checked(core.Set_Review_Budget{tokens = h.idx}, "Review token budget")
		sp_atlas_budget.editing = false
		sp_clear_active_field()
	case .Atlas_Budget_Edit:
		sp_atlas_budget.editing = !sp_atlas_budget.editing
		sp_sections_set_str(&sp_atlas_budget.err, "")
		if sp_atlas_budget.editing {
			tf_set(&sp_atlas_budget.field, fmt.tprintf("%d", core.review_daily_budget()))
			sp_focus_field(&sp_atlas_budget.field, clay.ID("sp_bud_text"), clay.ID("sp_bud_box"))
		} else {
			sp_clear_active_field()
		}
	case .Atlas_Budget_Field:
		sp_focus_field(&sp_atlas_budget.field, clay.ID("sp_bud_text"), clay.ID("sp_bud_box"))
	case .Atlas_Budget_Save:
		sp_atlas_budget_apply_custom()
	case .Atlas_Budget_Cancel:
		sp_atlas_budget.editing = false
		sp_sections_set_str(&sp_atlas_budget.err, "")
		sp_clear_active_field()
	case .Atlas_Retention_Set:
		ui_do_checked(core.Set_Memory_Fts_Retention{days = h.idx}, "Transcript retention")
	case .Job_Limit_Preset:
		if h.idx >= 0 && h.idx < len(Job_Limit_Row) {
			row := Job_Limit_Row(h.idx)
			steps := JOB_LIMIT_STEPS[row]
			if h.idx2 >= 0 && h.idx2 < len(steps) {
				ui_do_checked(sp_job_limit_cmd(row, steps[h.idx2]), JOB_LIMIT_LABELS[row])
				if sp_job_limit_edit.open && sp_job_limit_edit.row == row {
					sp_job_limit_edit.open = false
					sp_clear_active_field()
				}
			}
		}
	case .Job_Limit_Edit_Toggle:
		if h.idx >= 0 && h.idx < len(Job_Limit_Row) {
			row := Job_Limit_Row(h.idx)
			if sp_job_limit_edit.open && sp_job_limit_edit.row == row {
				sp_job_limit_edit.open = false
				sp_clear_active_field()
			} else {
				sp_job_limit_edit.open = true
				sp_job_limit_edit.row = row
				sp_sections_set_str(&sp_job_limit_edit.err, "")
				v := sp_job_limit_val(row)
				if row == .Max_Cost || row == .Day || row == .Week || row == .Month {
					tf_set(&sp_job_limit_edit.field, fmt.tprintf("%.2f", v))
				} else {
					tf_set(&sp_job_limit_edit.field, fmt.tprintf("%.0f", v))
				}
				sp_focus_field(&sp_job_limit_edit.field, clay.ID("sp_jlim_text"), clay.ID("sp_jlim_box"))
			}
		}
	case .Job_Limit_Field:
		sp_focus_field(&sp_job_limit_edit.field, clay.ID("sp_jlim_text"), clay.ID("sp_jlim_box"))
	case .Job_Limit_Save:
		sp_job_limit_apply_custom()
	case .Job_Limit_Cancel:
		sp_job_limit_edit.open = false
		sp_sections_set_str(&sp_job_limit_edit.err, "")
		sp_clear_active_field()
	case:
		return false
	}
	return true
}

// The Settings › Sessions, Folders & Safety group of Atlas_Op_Kind (ui_atlas_ops.odin's atlas_op_spec delegates here).
sp_sections_op_spec :: proc(kind: Atlas_Op_Kind) -> Atlas_Op_Spec {
	#partial switch kind {
	case .Projects_Forget_Missing:
		return {fail_msg = "Could not remove the missing projects", on_done = sp_forget_missing_done}
	}
	return {}
}

// The reply's count, never assumed: a project that got pinned, opened or busy meanwhile stays.
@(private = "file")
sp_forget_missing_done :: proc(kind: Atlas_Op_Kind, r: core.Result, key, arg1, arg2: string, uval: u64, bval: bool) -> bool {
	wire: struct {
		removed: int `json:"removed"`,
	}
	_ = atlas_decode_temp(r.data, &wire)
	n := max(wire.removed, 0)
	if n == 0 do toast_show("No missing projects were removed (pinned, open and busy ones stay)")
	else do toast_show(fmt.tprintf("Removed %d missing %s from Deckhand's list", n, n == 1 ? "project" : "projects"))
	return true
}

// ---- Remove missing projects (Sessions, Folders & Safety › Folders; the sidebar's Show hidden links here) ----

SP_FORGET_CONFIRM :: "forget_missing" // its inline confirmation's key (sp_md_confirm_open)

// Whether Remove missing projects takes p out of Deckhand's list, by the core's rule
// (core.project_forgettable) as the state shows it: this Mac's project, its folder gone
// (Project.missing), not pinned, no open tab, no work waiting.
sp_missing_project :: proc(p: core.Project) -> bool {
	if p.group != .Projects || p.machine != 0 || p.cwd == "" || !p.missing do return false
	return core.project_pinned(p) < 0 && !core.project_open(p.id) && core.project_status(p.id) != .Waiting
}

sp_missing_project_count :: proc() -> int {
	n := 0
	for p in state.projects do if sp_missing_project(p) do n += 1
	return n
}

// The projects the confirmation lists, in its order (temp).
sp_missing_projects :: proc() -> []core.Project {
	out := make([dynamic]core.Project, 0, 8, context.temp_allocator)
	for p in state.projects do if sp_missing_project(p) do append(&out, p)
	return out[:]
}

// Remove's command: exactly the folders the confirmation lists (not every project whose folder is
// gone by the time the core runs it).
sp_forget_missing_cmd :: proc() -> core.Projects_Forget_Missing {
	ps := sp_missing_projects()
	cwds := make([]string, len(ps), context.temp_allocator)
	for p, i in ps do cwds[i] = p.cwd
	return {cwds = cwds}
}

// The Folders card's row, hidden while there is none; Remove… asks inline, listing them.
@(private = "file")
sp_missing_projects_row :: proc() {
	n := sp_missing_project_count()
	asking := sp_md_confirm_shown(SP_FORGET_CONFIRM)
	if n == 0 {
		if asking do sp_md_confirm_close()
		return
	}
	busy := atlas_op_in_flight(.Projects_Forget_Missing)
	if sp_row(fmt.tprintf("Missing project folders: %d", n), "Projects whose folder no longer exists", controls_w = sp_ex_btn_w("Remove…")) {
		sp_ex_btn(clay.ID("sp_forget_start"), busy ? "Removing…" : "Remove…", {kind = .Folders_Forget_Start}, active = asking, disabled = busy)
	}
	if !asking do return
	room := max(spage.card_w - px(2 * SP_3), px(120))
	names := make([dynamic]string, 0, n, context.temp_allocator)
	for p in sp_missing_projects() do append(&names, fmt.tprintf("%s  %s", core.project_name(p), core.fs_display(p.cwd)))
	noun := n == 1 ? "project" : "projects"
	text := fmt.tprintf("Remove %d missing %s from Deckhand's list? Their session history stays on disk; a project comes back if its folder does.", n, noun)
	sp_row_confirm(clay.ID("sp_forget_confirm"), text, fmt.tprintf("Remove %d", n), {kind = .Folders_Forget_Confirm}, busy, room, strings.join(names[:], "\n", context.temp_allocator))
}

@(private = "file")
sp_overlay_confirm_key :: proc(overlay_id: string, remove: bool) -> string {
	return fmt.tprintf("overlay_%s:%s", remove ? "remove" : "reject", overlay_id)
}

// A confirmation inline under a card's row: the question, [ok_label] [Cancel] (Cancel and Esc
// close it: sp_md_confirm_close), then an optional list (all of it, in the page's scroll).
@(private = "file")
sp_row_confirm :: proc(id: clay.ElementId, text, ok_label: string, ok: Hit_Spage_Ex, busy: bool, room: f32, list := "") {
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_1), pu(SP_2)}}}) {
		if clay.UI(id)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
			backgroundColor = cc(with_alpha(th.error, 0.10)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(with_alpha(th.error, 0.6)), width = clay.BorderOutside(pu(core.BORDER_W))},
		}) {
			inner := max(px(80), room - px(2 * SP_2))
			lines, _ := wrap_clip(text, inner, 4, FONT_UI_SMALL)
			clay.TextDynamic(lines, txt_wrap(th.text, FONT_UI_SMALL))
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				sp_ex_btn(clay.ID("sp_row_confirm_ok"), busy ? "Working…" : ok_label, ok, warn = true, disabled = busy)
				sp_ex_btn(clay.ID("sp_row_confirm_no"), "Cancel", {kind = .Md_Confirm_Cancel}, disabled = busy, tip = "Esc")
			}
			if list != "" do sp_long_text(clay.ID("sp_row_confirm_list"), list, inner, mono = false)
		}
	}
}
