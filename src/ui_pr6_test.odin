package main

// PR 6 (part 1): the 5-tab Atlas's live views against a fake separate core (a socketpair):
// - Memory: + Remember (memory_write add, error keeps the text), inline Edit (update with the
//   CAS version, a refused save keeps the edit), filtered memory_search, Full rebuild;
// - Insights & Problems: a detector Case's Problem details and occurrences drill-down (paged),
//   routing telemetry from a curator report, rule_prune's min_age_days;
// - Activity & Audit: the change log's kind filter and Undo since… only from its confirmation;
// - the Job Sheet: a new job stays enabled, Run History from job_runs;
// - the centred 960pt content column and the health card's Settings link.
// Nothing shows success before the core's reply.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
P6_Harness :: struct {
	fds:          [2]posix.FD,
	sock_win:     cw.Sock_Transport,
	sock_core:    cw.Sock_Transport,
	saved_client: Client,
	saved_toast:  type_of(toast),
}

@(private = "file")
p6_begin :: proc(h: ^P6_Harness) -> bool {
	if posix.socketpair(.UNIX, .STREAM, .IP, &h.fds) != .OK do return false
	heap := runtime.heap_allocator()
	h.saved_client = client
	h.saved_toast = toast
	toast = {}
	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	cw.sock_open(&h.sock_win, h.fds[0])
	cw.sock_open(&h.sock_core, h.fds[1])
	client.sock = &h.sock_win
	atlas_page_cleanup()
	return true
}

@(private = "file")
p6_end :: proc(h: ^P6_Harness) {
	heap := runtime.heap_allocator()
	atlas_page_cleanup()
	settings_page_off()
	toast_clear()
	cw.sock_destroy(&h.sock_win)
	cw.sock_destroy(&h.sock_core)
	for k, r in client.results {
		core.result_free(r)
		delete(k, heap)
	}
	delete(client.results)
	for k in client.abandoned do delete(k, heap)
	delete(client.abandoned)
	for _, v in client.tab_facts_sent do delete(v, heap)
	delete(client.tab_facts_sent)
	delete(client.facts_sent, heap)
	delete(client.focus_wait, heap)
	client = h.saved_client
	toast = h.saved_toast
}

// The next command of type want the window sent (its id and JSON; "" when none came).
@(private = "file")
p6_cmd :: proc(h: ^P6_Harness, want: string) -> (id, payload: string) {
	needle := fmt.tprintf(`"type":"%s"`, want)
	for _ in 0 ..< 40 {
		cw.sock_wait(&h.sock_core, 50)
		f, err := cw.sock_recv(&h.sock_core, context.temp_allocator)
		if err != .None do break
		text := string(f.payload)
		if !strings.contains(text, needle) do continue
		if i := strings.index(text, `"id":"`); i >= 0 {
			rest := text[i + 6:]
			if e := strings.index_byte(rest, '"'); e > 0 do return strings.clone(rest[:e], context.temp_allocator), strings.clone(text, context.temp_allocator)
		}
	}
	return "", ""
}

// Whether no command of type want arrives (drains what is there).
@(private = "file")
p6_none :: proc(h: ^P6_Harness, want: string) -> bool {
	needle := fmt.tprintf(`"type":"%s"`, want)
	for _ in 0 ..< 8 {
		cw.sock_wait(&h.sock_core, 20)
		f, err := cw.sock_recv(&h.sock_core, context.temp_allocator)
		if err != .None do break
		if strings.contains(string(f.payload), needle) do return false
	}
	return true
}

// Replies to id with result (a JSON object's members: `"ok":true,"data":{…}`), then polls.
@(private = "file")
p6_reply :: proc(h: ^P6_Harness, id, result: string) {
	payload := fmt.tprintf(`{{"type":"result","id":"%s","result":{{%s}}}}`, id, result)
	_ = cw.sock_send(&h.sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload)
	_, _ = cw.sock_flush(&h.sock_core)
	client_io(50)
	_ = atlas_page_tick()
	_ = job_sheet_tick()
}

@(private = "file")
p6_texts :: proc(cmds_in: clay.ClayArray(clay.RenderCommand)) -> string {
	cmds := cmds_in
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< cmds.length {
		rc := clay.RenderCommandArray_Get(&cmds, i)
		if rc.commandType != .Text do continue
		strings.write_string(&b, string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length]))
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

@(test)
pr6_memory_remember_edit_filtered_search_and_full_rebuild :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: P6_Harness
	if !testing.expect(t, p6_begin(&h), "socketpair") do return
	defer p6_end(&h)

	// + Remember: add with target/kind; a refusal keeps the drawer, the text and shows the error inline.
	atlas_memory_add_open()
	tf_set(&atlas_page.mem_add_text, "Prefer small PRs")
	tf_set(&atlas_page.mem_add_why, "said twice")
	atlas_page.mem_add_target = "user"
	atlas_page.mem_add_kind = "preference"
	atlas_memory_add_submit()
	testing.expect_value(t, toast.text, "") // nothing before the reply
	testing.expect(t, atlas_op_in_flight(.Memory_Write_Add), "saving")
	id, p := p6_cmd(&h, "memory_write")
	testing.expect(t, strings.contains(p, `"op":"add"`) && strings.contains(p, `"target":"user"`) && strings.contains(p, `"kind":"preference"`), p)
	atlas_memory_add_submit() // a second click while saving sends nothing
	testing.expect(t, p6_none(&h, "memory_write"), "no double submit")
	p6_reply(&h, id, `"ok":false,"error":"USER.md is over its cap"`)
	testing.expect(t, atlas_page.mem_add_open, "drawer stays open")
	testing.expect(t, strings.contains(atlas_page.mem_add_err, "over its cap"), atlas_page.mem_add_err)
	testing.expect_value(t, tf_text(&atlas_page.mem_add_text), "Prefer small PRs")
	// success: closes, clears and reports
	toast_clear()
	atlas_memory_add_submit()
	id, _ = p6_cmd(&h, "memory_write")
	testing.expect_value(t, toast.text, "")
	p6_reply(&h, id, `"ok":true,"data":{"id":"mem_new","version":1}`)
	testing.expect(t, !atlas_page.mem_add_open, "drawer closed on success")
	testing.expect_value(t, tf_text(&atlas_page.mem_add_text), "")
	testing.expect_value(t, toast.text, "Memory entry saved")

	// inline Edit: update carries the id and the version it was opened at; a CAS refusal keeps the edit.
	atlas_page.mem_edit_open = true
	atlas_load_str_set(&atlas_page.mem_edit_id, "mem_a1")
	atlas_page.mem_edit_version = 3
	tf_set(&atlas_page.mem_edit_text, "Prefer small, reviewed PRs")
	toast_clear()
	atlas_memory_edit_submit()
	id, p = p6_cmd(&h, "memory_write")
	testing.expect(t, strings.contains(p, `"op":"update"`) && strings.contains(p, `"id":"mem_a1"`) && strings.contains(p, `"version":3`), p)
	testing.expect(t, atlas_row_mutating(.Memory_Write_Update, "mem_a1"), "row busy while saving")
	testing.expect_value(t, toast.text, "")
	p6_reply(&h, id, `"ok":false,"error":"version mismatch: the entry changed"`)
	testing.expect(t, atlas_page.mem_edit_open, "edit stays open")
	testing.expect(t, strings.contains(atlas_page.mem_edit_err, "version mismatch"), atlas_page.mem_edit_err)
	testing.expect_value(t, tf_text(&atlas_page.mem_edit_text), "Prefer small, reviewed PRs")
	atlas_memory_edit_close()

	// filtered search: every filter goes into memory_search
	atlas_page.mem_s_kind = "memory"
	atlas_page.mem_s_harness = "claude"
	atlas_page.mem_s_role = "assistant"
	atlas_page.mem_s_all_projects = false
	atlas_page.mem_s_project_id = 77
	atlas_page.mem_s_all_accounts = false
	c := atlas_memory_build_search_cmd("retry loop")
	testing.expect(t, c.kind == "memory" && c.harness == "claude" && c.role == "assistant", "kind/harness/role")
	testing.expect(t, c.project_id == 77 && !c.all_projects && !c.all_accounts, "project/accounts")
	atlas_page.mem_s_all_projects = true
	testing.expect_value(t, atlas_memory_build_search_cmd("x").project_id, u64(0)) // All projects: no project id
	atlas_page.mem_s_all_projects = false
	tf_set(&atlas_page.mem_field, "retry loop")
	atlas_memory_do_search(force = true)
	_, p = p6_cmd(&h, "memory_search")
	testing.expect(t, strings.contains(p, `"kind":"memory"`) && strings.contains(p, `"harness":"claude"`) && strings.contains(p, `"role":"assistant"`) && strings.contains(p, `"project_id":77`), p)

	// Full rebuild: full=true, busy until the reply, one command, the toast only after ok
	toast_clear()
	atlas_memory_rebuild(full = true)
	testing.expect(t, atlas_mem_rebuilding(), "Indexing… while in flight")
	atlas_memory_rebuild(full = false)
	id, p = p6_cmd(&h, "memory_rebuild")
	testing.expect(t, strings.contains(p, `"full":true`), p)
	testing.expect(t, p6_none(&h, "memory_rebuild"), "no second rebuild while one runs")
	testing.expect_value(t, toast.text, "")
	p6_reply(&h, id, `"ok":true`)
	testing.expect_value(t, toast.text, "Full memory index rebuild started in background…")
	testing.expect(t, !atlas_op_in_flight(.Memory_Rebuild), "done")
}

// PR 7b: the filtered Problems list is gone; a detector Case's Problem details are its
// atlas_problems row (30 days, its detector), matched by the problem id's group-key hash, with
// PR 6's Occurrences drill-down (paged) under it. Investigate is the Case's (ui_atlas_cases_test).
@(test)
pr6_insights_case_problem_details_occurrences_and_prune :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: P6_Harness
	if !testing.expect(t, p6_begin(&h), "socketpair") do return
	defer p6_end(&h)

	cases := make([]core.Atlas_Wire_Case, 2, context.temp_allocator)
	cases[0] = {case_id = "case_poll_aaaaaaaaaaaa", source_kind = "tool_problem", severity_tier = 2, status = "observed", title = "sleep 5 loop", counter_query = "detector=polling_loop;key=sleep 5"}
	cases[1] = {case_id = "case_cut_bbbbbbbbbbbb", source_kind = "papercut", severity_tier = 2, status = "observed", title = "a papercut"}
	atlas_cases.list.cases = cases
	testing.expect_value(t, atlas_case_problem_hex("polling_loop", "sleep 5"), "b557777951fc") // SHA-256("polling_loop\x00sleep 5"), as the core's atlas_problem_id
	testing.expect_value(t, atlas_cases_details_detector(), "")

	// a papercut has no Problem details
	atlas_insights_click({what = .Case_Details_Toggle, idx = 1})
	testing.expect(t, p6_none(&h, "atlas_problems"), "no details for a papercut Case")
	// a detector Case: atlas_problems for its detector, the last 30 days
	atlas_insights_click({what = .Case_Details_Toggle, idx = 0})
	id, q := p6_cmd(&h, "atlas_problems")
	testing.expect(t, strings.contains(q, `"days":30`) && strings.contains(q, `"detector":"polling_loop"`) && strings.contains(q, `"limit":25`), q)
	testing.expect_value(t, atlas_cases_details_detector(), "polling_loop")
	p6_reply(&h, id, `"ok":true,"data":{"problems":[{"id":"prob_poll_000000000000","detector":"polling_loop","title":"another loop","count":3},{"id":"prob_poll_b557777951fc","detector":"polling_loop","title":"sleep 5 loop","count":12,"sessions":4,"days":30}]}`)
	p := atlas_cases_details_problem(0)
	testing.expect(t, p != nil && p.id == "prob_poll_b557777951fc", "the row whose group key is the Case's")
	testing.expect(t, atlas_cases_details_problem(1) == nil, "only the open Case's")

	// Undo while this detector is expanded: discard the old telemetry and refresh
	// the detector once the Case is known again.
	atlas_page.tab = .Insights
	atlas_ledger_undo_refresh()
	p6_reply(&h, atlas_page.res[.Cases].load.async.req_id, `"ok":false,"error":"cases unavailable"`)
	atlas_insights_click({what = .Prob_Refresh})
	p6_reply(&h, atlas_page.res[.Cases].load.async.req_id, `"ok":true,"data":{"cases":[{"case_id":"case_poll_aaaaaaaaaaaa","source_kind":"tool_problem","status":"observed","counter_query":"detector=polling_loop;key=sleep 5"}]}`)
	testing.expect(t, atlas_cases_details_problem(0) == nil, "no pre-Undo telemetry")
	id, q = p6_cmd(&h, "atlas_problems")
	if !testing.expect(t, strings.contains(q, `"detector":"polling_loop"`), "reload the expanded detector") do return
	if !testing.expect(t, p6_none(&h, "atlas_problems"), "recovering Insights reads the detector only once") do return
	p6_reply(&h, id, `"ok":true,"data":{"problems":[{"id":"prob_poll_b557777951fc","detector":"polling_loop","count":13}]}`)
	p = atlas_cases_details_problem(0)
	testing.expect(t, p != nil && p.count == 13, "updated detector details")

	// occurrences: first page, then Load more with the next offset
	atlas_insights_click({what = .Prob_Occ_Toggle, idx = 0})
	id, q = p6_cmd(&h, "atlas_problem_occurrences")
	testing.expect(t, strings.contains(q, `"problem_id":"prob_poll_b557777951fc"`) && strings.contains(q, `"limit":10`) && strings.contains(q, `"days":30`), q)
	p6_reply(&h, id, `"ok":true,"data":{"problem_id":"prob_poll_b557777951fc","total":12,"occurrences":[{"session_id":"s1","turn_idx":3,"harness":"pi","op":"sleep 5"},{"session_id":"s2","turn_idx":8,"harness":"claude","op":"sleep 5"}]}`)
	testing.expect_value(t, len(atlas_page.prob_occ_items), 2)
	testing.expect_value(t, atlas_page.prob_occ_total, 12)
	atlas_insights_click({what = .Prob_Occ_More})
	id, q = p6_cmd(&h, "atlas_problem_occurrences")
	testing.expect(t, strings.contains(q, `"offset":2`), q)
	p6_reply(&h, id, `"ok":true,"data":{"problem_id":"prob_poll_b557777951fc","total":12,"occurrences":[{"session_id":"s3","turn_idx":1,"harness":"pi","op":"sleep 5"}]}`)
	testing.expect_value(t, len(atlas_page.prob_occ_items), 3)
	atlas_insights_click({what = .Prob_Occ_Toggle, idx = 0}) // Hide occurrences
	testing.expect_value(t, atlas_page.prob_occ_id, "")

	// closing the details folds their Occurrences; a reply still on its way goes nowhere
	atlas_insights_click({what = .Prob_Occ_Toggle, idx = 0})
	oid, _ := p6_cmd(&h, "atlas_problem_occurrences")
	atlas_insights_click({what = .Case_Details_Toggle, idx = 0})
	p6_reply(&h, oid, `"ok":true,"data":{"problem_id":"prob_poll_b557777951fc","total":12,"occurrences":[{"session_id":"s1","turn_idx":3}]}`)
	testing.expect(t, atlas_page.prob_occ_id == "" && len(atlas_page.prob_occ_items) == 0, "Occurrences folded and dropped")
	testing.expect_value(t, atlas_cases_details_detector(), "")

	// rule_prune uses the picked minimum age
	atlas_insights_click({what = .Rule_Prune_Days, idx = 30})
	testing.expect_value(t, atlas_page.prune_min_age_days, 30)
	atlas_insights_click({what = .Rule_Prune_Days, idx = 45}) // not offered: ignored
	testing.expect_value(t, atlas_page.prune_min_age_days, 30)
	_ = atlas_skills_click({what = .Rule_Prune})
	_, q = p6_cmd(&h, "rule_prune")
	testing.expect(t, strings.contains(q, `"min_age_days":30`), q)
	atlas_cases.list = {}
}

@(test)
pr6_insights_routing_telemetry_renders_from_curator_report :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	defer atlas_page_cleanup()
	render :: proc() -> string {
		clay.SetLayoutDimensions({1280, 2400})
		clay.BeginLayout()
		if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(1280), clay.SizingFixed(2400)}, layoutDirection = .TopToBottom}}) {
			atlas_tab_insights(900)
		}
		return p6_texts(clay.EndLayout(0))
	}
	atlas_page.res[.Curator].loaded = true
	atlas_page.curator.routing = {window_days = 30, min_sessions = 5}
	empty := render()
	testing.expect(t, strings.contains(empty, "Not enough session data yet"), "empty state when too few sessions")

	recs := make([]core.Atlas_Wire_Routing_Recommendation, 1, context.temp_allocator)
	recs[0] = {project = "api", best_harness = "claude", best_model = "sonnet", best_sessions = 12, worst_harness = "pi", worst_model = "qwen", worst_sessions = 9, spread = 0.3, z_score = 2.1, summary = "claude/sonnet retries less on api"}
	cells := make([]core.Atlas_Wire_Routing_Role_Cell, 1, context.temp_allocator)
	cells[0] = {agent_role = "reviewer", provider = "anthropic", model = "opus", runs = 14, success_rate = 0.9, error_rate = 0.1, avg_tokens = 1200, avg_cost_usd = 0.2, avg_duration_ms = 40000}
	atlas_page.curator.routing.recommendations = recs
	atlas_page.curator.routing.role_cells = cells
	full := render()
	testing.expect(t, strings.contains(full, "claude/sonnet retries less on api"), "project recommendation shown")
	testing.expect(t, strings.contains(full, "Subagent Role Performance"), "role cells shown")
	testing.expect(t, strings.contains(full, "reviewer"), "the role")
	// Run Curator Report stays; Apply Archival (weekly Hygiene Inbox cards replace it) and Open
	// Latest Report (no report file) are retired (Harness v3 PR 7b)
	testing.expect(t, strings.contains(full, "Run Curator Report"), full)
	testing.expect(t, !strings.contains(full, "Apply Archival") && !strings.contains(full, "Open Latest Report"), full)
	atlas_page.curator = {}
}

// Retired in Harness v3 PR 7b: the Inbox's Check patterns (pattern synthesis) and Memory's
// prompts/review.md chip (/learn's prompt is built in); Review now and the memory files stay.
@(test)
pr6_atlas_retired_check_patterns_and_review_prompt_chip :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	defer atlas_page_cleanup()
	saved := state.settings.atlas_learns
	defer state.settings.atlas_learns = saved
	state.settings.atlas_learns = true
	render :: proc(tab: proc(w: f32)) -> string {
		clay.SetLayoutDimensions({1280, 2400})
		clay.BeginLayout()
		if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(1280), clay.SizingFixed(2400)}, layoutDirection = .TopToBottom}}) {
			tab(900)
		}
		return p6_texts(clay.EndLayout(0))
	}
	inbox := render(atlas_tab_inbox)
	testing.expect(t, strings.contains(inbox, "Review now") && !strings.contains(inbox, "Check patterns"), inbox)
	atlas_page.overview.paths = {user_md = "/n/memory/USER.md", review_prompt_md = "/n/prompts/review.md"}
	memory := render(atlas_tab_memory)
	testing.expect(t, strings.contains(memory, "USER.md") && !strings.contains(memory, "review.md"), memory)
	atlas_page.overview.paths = {}
}

@(test)
pr6_activity_ledger_kind_filter_and_bulk_undo_gate :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: P6_Harness
	if !testing.expect(t, p6_begin(&h), "socketpair") do return
	defer p6_end(&h)

	// every chip sends a kind ledger_list takes (rules are recorded as prompt changes)
	rule_i := -1
	for k, i in ATLAS_LEDGER_KINDS {
		_, ok := core.ledger_kind_parse(k.val)
		testing.expectf(t, k.val == "" || ok, "chip %q sends kind %q, which ledger_list takes", k.label, k.val)
		if k.val == "prompt" do rule_i = i
	}
	if !testing.expect(t, rule_i >= 0, "a rules & prompts chip") do return
	// another filter's rows never stay listed under this one: a failed load shows its error instead
	stale := make([]core.Atlas_Wire_Ledger_Change, 1, context.temp_allocator)
	stale[0] = {change_id = 7, kind = "memory"}
	atlas_page.led_changes = stale
	_ = atlas_history_click({what = .Ledger_Kind_Filter, idx = rule_i})
	testing.expect_value(t, atlas_page.led_kind_filter, "prompt")
	testing.expect_value(t, len(atlas_page.led_changes), 0)
	lid, p := p6_cmd(&h, "ledger_list")
	testing.expect(t, strings.contains(p, `"kind":"prompt"`), p)
	p6_reply(&h, lid, `"ok":false,"error":"could not read the change log"`)
	testing.expect_value(t, len(atlas_page.led_changes), 0)
	testing.expect(t, atlas_page.res[.Ledger].load.err != "", "the error shows")

	// Undo since…: nothing without the confirmation; the confirmation carries since_ts
	_ = atlas_history_click({what = .Ledger_Bulk_Undo_Confirm})
	testing.expect(t, p6_none(&h, "ledger_undo"), "no bulk undo without the confirmation")
	now_s := time.now()._nsec / 1_000_000_000
	_ = atlas_history_click({what = .Ledger_Bulk_Undo_Pick, idx = 0}) // Last 1h
	bu, open := atlas_page.drawer.(Atlas_Drawer_Ledger_Bulk_Undo)
	testing.expect(t, open, "confirmation shown")
	testing.expect(t, abs(bu.since_ts - (now_s - 3600)) <= 2, "since one hour ago")
	toast_clear()
	_ = atlas_history_click({what = .Ledger_Bulk_Undo_Confirm})
	id, q := p6_cmd(&h, "ledger_undo")
	testing.expect(t, strings.contains(q, fmt.tprintf(`"since_ts":%d`, bu.since_ts)), q)
	testing.expect_value(t, toast.text, "")
	_ = atlas_history_click({what = .Ledger_Bulk_Undo_Cancel}) // ignored while it runs
	_, still := atlas_page.drawer.(Atlas_Drawer_Ledger_Bulk_Undo)
	testing.expect(t, still, "Cancel does nothing while undoing")
	p6_reply(&h, id, `"ok":true,"data":{"undone":3,"ids":["a","b","c"],"skipped":["d","e"]}`)
	_, still = atlas_page.drawer.(Atlas_Drawer_Ledger_Bulk_Undo)
	testing.expect(t, !still, "confirmation closed after the reply")
	testing.expect_value(t, toast.text, "Undid 3 changes (Last 1h), 2 skipped")
	// nothing in the window: no success claimed
	for rw in ([2][2]string{{`{"undone":0,"ids":[],"skipped":[]}`, "Nothing to undo in Last 24h"}, {`{"undone":1,"ids":["a"],"skipped":[]}`, "Undid 1 change (Last 24h)"}}) {
		reply, want := rw[0], rw[1]
		_ = atlas_history_click({what = .Ledger_Bulk_Undo_Pick, idx = 1}) // Last 24h
		_ = atlas_history_click({what = .Ledger_Bulk_Undo_Confirm})
		uid, _ := p6_cmd(&h, "ledger_undo")
		p6_reply(&h, uid, fmt.tprintf(`"ok":true,"data":%s`, reply))
		testing.expect_value(t, toast.text, want)
	}
}

@(test)
pr6_undo_failure_reloads_atlas_after_partial_restore :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for bulk in ([2]bool{false, true}) {
		h: P6_Harness
		if !testing.expect(t, p6_begin(&h), "socketpair") do return
		defer p6_end(&h)
		atlas_page.tab = .History_Safety
		atlas_page.led_kind_filter = "memory"
		atlas_ledger_apply({ok = true, data = `{"changes":[{"change_id":7,"undoable":true}]}`})
		atlas_overview_apply({ok = true, data = `{"receipts":{"items":[{"case_id":"a","post_uses":6}]}}`})
		atlas_cases_apply({ok = true, data = `{"cases":[{"case_id":"a","status":"verified"}]}`})
		testing.expect_value(t, atlas_receipts_shown(atlas_page.overview.receipts), 1)
		testing.expect_value(t, len(atlas_cases.list.cases), 1)
		atlas_overview_refresh()
		old_id, _ := p6_cmd(&h, "atlas_overview")
		if bulk {
			_ = atlas_history_click({what = .Ledger_Bulk_Undo_Pick, idx = 0})
			_ = atlas_history_click({what = .Ledger_Bulk_Undo_Confirm})
		} else {
			_ = atlas_history_click({what = .Ledger_Undo, uval = 7})
		}
		id, _ := p6_cmd(&h, "ledger_undo")
		// Leave Activity with the undo still pending.
		atlas_page.tab = .Memory
		p6_reply(&h, id, `"ok":false,"error":"ledger commit failed"`)
		testing.expect(t, toast.err && toast.text == "ledger commit failed", toast.text)
		testing.expect_value(t, atlas_page.tab, Atlas_Tab.Memory)
		testing.expect_value(t, atlas_page.led_kind_filter, "memory")
		for res in ([4]Atlas_Resource{.Overview, .Cases, .Ledger, .Mem_Browse}) {
			load := &atlas_page.res[res].load
			if testing.expectf(t, load.async.active, "reload %v after failed Undo (bulk=%v)", res, bulk) {
				p6_reply(&h, load.async.req_id, `"ok":false,"error":"reload failed"`)
				testing.expect_value(t, load.err, "reload failed")
			}
		}
		p6_reply(&h, old_id, `"ok":true,"data":{"receipts":{"items":[{"case_id":"a","post_uses":6}]}}`)
		testing.expect_value(t, atlas_receipts_shown(atlas_page.overview.receipts), 0)
		testing.expect_value(t, len(atlas_cases.list.cases), 0)
		testing.expect_value(t, len(atlas_page.led_changes), 0)
		testing.expect_value(t, toast.text, "ledger commit failed")
	}
}

@(test)
pr6_undo_preserves_hidden_memory_edit_through_failed_reload :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: P6_Harness
	if !testing.expect(t, p6_begin(&h), "socketpair") do return
	defer p6_end(&h)
	atlas_page.tab = .History_Safety
	atlas_page.mem_items = make([dynamic]core.Atlas_Wire_Memory_Item, 150, context.temp_allocator)
	atlas_page.mem_items[149].id = "selected"
	atlas_page.mem_user_used, atlas_page.mem_user_cap = 123, 1500
	atlas_mem_set_selected_id("selected")
	atlas_page.mem_edit_open = true
	atlas_load_str_set(&atlas_page.mem_edit_id, "selected")
	tf_set(&atlas_page.mem_edit_text, "draft")
	atlas_ledger_undo_refresh()
	testing.expect_value(t, atlas_page.mem_user_used, 0)
	testing.expect_value(t, len(atlas_page.mem_items), 0)
	atlas_page.tab = .Memory
	atlas_memory_browse_refresh(preserve_pages = true)
	id, _ := p6_cmd(&h, "memory_list")
	p6_reply(&h, id, `"ok":false,"error":"list unavailable"`)
	atlas_memory_browse_refresh(preserve_pages = true)
	id, _ = p6_cmd(&h, "memory_list")
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `"ok":true,"data":{"has_more":true,"next_cursor":"page2","items":[`)
	for i in 0 ..< 100 {
		if i > 0 do strings.write_byte(&b, ',')
		fmt.sbprintf(&b, `{{"id":"entry%d"}}`, i)
	}
	strings.write_string(&b, `]}`)
	p6_reply(&h, id, strings.to_string(b))
	second, q := p6_cmd(&h, "memory_list")
	if testing.expect(t, strings.contains(q, `"after":"page2"`), "recover the second page after retry") {
		p6_reply(&h, second, `"ok":true,"data":{"items":[{"id":"selected"}],"capacities":{"user_used":99,"user_cap":1500}}`)
	}
	testing.expect_value(t, atlas_page.mem_user_used, 99)
	testing.expect_value(t, atlas_page.mem_selected_id, "selected")
	testing.expect(t, atlas_page.mem_edit_open && tf_text(&atlas_page.mem_edit_text) == "draft", "edit survives an unrelated Undo")
}

@(test)
pr6_job_sheet_new_job_stays_enabled_and_run_history :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: P6_Harness
	if !testing.expect(t, p6_begin(&h), "socketpair") do return
	defer p6_end(&h)
	saved := job_sheet
	defer {
		job_sheet.open = true
		_, _ = job_sheet_apply(core.Job_Sheet{open = false}, {kind = .UI}) // frees the runs
		delete(job_sheet.job_id)
		delete(job_sheet.path)
		job_sheet = saved
	}
	job_sheet = {}

	// a new job: Disabled cannot stick (enabled: true)
	job_sheet.disabled = true
	f, _ := job_sheet_form()
	testing.expect(t, !f.disabled, "a new job is written enabled")
	// an existing job: the toggle is what it writes
	job_sheet.path = strings.clone("/n/jobs/x.md")
	f, _ = job_sheet_form()
	testing.expect(t, f.disabled, "an existing job can be disabled")

	// Run History: job_runs for the job, Loading… then its rows
	job_sheet.job_id = strings.clone("nightly")
	job_sheet_runs_refresh()
	testing.expect(t, job_sheet.runs_op.active, "loading")
	id, p := p6_cmd(&h, "job_runs")
	testing.expect(t, strings.contains(p, `"job":"nightly"`) && strings.contains(p, `"limit":30`), p)
	p6_reply(&h, id, `"ok":true,"data":{"job":"nightly","runs":[{"run":"2026-12-01T07-00","summary_path":"/tmp/s.md","meta":{"status":"ok","started":1764572400,"ended":1764572460,"cost":0.12,"turns":4,"headline":"all green"}}]}`)
	testing.expect(t, job_sheet.runs_loaded, "loaded")
	testing.expect_value(t, len(job_sheet.runs), 1)
	if len(job_sheet.runs) == 1 {
		testing.expect_value(t, job_sheet.runs[0].meta.status, "ok")
		testing.expect_value(t, job_sheet.runs[0].meta.headline, "all green")
	}
	// an error keeps the rows and says so
	job_sheet_runs_refresh()
	id, _ = p6_cmd(&h, "job_runs")
	p6_reply(&h, id, `"ok":false,"error":"no such job"`)
	testing.expect(t, strings.contains(job_sheet.runs_err, "no such job"), job_sheet.runs_err)
	testing.expect_value(t, len(job_sheet.runs), 1)
}

@(test)
pr6_atlas_content_max_width_and_health_settings_link :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	defer {
		atlas_page_cleanup()
		settings_page_off()
	}
	for w in ([2]f32{2400, 700}) {
		clay.SetLayoutDimensions({w, 900})
		clay.BeginLayout()
		if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(900)}}}) {
			atlas_view_pane_layout(.History_Safety, w)
		}
		_ = clay.EndLayout(0)
		col := clay.GetElementData(clay.ID("atlas_content_col", u32(core.Atlas_View.History_Safety)))
		testing.expectf(t, col.found, "content column laid out at %v", w)
		testing.expectf(t, col.boundingBox.width <= px(ATLAS_CONTENT_MAX_W) + 0.5, "content ≤ 960pt at %v (w=%.1f)", w, col.boundingBox.width)
		if w > 2000 {
			pane := clay.GetElementData(clay.ID("atlas_view_pane", u32(core.Atlas_View.History_Safety)))
			mid_col := col.boundingBox.x + col.boundingBox.width / 2
			mid_pane := pane.boundingBox.x + pane.boundingBox.width / 2
			testing.expectf(t, abs(mid_col - mid_pane) < 2, "centred (%.1f vs %.1f)", mid_col, mid_pane)
		}
	}
	atlas_page_click({what = .Open_Atlas_Settings})
	testing.expect(t, spage.on && spage.section == .Atlas, "health card link opens Settings → Atlas & Learning")
	atlas_page_click({what = .Open_Policies})
	testing.expect(t, spage.on && spage.section == .Policies, "the nudge's Why? opens Settings → Policies")
}

// "Atlas: what's applied to this tab": Settings → Instructions with the filter set and an
// "Applied to" chip on the pages that apply it (the Skills list filtered); Clear, closing Settings
// and opening Settings any other way leave no filter behind.
@(test)
pr6_applied_to_tab_scope_chip_filters_settings_and_clears :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	saved_state := state^
	saved_toast := toast
	toast = {}
	defer {
		settings_page_off()
		atlas_page_cleanup()
		toast_clear()
		toast = saved_toast
		state^ = saved_state
	}
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	settings_page_off()
	atlas_page_cleanup()
	defer sp_inst_set_project("")
	for res in ([3]Atlas_Resource{.Instructions, .Subagents, .Skills}) do atlas_page.res[res].loaded = true
	// the tab: a pi tab on a model, in a project
	proj := core.Project{id = core.new_id(), group = .Projects, cwd = "/tmp/pr6-applied", label = "pr6-applied"}
	append(&state.projects, proj)
	sess := core.Open_Session{id = core.new_id(), project_id = proj.id, cwd = "/tmp/pr6-applied", title = "Applied"}
	append(&sess.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{model = "qwen-x"}, title = "pi", status = .Running, agent = .Idle})
	sess.active_tab = sess.tabs[0].id
	append(&state.open_sessions, sess)
	state.current_session = sess.id
	sp_inst_set_project("/tmp/pr6-stale-picked") // a project picked on the page before
	// The chip's text in the last layout ("" = none).
	chip_text :: proc() -> string {
		cmds := ui_layout(1280, 800)
		chip := clay.GetElementData(clay.ID("atlas_sr_scope_chip"))
		if !chip.found do return ""
		b := chip.boundingBox
		for i in 0 ..< cmds.length {
			c := &cmds.internalArray[i]
			cb := c.boundingBox
			if c.commandType != .Text || cb.y < b.y || cb.y > b.y + b.height || cb.x < b.x || cb.x > b.x + b.width do continue
			txt := string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length])
			if strings.has_prefix(txt, "Applied to:") do return txt
		}
		return "?"
	}
	claude_only := make([]string, 1, context.temp_allocator)
	claude_only[0] = "claude"
	skills := make([dynamic]core.Atlas_Wire_Deckhand_Skill, 0, 2, context.temp_allocator)
	append(&skills, core.Atlas_Wire_Deckhand_Skill{name = "claude-only", status = "active", scope_harnesses = claude_only})
	append(&skills, core.Atlas_Wire_Deckhand_Skill{name = "everywhere", status = "active"})
	atlas_page.skills = skills

	atlas_open_applied_to_tab()
	core.inbox_drain()
	testing.expect(t, settings_page_shown() && spage.section == .Instructions, "opens Settings → Instructions")
	sf := &atlas_page.tab_scope_filter
	testing.expect(t, sf.active && sf.harness == "pi" && sf.model == "qwen-x", "the filter is the tab's (pi, qwen-x)")
	testing.expect_value(t, toast.text, "Settings: showing what applies to pr6-applied · pi · qwen-x")
	testing.expect(t, sf.project_root != "" && sp_inst_effective_project() == sf.project_root, "the page's project is the tab's, not the one picked before")
	testing.expect_value(t, sp_inst_propose.selected_project, "/tmp/pr6-stale-picked") // the pick is never written
	_ = ui_layout(1280, 800)
	testing.expect_value(t, chip_text(), "Applied to: pr6-applied") // Instructions filters by the project only

	spage.section = .Subagents
	_ = ui_layout(1280, 800)
	testing.expect_value(t, chip_text(), "Applied to: pr6-applied · pi") // profiles: project and harness

	spage.section = .Skills // moving inside Settings keeps the filter
	_ = ui_layout(1280, 800)
	testing.expect_value(t, chip_text(), "Applied to: pr6-applied · pi · qwen-x")
	testing.expect(t, !clay.GetElementData(clay.ID("sp_sk_drow", 0)).found, "a Claude-only skill is hidden for a pi tab")
	testing.expect(t, clay.GetElementData(clay.ID("sp_sk_drow", 1)).found, "an unscoped skill shows")

	atlas_page_click({what = .Sr_Scope_Clear})
	testing.expect(t, !atlas_page.tab_scope_filter.active, "Clear clears the filter")
	testing.expect_value(t, sp_inst_effective_project(), "/tmp/pr6-stale-picked") // the user's own pick again
	_ = ui_layout(1280, 800)
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_sr_scope_chip")).found, "no chip after Clear")
	testing.expect(t, clay.GetElementData(clay.ID("sp_sk_drow", 0)).found, "the list is whole again")

	settings_page_close()
	core.inbox_drain()
	testing.expect(t, core.active_tab_view() != nil, "back on the tab")
	atlas_open_applied_to_tab()
	core.inbox_drain()
	testing.expect(t, atlas_page.tab_scope_filter.active, "on again")
	settings_page_close()
	core.inbox_drain()
	testing.expect(t, !atlas_page.tab_scope_filter.active, "closing Settings clears the filter")

	// from Settings itself there is no tab: no filter, and the toast says so
	atlas_open_applied_to_tab()
	core.inbox_drain()
	atlas_open_applied_to_tab()
	testing.expect(t, settings_page_shown() && !atlas_page.tab_scope_filter.active, "no tab: Settings unfiltered")
	testing.expect(t, strings.has_prefix(toast.text, "No tab is open"), toast.text)
	settings_page_off()
	settings_page_open(.Skills) // ⌘, / palette / menu
	testing.expect(t, !atlas_page.tab_scope_filter.active, "a normal open has no filter")
	_ = ui_layout(1280, 800)
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_sr_scope_chip")).found, "no chip on a normal open")

	// Settings cannot open (the core's link is lost): its error toast stays, and no filter is set
	settings_page_close()
	core.inbox_drain()
	testing.expect(t, core.active_tab_view() != nil, "back on the tab again")
	saved_attached, saved_sock, saved_lost := client.attached, client.sock, client.lost
	defer client.attached, client.sock, client.lost = saved_attached, saved_sock, saved_lost
	fake_sock: cw.Sock_Transport
	client.attached, client.sock, client.lost = true, &fake_sock, true
	toast_clear()
	atlas_open_applied_to_tab()
	client.attached, client.sock, client.lost = saved_attached, saved_sock, saved_lost
	testing.expect(t, !settings_page_shown() && !atlas_page.tab_scope_filter.active, "no Settings, no filter")
	testing.expect_value(t, toast.text, LOST_NOTE)
	testing.expect(t, toast.err, "the error toast stays")

	// no pick: after the filter, a normal open follows the focused project again (never sticky)
	sp_inst_set_project("")
	atlas_open_applied_to_tab()
	core.inbox_drain()
	testing.expect(t, atlas_page.tab_scope_filter.active && sp_inst_effective_project() == atlas_page.tab_scope_filter.project_root, "filtered: the tab's project")
	settings_page_close()
	core.inbox_drain()
	other := core.Project{id = core.new_id(), group = .Projects, cwd = "/tmp/pr6-other", label = "pr6-other"}
	append(&state.projects, other)
	os2 := core.Open_Session{id = core.new_id(), project_id = other.id, cwd = "/tmp/pr6-other", title = "Other"}
	append(&os2.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running, agent = .Idle})
	os2.active_tab = os2.tabs[0].id
	append(&state.open_sessions, os2)
	state.current_session = os2.id
	settings_page_open(.Instructions)
	core.inbox_drain()
	testing.expect(t, settings_page_shown() && !atlas_page.tab_scope_filter.active, "a normal open")
	testing.expect_value(t, sp_inst_propose.selected_project, "")
	testing.expect_value(t, sp_inst_effective_project(), core.scope_canonical_project("/tmp/pr6-other"))
}

// PR 6 review: Memory's Search mode never lets the keyboard rewrite an entry through the Edit box it
// hides. Switching to Search moves the keyboard to the search box; and a focused Edit box the last
// layout did not draw loses the focus: its text and Enter go nowhere (ui.odin hidden_field_drops).
@(test)
pr6_memory_search_mode_keyboard_never_reaches_hidden_edit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: P6_Harness
	if !testing.expect(t, p6_begin(&h), "socketpair") do return
	defer p6_end(&h)
	saved_state := state^
	defer {
		atlas_page.focus_input = .None
		state^ = saved_state
	}
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	hs := core.Open_Session{id = 61, home = true, cwd = "/tmp"}
	append(&hs.tabs, core.Tab{id = 611, title = "Chat", kind = core.Pi_Tab{}, pinned = true, status = .Running})
	append(&hs.tabs, core.Tab{id = 612, title = "Memory", kind = core.Atlas_View_Tab{view = .Memory}, pinned = true})
	hs.active_tab = 612
	core.session_panes_init(&hs)
	append(&state.open_sessions, hs)
	state.home, state.current_session, state.home_open = 61, 61, true

	edit_open :: proc() {
		atlas_page.mem_edit_open = true
		atlas_load_str_set(&atlas_page.mem_edit_id, "mem_a1")
		atlas_page.mem_edit_version = 3
		tf_set(&atlas_page.mem_edit_text, "Prefer small PRs")
	}
	send :: proc(ev: sapp.Event) {e := ev; _ = widget_event(&e)}

	// 1. Browse with the Edit box focused, then the Search pill: the keyboard is the search box's
	atlas_page.mem_mode = .Browse
	edit_open()
	state.focus_widget = "atlas_input"
	atlas_page.focus_input = .Mem_Edit_Text
	atlas_page_click({what = .Mem_Mode_Search})
	testing.expect(t, atlas_page.mem_mode == .Search && atlas_page.focus_input == .Mem_Search, "Search takes the keyboard")

	// 2. the guard: Search shows, the hidden Edit box has the keyboard (however it got it)
	state.focus_widget = "atlas_input"
	atlas_page.focus_input = .Mem_Edit_Text
	_ = ui_layout(1280, 800)
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_mem_edit_text_b")).found, "the Edit box is not drawn in Search")
	send({type = .CHAR, char_code = 'q'})
	testing.expect(t, atlas_page.focus_input == .None, "the hidden box lost the keyboard")
	atlas_page.focus_input = .Mem_Edit_Text // and again, Enter alone
	send({type = .KEY_DOWN, key_code = .ENTER})
	testing.expect_value(t, tf_text(&atlas_page.mem_edit_text), "Prefer small PRs")
	testing.expect(t, !atlas_op_in_flight(.Memory_Write_Update), "Enter rewrote nothing")
	atlas_memory_edit_close()
}

// PR 6 review: a moved Atlas view's card button goes where that view lives now: Extensions & Mods to
// Settings › Extensions & Mods, Jobs to the left sidebar's Jobs tab, Skills & Rules to Settings ›
// Subagents (clicked where the button is drawn).
@(test)
pr6_atlas_legacy_redirect_cards_go_where_the_view_lives :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	saved_state := state^
	defer {
		settings_page_off()
		ui_hover = nil
		state^ = saved_state
	}
	for view in ([3]core.Atlas_View{.Mods, .Jobs, .Skills_Rules}) {
		settings_page_off()
		core.inbox_drain()
		state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, left_tab = .Sessions}}
		hs := core.Open_Session{id = 71, home = true, cwd = "/tmp"}
		append(&hs.tabs, core.Tab{id = 711, title = "Chat", kind = core.Pi_Tab{}, pinned = true, status = .Running})
		append(&hs.tabs, core.Tab{id = 712, title = "Moved", kind = core.Atlas_View_Tab{view = view}, pinned = true})
		hs.active_tab = 712
		core.session_panes_init(&hs)
		append(&state.open_sessions, hs)
		state.home, state.current_session, state.home_open = 71, 71, true
		for _ in 0 ..< 2 do _ = ui_layout(1280, 800)
		btn := clay.GetElementData(clay.ID("atlas_legacy_go", u32(view)))
		if !testing.expectf(t, btn.found, "%v: the card's button", view) do continue
		b := btn.boundingBox
		h, ok := chrome_hit({b.x + b.width / 2, b.y + b.height / 2}).(Hit_Atlas)
		if !testing.expectf(t, ok, "%v: the button is an Atlas hit", view) do continue
		atlas_page_click(h)
		core.inbox_drain()
		switch view {
		case .Mods:         testing.expect(t, settings_page_shown() && spage.section == .Mods, "Extensions & Mods: Settings › Extensions & Mods")
		case .Jobs:         testing.expect(t, !settings_page_shown() && state.layout.left_tab == .Jobs, "Jobs: the left sidebar's Jobs tab")
		case .Skills_Rules: testing.expect(t, settings_page_shown() && spage.section == .Subagents, "Skills & Rules: Settings › Subagents")
		case .Inbox, .Memory, .Insights, .History_Safety:
		}
	}
}

// PR 6 review: Esc in an Atlas view closes a Bulk Undo confirmation, as its Cancel does, but never
// while that undo runs (its reply closes it).
@(test)
pr6_atlas_esc_keeps_busy_bulk_undo_confirmation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: P6_Harness
	if !testing.expect(t, p6_begin(&h), "socketpair") do return
	defer p6_end(&h)
	saved_state := state^
	defer {
		atlas_drawer_clear()
		state^ = saved_state
	}
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	hs := core.Open_Session{id = 81, home = true, cwd = "/tmp"}
	append(&hs.tabs, core.Tab{id = 811, title = "Chat", kind = core.Pi_Tab{}, pinned = true, status = .Running})
	append(&hs.tabs, core.Tab{id = 812, title = "Activity", kind = core.Atlas_View_Tab{view = .History_Safety}, pinned = true})
	hs.active_tab = 812
	core.session_panes_init(&hs)
	append(&state.open_sessions, hs)
	state.home, state.current_session, state.home_open = 81, 81, true
	esc :: proc() {e := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}; _ = atlas_page_event(&e)}
	bulk_open :: proc() -> bool {_, open := atlas_page.drawer.(Atlas_Drawer_Ledger_Bulk_Undo); return open}

	// Bulk Undo: its question says what it undoes; Esc closes it when idle; not while the undo runs
	atlas_drawer_set(Atlas_Drawer_Ledger_Bulk_Undo{window_label = "Last 1h", since_ts = 1})
	if testing.expect(t, audit_ui(), "fonts") {
		shown := p6_texts(ui_layout(1280, 800))
		testing.expect(t, strings.contains(shown, "Undo every tracked change since") && strings.contains(shown, "your own edits") && strings.contains(shown, "redone"), shown)
	}
	esc()
	testing.expect(t, !bulk_open(), "Esc closes an idle Bulk Undo confirmation")
	atlas_drawer_set(Atlas_Drawer_Ledger_Bulk_Undo{window_label = "Last 1h", since_ts = 1})
	_ = atlas_history_click({what = .Ledger_Bulk_Undo_Confirm})
	id, _ := p6_cmd(&h, "ledger_undo")
	esc()
	testing.expect(t, bulk_open(), "Esc keeps it while the undo runs")
	p6_reply(&h, id, `"ok":true,"data":{"undone":1}`)
	testing.expect(t, !bulk_open(), "the reply closes it")
}

// Opening or refreshing Insights never runs the curator report (core: a recorded run, on the
// core's command thread): it reads problems, rules and the overview's
// cached routing summary. Run Curator Report runs it once, and its reply fills the routing table.
@(test)
pr6_insights_open_never_runs_curator_report :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: P6_Harness
	if !testing.expect(t, p6_begin(&h), "socketpair") do return
	defer p6_end(&h)

	atlas_refresh_tab(.Insights, force = true) // opening the tab
	testing.expect(t, p6_none(&h, "curator_report"), "opening Insights runs no curator report")
	atlas_insights_click({what = .Prob_Refresh}) // its Refresh
	testing.expect(t, p6_none(&h, "curator_report"), "Refresh runs no curator report")

	atlas_page_click({what = .Curator_Run})
	id, q := p6_cmd(&h, "curator_report")
	if !testing.expect(t, id != "", "Run Curator Report runs it") do return
	testing.expect(t, !strings.contains(q, `"apply_archival":true`), q)
	p6_reply(&h, id, `"ok":true,"data":{"routing":{"window_days":30,"min_sessions":5,"qualifying_cells":2,"recommendations":[{"project":"/p/api","best_harness":"claude","best_model":"sonnet","summary":"claude/sonnet retries less on api"}]},"skills_summary":{"stale_candidates":1}}`)
	testing.expect(t, p6_none(&h, "curator_report"), "its reply is the table: no second run")
	testing.expect(t, atlas_page.res[.Curator].loaded && len(atlas_page.curator.routing.recommendations) == 1, "the routing table is the report's")
}

// Before a report this run, Insights shows the overview's cached routing summary, or a prompt.
@(test)
pr6_insights_routing_shows_overview_summary_before_a_report :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	defer atlas_page_cleanup()
	render :: proc() -> string {
		clay.SetLayoutDimensions({1280, 2400})
		clay.BeginLayout()
		if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(1280), clay.SizingFixed(2400)}, layoutDirection = .TopToBottom}}) {
			atlas_tab_insights(900)
		}
		return p6_texts(clay.EndLayout(0))
	}
	// the overview not loaded yet, or failed: no summary line (its own error shows elsewhere)
	SUMMARY_NONE :: "No project, harness or model routing recommendations from recent sessions."
	PROMPT :: "Run Curator Report (below) for the full table, including subagent roles."
	pending := render()
	testing.expect(t, !strings.contains(pending, SUMMARY_NONE) && !strings.contains(pending, "routing recommendation"), pending)
	testing.expect(t, strings.contains(pending, PROMPT), pending)
	atlas_page.res[.Overview].loaded = true
	atlas_load_set_err(&atlas_page.res[.Overview].load, "could not load Atlas overview")
	failed := render()
	testing.expect(t, !strings.contains(failed, SUMMARY_NONE), "no summary after a failed overview")
	atlas_load_set_err(&atlas_page.res[.Overview].load, "")
	// loaded: the summary from recent sessions (never "the last curator report")
	none := render()
	testing.expect(t, strings.contains(none, SUMMARY_NONE), none)
	testing.expect(t, strings.contains(none, PROMPT), none)
	testing.expect(t, !strings.contains(none, "last curator report"), none)
	testing.expect(t, !strings.contains(none, "Not enough session data yet"), "no claim about session data before a report")
	atlas_page.overview.routing_recommendations_count = 2
	atlas_page.overview.routing_top_recommendation = "claude/sonnet retries less on api"
	some := render()
	testing.expect(t, strings.contains(some, "2 routing recommendations from recent sessions: claude/sonnet retries less on api"), some)
	atlas_page.overview.routing_recommendations_count = 1
	atlas_page.overview.routing_top_recommendation = ""
	one := render()
	testing.expect(t, strings.contains(one, "1 routing recommendation from recent sessions") && !strings.contains(one, "recommendations from"), one)
	atlas_page.overview.routing_top_recommendation = ""
}

// The change log says "No recorded changes yet." only for a list that loaded and is empty: not after
// a failed load (its error shows) and not while a new filter's list is on its way.
@(test)
pr6_activity_change_log_empty_text_only_for_a_loaded_empty_list :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: P6_Harness
	if !testing.expect(t, p6_begin(&h), "socketpair") do return
	defer p6_end(&h)
	if !testing.expect(t, audit_ui(), "fonts") do return
	render :: proc() -> string {
		clay.SetLayoutDimensions({1280, 2400})
		clay.BeginLayout()
		if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(1280), clay.SizingFixed(2400)}, layoutDirection = .TopToBottom}}) {
			atlas_tab_history_safety(900)
		}
		return p6_texts(clay.EndLayout(0))
	}
	EMPTY :: "No recorded changes yet."
	atlas_res_refresh(.Ledger, force = true)
	id, _ := p6_cmd(&h, "ledger_list")
	p6_reply(&h, id, `"ok":true,"data":{"changes":[]}`)
	testing.expect(t, strings.contains(render(), EMPTY), "a loaded empty list says so")

	// a chip: while its list is on its way, no empty text
	mem_i := -1
	for k, i in ATLAS_LEDGER_KINDS do if k.val == "memory" do mem_i = i
	_ = atlas_history_click({what = .Ledger_Kind_Filter, idx = mem_i})
	id, _ = p6_cmd(&h, "ledger_list")
	testing.expect(t, !strings.contains(render(), EMPTY), "no empty text while the new filter's list is pending")
	// it fails: the error, no empty text
	p6_reply(&h, id, `"ok":false,"error":"could not read the change log"`)
	failed := render()
	testing.expect(t, strings.contains(failed, "could not read the change log"), failed)
	testing.expect(t, !strings.contains(failed, EMPTY), "no empty text after a failed load")
	// it loads empty: the empty text again
	atlas_res_refresh(.Ledger, force = true)
	id, _ = p6_cmd(&h, "ledger_list")
	p6_reply(&h, id, `"ok":true,"data":{"changes":[]}`)
	testing.expect(t, strings.contains(render(), EMPTY), "a loaded empty list says so again")
}

// Queue Pruning Proposals (rule_prune) says what its reply did: how many removal proposals it
// queued, or how many candidates there were with none new to queue, or none.
@(test)
pr6_insights_queue_pruning_proposals_reports_the_reply :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: P6_Harness
	if !testing.expect(t, p6_begin(&h), "socketpair") do return
	defer p6_end(&h)
	if testing.expect(t, audit_ui(), "fonts") {
		clay.SetLayoutDimensions({1280, 2400})
		clay.BeginLayout()
		if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(1280), clay.SizingFixed(2400)}, layoutDirection = .TopToBottom}}) {
			atlas_tab_insights(900)
		}
		shown := p6_texts(clay.EndLayout(0))
		testing.expect(t, strings.contains(shown, "Queue Pruning Proposals (90d)") && !strings.contains(shown, "Check Pruning"), shown)
	}
	CAND :: `{{"rule_id":"r%d","rel_key":"AGENTS.md","target_friction":"","reason":"uncited","days_uncited":120,"days_since_applied":120,"baseline_rate":0.1,"current_rate":0.1}}`
	cases := [?]struct{ made, cands: int, want: string }{
		{2, 3, "Queued 2 rule removal proposals for approval"},
		{1, 1, "Queued 1 rule removal proposal for approval"},
		{0, 2, "2 pruning candidates; none new to queue"},
		{0, 1, "1 pruning candidate; none new to queue"},
		{0, 0, "No pruning candidates"},
	}
	for c in cases {
		b := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&b, `"ok":true,"data":{{"min_age_days":90,"proposals_created":%d,"candidates":[`, c.made)
		for i in 0 ..< c.cands {
			if i > 0 do strings.write_byte(&b, ',')
			fmt.sbprintf(&b, CAND, i)
		}
		strings.write_string(&b, "]}")
		toast_clear()
		_ = atlas_skills_click({what = .Rule_Prune})
		id, q := p6_cmd(&h, "rule_prune")
		if !testing.expectf(t, id != "", "%v: sent", c) do continue
		testing.expect(t, strings.contains(q, `"min_age_days":90`), q)
		p6_reply(&h, id, strings.to_string(b))
		testing.expect_value(t, toast.text, c.want)
	}
}
