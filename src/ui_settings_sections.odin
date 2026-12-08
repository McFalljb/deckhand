package main

// Extended Settings sections:
//   - .Sessions: Running, Folders, Safety Prompts (Set_Confirm_Policy + Set_Close_Confirm), Fix-ups
//   - .Agents: Cross-links to Instructions/Subagents/Skills, canonical 5-harness order (pi, Claude Code,
//     Codex, Antigravity, Copilot), upgraded Add Antigravity Account form (dir, name, method, GCP),
//     and Harness Overlays card (Harness_Overlay_List/Approve/Remove)
//   - .Atlas: Identity (agent_name), grouped searchable model pickers (review_model, investigator_model),
//     learning switches, 3 safety dials, 24h review token budget (presets + custom), transcript retention,
//     and Open Atlas Operations deep-link
//   - .Jobs: Pause all jobs switch, pi_path editor, all 10 Job_Limits with presets + custom numeric input

import "base:runtime"
import "core:fmt"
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

sp_agy_add: Sp_Agy_Add_State
sp_overlays: Sp_Overlays_State
sp_atlas_budget: Sp_Atlas_Budget_State
sp_job_limit_edit: Sp_Job_Limit_Edit_State

// ---- Safety prompts tables ----

SP_CONFIRM_CALLERS := [3]core.Caller_Kind{.Script, .Control, .Panel}
SP_CONFIRM_CALLER_LABELS := [3]string{"Script", "Control", "Panel"}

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
	btn_id := clay.ID(is_review ? "sp_atlas_review_model_btn" : "sp_atlas_inv_model_btn")
	cur := is_review ? state.settings.review_model : state.settings.investigator_model
	btn_lbl := cur != "" ? fmt.tprintf("%s ▾", clip(cur, px(180), FONT_UI_SMALL)) : "Choose model ▾"
	if sp_row(label, hint, nil, controls_w = sp_ex_btn_w(btn_lbl)) {
		sp_ex_btn(btn_id, btn_lbl, {kind = is_review ? .Atlas_Review_Model_Pick : .Atlas_Investigator_Model_Pick})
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
		sp_files(rows, .Sessions, "Folders")
	}
	if sp_card("Safety prompts") {
		room := max(spage.card_w - px(2 * SP_3), px(140))
		// 1) Caller x Command Class matrix (Settings.confirm -> Set_Confirm_Policy)
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_2), pu(SP_1)}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
			clay.Text("Caller confirmation rules", txt_single(th.text, WEIGHT_BOLD))
			lines, _ := wrap_clip("Choose whether Script, Control, and Panel callers must Ask, are Trusted, or run Auto for each command class.", room, 2, FONT_UI_SMALL)
			clay.TextDynamic(lines, txt_wrap(th.text_muted, FONT_UI_SMALL))
		}
		col_w := clamp(room * 0.19, px(54), px(88))
		lbl_w := max(px(64), room - 3 * col_w - px(3 * SP_2))
		// Header row
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(24))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			if clay.UI()({layout = {sizing = {clay.SizingFixed(lbl_w), clay.SizingFit()}}}) {
				clay.Text("Action class", txt_single(th.text_muted, FONT_UI_SMALL))
			}
			for cl in SP_CONFIRM_CALLER_LABELS {
				if clay.UI()({layout = {sizing = {clay.SizingFixed(col_w), clay.SizingFit()}, childAlignment = {x = .Center}}}) {
					clay.TextDynamic(clip(cl, col_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
		}
		for cls, ci in SP_CONFIRM_CLASSES {
			if clay.UI()({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(30))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
				border = {color = cc(th.border), width = {top = ci == 0 ? 0 : pu(core.BORDER_W)}},
			}) {
				if clay.UI()({layout = {sizing = {clay.SizingFixed(lbl_w), clay.SizingFit()}}}) {
					clay.TextDynamic(clip(SP_CONFIRM_CLASS_LABELS[ci], lbl_w, FONT_UI_SMALL), txt_single(th.text, FONT_UI_SMALL))
				}
				for caller, ki in SP_CONFIRM_CALLERS {
					mode := state.settings.confirm[caller][cls]
					if clay.UI()({layout = {sizing = {clay.SizingFixed(col_w), clay.SizingFit()}, childAlignment = {x = .Center}}}) {
						sp_ex_btn(
							clay.ID("sp_cpol", u32(ci * 4 + ki)),
							SP_CONFIRM_MODE_LABELS[mode],
							{kind = .Confirm_Policy_Cycle, idx = ci, idx2 = ki},
							active = mode == .Ask,
							warn = mode == .Auto,
							tip = fmt.tprintf("Click to cycle %s · %s (Ask / Trusted / Auto)", SP_CONFIRM_CALLER_LABELS[ki], SP_CONFIRM_CLASS_LABELS[ci]),
							max_w = col_w,
						)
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
			lines, _ := wrap_clip("When closing a running tab asks first (Auto, Always, or Never).", room, 2, FONT_UI_SMALL)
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
	// Concise cross-links to sibling Settings authoring pages (replaces old Atlas portal card)
	if sp_card("Shared Authoring") {
		bw := sp_ex_btn_w("Instructions →") + sp_ex_btn_w("Subagents →") + sp_ex_btn_w("Skills →") + px(2 * SP_2)
		if sp_row("Cross-harness authoring", "Manage shared instructions, subagent profiles, and skills right here in Settings.", controls_w = bw) {
			sp_ex_btn(clay.ID("sp_link_inst"), "Instructions →", {kind = .Nav_Section, idx = int(core.Setting_Section.Instructions)})
			sp_ex_btn(clay.ID("sp_link_sub"), "Subagents →", {kind = .Nav_Section, idx = int(core.Setting_Section.Subagents)})
			sp_ex_btn(clay.ID("sp_link_sk"), "Skills →", {kind = .Nav_Section, idx = int(core.Setting_Section.Skills)})
		}
	}
	// Harness Overlays card (Harness_Overlay_List / Approve / Remove)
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
	if sp_card("Harness Overlays", badge) {
		if sp_row("Mod-proposed & custom harness overlays", "Version minimums, install/update commands, or status match rules.", controls_w = sp_ex_btn_w("Refresh")) {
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
				if ov.install_cmd != "" do append(&detail_parts, fmt.tprintf("install: %s", ov.install_cmd))
				if ov.update_cmd != "" do append(&detail_parts, fmt.tprintf("update: %s", ov.update_cmd))
				if len(ov.status_rules) > 0 do append(&detail_parts, fmt.tprintf("%d status rule(s)", len(ov.status_rules)))
				if ov.why != "" do append(&detail_parts, ov.why)
				detail := strings.join(detail_parts[:], " · ", context.temp_allocator)
				bw := is_pending ? sp_ex_btn_w("Approve") + sp_ex_btn_w("Reject") + px(SP_2) : sp_ex_btn_w("Remove")
				if sp_row(title, detail, []string{ov.status}, stack = is_pending, controls_w = bw) {
					if is_pending {
						sp_ex_btn(clay.ID("sp_ov_ok", u32(i)), busy ? "Working…" : "Approve", {kind = .Overlay_Approve, idx = i}, primary = true, disabled = busy)
						sp_ex_btn(clay.ID("sp_ov_rej", u32(i)), "Reject", {kind = .Overlay_Reject, idx = i}, warn = true, disabled = busy)
					} else {
						sp_ex_btn(clay.ID("sp_ov_rm", u32(i)), busy ? "Removing…" : "Remove", {kind = .Overlay_Remove, idx = i}, warn = true, disabled = busy)
					}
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

	if sp_card("Identity, Prompt & Models") {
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
		if sp_row("Transcript search retention", "Transcripts older than this window leave the FTS5 index (files stay on disk).", nil, stack = true, controls_w = rw) {
			for ro, ri in ret_opts {
				sp_ex_btn(clay.ID("sp_ret_opt", u32(ri)), ro.label, {kind = .Atlas_Retention_Set, idx = ro.days}, active = cur_ret == ro.days)
			}
		}
	}

	if sp_card("Operations") {
		if sp_row("Atlas Operations Console", "Chat, Inbox triage, Memory search, Insights & Audit log.", controls_w = sp_ex_btn_w("Open Atlas Operations →")) {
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
	raw := strings.trim_space(tf_text(&sp_job_limit_edit.field))
	v, ok := strconv.parse_f64(raw)
	if !ok || v < 0 {
		sp_sections_set_str(&sp_job_limit_edit.err, "Enter a valid non-negative number")
		app.redraw = true
		return
	}
	sp_sections_set_str(&sp_job_limit_edit.err, "")
	ui_do_checked(sp_job_limit_cmd(sp_job_limit_edit.row, v), JOB_LIMIT_LABELS[sp_job_limit_edit.row])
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
	case .Confirm_Policy_Cycle:
		if h.idx >= 0 && h.idx < len(SP_CONFIRM_CLASSES) && h.idx2 >= 0 && h.idx2 < len(SP_CONFIRM_CALLERS) {
			cls := SP_CONFIRM_CLASSES[h.idx]
			caller := SP_CONFIRM_CALLERS[h.idx2]
			cur := state.settings.confirm[caller][cls]
			next := core.Confirm_Mode((int(cur) + 1) % len(core.Confirm_Mode))
			ui_do_checked(core.Set_Confirm_Policy{caller = caller, class = cls, mode = next}, "Confirmation policy")
		}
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
	case .Overlay_Reject:
		if h.idx >= 0 && h.idx < len(sp_overlays.list.overlays) {
			ov := sp_overlays.list.overlays[h.idx]
			sp_overlay_mutate(ov.overlay_id, core.Harness_Overlay_Approve{overlay_id = ov.overlay_id, reject = true}, "Harness overlay rejected")
		}
	case .Overlay_Remove:
		if h.idx >= 0 && h.idx < len(sp_overlays.list.overlays) {
			ov := sp_overlays.list.overlays[h.idx]
			sp_overlay_mutate(ov.overlay_id, core.Harness_Overlay_Remove{overlay_id = ov.overlay_id}, "Harness overlay removed")
		}
	case .Atlas_Dial_Set:
		ui_do_checked(core.Set_Safety_Dial{area = core.Safety_Area(h.idx), level = core.Safety_Dial(h.idx2)}, "Safety dial")
	case .Atlas_Budget_Preset:
		ui_do_checked(core.Set_Review_Budget{tokens = h.idx}, "Review token budget")
		sp_atlas_budget.editing = false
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
	case .Atlas_Review_Model_Pick:
		sp_open_atlas_model_picker(true, anchor_of(clay.ID("sp_atlas_review_model_btn"), app.pointer))
	case .Atlas_Investigator_Model_Pick:
		sp_open_atlas_model_picker(false, anchor_of(clay.ID("sp_atlas_inv_model_btn"), app.pointer))
	case .Job_Limit_Preset:
		if h.idx >= 0 && h.idx < len(Job_Limit_Row) {
			row := Job_Limit_Row(h.idx)
			steps := JOB_LIMIT_STEPS[row]
			if h.idx2 >= 0 && h.idx2 < len(steps) {
				ui_do_checked(sp_job_limit_cmd(row, steps[h.idx2]), JOB_LIMIT_LABELS[row])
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
