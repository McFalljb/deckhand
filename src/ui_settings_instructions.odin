package main

// Settings -> Instructions page:
//   - Reuses atlas_instructions_section (atlas_page.res[.Instructions] & atlas_inst_* ops — zero duplication!)
//   - Focused Project Instructions card (AGENTS.md / CLAUDE.md status + Open)
//   - Propose repo AGENTS.md interactive 2-step flow calling core.Agents_Md_Propose
//     (dry-run preview with unified diff + preview_digest CAS, then explicit Apply)

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core"
import clay "../build/clay-odin"

Sp_Wire_Agents_Md_Propose :: struct {
	ok:              bool   `json:"ok"`,
	project_root:    string `json:"project_root"`,
	target_path:     string `json:"target_path"`,
	added_count:     int    `json:"added_count"`,
	already_covered: int    `json:"already_covered"`,
	diff:            string `json:"diff"`,
	preview_digest:  string `json:"preview_digest"`,
	applied:         bool   `json:"applied"`,
	undoable:        bool   `json:"undoable"`,
	change_id:       u64    `json:"change_id"`,
	ledger_id:       string `json:"ledger_id"`,
}

Sp_Inst_Propose_State :: struct {
	selected_project: string, // heap; empty = focused project
	has_preview:      bool,
	project_root:     string, // heap
	target_path:      string, // heap
	added_count:      int,
	already_covered:  int,
	diff:             string, // heap
	preview_digest:   string, // heap
	err:              string, // heap
	applying:         bool,
	op:               Client_Async,
}

sp_inst_propose: Sp_Inst_Propose_State

sp_inst_propose_clear :: proc() {
	sp_inst_propose.has_preview = false
	sp_inst_propose.added_count = 0
	sp_inst_propose.already_covered = 0
	sp_sections_set_str(&sp_inst_propose.project_root, "")
	sp_sections_set_str(&sp_inst_propose.target_path, "")
	sp_sections_set_str(&sp_inst_propose.diff, "")
	sp_sections_set_str(&sp_inst_propose.preview_digest, "")
	sp_sections_set_str(&sp_inst_propose.err, "")
	sp_inst_propose.applying = false
}

// The page's project: while "Atlas: what's applied to this tab" filters, the tab's; else one picked
// on the page; else the focused project's. (The filter never writes the pick, so after it ends the
// page follows the focused project again.)
@(private)
sp_inst_effective_project :: proc(allocator := context.temp_allocator) -> string {
	if f := &atlas_page.tab_scope_filter; f.active && f.project_root != "" do return strings.clone(f.project_root, allocator)
	if sp_inst_propose.selected_project != "" {
		return strings.clone(sp_inst_propose.selected_project, allocator)
	}
	return atlas_focused_project_root(allocator)
}

sp_inst_propose_start :: proc(apply: bool) {
	if sp_inst_propose.op.active do return
	proj := apply ? sp_inst_propose.project_root : sp_inst_effective_project(context.temp_allocator)
	if proj == "" {
		sp_sections_set_str(&sp_inst_propose.err, "Focus or choose a local git project first.")
		app.redraw = true
		return
	}
	if apply && sp_inst_propose.preview_digest == "" {
		sp_sections_set_str(&sp_inst_propose.err, "Run Preview first to compute a fresh digest.")
		app.redraw = true
		return
	}
	sp_sections_set_str(&sp_inst_propose.err, "")
	sp_inst_propose.applying = apply
	cmd := core.Agents_Md_Propose{
		project_root    = proj,
		apply           = apply,
		expected_digest = apply ? sp_inst_propose.preview_digest : "",
	}
	r, ready, err := client_async_start(&sp_inst_propose.op, cmd)
	if err != "" {
		sp_inst_propose.applying = false
		sp_sections_set_str(&sp_inst_propose.err, err)
		app.redraw = true
		return
	}
	if ready do sp_inst_propose_apply_result(r, apply)
	app.redraw = true
}

@(private = "file")
sp_inst_propose_apply_result :: proc(r: core.Result, was_apply: bool) {
	sp_inst_propose.applying = false
	if !r.ok {
		sp_sections_set_str(&sp_inst_propose.err, r.error != "" ? r.error : (was_apply ? "Could not apply AGENTS.md update" : "Could not preview repo AGENTS.md proposal"))
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		sp_sections_set_str(&sp_inst_propose.err, "Background core reply did not finish")
		app.redraw = true
		return
	}
	wire: Sp_Wire_Agents_Md_Propose
	if ok, _ := core.atlas_wire_decode(r.data, &wire, context.temp_allocator); !ok {
		sp_sections_set_str(&sp_inst_propose.err, "Could not parse AGENTS.md proposal response")
		app.redraw = true
		return
	}
	if was_apply {
		sp_inst_propose_clear()
		toast_show(fmt.tprintf("Updated %s (+%d learned convention(s))", filepath.base(wire.target_path), wire.added_count))
		app.redraw = true
		return
	}
	sp_inst_propose.has_preview = true
	sp_inst_propose.added_count = wire.added_count
	sp_inst_propose.already_covered = wire.already_covered
	sp_sections_set_str(&sp_inst_propose.project_root, wire.project_root)
	sp_sections_set_str(&sp_inst_propose.target_path, wire.target_path)
	sp_sections_set_str(&sp_inst_propose.diff, wire.diff)
	sp_sections_set_str(&sp_inst_propose.preview_digest, wire.preview_digest)
	sp_sections_set_str(&sp_inst_propose.err, "")
	app.redraw = true
}

sp_inst_tick :: proc(timeout := CLIENT_ASYNC_DEFAULT_TIMEOUT) -> bool {
	status, r := client_async_poll(&sp_inst_propose.op, timeout)
	if status == .Idle || status == .Pending do return false
	was_apply := sp_inst_propose.applying
	sp_inst_propose.applying = false
	#partial switch status {
	case .Done:      sp_inst_propose_apply_result(r, was_apply)
	case .Lost:      sp_sections_set_str(&sp_inst_propose.err, LOST_NOTE)
	case .Timed_Out: sp_sections_set_str(&sp_inst_propose.err, "Timed out waiting for background core")
	}
	return true
}

// The project picked on the page ("" = the focused one). A change drops the proposal made for the
// one before.
sp_inst_set_project :: proc(root: string) {
	if root == sp_inst_propose.selected_project do return
	sp_inst_drop_proposal()
	sp_sections_set_str(&sp_inst_propose.selected_project, root)
}

// The page's project changed (a pick, or the "Applied to" filter on or off): a proposal made for
// the one before goes.
sp_inst_drop_proposal :: proc() {
	sp_inst_async_clear(abandon = true)
	sp_inst_propose_clear()
	app.redraw = true
}

sp_inst_async_clear :: proc(abandon := false) {
	client_async_drop(&sp_inst_propose.op, abandon = abandon)
	sp_inst_propose.applying = false
}

@(private = "file")
sp_inst_open_project_picker :: proc(anchor: [4]f32) {
	cur := sp_inst_effective_project(context.temp_allocator)
	opts := make([dynamic]Picker_Option, 0, len(state.projects), context.temp_allocator)
	seen := make(map[string]bool, len(state.projects), context.temp_allocator)
	for p in state.projects {
		if p.machine != 0 || p.group != .Projects || p.temp || p.cwd == "" do continue
		canon := core.scope_canonical_project(p.cwd, context.temp_allocator)
		if canon == "" || seen[canon] do continue
		seen[canon] = true
		append(&opts, Picker_Option{
			id      = canon,
			label   = core.project_name(p),
			detail  = core.fs_display(canon),
			checked = canon == cur,
		})
	}
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {sp_inst_set_project(val)}
	picker_open_with({
		mode        = .Single,
		kind        = .Custom,
		cb          = {on_pick = on_pick},
		anchor      = anchor,
		searchable  = true,
		placeholder = "Choose local project…",
		empty_text  = "No local projects found",
		min_w       = 280,
		max_w       = 440,
	}, opts[:])
}

// ---- Instructions page layout ----

sp_section_instructions :: proc(w: f32) {
	th := theme()
	atlas_res_ensure(.Instructions)
	atlas_scope_chip(w, harness = false, model = false) // it filters by the project only (sp_inst_effective_project)

	// Shared Instructions UI (Global AGENTS.md, Per-Harness Overrides, Effective Preview, Native Files + 2-step Adopt)
	if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childGap = pu(SP_3), layoutDirection = .TopToBottom}}) {
		atlas_instructions_section(w, "")
	}

	// Focused Project Instructions & Propose repo AGENTS.md
	proj := sp_inst_effective_project(context.temp_allocator)
	proj_name := proj != "" ? filepath.base(proj) : "None selected"
	room := max(w - px(2 * SP_3), px(120))
	if sp_card("Repository AGENTS.md & Proposal", width = w) {
		if proj != "" {
			agents_p := fmt.tprintf("%s/AGENTS.md", proj)
			claude_p := fmt.tprintf("%s/CLAUDE.md", proj)
			has_a := os.exists(agents_p)
			has_c := os.exists(claude_p)
			status_s := has_a && has_c ? "AGENTS.md & CLAUDE.md present" : (has_a ? "AGENTS.md present" : (has_c ? "CLAUDE.md present" : "No repo AGENTS.md yet"))
			bw := sp_ex_btn_w("Choose project ▾") + (has_a ? sp_ex_btn_w("Open AGENTS.md") + px(SP_1) : 0)
			if sp_row(fmt.tprintf("Project: %s", proj_name), fmt.tprintf("%s · %s", core.fs_display(proj), status_s), stack = true, controls_w = bw) {
				sp_ex_btn(clay.ID("sp_inst_proj_pick"), "Choose project ▾", {kind = .Inst_Propose_Project_Pick}, disabled = sp_inst_propose.op.active)
				if has_a do sp_ex_btn(clay.ID("sp_inst_repo_open"), "Open AGENTS.md", {kind = .Inst_Repo_Open})
			}
		} else {
			if sp_row("Repository project", "No local git project focused. Choose a project to propose learned conventions for its AGENTS.md.", controls_w = sp_ex_btn_w("Choose project ▾")) {
				sp_ex_btn(clay.ID("sp_inst_proj_pick"), "Choose project ▾", {kind = .Inst_Propose_Project_Pick}, disabled = sp_inst_propose.op.active)
			}
		}

		// Propose repo AGENTS.md controls
		busy_prev := sp_inst_propose.op.active && !sp_inst_propose.applying
		prev_lbl := busy_prev ? "Previewing…" : "Propose repo AGENTS.md"
		if sp_row("Propose repo AGENTS.md", "Collect durable user-approved conventions for this repo and preview a minimal unified diff (never commits or pushes).", controls_w = sp_ex_btn_w(prev_lbl)) {
			sp_ex_btn(clay.ID("sp_inst_prop_prev"), prev_lbl, {kind = .Inst_Propose_Preview}, primary = !sp_inst_propose.has_preview, disabled = sp_inst_propose.op.active || proj == "")
		}

		if sp_inst_propose.err != "" {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_1), pu(SP_2)}}}) {
				ui_err_line(sp_inst_propose.err, room, max_lines = 3)
			}
		}

		if sp_inst_propose.has_preview {
			if clay.UI(clay.ID("sp_inst_prop_drawer"))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_2), pu(SP_3)}, childGap = pu(SP_2), layoutDirection = .TopToBottom},
				border = {color = cc(th.border), width = {top = pu(core.BORDER_W)}},
			}) {
				summary := ""
				if sp_inst_propose.added_count > 0 {
					summary = fmt.tprintf("%d new convention(s) to add (%d already covered) → %s", sp_inst_propose.added_count, sp_inst_propose.already_covered, core.fs_display(sp_inst_propose.target_path))
				} else {
					summary = fmt.tprintf("No new conventions to add (%d already covered in repo instructions).", sp_inst_propose.already_covered)
				}
				lines, _ := wrap_clip(summary, room, 2, FONT_UI_SMALL)
				clay.TextDynamic(lines, txt_wrap(sp_inst_propose.added_count > 0 ? th.text : th.text_muted, FONT_UI_SMALL))
				if sp_inst_propose.diff != "" {
					if clay.UI()({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
						backgroundColor = cc(th.bg_field),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						diff_cut := core.cut_utf8(sp_inst_propose.diff, 2000)
						dlines, _ := wrap_clip(diff_cut, max(px(80), room - px(2 * SP_2)), 20, FONT_MONO)
						clay.TextDynamic(dlines, txt_wrap(th.text_secondary, FONT_MONO))
					}
				}
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					if sp_inst_propose.added_count > 0 {
						busy_app := sp_inst_propose.op.active && sp_inst_propose.applying
						sp_ex_btn(clay.ID("sp_inst_prop_apply"), busy_app ? "Applying…" : "Apply to AGENTS.md", {kind = .Inst_Propose_Apply}, primary = true, disabled = sp_inst_propose.op.active)
					}
					sp_ex_btn(clay.ID("sp_inst_prop_cancel"), "Dismiss", {kind = .Inst_Propose_Cancel}, disabled = sp_inst_propose.op.active)
				}
			}
		}
	}
}

sp_inst_click :: proc(h: Hit_Spage_Ex) -> bool {
	#partial switch h.kind {
	case .Inst_Propose_Project_Pick:
		sp_inst_open_project_picker(anchor_of(clay.ID("sp_inst_proj_pick"), app.pointer))
	case .Inst_Repo_Open:
		if proj := sp_inst_effective_project(context.temp_allocator); proj != "" {
			atlas_open_file_path(fmt.tprintf("%s/AGENTS.md", proj), "AGENTS.md")
		}
	case .Inst_Propose_Preview:
		sp_inst_propose_start(apply = false)
	case .Inst_Propose_Apply:
		sp_inst_propose_start(apply = true)
	case .Inst_Propose_Cancel:
		if !sp_inst_propose.op.active do sp_inst_propose_clear()
	case:
		return false
	}
	return true
}
