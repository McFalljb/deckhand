package main

// Atlas Insights & Problems tab:
//   1. Cases (ui_atlas_cases.odin): the primary list; a detector Case's Problem details are its
//      atlas_problems row (Atlas_Problems for its detector, 30 days) with the Occurrences drill-down
//      (Atlas_Problem_Occurrences) kept here
//   2. Model & Role Routing Telemetry: the overview's cached summary (atlas_overview routing_*) until
//      Run Curator Report (Curator_Report, which records a run, so never on open or Refresh)
//      returns a report with the full table; the curator inventory sits beside it
//   3. Rules Hygiene & Weekly Curator (tracked rules + Open file, Drift Lint, configurable Rule_Prune,
//      Run Curator Report)

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:path/filepath"
import "core:strings"
import "core:time"
import "core"
import clay "../build/clay-odin"

// ---- Typed wire decoders for Occurrences & Investigate (decoded via core.atlas_wire_decode) ----

Atlas_Wire_Problem_Occurrences :: struct {
	problem_id:  string                          `json:"problem_id"`,
	detector:    string                          `json:"detector"`,
	title:       string                          `json:"title"`,
	window_days: int                             `json:"window_days"`,
	total:       int                             `json:"total"`,
	limit:       int                             `json:"limit"`,
	offset:      int                             `json:"offset"`,
	fenced:      bool                            `json:"fenced"`,
	note:        string                          `json:"note"`,
	occurrences: []Atlas_Wire_Problem_Occurrence `json:"occurrences"`,
}

Atlas_Wire_Problem_Occurrence :: struct {
	session_id:        string `json:"session_id"`,
	parent_session_id: string `json:"parent_session_id,omitempty"`,
	subagent_run:      string `json:"subagent_run,omitempty"`,
	agent_role:        string `json:"agent_role,omitempty"`,
	turn_idx:          int    `json:"turn_idx"`,
	ts:                i64    `json:"ts"`,
	harness:           string `json:"harness"`,
	project:           string `json:"project"`,
	op:                string `json:"op"`,
	duration_ms:       i64    `json:"duration_ms"`,
	retry_pos:         int    `json:"retry_pos"`,
}

@(rodata)
ATLAS_PRUNE_DAYS := [4]int{30, 60, 90, 180}
ATLAS_PROB_OCC_PAGE :: 10
ATLAS_PROB_DAYS :: 30 // a detector Case's Problem details: its rows and occurrences over the last 30 days
ATLAS_PROB_LIMIT :: 25 // Problem details: the detector's top rows read

// ---- Cleanup ----

atlas_insights_cleanup :: proc() {
	heap := runtime.heap_allocator()
	delete(atlas_page.prob_occ_id, heap)
	delete(atlas_page.prob_occ_req_id, heap)
	atlas_page.prob_occ_id = ""
	atlas_page.prob_occ_req_id = ""
}

// ---- Problems & Curator resource builders/appliers ----

atlas_problems_make_cmd :: proc() -> core.Command {
	return core.Atlas_Problems{days = ATLAS_PROB_DAYS, detector = atlas_cases_details_detector(), limit = ATLAS_PROB_LIMIT}
}

atlas_problems_apply :: proc(r: core.Result) {
	wire: core.Atlas_Wire_Problems
	if ok, _ := atlas_res_decode(.Problems, r, &wire, "problems"); ok {
		atlas_page.problems = wire
	}
}

atlas_curator_res_apply :: proc(r: core.Result) {
	wire: core.Atlas_Wire_Curator_Report
	if ok, _ := atlas_res_decode(.Curator, r, &wire, "routing telemetry & curator report"); ok {
		atlas_page.curator = wire
	}
}

// Queue Pruning Proposals' reply (core rule_prune_apply): the removal proposals it queued, else the
// candidates it found (each already proposed, or with no lines to remove), else none. (Its per-call
// cap is not in the reply, so whether more remain is not said.)
atlas_rule_prune_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	wire: struct {
		proposals_created: int,
		candidates:        []struct {
			rule_id: string,
		},
	}
	_ = atlas_decode_temp(r.data, &wire)
	made, n := wire.proposals_created, len(wire.candidates)
	switch {
	case made > 0: toast_show(fmt.tprintf("Queued %d rule removal proposal%s for approval", made, made == 1 ? "" : "s"))
	case n > 0:    toast_show(fmt.tprintf("%d pruning candidate%s; none new to queue", n, n == 1 ? "" : "s"))
	case:          toast_show("No pruning candidates")
	}
	return true
}

// ---- Occurrences drill-down ----

@(private = "file")
atlas_prob_occ_reset_arena :: proc() -> runtime.Allocator {
	a := atlas_res_reset_arena(.Problem_Occurrences)
	atlas_page.prob_occ_items = make([dynamic]Atlas_Wire_Problem_Occurrence, 0, ATLAS_PROB_OCC_PAGE, a)
	atlas_page.prob_occ_total = 0
	return a
}

// Folds the open Occurrences list and drops its pages (a reply on its way goes nowhere): Hide, and
// closing or switching the Case whose Problem details hold it.
atlas_prob_occ_close :: proc() {
	atlas_page.prob_occ_seq += 1
	atlas_load_clear(&atlas_page.res[.Problem_Occurrences].load, abandon = true)
	atlas_load_str_set(&atlas_page.prob_occ_id, "")
	atlas_load_str_set(&atlas_page.prob_occ_req_id, "")
	_ = atlas_prob_occ_reset_arena()
}

atlas_problem_occ_fetch :: proc(problem_id: string, append_more := false) {
	if problem_id == "" do return
	pid := strings.clone(problem_id, context.temp_allocator)
	l := &atlas_page.res[.Problem_Occurrences].load
	offset := append_more ? len(atlas_page.prob_occ_items) : 0
	atlas_page.prob_occ_seq += 1
	seq := atlas_page.prob_occ_seq
	atlas_page.prob_occ_req_seq = seq
	atlas_page.prob_occ_req_append = append_more
	atlas_load_str_set(&atlas_page.prob_occ_id, pid)
	atlas_load_str_set(&atlas_page.prob_occ_req_id, pid)
	cmd := core.Atlas_Problem_Occurrences{problem_id = pid, days = ATLAS_PROB_DAYS, limit = ATLAS_PROB_OCC_PAGE, offset = offset}
	if r, ready := atlas_load_start(l, cmd, force = true); ready {
		atlas_problem_occ_apply(r, seq, pid, append_more)
	}
}

atlas_problem_occ_apply :: proc(r: core.Result, seq: u64, pid: string, append_more: bool) {
	if seq != atlas_page.prob_occ_seq || pid != atlas_page.prob_occ_id do return
	slot := &atlas_page.res[.Problem_Occurrences]
	if !r.ok {
		atlas_load_set_err(&slot.load, r.error != "" ? r.error : "could not load occurrences")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&slot.load, "background core reply did not finish")
		app.redraw = true
		return
	}
	check: Atlas_Wire_Problem_Occurrences
	if ok, _ := core.atlas_wire_decode(r.data, &check, context.temp_allocator); !ok {
		atlas_load_set_err(&slot.load, "could not parse occurrences")
		app.redraw = true
		return
	}
	a := (!append_more || !slot.arena_init) ? atlas_prob_occ_reset_arena() : virtual.arena_allocator(&slot.arena)
	wire: Atlas_Wire_Problem_Occurrences
	_, _ = core.atlas_wire_decode(r.data, &wire, a)
	atlas_page.prob_occ_total = wire.total
	for occ in wire.occurrences {
		append(&atlas_page.prob_occ_items, occ)
	}
	slot.loaded = true
	atlas_load_set_err(&slot.load, "")
	app.redraw = true
}

atlas_problem_occ_poll :: proc() -> bool {
	l := &atlas_page.res[.Problem_Occurrences].load
	status, r := client_async_poll(&l.async, ATLAS_LOAD_TIMEOUT)
	switch status {
	case .Idle:
		return false
	case .Pending:
		if l.async.active && !l.header_shown && time.tick_since(l.async.sent_at) >= ATLAS_LOAD_HEADER_DELAY {
			l.header_shown = true
			return true
		}
		return false
	case .Done:
		req_seq := atlas_page.prob_occ_req_seq
		req_id := strings.clone(atlas_page.prob_occ_req_id, context.temp_allocator)
		append_more := atlas_page.prob_occ_req_append
		l.dirty = false
		l.header_shown = false
		atlas_problem_occ_apply(r, req_seq, req_id, append_more)
		return true
	case .Lost:
		l.dirty = false
		l.header_shown = false
		atlas_load_set_err(l, LOST_NOTE)
		return true
	case .Timed_Out:
		l.dirty = false
		l.header_shown = false
		atlas_load_set_err(l, "Timed out waiting for Deckhand's background core")
		return true
	}
	return false
}

// ---- Helpers ----

atlas_strip_fence :: proc(s: string) -> string {
	out := strings.trim_space(s)
	if strings.has_prefix(out, "<<<") {
		if nl := strings.index_byte(out, '\n'); nl >= 0 {
			out = out[nl + 1:]
		}
	}
	if idx := strings.last_index(out, "\n<<<"); idx >= 0 {
		out = out[:idx]
	}
	return strings.trim_space(out)
}

@(private = "file")
atlas_fmt_ms :: proc(ms: i64) -> string {
	if ms <= 0 do return "0ms"
	if ms < 1000 do return fmt.tprintf("%dms", ms)
	if ms < 60_000 do return fmt.tprintf("%.1fs", f64(ms) / 1000.0)
	return fmt.tprintf("%.1fm", f64(ms) / 60_000.0)
}

// ---- Insights & Problems tab layout ----

atlas_tab_insights :: proc(w: f32) {
	atlas_res_err(.Overview, "Atlas overview", w)
	atlas_cases_kbd_begin()
	atlas_cases_section(w)
	atlas_insights_routing_row(w)
	atlas_insights_rules_curator_section(w)
}

// A detector Case's Problem details (ui_atlas_cases.odin, idx = the Case's): its atlas_problems row
// for the last 30 days (p; nil: none matched) and that row's Occurrences.
atlas_prob_details_box :: proc(idx: int, p: ^core.Atlas_Wire_Problem, w: f32) {
	th := theme()
	p_slot := &atlas_page.res[.Problems]
	occ_slot := &atlas_page.res[.Problem_Occurrences]
	inner_w := max(px(60), w - px(2 * SP_2))
	if clay.UI(clay.ID("atlas_case_details", u32(idx)))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_app)) {
		if p_slot.load.err != "" {
			ui_err_line(fmt.tprintf("Could not load problem details: %s", p_slot.load.err), inner_w, max_lines = 2)
			return
		}
		if p == nil {
			msg := "No detector rows for this Case in the last 30 days."
			if p_slot.load.async.active do msg = "Loading problem details…"
			else if len(atlas_page.problems.problems) >= ATLAS_PROB_LIMIT do msg = "Not in the top 25 detector rows for the last 30 days." // fewer: none is its
			clay.TextDynamic(msg, txt_single(th.text_muted, FONT_UI_SMALL))
			return
		}
		expanded := atlas_page.prob_occ_id == p.id && p.id != ""
		counts_s := fmt.tprintf("%d hits · %d sessions · last %dd", p.count, p.sessions, p.days > 0 ? p.days : ATLAS_PROB_DAYS)
		if p.total_ms > 0 do counts_s = fmt.tprintf("%s · %s", counts_s, atlas_fmt_ms(p.total_ms))
		occ_lbl := expanded ? "Hide occurrences" : "Occurrences"
		ws := make([dynamic]f32, 0, 4, context.temp_allocator)
		append(&ws, ui_badge_w(p.detector != "" ? p.detector : "problem"))
		has_trend := p.trend != ""
		if has_trend do append(&ws, ui_badge_w(p.trend))
		cnt_idx := len(ws)
		append(&ws, text_w(counts_s, FONT_UI_SMALL), atlas_pill_w(occ_lbl))
		rows := ui_flow_rows(ws[:], inner_w, px(SP_1))
		for r in rows {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for i in r[0] ..< r[1] {
					switch {
					case i == 0:
						ui_badge(p.detector != "" ? p.detector : "problem", th.text_secondary)
					case has_trend && i == 1:
						ui_badge(p.trend, p.trend == "up" || p.trend == "new" ? th.waiting : (p.trend == "down" ? th.done : th.text_muted))
					case i == cnt_idx:
						clay.TextDynamic(clip(counts_s, inner_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
					case:
						if len(rows) == 1 do spacer()
						atlas_cases_btn(clay.ID("atlas_prob_occ", u32(idx)), occ_lbl, {what = .Prob_Occ_Toggle, idx = idx}, active = expanded)
					}
				}
			}
		}
		if len(p.top_ops) > 0 {
			ob := strings.builder_make(context.temp_allocator)
			strings.write_string(&ob, "Top ops: ")
			for op, oi in p.top_ops {
				if oi > 0 do strings.write_string(&ob, ", ")
				fmt.sbprintf(&ob, "%s (%d)", op.op, op.count)
			}
			atlas_wrap_text(strings.to_string(ob), inner_w, th.text_muted, 2)
		}
		if !expanded do return
		if occ_slot.load.err != "" {
			ui_err_line(fmt.tprintf("Could not load occurrences: %s", occ_slot.load.err), inner_w, max_lines = 2)
		} else if occ_slot.load.async.active && len(atlas_page.prob_occ_items) == 0 {
			clay.Text("Loading occurrences…", txt_single(th.text_muted, FONT_UI_SMALL))
		} else if len(atlas_page.prob_occ_items) == 0 {
			clay.Text("No occurrences in the last 30 days.", txt_single(th.text_muted, FONT_UI_SMALL))
		} else {
			clay.TextDynamic(fmt.tprintf("Showing %d of %d occurrence(s)", len(atlas_page.prob_occ_items), atlas_page.prob_occ_total), txt_single(th.text_muted, FONT_UI_SMALL))
			for occ, oi in atlas_page.prob_occ_items {
				if clay.UI(clay.ID("atlas_prob_occ_row", u32(oi)))({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_1), pu(SP_1), pu(2), pu(2)}, childGap = pu(SP_1), childAlignment = {y = .Center}},
					backgroundColor = oi % 2 == 1 ? cc(with_alpha(th.text, 0.03)) : {},
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					if occ.harness != "" do ui_badge(occ.harness, th.accent)
					if occ.agent_role != "" do ui_badge(occ.agent_role, th.text_secondary)
					meta := fmt.tprintf("%s · turn %d", occ.project != "" ? filepath.base(occ.project) : occ.session_id, occ.turn_idx)
					if occ.op != "" do meta = fmt.tprintf("%s · %s", meta, occ.op)
					if occ.duration_ms > 0 do meta = fmt.tprintf("%s · %s", meta, atlas_fmt_ms(occ.duration_ms))
					ts_s := occ.ts > 0 ? atlas_rel_ts(occ.ts) : ""
					ts_w := ts_s != "" ? text_w(ts_s, FONT_UI_SMALL) + px(SP_2) : 0
					badge_est := (occ.harness != "" ? ui_badge_w(occ.harness) + px(SP_1) : 0) + (occ.agent_role != "" ? ui_badge_w(occ.agent_role) + px(SP_1) : 0)
					clay.TextDynamic(clip(meta, max(px(48), inner_w - badge_est - ts_w - px(2 * SP_1)), FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
					spacer()
					if ts_s != "" do clay.TextDynamic(ts_s, txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
			if len(atlas_page.prob_occ_items) < atlas_page.prob_occ_total {
				loading_more := occ_slot.load.async.active
				rem := atlas_page.prob_occ_total - len(atlas_page.prob_occ_items)
				atlas_cases_btn(clay.ID("atlas_prob_occ_more"), loading_more ? "Loading…" : fmt.tprintf("Load more (%d remaining)", rem), {what = .Prob_Occ_More}, disabled = loading_more)
			}
		}
	}
}

// Routing Telemetry with the curator inventory beside it (stacked under it when narrow).
@(private = "file")
atlas_insights_routing_row :: proc(w: f32) {
	inv_w := px(ATLAS_CURATOR_INV_W)
	if w < px(ATLAS_CURATOR_INV_SIDE_MIN_W) {
		atlas_insights_routing_section(w)
		atlas_curator_inventory_card(w)
		return
	}
	if clay.UI(clay.ID("atlas_routing_row"))({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childGap = pu(SP_3), childAlignment = {y = .Top}}}) {
		if clay.UI()({layout = {sizing = {clay.SizingFixed(w - inv_w - px(SP_3)), clay.SizingFit()}, layoutDirection = .TopToBottom}}) {
			atlas_insights_routing_section(w - inv_w - px(SP_3))
		}
		atlas_curator_inventory_card(inv_w)
	}
}

@(private = "file")
atlas_insights_routing_section :: proc(w: f32) {
	th := theme()
	c_slot := &atlas_page.res[.Curator]
	rt := &atlas_page.curator.routing
	inner_w := max(px(80), w - px(2 * SP_3))

	if clay.UI(clay.ID("atlas_routing_card"))(atlas_card_cfg(SP_3, SP_2)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.Text("Model & Role Routing Telemetry", txt_single(th.text, WEIGHT_BOLD))
			if rt.window_days > 0 {
				ui_badge(fmt.tprintf("%dd · %d cells", rt.window_days, rt.qualifying_cells), th.text_muted)
			}
		}
		atlas_res_err(.Curator, "routing telemetry", inner_w)

		// no report this run: the overview's summary (atlas_overview computes it from recent sessions,
		// cached per day; project, harness and model recommendations only), once it has loaded, and how
		// to get the full table (its error, if it failed, shows elsewhere)
		if !c_slot.loaded {
			ov_slot := &atlas_page.res[.Overview]
			if ov_slot.loaded && ov_slot.load.err == "" {
				ov := &atlas_page.overview
				n := ov.routing_recommendations_count
				if n > 0 {
					top := ov.routing_top_recommendation != "" ? fmt.tprintf(": %s", ov.routing_top_recommendation) : ""
					atlas_wrap_text(fmt.tprintf("%d routing recommendation%s from recent sessions%s", n, n == 1 ? "" : "s", top), inner_w, th.text, 3)
				} else {
					atlas_wrap_text("No project, harness or model routing recommendations from recent sessions.", inner_w, th.text, 2)
				}
			}
			atlas_wrap_text("Run Curator Report (below) for the full table, including subagent roles.", inner_w, th.text_muted, 2)
			return
		}

		has_any := len(rt.recommendations) > 0 || len(rt.role_cells) > 0 || len(rt.role_recommendations) > 0
		if !has_any {
			min_s := rt.min_sessions > 0 ? rt.min_sessions : 5
			win_d := rt.window_days > 0 ? rt.window_days : 30
			atlas_wrap_text(fmt.tprintf("Not enough session data yet (need at least %d sessions per model/role in the last %d days) to generate routing recommendations.", min_s, win_d), inner_w, th.text_muted, 3)
			return
		}

		// Project × harness × model recommendations
		if len(rt.recommendations) > 0 {
			clay.Text("Per-Project Harness & Model Recommendations", txt_single(th.text_secondary, FONT_UI_SMALL | WEIGHT_BOLD))
			for rec, i in rt.recommendations {
				r_inner := max(px(60), inner_w - px(2 * SP_2))
				if clay.UI(clay.ID("atlas_rt_rec", u32(i)))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_panel)) {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						ui_badge(rec.project != "" ? filepath.base(rec.project) : "project", th.accent)
						spread_s := fmt.tprintf("spread %.0f%% · z=%.2f", rec.spread * 100.0, rec.z_score)
						spacer()
						clay.TextDynamic(spread_s, txt_single(th.done, FONT_UI_SMALL))
					}
					best_s := fmt.tprintf("Best: %s / %s (%d sess · %.0f%% bad)", rec.best_harness, rec.best_model, rec.best_sessions, rec.best_bad_rate * 100.0)
					worst_s := fmt.tprintf("Worst: %s / %s (%d sess · %.0f%% bad)", rec.worst_harness, rec.worst_model, rec.worst_sessions, rec.worst_bad_rate * 100.0)
					atlas_wrap_text(best_s, r_inner, th.text, 2)
					atlas_wrap_text(worst_s, r_inner, th.text_muted, 2)
					if rec.summary != "" do atlas_wrap_text(rec.summary, r_inner, th.text_secondary, 3)
				}
			}
		}

		// Subagent role recommendations
		if len(rt.role_recommendations) > 0 {
			clay.Text("Subagent Role Recommendations", txt_single(th.text_secondary, FONT_UI_SMALL | WEIGHT_BOLD))
			for rr, i in rt.role_recommendations {
				r_inner := max(px(60), inner_w - px(2 * SP_2))
				if clay.UI(clay.ID("atlas_rt_rrec", u32(i)))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_panel)) {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						ui_badge(rr.agent_role, th.accent)
						spacer()
						clay.TextDynamic(fmt.tprintf("spread %.0f%% · z=%.2f", rr.spread * 100.0, rr.z_score), txt_single(th.done, FONT_UI_SMALL))
					}
					best_s := fmt.tprintf("Best: %s / %s (%d runs · %.0f%% err · $%.2f avg)", rr.best_provider, rr.best_model, rr.best_runs, rr.best_error_rate * 100.0, rr.best_avg_cost)
					worst_s := fmt.tprintf("Worst: %s / %s (%d runs · %.0f%% err · $%.2f avg)", rr.worst_provider, rr.worst_model, rr.worst_runs, rr.worst_error_rate * 100.0, rr.worst_avg_cost)
					atlas_wrap_text(best_s, r_inner, th.text, 2)
					atlas_wrap_text(worst_s, r_inner, th.text_muted, 2)
					if rr.summary != "" do atlas_wrap_text(rr.summary, r_inner, th.text_secondary, 3)
				}
			}
		}

		// Subagent role × provider × model performance cells
		if len(rt.role_cells) > 0 {
			clay.Text("Subagent Role Performance", txt_single(th.text_secondary, FONT_UI_SMALL | WEIGHT_BOLD))
			for cell, i in rt.role_cells {
				c_inner := max(px(60), inner_w - px(2 * SP_2))
				if clay.UI(clay.ID("atlas_rt_cell", u32(i)))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_panel)) {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						ui_badge(cell.agent_role, th.accent)
						pm := cell.provider != "" ? fmt.tprintf("%s / %s", cell.provider, cell.model) : cell.model
						runs_s := fmt.tprintf("%d runs", cell.runs)
						rw := text_w(runs_s, FONT_UI_SMALL) + px(SP_2)
						bw := ui_badge_w(cell.agent_role) + px(SP_2)
						clay.TextDynamic(clip(pm, max(px(48), c_inner - bw - rw), WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
						spacer()
						clay.TextDynamic(runs_s, txt_single(th.text_muted, FONT_UI_SMALL))
					}
					stats := fmt.tprintf("Success %.0f%% · Error %.0f%% · Avg %s tok · $%.3f · %s",
						cell.success_rate * 100.0, cell.error_rate * 100.0,
						atlas_fmt_tokens(int(cell.avg_tokens + 0.5)), cell.avg_cost_usd,
						atlas_fmt_ms(i64(cell.avg_duration_ms + 0.5)))
					atlas_wrap_text(stats, c_inner, th.text_secondary, 2)
				}
			}
		}
	}
}

@(private = "file")
atlas_insights_rules_curator_section :: proc(w: f32) {
	th := theme()
	ov := &atlas_page.overview
	rules_slot := &atlas_page.res[.Rules]
	inner_w := max(px(80), w - px(2 * SP_3))

	if clay.UI(clay.ID("atlas_hygiene_card"))(atlas_card_cfg(SP_3, SP_2)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.Text("Rules Hygiene & Weekly Curator", txt_single(th.text, WEIGHT_BOLD))
			if len(atlas_page.tracked_rules) > 0 do ui_badge(fmt.tprintf("%d rules", len(atlas_page.tracked_rules)), th.text_muted)
			if rules_slot.loaded && atlas_load_show_header(rules_slot.load) do clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		}

		// Hygiene & Curator action bar
		{
			lint_lbl := atlas_op_in_flight(.Drift_Lint) ? "Linting…" : "Run Drift Lint"
			prune_days := atlas_page.prune_min_age_days > 0 ? atlas_page.prune_min_age_days : 90
			prune_lbl := atlas_op_in_flight(.Rule_Prune) ? "Queuing…" : fmt.tprintf("Queue Pruning Proposals (%dd)", prune_days)
			cur_lbl := atlas_op_in_flight(.Curator_Run) ? "Running…" : "Run Curator Report"
			ws := [3]f32{atlas_pill_w(lint_lbl), atlas_pill_w(prune_lbl), atlas_pill_w(cur_lbl)}
			for r in ui_flow_rows(ws[:], inner_w, px(SP_2)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						switch idx {
						case 0: atlas_pill_btn(clay.ID("atlas_ins_lint"), lint_lbl, {what = .Rule_Drift_Lint}, disabled = atlas_op_in_flight(.Drift_Lint))
						case 1: atlas_pill_btn(clay.ID("atlas_ins_prune"), prune_lbl, {what = .Rule_Prune}, disabled = atlas_op_in_flight(.Rule_Prune))
						case 2: atlas_pill_btn(clay.ID("atlas_ins_curator"), cur_lbl, {what = .Curator_Run}, disabled = atlas_op_in_flight(.Curator_Run))
						}
					}
				}
			}
		}

		// Configurable min_age_days selector for Queue Pruning Proposals
		{
			cur_age := atlas_page.prune_min_age_days > 0 ? atlas_page.prune_min_age_days : 90
			pws := [5]f32{text_w("Prune min age:", FONT_UI_SMALL), atlas_pill_w("30d"), atlas_pill_w("60d"), atlas_pill_w("90d"), atlas_pill_w("180d")}
			for r in ui_flow_rows(pws[:], inner_w, px(SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							clay.Text("Prune min age:", txt_single(th.text_muted, FONT_UI_SMALL))
						} else {
							d := ATLAS_PRUNE_DAYS[idx - 1]
							atlas_pill_btn(clay.ID("atlas_prune_age", u32(idx - 1)), fmt.tprintf("%dd", d), {what = .Rule_Prune_Days, idx = d}, active = cur_age == d)
						}
					}
				}
			}
		}

		if atlas_page.drift_summary != "" {
			atlas_wrap_text(atlas_page.drift_summary, inner_w, th.accent, 2)
		}
		atlas_res_err(.Rules, "tracked rules", inner_w)

		if len(atlas_page.tracked_rules) == 0 {
			if !rules_slot.loaded && rules_slot.load.async.active {
				clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
			} else if !rules_slot.loaded && rules_slot.load.err != "" {
				// Error shown above
			} else {
				atlas_wrap_text("No tracked Atlas instruction rules yet.", inner_w, th.text_muted, 2)
			}
		} else {
			for tr, i in atlas_page.tracked_rules {
				r_inner := max(px(60), inner_w - px(2 * SP_2))
				cap_n := tr.target_kind == "project" ? 200 : 150
				scol := tr.status == "active" ? th.done : th.text_muted
				sb := strings.builder_make(context.temp_allocator)
				atlas_rule_join_lines(tr.lines, "", &sb)
				summary := strings.to_string(sb)
				if clay.UI(clay.ID("atlas_ins_trule", u32(i)))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_panel)) {
					lines_s := fmt.tprintf("%d / %d lines", len(tr.lines), cap_n)
					open_w := tr.target_file != "" ? atlas_pill_w("Open file") + px(SP_2) : 0
					right_w := text_w(lines_s, FONT_UI_SMALL) + open_w + px(SP_2)
					badges_w := ui_badge_w(tr.target_kind != "" ? tr.target_kind : "global") + ui_badge_w(tr.status != "" ? tr.status : "active") + px(2 * SP_2)
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						ui_badge(tr.target_kind != "" ? tr.target_kind : "global", th.accent)
						clay.TextDynamic(clip(tr.rel_key != "" ? tr.rel_key : tr.target_file, max(px(48), r_inner - badges_w - right_w), WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
						ui_badge(tr.status != "" ? tr.status : "active", scol)
						spacer()
						clay.TextDynamic(lines_s, txt_single(th.text_muted, FONT_UI_SMALL))
						if tr.target_file != "" {
							atlas_pill_btn(clay.ID("atlas_ins_rule_open", u32(i)), "Open file", {what = .Rule_Open_File, idx = i})
						}
					}
					if summary != "" do atlas_wrap_text(summary, r_inner, th.text_secondary, 2)
				}
			}
		}
	}
}

// ---- Insights & Problems click handler ----

atlas_insights_click :: proc(h: Hit_Atlas) -> bool {
	#partial switch h.what {
	case .Prob_Refresh:
		atlas_res_refresh(.Cases, force = true) // not the curator report: only its button runs it
		if atlas_cases_details_detector() != "" do atlas_res_refresh(.Problems, force = true)
		atlas_res_refresh(.Rules, force = true)
		atlas_overview_refresh(force = true)
	case .Prob_Occ_Toggle:
		if p := atlas_cases_details_problem(h.idx); p != nil {
			if atlas_page.prob_occ_id == p.id {
				atlas_prob_occ_close()
			} else {
				atlas_problem_occ_fetch(p.id, append_more = false)
			}
		}
	case .Prob_Occ_More:
		if !atlas_cases.invalidated && atlas_page.prob_occ_id != "" && !atlas_page.res[.Problem_Occurrences].load.async.active {
			atlas_problem_occ_fetch(atlas_page.prob_occ_id, append_more = true)
		}
	case .Rule_Open_File:
		if h.idx >= 0 && h.idx < len(atlas_page.tracked_rules) {
			tr := atlas_page.tracked_rules[h.idx]
			if tr.target_file != "" {
				atlas_open_file_path(tr.target_file, filepath.base(tr.target_file))
			}
		}
	case .Rule_Prune_Days:
		if h.idx == 30 || h.idx == 60 || h.idx == 90 || h.idx == 180 {
			atlas_page.prune_min_age_days = h.idx
		}
	case:
		return atlas_cases_click(h)
	}
	return true
}
