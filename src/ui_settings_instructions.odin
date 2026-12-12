package main

// Settings › Instructions page:
//   - Reuses atlas_instructions_section (atlas_page.res[.Instructions] & atlas_inst_* ops)
//   - The repository's AGENTS.md card (AGENTS.md / CLAUDE.md status + Open; the project from the
//     one project picker, sp_project_options)
//   - Links to Atlas's learned rules (Insights & Problems) and adoption backups (Activity & Audit)

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core"
import clay "../build/clay-odin"

// The project picked on the page ("" = the focused one; heap)
sp_inst_selected_project: string

// The page's project: while "Atlas: what's applied to this tab" filters, the tab's; else one picked
// on the page; else the focused project's. (The filter never writes the pick, so after it ends the
// page follows the focused project again.)
@(private)
sp_inst_effective_project :: proc(allocator := context.temp_allocator) -> string {
	if f := &atlas_page.tab_scope_filter; f.active && f.project_root != "" do return strings.clone(f.project_root, allocator)
	if sp_inst_selected_project != "" {
		return strings.clone(sp_inst_selected_project, allocator)
	}
	return atlas_focused_project_root(allocator)
}

// The project picked on the page ("" = the focused one).
sp_inst_set_project :: proc(root: string) {
	if root == sp_inst_selected_project do return
	sp_sections_set_str(&sp_inst_selected_project, root)
	app.redraw = true
}

// The one project picker's options (sp_project_options), one to pick: a repository has one AGENTS.md.
@(private = "file")
sp_inst_open_project_picker :: proc(anchor: [4]f32) {
	cur := sp_inst_effective_project(context.temp_allocator)
	sel := cur != "" ? []string{cur} : nil
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {sp_inst_set_project(val)}
	dpi := app.dpi > 0 ? app.dpi : 1
	max_w := sp_project_picker_max_w(ui_win_w / dpi)
	picker_open_with({
		mode        = .Single,
		kind        = .Custom,
		cb          = {on_pick = on_pick},
		anchor      = anchor,
		searchable  = true,
		placeholder = "Search projects…",
		empty_text  = "No local projects found",
		min_w       = min(280, max_w),
		max_w       = max_w,
	}, sp_project_options(sel))
}

// ---- Instructions page layout ----

sp_section_instructions :: proc(w: f32) {
	atlas_res_ensure(.Instructions)
	atlas_scope_chip(w, harness = false, model = false) // it filters by the project only (sp_inst_effective_project)

	// Shared Instructions UI (Global AGENTS.md, Per-Harness Overrides, Effective Preview, Native Files + 2-step Adopt)
	if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childGap = pu(SP_3), layoutDirection = .TopToBottom}}) {
		atlas_instructions_section(w, "")
	}

	// Focused Project Instructions
	proj := sp_inst_effective_project(context.temp_allocator)
	proj_name := proj != "" ? filepath.base(proj) : "None picked"
	if sp_card("Repository AGENTS.md", width = w) {
		if proj != "" {
			agents_p := fmt.tprintf("%s/AGENTS.md", proj)
			claude_p := fmt.tprintf("%s/CLAUDE.md", proj)
			has_a := os.exists(agents_p)
			has_c := os.exists(claude_p)
			status_s := has_a && has_c ? "has AGENTS.md and CLAUDE.md" : (has_a ? "has AGENTS.md" : (has_c ? "has CLAUDE.md, no AGENTS.md" : "no AGENTS.md yet"))
			bw := sp_ex_btn_w("Choose project ▾") + (has_a ? sp_ex_btn_w("Open AGENTS.md") + px(SP_1) : 0)
			if sp_row(fmt.tprintf("Project: %s", proj_name), fmt.tprintf("%s · %s", core.fs_display(proj), status_s), stack = true, controls_w = bw) {
				sp_ex_btn(clay.ID("sp_inst_proj_pick"), "Choose project ▾", {kind = .Inst_Propose_Project_Pick})
				if has_a do sp_ex_btn(clay.ID("sp_inst_repo_open"), "Open AGENTS.md", {kind = .Inst_Repo_Open})
			}
		} else {
			if sp_row("Project", "No project picked. Pick a local git project to see its AGENTS.md.", controls_w = sp_ex_btn_w("Choose project ▾")) {
				sp_ex_btn(clay.ID("sp_inst_proj_pick"), "Choose project ▾", {kind = .Inst_Propose_Project_Pick})
			}
		}
	}
	sp_inst_links_card(w)
}

// Where Atlas keeps what it learned for instructions, and the backups an adoption leaves.
@(private = "file")
sp_inst_links_card :: proc(w: f32) {
	if sp_card("Learned rules & backups", width = w) {
		bw := sp_ex_btn_w("Learned rules →") + sp_ex_btn_w("Adoption backups →") + px(SP_2)
		if sp_row("In Atlas", "Rules Atlas learned from your sessions are in Insights & Problems; the backups an adoption left, to undo it, are in Activity & Audit.", controls_w = bw) {
			sp_ex_btn(clay.ID("sp_inst_rules"), "Learned rules →", {kind = .Inst_Open_Rules}, tip = "Atlas › Insights & Problems")
			sp_ex_btn(clay.ID("sp_inst_backups"), "Adoption backups →", {kind = .Inst_Open_Backups}, tip = "Atlas › Activity & Audit")
		}
	}
}

sp_inst_click :: proc(h: Hit_Spage_Ex) -> bool {
	#partial switch h.kind {
	case .Inst_Open_Rules:
		atlas_page_open(.Insights)
	case .Inst_Open_Backups:
		atlas_page_open(.History_Safety)
	case .Inst_Propose_Project_Pick:
		sp_inst_open_project_picker(anchor_of(clay.ID("sp_inst_proj_pick"), app.pointer))
	case .Inst_Repo_Open:
		if proj := sp_inst_effective_project(context.temp_allocator); proj != "" {
			atlas_open_file_path(fmt.tprintf("%s/AGENTS.md", proj), "AGENTS.md")
		}
	case:
		return false
	}
	return true
}
