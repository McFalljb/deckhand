package main

// Atlas Insights & Problems tab:
//   1. Problems & Investigation (Atlas_Problems filters, Atlas_Problem_Occurrences drill-down, Atlas_Investigate)
//   2. Model & Role Routing Telemetry: the overview's cached summary (atlas_overview routing_*) until
//      Run Curator Report (Curator_Report, which records a run and rewrites curator-latest.md, so
//      never on open or Refresh) or Apply Archival returns a report with the full table
//   3. Rules Hygiene & Weekly Curator (tracked rules + Open file, Drift Lint, configurable Rule_Prune,
//      Run Curator Report, confirm-gated Apply Archival, Open Latest Report)

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:path/filepath"
import "core:strconv"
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

Atlas_Wire_Investigate_Fix :: struct {
	kind:   string `json:"kind"`,
	target: string `json:"target"`,
	draft:  string `json:"draft"`,
}

Atlas_Wire_Investigate_Finding :: struct {
	problem_id: string                     `json:"problem_id"`,
	verdict:    string                     `json:"verdict"`,
	summary:    string                     `json:"summary"`,
	cause:      string                     `json:"cause"`,
	confidence: string                     `json:"confidence"`,
	fix:        Atlas_Wire_Investigate_Fix `json:"fix"`,
	prediction: string                     `json:"prediction"`,
	falsifier:  string                     `json:"falsifier"`,
}

Atlas_Wire_Investigate_Result :: struct {
	finding:            Atlas_Wire_Investigate_Finding `json:"finding"`,
	finding_json_path:  string                         `json:"finding_json_path"`,
	finding_md_path:    string                         `json:"finding_md_path"`,
	run_dir:            string                         `json:"run_dir"`,
	input_tokens:       int                            `json:"input_tokens"`,
	output_tokens:      int                            `json:"output_tokens"`,
	tokens:             int                            `json:"tokens"`,
	verified_citations: int                            `json:"verified_citations"`,
	total_citations:    int                            `json:"total_citations"`,
	cost_usd:           f64                            `json:"cost_usd,omitempty"`,
}

// Heap-owned cached investigation outcome per problem_id (cleared in atlas_insights_cleanup).
Atlas_Investigate_Note :: struct {
	verdict:         string,
	confidence:      string,
	summary:         string,
	cause:           string,
	fix_kind:        string,
	fix_target:      string,
	fix_draft:       string,
	finding_md_path: string,
	err:             string,
	tokens:          int,
}

@(rodata)
ATLAS_PROB_DAYS := [3]int{7, 14, 30}
@(rodata)
ATLAS_PRUNE_DAYS := [4]int{30, 60, 90, 180}
ATLAS_PROB_OCC_PAGE :: 10

ATLAS_PROB_DETECTORS :: [7]struct{ val, label: string }{
	{"", "All detectors"},
	{"recurring_failure", "Recurring failure"},
	{"polling_loop", "Polling loop"},
	{"slow_step", "Slow step"},
	{"session_error_end", "Session error end"},
	{"retry_loop", "Retry loop"},
	{"high_compaction", "High compaction"},
}

// ---- Cleanup ----

atlas_insights_cleanup :: proc() {
	heap := runtime.heap_allocator()
	delete(atlas_page.prob_occ_id, heap)
	delete(atlas_page.prob_occ_req_id, heap)
	atlas_page.prob_occ_id = ""
	atlas_page.prob_occ_req_id = ""
	for k, v in atlas_page.prob_findings {
		delete(k, heap)
		delete(v.verdict, heap)
		delete(v.confidence, heap)
		delete(v.summary, heap)
		delete(v.cause, heap)
		delete(v.fix_kind, heap)
		delete(v.fix_target, heap)
		delete(v.fix_draft, heap)
		delete(v.finding_md_path, heap)
		delete(v.err, heap)
	}
	delete(atlas_page.prob_findings)
	atlas_page.prob_findings = nil
}

// ---- Problems & Curator resource builders/appliers ----

atlas_problems_make_cmd :: proc() -> core.Command {
	days := atlas_page.prob_days > 0 ? atlas_page.prob_days : 14
	return core.Atlas_Problems{
		days             = days,
		detector         = atlas_page.prob_detector,
		project_id       = atlas_page.prob_project_id,
		all_accounts     = atlas_page.prob_all_accounts,
		include_resolved = atlas_page.prob_include_resolved,
		limit            = 25,
	}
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

atlas_curator_archive_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	atlas_drawer_clear_if(Atlas_Drawer_Curator_Archive)
	atlas_curator_res_apply(r) // its report is the latest: the routing table is this one's
	msg := "Applied curator archival recommendations"
	wire: core.Atlas_Wire_Curator_Report
	if atlas_decode_temp(r.data, &wire) {
		msg = fmt.tprintf("Archival applied (%d skills, %d recall notes, %d quarantined)",
			wire.skills_summary.archived, wire.recall_decay.archived, wire.quarantine.archived)
	}
	toast_show(msg)
	return true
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
// any change of the filters it was read with (window, detector, project, accounts, resolved).
atlas_prob_occ_close :: proc() {
	atlas_page.prob_occ_seq += 1
	atlas_load_clear(&atlas_page.res[.Problem_Occurrences].load, abandon = true)
	atlas_load_str_set(&atlas_page.prob_occ_id, "")
	atlas_load_str_set(&atlas_page.prob_occ_req_id, "")
	_ = atlas_prob_occ_reset_arena()
}

// The Problems filters changed: the list again, and no Occurrences from the old filters.
@(private = "file")
atlas_prob_filters_changed :: proc() {
	atlas_prob_occ_close()
	atlas_res_refresh(.Problems, force = true)
}

atlas_problem_occ_fetch :: proc(problem_id: string, append_more := false) {
	if problem_id == "" do return
	pid := strings.clone(problem_id, context.temp_allocator)
	l := &atlas_page.res[.Problem_Occurrences].load
	offset := append_more ? len(atlas_page.prob_occ_items) : 0
	days := atlas_page.prob_days > 0 ? atlas_page.prob_days : 14
	atlas_page.prob_occ_seq += 1
	seq := atlas_page.prob_occ_seq
	atlas_page.prob_occ_req_seq = seq
	atlas_page.prob_occ_req_append = append_more
	atlas_load_str_set(&atlas_page.prob_occ_id, pid)
	atlas_load_str_set(&atlas_page.prob_occ_req_id, pid)
	cmd := core.Atlas_Problem_Occurrences{
		problem_id   = pid,
		days         = days,
		project_id   = atlas_page.prob_project_id,
		all_accounts = atlas_page.prob_all_accounts,
		limit        = ATLAS_PROB_OCC_PAGE,
		offset       = offset,
	}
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

// ---- Investigate ----

@(private = "file")
atlas_investigate_store :: proc(pid: string, note: Atlas_Investigate_Note) {
	if pid == "" do return
	heap := runtime.heap_allocator()
	if atlas_page.prob_findings == nil {
		atlas_page.prob_findings = make(map[string]Atlas_Investigate_Note, 8, heap)
	}
	if old, has := atlas_page.prob_findings[pid]; has {
		delete(old.verdict, heap)
		delete(old.confidence, heap)
		delete(old.summary, heap)
		delete(old.cause, heap)
		delete(old.fix_kind, heap)
		delete(old.fix_target, heap)
		delete(old.fix_draft, heap)
		delete(old.finding_md_path, heap)
		delete(old.err, heap)
		atlas_page.prob_findings[pid] = note
		return
	}
	atlas_page.prob_findings[strings.clone(pid, heap)] = note
}

atlas_investigate_set_err :: proc(pid, msg: string) {
	heap := runtime.heap_allocator()
	atlas_investigate_store(pid, Atlas_Investigate_Note{err = strings.clone(msg, heap)})
}

atlas_investigate_done :: proc(_: Atlas_Op_Kind, r: core.Result, key, _, _: string, _: u64, _: bool) -> bool {
	wire: Atlas_Wire_Investigate_Result
	heap := runtime.heap_allocator()
	if atlas_decode_temp(r.data, &wire) {
		pid := wire.finding.problem_id != "" ? wire.finding.problem_id : key
		atlas_investigate_store(pid, Atlas_Investigate_Note{
			verdict         = strings.clone(wire.finding.verdict, heap),
			confidence      = strings.clone(wire.finding.confidence, heap),
			summary         = strings.clone(wire.finding.summary, heap),
			cause           = strings.clone(wire.finding.cause, heap),
			fix_kind        = strings.clone(wire.finding.fix.kind, heap),
			fix_target      = strings.clone(wire.finding.fix.target, heap),
			fix_draft       = strings.clone(wire.finding.fix.draft, heap),
			finding_md_path = strings.clone(wire.finding_md_path, heap),
			tokens          = wire.tokens,
		})
		v := wire.finding.verdict != "" ? wire.finding.verdict : "complete"
		toast_show(fmt.tprintf("Investigation complete (%s)", v))
		return true
	}
	toast_show("Investigation complete")
	return true
}

atlas_investigate_fail :: proc(_: Atlas_Op_Kind, r: core.Result, key, _, _: string, _: u64, _: bool) -> bool {
	msg := !r.ok ? (r.error != "" ? r.error : "Investigation failed") : "Investigation did not finish"
	atlas_investigate_set_err(key, msg)
	toast_show(msg, err = true)
	return true
}

// ---- Helpers & pickers ----

@(private = "file")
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

@(private = "file")
atlas_prob_detector_label :: proc(val: string) -> string {
	for d in ATLAS_PROB_DETECTORS do if d.val == val do return d.label
	return val != "" ? val : "All detectors"
}

@(private = "file")
atlas_prob_project_label :: proc() -> string {
	if atlas_page.prob_project_id == 0 do return "All projects"
	if p := core.find_project(atlas_page.prob_project_id); p != nil do return core.project_display(p^)
	return "Selected project"
}

@(private = "file")
atlas_prob_open_detector_picker :: proc(anchor: [4]f32) {
	opts := make([dynamic]Picker_Option, 0, len(ATLAS_PROB_DETECTORS), context.temp_allocator)
	for d in ATLAS_PROB_DETECTORS {
		append(&opts, Picker_Option{
			id      = d.val,
			label   = d.label,
			detail  = d.val,
			checked = atlas_page.prob_detector == d.val,
		})
	}
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		picked := ""
		for d in ATLAS_PROB_DETECTORS do if d.val == val do picked = d.val
		atlas_page.prob_detector = picked
		atlas_prob_filters_changed()
		app.redraw = true
	}
	picker_open_with({
		mode        = .Single,
		kind        = .Custom,
		cb          = {on_pick = on_pick},
		anchor      = anchor,
		searchable  = true,
		placeholder = "Filter detectors…",
		empty_text  = "No detectors",
		min_w       = 240,
		max_w       = 360,
	}, opts[:])
}

@(private = "file")
atlas_prob_open_project_picker :: proc(anchor: [4]f32) {
	opts := make([dynamic]Picker_Option, 0, len(state.projects) + 1, context.temp_allocator)
	append(&opts, Picker_Option{
		id      = "0",
		label   = "All projects",
		checked = atlas_page.prob_project_id == 0,
	})
	for p in state.projects {
		if p.machine != 0 || p.group != .Projects || p.temp || p.cwd == "" do continue
		append(&opts, Picker_Option{
			id           = fmt.tprintf("%d", p.id),
			label        = core.project_display(p),
			detail       = core.fs_display(p.cwd),
			search_extra = p.cwd,
			checked      = atlas_page.prob_project_id == p.id,
		})
	}
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		pid, ok := strconv.parse_u64(val)
		atlas_page.prob_project_id = ok ? pid : 0
		atlas_prob_filters_changed()
		app.redraw = true
	}
	picker_open_with({
		mode        = .Single,
		kind        = .Custom,
		cb          = {on_pick = on_pick},
		anchor      = anchor,
		searchable  = true,
		placeholder = "Filter projects…",
		empty_text  = "No projects",
		min_w       = 260,
		max_w       = 420,
	}, opts[:])
}

// ---- Insights & Problems tab layout ----

atlas_tab_insights :: proc(w: f32) {
	atlas_insights_problems_section(w)
	atlas_insights_routing_section(w)
	atlas_insights_rules_curator_section(w)
}

@(private = "file")
atlas_insights_problems_section :: proc(w: f32) {
	th := theme()
	p_slot := &atlas_page.res[.Problems]
	occ_slot := &atlas_page.res[.Problem_Occurrences]
	probs := atlas_page.problems.problems
	inner_w := max(px(80), w - px(2 * SP_2))

	// Header
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Problems & Investigation", txt_single(th.text, WEIGHT_BOLD))
		if len(probs) > 0 do ui_badge(fmt.tprintf("%d", len(probs)), th.waiting)
		if p_slot.loaded && atlas_load_show_header(p_slot.load) do clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		spacer()
		atlas_pill_btn(clay.ID("atlas_prob_refresh"), "Refresh", {what = .Prob_Refresh})
	}

	// Filter bar
	if clay.UI(clay.ID("atlas_prob_filters"))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_panel)) {
		f_inner := max(px(80), w - px(2 * SP_2))
		det_lbl := fmt.tprintf("Detector: %s ▾", clip(atlas_prob_detector_label(atlas_page.prob_detector), px(120), FONT_UI_SMALL))
		proj_lbl := fmt.tprintf("Project: %s ▾", clip(atlas_prob_project_label(), px(110), FONT_UI_SMALL))
		acct_lbl := atlas_page.prob_all_accounts ? "All accounts: ON" : "All accounts: OFF"
		res_lbl := atlas_page.prob_include_resolved ? "Include resolved: ON" : "Include resolved: OFF"
		ws := [8]f32{
			text_w("Window:", FONT_UI_SMALL),
			atlas_pill_w("7d"),
			atlas_pill_w("14d"),
			atlas_pill_w("30d"),
			atlas_pill_w(det_lbl),
			atlas_pill_w(proj_lbl),
			atlas_pill_w(acct_lbl),
			atlas_pill_w(res_lbl),
		}
		cur_days := atlas_page.prob_days > 0 ? atlas_page.prob_days : 14
		for r in ui_flow_rows(ws[:], f_inner, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					switch idx {
					case 0: clay.Text("Window:", txt_single(th.text_muted, FONT_UI_SMALL))
					case 1: atlas_pill_btn(clay.ID("atlas_prob_d7"), "7d", {what = .Prob_Days, idx = 7}, active = cur_days == 7)
					case 2: atlas_pill_btn(clay.ID("atlas_prob_d14"), "14d", {what = .Prob_Days, idx = 14}, active = cur_days == 14)
					case 3: atlas_pill_btn(clay.ID("atlas_prob_d30"), "30d", {what = .Prob_Days, idx = 30}, active = cur_days == 30)
					case 4: atlas_pill_btn(clay.ID("atlas_prob_det"), det_lbl, {what = .Prob_Detector_Pick}, active = atlas_page.prob_detector != "")
					case 5: atlas_pill_btn(clay.ID("atlas_prob_proj"), proj_lbl, {what = .Prob_Project_Pick}, active = atlas_page.prob_project_id != 0)
					case 6: atlas_pill_btn(clay.ID("atlas_prob_acct"), acct_lbl, {what = .Prob_All_Accounts}, active = atlas_page.prob_all_accounts)
					case 7: atlas_pill_btn(clay.ID("atlas_prob_res"), res_lbl, {what = .Prob_Include_Resolved}, active = atlas_page.prob_include_resolved)
					}
				}
			}
		}
	}

	atlas_res_err(.Problems, "problems", w)
	if len(probs) == 0 {
		if !p_slot.loaded && p_slot.load.async.active {
			clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		} else if !p_slot.loaded && p_slot.load.err != "" {
			// Error shown above
		} else {
			atlas_wrap_text("No recurring problems detected in this window. Adjust window/filters or check back as sessions accumulate.", w, th.text_muted, 3)
		}
		return
	}

	for p, i in probs {
		expanded := atlas_page.prob_occ_id == p.id && p.id != ""
		investigating := atlas_op_in_flight(.Investigate, p.id)
		det_col := p.detector == "session_error_end" || p.detector == "recurring_failure" ? th.error : th.waiting
		if clay.UI(clay.ID("atlas_prob_card", u32(i)))(atlas_card_cfg(SP_2, SP_1, border_col = expanded ? th.accent : th.border)) {
			// Top badges + actions
			counts_s := fmt.tprintf("%d hits · %d sess · %dd", p.count, p.sessions, p.days)
			if p.total_ms > 0 {
				counts_s = fmt.tprintf("%s · %s", counts_s, atlas_fmt_ms(p.total_ms))
			}
			occ_lbl := expanded ? "Hide occurrences" : "Occurrences"
			inv_lbl := investigating ? "Investigating…" : "Investigate"
			hdr_ws := make([dynamic]f32, 0, 6, context.temp_allocator)
			append(&hdr_ws, ui_badge_w(p.detector != "" ? p.detector : "problem"))
			if p.trend != "" do append(&hdr_ws, ui_badge_w(p.trend))
			if p.status != "" && p.status != "open" do append(&hdr_ws, ui_badge_w(p.status))
			cnt_idx := len(hdr_ws)
			append(&hdr_ws, text_w(counts_s, FONT_UI_SMALL))
			occ_idx := len(hdr_ws)
			append(&hdr_ws, atlas_pill_w(occ_lbl), atlas_pill_w(inv_lbl))
			hrows := ui_flow_rows(hdr_ws[:], inner_w, px(SP_1))
			for r in hrows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == occ_idx && len(hrows) == 1 do spacer()
						if idx == 0 {
							ui_badge(p.detector != "" ? p.detector : "problem", det_col)
						} else if idx == cnt_idx {
							clay.TextDynamic(counts_s, txt_single(th.text_muted, FONT_UI_SMALL))
						} else if idx == occ_idx {
							atlas_pill_btn(clay.ID("atlas_prob_occ", u32(i)), occ_lbl, {what = .Prob_Occ_Toggle, idx = i}, active = expanded)
						} else if idx == occ_idx + 1 {
							atlas_pill_btn(clay.ID("atlas_prob_inv", u32(i)), inv_lbl, {what = .Prob_Investigate, idx = i}, active = !investigating, disabled = investigating)
						} else {
							k := idx - 1
							if p.trend != "" {
								if k == 0 {
									tcol := p.trend == "up" || p.trend == "new" ? th.waiting : (p.trend == "down" ? th.done : th.text_muted)
									ui_badge(p.trend, tcol)
									continue
								}
								k -= 1
							}
							if p.status != "" && p.status != "open" {
								ui_badge(p.status, p.status == "resolved" ? th.done : th.text_muted)
							}
						}
					}
				}
			}

			title := atlas_strip_fence(p.title)
			if title == "" do title = p.id
			atlas_wrap_text(title, inner_w, th.text, 3, WEIGHT_BOLD)

			if len(p.top_ops) > 0 {
				ob := strings.builder_make(context.temp_allocator)
				strings.write_string(&ob, "Top ops: ")
				for op, oi in p.top_ops {
					if oi > 0 do strings.write_string(&ob, ", ")
					fmt.sbprintf(&ob, "%s (%d)", op.op, op.count)
				}
				atlas_wrap_text(strings.to_string(ob), inner_w, th.text_muted, 2)
			}

			// Inline investigation finding or error
			if atlas_page.prob_findings != nil {
				if note, has := atlas_page.prob_findings[p.id]; has {
					if note.err != "" {
						ui_err_line(fmt.tprintf("Investigation failed: %s", note.err), inner_w, max_lines = 3)
					} else {
						f_inner := max(px(60), inner_w - px(2 * SP_2))
						if clay.UI(clay.ID("atlas_prob_find", u32(i)))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_panel, border_col = with_alpha(th.accent, 0.45))) {
							if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
								vcol := note.verdict == "real_problem" ? th.waiting : (note.verdict == "benign" || note.verdict == "detector_noise" ? th.done : th.text_muted)
								ui_badge(note.verdict != "" ? note.verdict : "finding", vcol)
								if note.confidence != "" do ui_badge(fmt.tprintf("%s confidence", note.confidence), th.text_muted)
								spacer()
								if note.finding_md_path != "" {
									atlas_pill_btn(clay.ID("atlas_prob_open_find", u32(i)), "Open finding.md", {what = .Prob_Open_Finding, idx = i})
								}
							}
							if note.summary != "" do atlas_wrap_text(note.summary, f_inner, th.text, 4)
							if note.cause != "" do atlas_wrap_text(fmt.tprintf("Cause: %s", note.cause), f_inner, th.text_secondary, 3)
							if note.fix_kind != "" && note.fix_kind != "nothing_to_do" {
								fix_s := note.fix_target != "" ? fmt.tprintf("Suggested fix (%s → %s): %s", note.fix_kind, note.fix_target, note.fix_draft) : fmt.tprintf("Suggested fix (%s): %s", note.fix_kind, note.fix_draft)
								atlas_wrap_text(fix_s, f_inner, th.accent, 3)
							}
						}
					}
				}
			}

			// Expandable Occurrences drill-down
			if expanded {
				o_inner := max(px(60), inner_w - px(2 * SP_2))
				if clay.UI(clay.ID("atlas_prob_occ_box", u32(i)))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_app)) {
					if occ_slot.load.err != "" {
						ui_err_line(fmt.tprintf("Could not load occurrences: %s", occ_slot.load.err), o_inner, max_lines = 2)
					} else if occ_slot.load.async.active && len(atlas_page.prob_occ_items) == 0 {
						clay.Text("Loading occurrences…", txt_single(th.text_muted, FONT_UI_SMALL))
					} else if len(atlas_page.prob_occ_items) == 0 {
						clay.Text("No occurrences in this window.", txt_single(th.text_muted, FONT_UI_SMALL))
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
								clay.TextDynamic(clip(meta, max(px(48), o_inner - badge_est - ts_w - px(2 * SP_1)), FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
								spacer()
								if ts_s != "" do clay.TextDynamic(ts_s, txt_single(th.text_muted, FONT_UI_SMALL))
							}
						}
						if len(atlas_page.prob_occ_items) < atlas_page.prob_occ_total {
							loading_more := occ_slot.load.async.active
							rem := atlas_page.prob_occ_total - len(atlas_page.prob_occ_items)
							atlas_pill_btn(clay.ID("atlas_prob_occ_more"), loading_more ? "Loading…" : fmt.tprintf("Load more (%d remaining)", rem), {what = .Prob_Occ_More}, disabled = loading_more)
						}
					}
				}
			}
		}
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
			arch_lbl := atlas_op_in_flight(.Curator_Archive) ? "Applying…" : "Apply Archival…"
			has_rep := ov.paths.curator_report_md != ""
			ws := make([dynamic]f32, 0, 5, context.temp_allocator)
			append(&ws, atlas_pill_w(lint_lbl), atlas_pill_w(prune_lbl), atlas_pill_w(cur_lbl), atlas_pill_w(arch_lbl))
			if has_rep do append(&ws, atlas_pill_w("Open Latest Report"))
			for r in ui_flow_rows(ws[:], inner_w, px(SP_2)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						switch idx {
						case 0: atlas_pill_btn(clay.ID("atlas_ins_lint"), lint_lbl, {what = .Rule_Drift_Lint}, disabled = atlas_op_in_flight(.Drift_Lint))
						case 1: atlas_pill_btn(clay.ID("atlas_ins_prune"), prune_lbl, {what = .Rule_Prune}, disabled = atlas_op_in_flight(.Rule_Prune))
						case 2: atlas_pill_btn(clay.ID("atlas_ins_curator"), cur_lbl, {what = .Curator_Run}, disabled = atlas_op_in_flight(.Curator_Run))
						case 3: atlas_pill_btn(clay.ID("atlas_ins_archive"), arch_lbl, {what = .Curator_Archive_Start}, warn = true, disabled = atlas_op_in_flight(.Curator_Archive))
						case 4: atlas_pill_btn(clay.ID("atlas_ins_open_rep"), "Open Latest Report", {what = .Curator_Report_Open})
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

		// Confirm-gated Apply Archival drawer
		if _, open := atlas_page.drawer.(Atlas_Drawer_Curator_Archive); open {
			applying := atlas_op_in_flight(.Curator_Archive)
			c_inner := max(px(60), inner_w - px(2 * SP_2))
			if clay.UI(clay.ID("atlas_curator_arch_confirm"))(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.waiting, 0.12), border_col = with_alpha(th.waiting, 0.75))) {
				clay.Text("Confirm Curator Archival", txt_single(th.waiting, WEIGHT_BOLD))
				atlas_wrap_text("Apply weekly curator archival recommendations (archive stale skills, decay idle recall notes, and quarantine harmful items)? Every change is recorded in Activity & Audit and can be undone.", c_inner, th.text, 3)
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					spacer()
					atlas_pill_btn(clay.ID("atlas_cur_arch_no"), "Cancel", {what = .Curator_Archive_Cancel}, disabled = applying)
					atlas_pill_btn(clay.ID("atlas_cur_arch_ok"), applying ? "Applying…" : "Confirm Apply Archival", {what = .Curator_Archive_Confirm}, active = !applying, warn = !applying, disabled = applying)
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
	case .Prob_Days:
		if h.idx == 7 || h.idx == 14 || h.idx == 30 {
			atlas_page.prob_days = h.idx
			atlas_prob_filters_changed()
		}
	case .Prob_Detector_Pick:
		atlas_prob_open_detector_picker(anchor_of(clay.ID("atlas_prob_det"), app.pointer))
	case .Prob_Project_Pick:
		atlas_prob_open_project_picker(anchor_of(clay.ID("atlas_prob_proj"), app.pointer))
	case .Prob_All_Accounts:
		atlas_page.prob_all_accounts = !atlas_page.prob_all_accounts
		atlas_prob_filters_changed()
	case .Prob_Include_Resolved:
		atlas_page.prob_include_resolved = !atlas_page.prob_include_resolved
		atlas_prob_filters_changed()
	case .Prob_Refresh:
		atlas_res_refresh(.Problems, force = true) // not the curator report: only its button runs it
		atlas_res_refresh(.Rules, force = true)
		atlas_overview_refresh(force = true)
	case .Prob_Occ_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.problems.problems) {
			pid := atlas_page.problems.problems[h.idx].id
			if atlas_page.prob_occ_id == pid {
				atlas_prob_occ_close()
			} else {
				atlas_problem_occ_fetch(pid, append_more = false)
			}
		}
	case .Prob_Occ_More:
		if atlas_page.prob_occ_id != "" && !atlas_page.res[.Problem_Occurrences].load.async.active {
			atlas_problem_occ_fetch(atlas_page.prob_occ_id, append_more = true)
		}
	case .Prob_Investigate:
		if h.idx >= 0 && h.idx < len(atlas_page.problems.problems) {
			p := atlas_page.problems.problems[h.idx]
			if p.id == "" || atlas_op_in_flight(.Investigate, p.id) do break
			pid := strings.clone(p.id, context.temp_allocator)
			_ = atlas_op_start(.Investigate, core.Atlas_Investigate{problem_id = pid}, key = pid)
		}
	case .Prob_Open_Finding:
		if h.idx >= 0 && h.idx < len(atlas_page.problems.problems) && atlas_page.prob_findings != nil {
			if note, has := atlas_page.prob_findings[atlas_page.problems.problems[h.idx].id]; has && note.finding_md_path != "" {
				atlas_open_file_path(note.finding_md_path, "finding.md")
			}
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
	case .Curator_Archive_Start:
		if atlas_op_in_flight(.Curator_Archive) do break
		atlas_drawer_set(Atlas_Drawer_Curator_Archive{})
	case .Curator_Archive_Confirm:
		// only from the inline confirmation (never a stray click or key)
		if _, open := atlas_page.drawer.(Atlas_Drawer_Curator_Archive); !open || atlas_op_in_flight(.Curator_Archive) do break
		_ = atlas_op_start(.Curator_Archive, core.Curator_Report{apply_archival = true})
	case .Curator_Archive_Cancel:
		if atlas_op_in_flight(.Curator_Archive) do break
		atlas_drawer_clear_if(Atlas_Drawer_Curator_Archive)
	case:
		return false
	}
	return true
}
