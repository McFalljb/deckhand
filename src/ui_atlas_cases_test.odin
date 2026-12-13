package main

// Harness v3 PR 7b: Atlas › Insights & Problems › Cases against a fake separate core (a socketpair):
// the rows and their order as the core gives them, every status's section, no Mute on tier 1,
// Muted (N) and Unmute (also from the keyboard), Investigate queued then finished, the issue
// draft (copy only), Open Fix Session (full text, project picker, unverified source, preview
// again, still opening, the reply's tab focused and nothing submitted), the curator inventory,
// the Auto-investigate switch, and the layout at the smallest window and wide.

import "base:runtime"
import "core:fmt"
import "core:os"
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
CT_Harness :: struct {
	fds:          [2]posix.FD,
	sock_win:     cw.Sock_Transport,
	sock_core:    cw.Sock_Transport,
	saved_client: Client,
	saved_toast:  type_of(toast),
}

@(private = "file")
ct_begin :: proc(h: ^CT_Harness) -> bool {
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
	atlas_cases_cleanup()
	return true
}

@(private = "file")
ct_end :: proc(h: ^CT_Harness) {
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
	for k in client.pending do delete(k, heap)
	delete(client.pending)
	for _, v in client.tab_facts_sent do delete(v, heap)
	delete(client.tab_facts_sent)
	delete(client.facts_sent, heap)
	delete(client.focus_wait, heap)
	client = h.saved_client
	toast = h.saved_toast
}

// The next command of type want the window sent (its id and JSON; "" when none came).
@(private = "file")
ct_cmd :: proc(h: ^CT_Harness, want: string) -> (id, payload: string) {
	needle := fmt.tprintf(`"type":"%s"`, want)
	for _ in 0 ..< 1000 {
		cw.sock_wait(&h.sock_core, 50)
		f, err := cw.sock_recv(&h.sock_core, context.temp_allocator)
		if err != .None do break
		text := string(f.payload)
		if !strings.contains(text, needle) do continue
		if i := strings.index(text, `"id":"`); i >= 0 {
			rest := text[i + 6:]
			if e := strings.index_byte(rest, '"'); e >= 0 do return strings.clone(rest[:e], context.temp_allocator), strings.clone(text, context.temp_allocator) // "": a ui command (its outcome is state)
		}
	}
	return "", ""
}

// Every command the window sent since (drains them).
@(private = "file")
ct_sent :: proc(h: ^CT_Harness) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for _ in 0 ..< 8 {
		cw.sock_wait(&h.sock_core, 20)
		f, err := cw.sock_recv(&h.sock_core, context.temp_allocator)
		if err != .None do break
		append(&out, strings.clone(string(f.payload), context.temp_allocator))
	}
	return out[:]
}

@(private = "file")
ct_none :: proc(h: ^CT_Harness, want: string) -> bool {
	needle := fmt.tprintf(`"type":"%s"`, want)
	for s in ct_sent(h) do if strings.contains(s, needle) do return false
	return true
}

@(private = "file")
ct_send :: proc(h: ^CT_Harness, payload: string) {
	_ = cw.sock_send(&h.sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload)
	_, _ = cw.sock_flush(&h.sock_core)
	client_io(50)
	_ = atlas_page_tick()
}

// Replies to id with result (a JSON object's members: `"ok":true,"data":{…}`).
@(private = "file")
ct_reply :: proc(h: ^CT_Harness, id, result: string, request_id: u64 = 0) {
	rid := request_id != 0 ? fmt.tprintf(`,"request_id":%d`, request_id) : ""
	ct_send(h, fmt.tprintf(`{{"type":"result","id":"%s"%s,"result":{{%s}}}}`, id, rid, result))
}

@(private = "file")
ct_texts :: proc(cmds_in: clay.ClayArray(clay.RenderCommand)) -> string {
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

// An Atlas pane at width w (by default, Insights tall enough for everything), its text.
@(private = "file")
ct_render :: proc(w: f32 = 1100, hgt: f32 = 6000, view: core.Atlas_View = .Insights) -> string {
	ui_hit_reset()
	clay.SetLayoutDimensions({w, hgt})
	clay.BeginLayout()
	if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(hgt)}, layoutDirection = .TopToBottom}}) {
		atlas_view_pane_layout(view, w)
	}
	return ct_texts(clay.EndLayout(0))
}

@(private = "file")
ct_key :: proc(k: sapp.Keycode, shift := false) -> bool {
	e := sapp.Event{type = .KEY_DOWN, key_code = k, modifiers = shift ? sapp.MODIFIER_SHIFT : 0}
	return atlas_cases_key(&e)
}

// Tabs until the focus is on hit (false: it never got there).
@(private = "file")
ct_tab_to :: proc(hit: Hit_Atlas) -> bool {
	for _ in 0 ..< 64 {
		_ = ct_key(.TAB)
		if atlas_cases.kbd.has && atlas_cases.kbd.focus == hit do return true
	}
	return false
}

@(private = "file")
ct_found :: proc(name: string, i: int) -> bool {
	return clay.GetElementData(clay.ID(name, u32(i))).found
}

@(private = "file")
ct_case :: proc(id, status: string, tier := 2, kind := "papercut") -> core.Atlas_Wire_Case {
	return {case_id = id, status = status, severity_tier = tier, source_kind = kind, title = fmt.tprintf("title of %s", id)}
}

@(test)
cases_rows_order_and_every_status_section :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	defer atlas_page_cleanup()

	// every status the core writes (atlas_case_valid_status) has one section; an unknown one stays open
	Want :: struct {
		status: string,
		sec:    Atlas_Case_Section,
	}
	want := []Want{
		{"observed", .Main}, {"investigating", .Main}, {"change_ready", .Main}, {"applied", .Main},
		{"no_effect", .Main}, {"regressed", .Main}, {"inconclusive", .Main},
		{"verified", .Closed}, {"resolved", .Closed}, {"unverifiable", .Closed}, {"a_new_status", .Main},
	}
	for x in want {
		st, sec := x.status, x.sec
		testing.expectf(t, atlas_case_section(ct_case("c", st)) == sec, "%s: %v", st, sec)
		m := ct_case("c", st)
		m.muted = true
		closed := st == "verified" || st == "resolved" || st == "unverifiable"
		testing.expectf(t, atlas_case_section(m) == (closed ? .Closed : .Muted), "muted %s", st)
	}

	cases := make([]core.Atlas_Wire_Case, 6, context.temp_allocator)
	refs := []string{"sess_8879d3a3aaaa0000#14", "sess_941f68ebbbbb0000#6"}
	cases[0] = {case_id = "case_mcp_000000000001", source_kind = "tool_problem", severity_tier = 1, status = "observed", title = "MCP server fails to launch", target_kind = "mcp", target_name = "blender", friction_minutes = 52, distinct_root_sessions = 3, distinct_projects = 1, counter_query = "detector=recurring_failure;key=mcp:blender", baseline_hits = 12, baseline_uses = 18, evidence_refs = refs}
	cases[1] = {case_id = "case_cut_000000000002", source_kind = "papercut", severity_tier = 2, status = "applied", title = "Adopted custom subagents disappear", target_kind = "deckhand", target_name = "pi-subagents", friction_minutes = 38, distinct_root_sessions = 2, distinct_projects = 2, cause = "agents.ts only loads the 4 built-in roles", last_finding_summary = "the loader skips custom roles", last_confidence = "high", core_stamped = true}
	cases[2] = {case_id = "case_cor_000000000003", source_kind = "recurring_correction", severity_tier = 2, status = "observed", title = "Keeps using npm instead of pnpm", friction_minutes = 9, distinct_root_sessions = 1}
	cases[3] = {case_id = "case_mut_000000000004", source_kind = "papercut", severity_tier = 3, status = "observed", title = "A muted slow step", muted = true, mute_expires_ts = time.now()._nsec / 1_000_000_000 + 12 * 86400 - 60}
	cases[4] = {case_id = "case_ver_000000000005", source_kind = "skill_friction", severity_tier = 2, status = "verified", title = "Skill recovery errors", verified_summary = "7 → 1 in 14 runs"}
	cases[5] = {case_id = "case_res_000000000006", source_kind = "hygiene", severity_tier = 4, status = "resolved", title = "Old note", auto_retired_ts = 1}
	atlas_cases.list.cases = cases
	ver := make([]core.Atlas_Wire_Verifying, 1, context.temp_allocator)
	ver[0] = {case_id = "case_cut_000000000002", days_left = 6}
	atlas_cases.list.verifying = ver
	atlas_page.res[.Cases].loaded = true

	shown := ct_render()
	WANT :: []string{
		"Harness / MCP breakage", "Recurring friction", "Detector", "Papercut", "Correction",
		"52 min across 3 sessions", "38 min across 2 sessions (2 repos)", "9 min across 1 session",
		"Watching: detector=recurring_failure;key=mcp:blender (baseline: 12 in 18 runs)", "Evidence:", "sess_8879d3a3#14", // the shared chips' short label (atlas_evidence_label)
		"Cause: agents.ts only loads the 4 built-in roles", "Last finding (high confidence): the loader skips custom roles",
		"Verifying (6d left)", "Muted (1)", "Closed (2)",
	}
	for s in WANT do testing.expectf(t, strings.contains(shown, s), "shows %q", s)
	testing.expect(t, !strings.contains(shown, "A muted slow step") && !strings.contains(shown, "Skill recovery errors"), "Muted and Closed start folded")
	// the core's order, as given
	y := [3]f32{}
	for i in 0 ..< 3 {
		d := clay.GetElementData(clay.ID("atlas_case_card", u32(i)))
		testing.expectf(t, d.found, "row %d", i)
		y[i] = d.boundingBox.y
	}
	testing.expect(t, y[0] < y[1] && y[1] < y[2], "rows in the core's order")
	testing.expect(t, !ct_found("atlas_case_card", 3) && !ct_found("atlas_case_closed", 4), "folded rows not drawn")

	atlas_cases_click({what = .Case_Muted_Toggle})
	atlas_cases_click({what = .Case_Closed_Toggle})
	shown = ct_render()
	for s in ([]string{"A muted slow step", "Muted for 12 more days", "Lifts by itself if its rate doubles", "Unmute", "Verified", "7 → 1 in 14 runs", "Auto-retired", "Old note"}) do testing.expectf(t, strings.contains(shown, s), "unfolded: %q", s)
	testing.expect(t, ct_found("atlas_case_closed", 4) && !ct_found("atlas_case_mute", 4) && !ct_found("atlas_case_inv", 4), "a closed row has no actions")
	testing.expect(t, ct_found("atlas_case_unmute", 3) && !ct_found("atlas_case_mute", 3) && !ct_found("atlas_case_inv", 3), "a muted row: Unmute only")

	// curator inventory: the list's counts beside Routing Telemetry
	testing.expect(t, strings.contains(shown, "Not counted yet"), "before the first sweep")
	atlas_cases.list.curator_inventory = {skills = 14, agent_skills = 3, papercuts = 5, ts = time.now()._nsec / 1_000_000_000 - 2 * 86400}
	shown = ct_render()
	for s in ([]string{"Curator Inventory", "Skills", "14", "Made by agents", "Papercuts", "Counted 2d ago by the weekly sweep", "Model & Role Routing Telemetry", "Run Curator Report"}) do testing.expectf(t, strings.contains(shown, s), "inventory: %q", s)
	inv, rt := clay.GetElementData(clay.ID("atlas_curator_inv")), clay.GetElementData(clay.ID("atlas_routing_card"))
	testing.expect(t, inv.found && rt.found && inv.boundingBox.x >= rt.boundingBox.x + rt.boundingBox.width && abs(inv.boundingBox.y - rt.boundingBox.y) < 1, "beside it when wide")
	_ = ct_render(px(CENTRE_MIN))
	inv, rt = clay.GetElementData(clay.ID("atlas_curator_inv")), clay.GetElementData(clay.ID("atlas_routing_card"))
	testing.expect(t, inv.found && rt.found && inv.boundingBox.y >= rt.boundingBox.y + rt.boundingBox.height, "under it when narrow")
	// A saved patch has a change number, separate from the verification status.
	cases[1].source_kind, cases[1].applied_change_id = "skill_friction", 42
	shown = ct_render(460)
	testing.expect(t, strings.contains(shown, "Last recorded change: #42") && strings.contains(shown, "Verifying (6d left)"), "receipt on the applied Case")
	// before the list loads, the overview's
	atlas_page.res[.Cases].loaded = false
	atlas_page.overview.curator_inventory = {skills = 2, ts = 1}
	testing.expect(t, strings.contains(ct_render(), "Made by agents"), "the overview's inventory")
	atlas_cases = {}
	atlas_page.overview = {}
}

@(test)
cases_mute_never_on_tier_1_and_unmute_from_the_keyboard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)

	cases := make([]core.Atlas_Wire_Case, 3, context.temp_allocator)
	cases[0] = ct_case("case_brk_000000000001", "observed", tier = 1, kind = "tool_problem")
	cases[1] = ct_case("case_cut_000000000002", "observed")
	cases[2] = ct_case("case_mut_000000000003", "observed")
	cases[2].muted = true
	cases[2].mute_reason = "too noisy this week"
	cases[2].mute_expires_ts = time.now()._nsec / 1_000_000_000 + 3 * 86400
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true

	_ = ct_render()
	testing.expect(t, !ct_found("atlas_case_mute", 0), "no Mute 30d on a tier-1 Case")
	testing.expect(t, ct_found("atlas_case_mute", 1), "Mute 30d on a tier-2 Case")
	atlas_cases_click({what = .Case_Mute, idx = 0})
	testing.expect(t, ct_none(&h, "atlas_case_mute"), "never sent for tier 1")

	toast_clear()
	atlas_cases_click({what = .Case_Mute, idx = 1})
	id, q := ct_cmd(&h, "atlas_case_mute")
	testing.expect(t, strings.contains(q, `"case_id":"case_cut_000000000002"`) && strings.contains(q, `"days":30`), q)
	testing.expect_value(t, toast.text, "") // nothing before the reply
	ct_reply(&h, id, fmt.tprintf(`"ok":true,"data":{{"muted":true,"case_id":"case_cut_000000000002","rejection_id":"rej_1","expires_ts":%d,"baseline_rate_at_suppress":0.1}}`, time.now()._nsec / 1_000_000_000 + 30 * 86400))
	testing.expect(t, strings.contains(toast.text, "Muted until"), toast.text)
	lid, _ := ct_cmd(&h, "atlas_cases_list")
	testing.expect(t, lid != "", "the list again")

	// Muted (1): Tab to it, Enter opens it; Tab to Unmute, Enter sends atlas_case_unmute
	_ = ct_render()
	testing.expect(t, ct_tab_to({what = .Case_Muted_Toggle}), "Tab reaches Muted (1)")
	testing.expect(t, ct_key(.ENTER), "Enter presses it")
	testing.expect(t, atlas_cases.show_muted, "opened")
	shown := ct_render()
	for s in ([]string{"Muted for 3 more days", "Reason: too noisy this week", "Lifts by itself if its rate doubles"}) do testing.expectf(t, strings.contains(shown, s), "%q", s)
	testing.expect(t, ct_tab_to({what = .Case_Unmute, idx = 2}), "Tab reaches Unmute")
	_ = ct_key(.SPACE)
	id, q = ct_cmd(&h, "atlas_case_unmute")
	testing.expect(t, strings.contains(q, `"case_id":"case_mut_000000000003"`), q)
	ct_reply(&h, id, `"ok":true,"data":{"unmuted":true,"case_id":"case_mut_000000000003"}`)
	testing.expect(t, strings.contains(toast.text, "Unmuted"), toast.text)
	atlas_cases = {}
}

@(test)
cases_investigate_queued_then_finished :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)

	cases := make([]core.Atlas_Wire_Case, 2, context.temp_allocator)
	cases[0] = ct_case("case_cut_000000000001", "observed")
	cases[1] = ct_case("case_hyg_000000000002", "observed", tier = 4, kind = "hygiene")
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	_ = ct_render()
	testing.expect(t, ct_found("atlas_case_inv", 0) && !ct_found("atlas_case_inv", 1), "no Investigate for a hygiene Case")

	toast_clear()
	atlas_cases_click({what = .Case_Investigate, idx = 0})
	id, q := ct_cmd(&h, "atlas_investigate")
	testing.expect(t, strings.contains(q, `"case_id":"case_cut_000000000001"`), q)
	testing.expect(t, strings.contains(ct_render(), "Investigating…"), "busy at once")
	atlas_cases_click({what = .Case_Investigate, idx = 0})
	testing.expect(t, ct_none(&h, "atlas_investigate"), "not asked twice")

	// queued (never busy): its position
	ct_reply(&h, id, `"ok":true,"pending":true,"data":{"problem_id":"","case_id":"case_cut_000000000001","queued":true,"position":2,"busy":false}`, request_id = 77)
	e := atlas_cases.invs[0]
	testing.expect(t, e.phase == .Queued && e.request_id == 77 && e.position == 2, "queued, position 2")
	testing.expect(t, strings.contains(ct_render(), "Queued for investigation (position 2)"), "its position")
	testing.expect_value(t, toast.text, "")

	// the finished event: the finding
	ct_send(&h, `{"type":"finished","request_id":77,"result":{"ok":true,"data":{"finding":{"verdict":"real_problem","summary":"pi drops custom agents","cause":"the loader lists 4 roles","confidence":"high","evidence_refs":[{"session_id":"sess_8879d3a3aaaa0000","from_turn":14,"to_turn":14,"why":"x","verified":true},{"session_id":"sess_0000000000000bad","from_turn":2,"to_turn":3,"why":"y","verified":false}],"fix":{"kind":"fix_brief","target":"deckhand","op":"","trigger_kind":"","trigger_key":"","content":"load every role"}},"case_id":"case_cut_000000000001","problem_id":"","routing":{"outcome":"staged","kind":"fix_brief","proposal_id":"p1","note":""},"finding_json_path":"","finding_md_path":"/tmp/f.md","run_dir":"","input_tokens":1,"output_tokens":1,"tokens":2,"verified_citations":1,"total_citations":2}}}`)
	testing.expect(t, atlas_cases.invs[0].phase == .Done, "finished")
	shown := ct_render()
	for s in ([]string{"Real problem", "high confidence", "pi drops custom agents", "Cause: the loader lists 4 roles", "Verified evidence:", "sess_8879d3a3#14", "1 of 2 citations", "load every role", "Sent to Inbox for your approval (fix_brief).", "Open finding"}) do testing.expectf(t, strings.contains(shown, s), "finding: %q", s)
	testing.expect(t, !strings.contains(shown, "sess_00000000"), "an unverified citation is not shown as evidence")
	testing.expect(t, !ct_found("atlas_case_admit", 0), "ordinary Investigate never offers admission")
	testing.expect(t, strings.contains(toast.text, "Real problem"), toast.text)

	// a refused one says why
	atlas_cases_click({what = .Case_Investigate, idx = 0})
	id, _ = ct_cmd(&h, "atlas_investigate")
	ct_reply(&h, id, `"ok":false,"error":"Atlas learning is paused"`)
	testing.expect(t, atlas_cases.invs[0].phase == .Failed, "failed")
	testing.expect(t, strings.contains(ct_render(), "Investigation failed: Atlas learning is paused"), "its error")
	atlas_cases_cleanup()
}

@(test)
cases_issue_draft_is_copy_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	@(static) clip: string
	saved := win_os
	defer {
		win_os = saved
		delete(clip)
		clip = ""
	}
	win_os.set_clipboard = proc(s: string) {delete(clip); clip = strings.clone(s)}

	cases := make([]core.Atlas_Wire_Case, 2, context.temp_allocator)
	cases[0] = ct_case("case_cut_000000000001", "observed")
	cases[0].target_kind = "deckhand"
	cases[1] = ct_case("case_cut_000000000002", "observed")
	cases[1].target_kind = "tool"
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	_ = ct_render()
	testing.expect(t, ct_found("atlas_case_issue", 0) && !ct_found("atlas_case_issue", 1), "Draft Issue for deckhand targets only")
	atlas_cases_click({what = .Case_Issue_Draft, idx = 1})
	testing.expect(t, ct_none(&h, "atlas_case_issue_draft"), "not for another target")

	atlas_cases_click({what = .Case_Issue_Draft, idx = 0})
	id, q := ct_cmd(&h, "atlas_case_issue_draft")
	testing.expect(t, strings.contains(q, `"case_id":"case_cut_000000000001"`), q)
	ct_reply(&h, id, `"ok":true,"data":{"case_id":"case_cut_000000000001","title":"Custom subagents vanish","body":"## What happened\nThey vanish.","posted":false}`)
	shown := ct_render()
	for s in ([]string{"Draft issue", "Deckhand posts nothing", "Custom subagents vanish", "## What happened", "They vanish.", "Copy"}) do testing.expectf(t, strings.contains(shown, s), "draft: %q", s)
	atlas_page_click({what = .Case_Issue_Copy})
	testing.expect_value(t, clip, "Custom subagents vanish\n\n## What happened\nThey vanish.")
	testing.expect(t, strings.contains(toast.text, "Nothing was posted"), toast.text)
	testing.expect(t, strings.contains(ct_render(), "Copied"), "Copied after the clipboard took it")
	testing.expect_value(t, len(ct_sent(&h)), 0) // copying sends nothing anywhere
	atlas_page_click({what = .Case_Drawer_Close})
	testing.expect(t, atlas_page.drawer == nil, "closed")
	atlas_cases = {}
}

@(test)
cases_fix_session_preview_open_and_never_submitted :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)

	cases := make([]core.Atlas_Wire_Case, 6, context.temp_allocator)
	cases[0] = ct_case("case_cut_000000000001", "observed")
	cases[0].core_stamped = true
	cases[1] = ct_case("case_cut_000000000002", "observed")
	cases[1].unverified_source = true // an unstamped papercut, possibly hand-written
	cases[2] = ct_case("case_det_000000000003", "observed", kind = "tool_problem") // Deckhand's own telemetry:
	cases[3] = ct_case("case_cor_000000000004", "observed", kind = "recurring_correction") // not stamped, not
	cases[4] = ct_case("case_skf_000000000005", "observed", kind = "skill_friction") // unverified either
	cases[5] = ct_case("case_hyg_000000000006", "observed", tier = 4, kind = "hygiene")
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	shown := ct_render()
	testing.expect(t, ct_found("atlas_case_fix", 0), "Preview Fix Session for a core-stamped Case")
	for i in 1 ..< 6 do testing.expectf(t, !ct_found("atlas_case_fix", i), "no Preview Fix Session for case %d", i)
	testing.expect_value(t, strings.count(shown, "Unverified source"), 1) // the unstamped papercut's only
	for i in 2 ..< 5 do testing.expectf(t, ct_found("atlas_case_inv", i), "Investigate stays for case %d", i)
	for i in 1 ..< 6 {
		atlas_cases_click({what = .Case_Fix_Preview, idx = i})
		testing.expectf(t, ct_none(&h, "atlas_fix_session_preview"), "no preview for case %d", i)
	}

	// the preview: the full text and Fix in: the remembered project first
	PROMPT_LINES :: [4]string{"You are fixing Deckhand Case case_cut_000000000001.", "Verify the report yourself before changing anything.", "Read the Case with atlas_case_get first.", "The last line of the fixed template."}
	pb := strings.builder_make(context.temp_allocator)
	for l, i in PROMPT_LINES {
		if i > 0 do strings.write_string(&pb, `\n`)
		strings.write_string(&pb, l)
		if i == 1 do for _ in 0 ..< 30 do strings.write_string(&pb, `\nfiller line of the prompt`)
	}
	preview :: proc(h: ^CT_Harness, id, prompt, hash: string, project: u64) {
		ct_reply(h, id, fmt.tprintf(`"ok":true,"data":{{"case_id":"case_cut_000000000001","prompt":"%s","prompt_hash":"%s","submits":false,"core_stamped":true,"target_kind":"deckhand","target_name":"pi","project_id":%d,"suggested_project_id":5,"projects":[{{"project_id":5,"label":"deckhand","remembered":true}},{{"project_id":6,"label":"creature-town","remembered":false}}]}}`, prompt, hash, project))
	}
	atlas_cases_click({what = .Case_Fix_Preview, idx = 0})
	id, q := ct_cmd(&h, "atlas_fix_session_preview")
	testing.expect(t, strings.contains(q, `"case_id":"case_cut_000000000001"`) && !strings.contains(q, `"project_id":5`), q)
	testing.expect(t, strings.contains(ct_render(), "Building the text…"), "before the reply")
	preview(&h, id, strings.to_string(pb), "h1", 0)
	testing.expect_value(t, atlas_cases.fix.project_id, 5)
	shown = ct_render()
	for l in PROMPT_LINES do testing.expectf(t, strings.contains(shown, l), "the full text: %q", l)
	testing.expect(t, strings.count(shown, "filler line of the prompt") == 30, "every line of it")
	for s in ([]string{"Fix in: deckhand (remembered) ▾", "The text a new pi session's input is pre-filled with:", "Nothing is sent until you press Enter there.", "Open Fix Session", "Cancel"}) do testing.expectf(t, strings.contains(shown, s), "%q", s)

	// another project: previewed again with it
	atlas_page_click({what = .Case_Fix_Project_Pick})
	if testing.expect(t, picker_open() && picker.cb.on_pick != nil, "the project picker") {
		picker.cb.on_pick("6", false, {}, nil)
		picker_close()
	}
	id, q = ct_cmd(&h, "atlas_fix_session_preview")
	testing.expect(t, strings.contains(q, `"project_id":6`), q)
	preview(&h, id, "text for creature-town", "h2", 6)
	testing.expect(t, strings.contains(ct_render(), "Fix in: creature-town ▾"), "the picked project")

	// Open: its hash. A refusal (whatever its wording: the Case changed, one still opening...)
	// shows the core's reason and previews again, so the drawer holds the text Open would send
	atlas_page_click({what = .Case_Fix_Open})
	id, q = ct_cmd(&h, "atlas_fix_session_open")
	testing.expect(t, strings.contains(q, `"project_id":6`) && strings.contains(q, `"expected_prompt_hash":"h2"`), q)
	ct_reply(&h, id, `"ok":false,"error":"refusal number one"`)
	id, q = ct_cmd(&h, "atlas_fix_session_preview")
	testing.expect(t, strings.contains(q, `"project_id":6`), q)
	preview(&h, id, "the changed text", "h3", 6)
	shown = ct_render()
	testing.expect(t, strings.contains(shown, "refusal number one") && strings.contains(shown, "the changed text"), shown)
	atlas_page_click({what = .Case_Fix_Open})
	id, q = ct_cmd(&h, "atlas_fix_session_open")
	testing.expect(t, strings.contains(q, `"expected_prompt_hash":"h3"`), q)
	ct_reply(&h, id, `"ok":false,"error":"another refusal"`)
	id, _ = ct_cmd(&h, "atlas_fix_session_preview")
	preview(&h, id, "the changed text", "h3", 6)
	testing.expect(t, strings.contains(ct_render(), "another refusal"), "the second reason")

	// opened: the reply's tab is focused; nothing is submitted
	toast_clear()
	atlas_page_click({what = .Case_Fix_Open})
	id, _ = ct_cmd(&h, "atlas_fix_session_open")
	testing.expect_value(t, toast.text, "")
	ct_reply(&h, id, `"ok":true,"data":{"case_id":"case_cut_000000000001","project_id":6,"session":9,"tab_id":42,"pi_session_id":"u-1","prompt_hash":"h3","submits":false}`)
	sent := ct_sent(&h)
	focused := false
	for s in sent {
		if strings.contains(s, `"type":"focus_tab"`) && strings.contains(s, "42") do focused = true
		for bad in ([]string{"send", "prompt", "submit", "paste", "type_text", "input"}) {
			if strings.contains(s, fmt.tprintf(`"type":"%s`, bad)) || strings.contains(s, fmt.tprintf(`_%s"`, bad)) do testing.expectf(t, false, "nothing submitted: %s", s)
		}
	}
	testing.expect(t, focused, "the new tab is focused")
	testing.expect(t, atlas_page.drawer == nil, "the drawer closed")
	testing.expect(t, strings.contains(toast.text, "not sent"), toast.text)
	atlas_cases = {}
}

// A reloaded Cases list closes a Case's preview or draft only when that Case changed (updated_ts)
// or left the list; an unchanged one keeps it, with its note.
@(test)
cases_reload_closes_preview_and_draft :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	defer atlas_page_cleanup()
	list :: proc(ts: int) -> string {
		return fmt.tprintf(`"ok":true,"data":{{"count":1,"total":1,"muted_count":0,"cases":[{{"case_id":"case_cut_000000000001","status":"observed","severity_tier":2,"source_kind":"papercut","title":"t","target_kind":"deckhand","core_stamped":true,"updated_ts":%d}}]}}`, ts)
	}
	EMPTY :: `"ok":true,"data":{"count":0,"total":0,"muted_count":0,"cases":[]}`
	reload :: proc(h: ^CT_Harness, reply: string, undo := false) {
		if undo do atlas_ledger_undo_refresh()
		else do atlas_insights_click({what = .Prob_Refresh})
		id, _ := ct_cmd(h, "atlas_cases_list")
		ct_reply(h, id, reply)
	}
	cases := make([]core.Atlas_Wire_Case, 1, context.temp_allocator)
	cases[0] = ct_case("case_cut_000000000001", "observed")
	cases[0].target_kind, cases[0].core_stamped, cases[0].updated_ts = "deckhand", true, 100
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	_ = ct_render()

	atlas_cases_click({what = .Case_Issue_Draft, idx = 0})
	id, _ := ct_cmd(&h, "atlas_case_issue_draft")
	DRAFT :: `"ok":true,"data":{"case_id":"case_cut_000000000001","title":"T","body":"B","posted":false}`
	ct_reply(&h, id, DRAFT)
	_, is_draft := atlas_page.drawer.(Atlas_Drawer_Case_Issue)
	testing.expect(t, is_draft, "the draft")
	reload(&h, list(100), undo = true)
	_, is_draft = atlas_page.drawer.(Atlas_Drawer_Case_Issue)
	testing.expect(t, is_draft, "an unchanged Case keeps its draft")
	reload(&h, list(200), undo = true)
	testing.expect(t, atlas_page.drawer == nil, "a changed Case closes it")

	_ = ct_render()
	atlas_cases_click({what = .Case_Fix_Preview, idx = 0})
	id, _ = ct_cmd(&h, "atlas_fix_session_preview")
	ct_reply(&h, id, `"ok":true,"data":{"case_id":"case_cut_000000000001","prompt":"p","prompt_hash":"h1","submits":false,"project_id":5,"projects":[{"project_id":5,"label":"deckhand","remembered":true}]}`)
	testing.expect(t, atlas_fix_drawer_open() && atlas_cases.fix.has_preview, "the preview")
	atlas_fix_set_note("case_cut_000000000001", "Not opened: timed out. The text below is current.", err = true)
	reload(&h, `"ok":false,"error":"cases unavailable"`, undo = true)
	atlas_cases_click({what = .Case_Fix_Open})
	testing.expect(t, !atlas_op_in_flight(.Fix_Session_Open), "cannot open an unconfirmed preview")
	reload(&h, list(200))
	testing.expect_value(t, atlas_cases.fix.project_id, 5)
	testing.expect(t, atlas_fix_drawer_open() && atlas_cases.fix.has_preview, "an unchanged Case keeps its preview")
	testing.expect(t, strings.contains(atlas_cases.fix.note, "Not opened"), "and its note")
	reload(&h, EMPTY)
	testing.expect(t, atlas_page.drawer == nil, "a Case gone from the list closes it")

	// The draft was requested before invalidation, but may arrive either side of
	// recovery. Only an unchanged Case may keep or open it after a failed read.
	for draft_first in ([2]bool{true, false}) {
		for reply, i in ([3]string{list(100), list(200), EMPTY}) {
			reload(&h, list(100))
			atlas_cases_click({what = .Case_Issue_Draft, idx = 0})
			did, _ := ct_cmd(&h, "atlas_case_issue_draft")
			reload(&h, `"ok":false,"error":"cases unavailable"`, undo = true)
			if draft_first do ct_reply(&h, did, DRAFT)
			reload(&h, reply, undo = true)
			if !draft_first do ct_reply(&h, did, DRAFT)
			_, shown := atlas_page.drawer.(Atlas_Drawer_Case_Issue)
			testing.expectf(t, shown == (i == 0), "draft first=%v, Cases reply=%d", draft_first, i)
			atlas_drawer_clear()
		}
	}
	atlas_cases_cleanup()
}

// A Case's evidence chips are the Inbox's (ui_atlas_evidence.odin): a click reads the cited turns
// and the panel opens under that Case.
@(test)
cases_evidence_chip_opens_the_shared_panel :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	defer atlas_page_cleanup()
	refs := []string{"sess_8879d3a3aaaabbbb#14"}
	cases := make([]core.Atlas_Wire_Case, 2, context.temp_allocator)
	cases[0] = ct_case("case_a", "observed")
	cases[1] = ct_case("case_b", "observed")
	cases[1].evidence_refs = refs
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	atlas_evidence_frame_begin()
	text := ct_render()
	testing.expect(t, strings.contains(text, "Evidence:"), "the chips' label")
	testing.expect_value(t, len(atlas_ev.chips), 1)
	if len(atlas_ev.chips) != 1 do return
	testing.expect_value(t, atlas_ev.chips[0].owner, "case_b")

	atlas_page_click({what = .Evidence_Open, idx = 0})
	id, payload := ct_cmd(&h, "memory_read_session")
	testing.expect(t, id != "" && strings.contains(payload, `"session_id":"sess_8879d3a3aaaabbbb"`) && strings.contains(payload, `"from_turn":12`), payload)
	testing.expect_value(t, atlas_ev.owner, "case_b")
	ct_reply(&h, id, `"ok":true,"data":{"session_id":"sess_8879d3a3aaaabbbb","from_turn":12,"to_turn":16,"returned_from":14,"returned_to":14,"turn_count":30,"content":"[Turn 14]\nthe cited turn's text"}`)
	atlas_evidence_frame_begin()
	text = ct_render()
	testing.expect(t, strings.contains(text, "Evidence · sess_8879d3a3#14") && strings.contains(text, "the cited turn's text"), "the panel under the Case")
	testing.expect(t, clay.GetElementData(clay.ID("atlas_ev_panel")).found, "one panel")
	atlas_page_click({what = .Evidence_Close})
	testing.expect(t, !atlas_evidence_is_open(), "closed")
	atlas_cases_cleanup()
}

// Problem details that find no row say why: none at all, or not among the top 25.
@(test)
cases_problem_details_miss_says_why :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	defer atlas_page_cleanup()
	cases := make([]core.Atlas_Wire_Case, 1, context.temp_allocator)
	cases[0] = ct_case("case_det_000000000001", "observed", kind = "tool_problem")
	cases[0].counter_query = "detector=polling_loop;key=sleep 5"
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	_ = ct_render()
	atlas_insights_click({what = .Case_Details_Toggle, idx = 0})
	id, _ := ct_cmd(&h, "atlas_problems")
	ct_reply(&h, id, `"ok":true,"data":{"problems":[{"id":"prob_poll_000000000000","detector":"polling_loop","title":"another loop","count":3}]}`)
	shown := ct_render()
	testing.expect(t, strings.contains(shown, "No detector rows for this Case in the last 30 days.") && !strings.contains(shown, "top 25"), "fewer than 25 rows, none of them its: there is none")
	rows := strings.builder_make(context.temp_allocator)
	for k in 0 ..< ATLAS_PROB_LIMIT {
		if k > 0 do strings.write_byte(&rows, ',')
		fmt.sbprintf(&rows, `{{"id":"prob_poll_%012x","detector":"polling_loop","title":"loop %d","count":%d}}`, k + 1, k, 100 - k)
	}
	atlas_insights_click({what = .Prob_Refresh})
	for _ in 0 ..< 3 {
		qid, _ := ct_cmd(&h, "atlas_problems")
		if qid == "" do break
		ct_reply(&h, qid, fmt.tprintf(`"ok":true,"data":{{"problems":[%s]}}`, strings.to_string(rows)))
	}
	testing.expect(t, strings.contains(ct_render(), "Not in the top 25 detector rows for the last 30 days."), "25 rows, none of them its")
	atlas_insights_click({what = .Prob_Refresh})
	for _ in 0 ..< 3 {
		qid, _ := ct_cmd(&h, "atlas_problems")
		if qid == "" do break
		ct_reply(&h, qid, `"ok":true,"data":{"problems":[]}`)
	}
	testing.expect(t, strings.contains(ct_render(), "No detector rows for this Case in the last 30 days."), "no rows at all")
	atlas_cases_cleanup()
}

// The Watching line uses the core's three forms (its Inbox string and the web's).
@(test)
cases_watching_baseline_forms :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer atlas_page_cleanup()
	atlas_page_cleanup()
	cases := make([]core.Atlas_Wire_Case, 3, context.temp_allocator)
	cases[0] = ct_case("case_a", "observed")
	cases[0].counter_query, cases[0].baseline_hits, cases[0].baseline_uses = "bash:a", 3, 40
	cases[1] = ct_case("case_b", "observed")
	cases[1].counter_query, cases[1].baseline_hits, cases[1].distinct_root_sessions = "bash:b", 3, 2
	cases[2] = ct_case("case_c", "observed")
	cases[2].counter_query, cases[2].baseline_hits = "bash:c", 3
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	shown := ct_render()
	testing.expect(t, strings.contains(shown, "Watching: bash:a (baseline: 3 in 40 runs)"), "with uses")
	testing.expect(t, strings.contains(shown, "Watching: bash:b (baseline: 2 sessions)"), "with sessions")
	testing.expect(t, strings.contains(shown, "Watching: bash:c\n"), "bare")
	testing.expect(t, !strings.contains(shown, "(baseline: 3)"), "never a bare count")
	atlas_cases_cleanup()
}

// Enter re-checks what the focused button acts on: a list changed since the last layout presses
// nothing (the focus drops).
@(test)
cases_enter_after_list_change_presses_nothing :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	defer atlas_page_cleanup()
	first := make([]core.Atlas_Wire_Case, 2, context.temp_allocator)
	first[0], first[1] = ct_case("case_aaa_000000000001", "observed"), ct_case("case_bbb_000000000002", "observed")
	atlas_cases.list.cases = first
	atlas_page.res[.Cases].loaded = true
	_ = ct_render()
	testing.expect(t, ct_tab_to({what = .Case_Mute, idx = 0}), "Tab reaches A's Mute")
	swapped := make([]core.Atlas_Wire_Case, 2, context.temp_allocator)
	swapped[0], swapped[1] = first[1], first[0]
	atlas_cases.list.cases = swapped // the list changed after the layout, before Enter
	_ = ct_key(.ENTER)
	testing.expect(t, ct_none(&h, "atlas_case_mute"), "nothing muted")
	testing.expect(t, !atlas_cases.kbd.has, "the focus dropped")
	atlas_cases_cleanup()
}

@(private = "file")
ct_home_begin :: proc() -> core.State {
	saved := state^
	state^ = {}
	hs := core.Open_Session{id = 81, home = true, active_tab = 812}
	append(&hs.tabs, core.Tab{id = 811, kind = core.Atlas_View_Tab{view = .Inbox}, pinned = true})
	append(&hs.tabs, core.Tab{id = 812, kind = core.Atlas_View_Tab{view = .Insights}, pinned = true})
	core.session_panes_init(&hs)
	append(&state.open_sessions, hs)
	state.home, state.current_session, state.home_open = 81, 81, true
	atlas_page.res[.Overview].loaded = true
	atlas_page.res[.Cases].loaded = true
	return saved
}

@(private = "file")
ct_home_end :: proc(saved: core.State) {
	core.session_panes_free(core.home_session())
	delete(state.open_sessions[0].tabs)
	delete(state.open_sessions)
	state^ = saved
}

// In process, a Refresh press can replace the Rules arena before the next mouse-down,
// while Clay still has the previous layout. Use the socketpair only to observe decisions.
@(test)
inbox_rule_decisions_belong_to_the_drawn_list :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	for reject in ([]bool{false, true}) {
		h: CT_Harness
		if !testing.expect(t, ct_begin(&h), "socketpair") do return
		defer ct_end(&h)
		saved := ct_home_begin()
		defer ct_home_end(saved)
		core.session_show_tab(core.home_session(), 811)
		atlas_page.tab = .Inbox
		scroll_reset(atlas_scroll_id(.Inbox)) // Clay keeps a previous test's scroll to a linked proposal.
		atlas_page.res[.Proposals].loaded, atlas_page.res[.Mods].loaded = true, true
		A :: `{"id":"rulep_a","status":"pending","why":"First"}`
		B :: `{"id":"rulep_b","status":"pending","why":"Second"}`
		load :: proc(rows: string) {atlas_rules_apply({ok = true, data = fmt.tprintf(`{{"proposals":[%s]}}`, rows)})}
		click :: proc(pt: [2]f32) {
			e := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = pt.x, mouse_y = pt.y}
			event(&e)
			e.type = .MOUSE_UP
			event(&e)
		}
		center :: proc(t: ^testing.T, reject: bool) -> [2]f32 {
			el := clay.GetElementData(clay.ID(reject ? "atlas_inb_rp_no" : "atlas_inb_rp_ok", 0))
			testing.expect(t, el.found, "drawn rule decision")
			box := el.boundingBox
			return {box.x + box.width / 2, box.y + box.height / 2}
		}
		load(A)
		for rows in ([]string{B, A + "," + B, B + "," + A, B + "," + A}) {
			_ = ct_render(view = .Inbox)
			pt := center(t, reject)
			load(rows) // replacement, insertion, reorder, identical reload
			old, ok := chrome_hit(pt).(Hit_Atlas)
			if !testing.expect(t, ok && old.idx == 0 && old.what == (reject ? .Rule_Reject : .Rule_Approve), "old button still hit") do return
			click(pt)
			if !testing.expect(t, ct_none(&h, "rule_approve") && len(atlas_page.ops) == 0, "no decision from the old geometry") do return
		}
		_ = ct_render(view = .Inbox)
		pt := center(t, reject)
		hit := chrome_hit(pt)
		_ = ct_render(view = .Inbox)
		testing.expect(t, hit != nil && chrome_hit(pt) == hit, "ordinary repaint keeps the hit")
		click(pt)
		id, cmd := ct_cmd(&h, "rule_approve")
		if !testing.expect(t, id != "" && strings.contains(cmd, `"proposal_id":"rulep_b"`) && strings.contains(cmd, `"reject":true`) == reject, cmd) do return
		click(pt)
		click(center(t, !reject))
		testing.expect(t, atlas_rule_mutating("rulep_b") && ct_none(&h, "rule_approve"), "one decision at a time")
		ct_reply(&h, id, `"ok":false,"error":"refused"`)
		testing.expect(t, !atlas_rule_mutating("rulep_b") && atlas_page.rule_proposals[0].status == "pending", "failure permits retry")
		click(pt)
		retry, _ := ct_cmd(&h, "rule_approve")
		if !testing.expect(t, retry != "", "retry sent") do return
		load(A + "," + B)
		ct_reply(&h, retry, `"ok":true`)
		testing.expect(t, atlas_page.rule_proposals[0].status == "pending" && atlas_page.rule_proposals[1].status == (reject ? "rejected" : "approved"), "completion follows the rule, not the row")
	}
}

@(test)
cases_inbox_patch_review_survives_only_unchanged_selection :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	saved := ct_home_begin()
	defer ct_home_end(saved)
	core.session_show_tab(core.home_session(), 811)
	atlas_page.visible_views = {.Inbox}
	show :: proc(pin: string, prefix := "", kind := "skill_patch") {
		atlas_proposals_apply({ok = true, data = fmt.tprintf(`{{"proposals":[%s{{"id":"p","case_id":"case","kind":%q,"skill_name":"widget","skill_op":"append_step","current_body_hash":"base","patch_review":%q,"scope_projects":"widget","scope_harnesses":"pi","scope_models":"model-a","case":{{"case_id":"case","status":"change_ready","links_proposal":true}}}}]}}`, prefix, kind, pin)})
	}
	key := sapp.Event{type = .KEY_DOWN, key_code = .A}
	for kind in ([]string{"skill_patch", "skill"}) {
		show("", "", kind)
		atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
		shown := ct_render(860, 1600, .Inbox)
		testing.expect(t, !ct_found("atlas_prop_ok", 0) && strings.contains(shown, "update the core"), "old core: no Apply button")
		atlas_page_click(atlas_proposal_hit(.Proposal_Approve, 0))
		_ = atlas_page_event(&key)
		action_run("atlas_inbox_approve")
		testing.expect(t, ct_none(&h, "proposal_approve"), "old core: no keyboard, palette or mouse approval")
		show("one", "", kind)
		testing.expect_value(t, atlas_page.inbox_selected, -1)
		atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
		shown = ct_render(860, 1600, .Inbox)
		testing.expect(t, strings.contains(shown, "projects: widget") && strings.contains(shown, "harnesses: pi") && strings.contains(shown, "models: model-a"), "show all inherited axes")
	}
	atlas_proposals_apply({ok = true, data = `{"proposals":[{"id":"p","case_id":"case","kind":"skill_patch","patch_error":"Interrupted patch: cannot verify the saved change.","stale":true}]}`})
	atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
	blocked := ct_render(860, 1600, .Inbox)
	testing.expect(t, strings.contains(blocked, "Interrupted patch") && !ct_found("atlas_prop_ok", 0), "no write without proof")
	atlas_proposals_apply({ok = true, data = `{"proposals":[{"id":"p","case_id":"case","kind":"skill_patch","patch_receipt":"42","patch_review":"receipt","current_body_hash":"saved"}]}`})
	testing.expect_value(t, atlas_page.inbox_selected, -1)
	atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
	recovery := ct_render(860, 1600, .Inbox)
	testing.expect(t, strings.contains(recovery, "Saved change #42") && strings.contains(recovery, "Finish receipt") && !strings.contains(recovery, "Apply patch"))
	show("two")
	testing.expect_value(t, atlas_page.inbox_selected, -1)
	atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
	show("two")
	testing.expect_value(t, atlas_page.inbox_selected_id, "p")
	stale := atlas_proposal_hit(.Proposal_Approve, 0)
	show("two", `{"id":"m","kind":"memory"},`)
	testing.expect_value(t, atlas_page.inbox_selected, -1)
	atlas_page_click(stale)
	_ = atlas_page_event(&key)
	action_run("atlas_inbox_approve")
	testing.expect(t, ct_none(&h, "proposal_approve"), "moved card needs deliberate selection")
	atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
	_ = atlas_proposal_triage_done(.Proposal_Triage, {}, "m", "dismiss_once", "", atlas_page.inbox_revision, false)
	testing.expect_value(t, atlas_page.inbox_selected, -1)
	atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
	_ = atlas_page_event(&key)
	decision, cmd := ct_cmd(&h, "proposal_approve")
	testing.expect(t, strings.contains(cmd, `"patch_review":"two"`), "a deliberate fresh approval sends the new pin")
	if decision != "" do ct_reply(&h, decision, `"ok":false,"error":"test rejection"`)
}

// The last layout had Inbox focused. A press in the other pane focuses Insights immediately;
// the jump back to Inbox and the proposal list both await the separate core.
@(test)
cases_inbox_interlocks_decisions_until_reveal :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	saved := ct_home_begin()
	defer ct_home_end(saved)
	hs := core.home_session()
	side := core.pane_split(hs, hs.focused_pane, .Right)
	_ = core.pane_move_tab(hs, 812, side)
	atlas_page.visible_views = {.Inbox, .Insights}
	atlas_cases.list.cases = []core.Atlas_Wire_Case{{case_id = "c", status = "change_ready", linked_proposal_id = "b"}}
	_ = atlas_prop_reset_arena()
	for i in 0 ..< ATLAS_INBOX_PAGE_SIZE do append(&atlas_page.proposals, core.Atlas_Wire_Proposal{id = fmt.tprintf("old%d", i), kind = "memory"})
	append(&atlas_page.proposals, core.Atlas_Wire_Proposal{id = "a", kind = "memory"})
	atlas_inbox_set_selected(ATLAS_INBOX_PAGE_SIZE)
	atlas_inbox_set_expanded(ATLAS_INBOX_PAGE_SIZE)
	core.session_show_tab(core.home_session(), 811)
	atlas_page_sync()
	old := atlas_proposal_hit(.Proposal_Approve, 0)
	core.pane_focus(core.home_session(), side)
	atlas_page_click({what = .Case_Inbox})
	focus, _ := ct_cmd(&h, "focus_tab")
	list, _ := ct_cmd(&h, "proposal_list")
	atlas_page_sync()
	testing.expect(t, atlas_cases.inbox_proposal == "b", "the intervening Insights layout keeps the jump")
	core.session_show_tab(core.home_session(), 811)
	if !testing.expect(t, focus != "" && list != "", "tracked focus and brief list") do return
	ct_reply(&h, focus, `"ok":true`)
	atlas_page_sync()
	e := sapp.Event{type = .KEY_DOWN, key_code = .ENTER, key_repeat = true}
	_ = atlas_page_event(&e)
	e.key_code = .DOWN
	_ = atlas_page_event(&e)
	e = {type = .KEY_DOWN, key_code = .Q}
	_ = atlas_page_event(&e)
	testing.expect(t, atlas_cases.inbox_proposal == "b", "repeat and unrelated keys leave the interlock armed")
	for key in ([]sapp.Keycode{.A, .X, .D}) {
		e = {type = .KEY_DOWN, key_code = key}
		testing.expect(t, atlas_page_event(&e), "consume decision")
	}
	e = {type = .KEY_DOWN, key_code = .D, modifiers = sapp.MODIFIER_SHIFT}
	_ = atlas_page_event(&e)
	for id in ([]string{"atlas_inbox_approve", "atlas_inbox_dismiss", "atlas_inbox_dismiss_once"}) {
		testing.expect(t, action_ok(id), "exercise the palette action")
		action_run(id)
	}
	for what, i in ([]Atlas_Hit_Kind{.Proposal_Approve, .Proposal_Dismiss, .Proposal_Dismiss_Once}) do atlas_page_click(atlas_proposal_hit(what, i))
	testing.expect(t, atlas_cases.inbox_proposal == "b" && atlas_page.inbox_selected == -1 && atlas_page.inbox_expanded == -1, "no other card selected or expanded")
	for sent in ct_sent(&h) do testing.expect(t, !strings.contains(sent, "proposal_approve") && !strings.contains(sent, "proposal_dismiss"), "no mutation while waiting for B")
	VALID :: `"ok":true,"data":{"proposals":[{"id":"a","kind":"memory"},{"id":"b","kind":"skill_patch","skill_name":"widget-deploy","patch_diff":["+ 2. Check the logs."],"current_body_hash":"live-body","patch_review":"exact-card","case_id":"c","case":{"case_id":"c","status":"change_ready","links_proposal":true}}]}`
	ct_reply(&h, list, VALID)
	atlas_page_sync()
	testing.expect(t, atlas_page.inbox_selected_id == "b" && atlas_page.inbox_expanded_id == "b", "only the requested card opens")
	_ = ct_render(460, 480, .Inbox)
	action_run("atlas_inbox_approve")
	atlas_page_click(atlas_proposal_hit(.Proposal_Dismiss, 0))
	testing.expect(t, len(ct_sent(&h)) == 0 && atlas_page.inbox_selected_id == "b", "still guarded before reveal")
	_ = atlas_inbox_reveal()
	atlas_page_click(old)
	testing.expect(t, len(ct_sent(&h)) == 0 && atlas_page.inbox_selected_id == "b", "old hit cannot change the decision target")
	e = {type = .KEY_DOWN, key_code = .A}
	_ = atlas_page_event(&e)
	decision, cmd := ct_cmd(&h, "proposal_approve")
	testing.expect(t, strings.contains(cmd, `"id":"b"`) && strings.contains(cmd, `"base_hash":"live-body"`) && strings.contains(cmd, `"patch_review":"exact-card"`), "after reveal only a fresh decision acts on the exact patch")
	ct_reply(&h, decision, `"ok":false,"error":"test rejection"`)

	// The other order: a good list alone never establishes focus. A failed or uncertain
	// focus leaves no selection, even after a refresh. Only explicit selection supersedes it.
	for reply in ([]string{`"ok":false,"error":"denied"`, `"ok":true,"pending":true`}) {
		atlas_page_click({what = .Case_Inbox})
		focus, _ = ct_cmd(&h, "focus_tab")
		list, _ = ct_cmd(&h, "proposal_list")
		ct_reply(&h, list, VALID)
		atlas_page_sync()
		testing.expect(t, !atlas_inbox_reveal() && atlas_cases.inbox_proposal == "b" && atlas_page.inbox_selected == -1, "wait for focus")
		ct_reply(&h, focus, reply)
		atlas_page_sync()
		_ = atlas_page_event(&e)
		testing.expect(t, len(ct_sent(&h)) == 0 && atlas_cases.inbox_case == "" && atlas_page.inbox_selected == -1, "no decision after failed focus")
	}
	atlas_page_click({what = .Case_Inbox})
	focus, _ = ct_cmd(&h, "focus_tab")
	list, _ = ct_cmd(&h, "proposal_list")
	atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
	ct_reply(&h, focus, `"ok":true`)
	ct_reply(&h, list, VALID)
	atlas_page_sync()
	testing.expect(t, atlas_cases.inbox_case == "" && atlas_page.inbox_selected_id == "a", "explicit selection wins")
	atlas_proposals_refresh()
	list, _ = ct_cmd(&h, "proposal_list")
	ct_reply(&h, list, `"ok":true,"data":{"proposals":[{"id":"b","kind":"memory"}]}`)
	_ = atlas_page_event(&e)
	testing.expect(t, len(ct_sent(&h)) == 0 && atlas_page.inbox_selected == -1, "a vanished selection does not authorize the card at its old index")
	atlas_page_click({what = .Case_Inbox})
	client.lost = true
	_ = atlas_page_tick()
	testing.expect(t, atlas_cases.inbox_case == "" && atlas_page.inbox_selected == -1, "link loss disarms the jump")
}

// A Case read and a proposal read own different arenas and can finish in either order.
@(test)
cases_inbox_invalidated_by_undo_and_reattach :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	saved := ct_home_begin()
	defer ct_home_end(saved)
	hs := core.home_session()
	side := core.pane_split(hs, hs.focused_pane, .Right)
	_ = core.pane_move_tab(hs, 812, side)
	atlas_page.visible_views = {.Inbox, .Insights}
	atlas_page_sync()
	CASES :: `"ok":true,"data":{"cases":[{"case_id":"c","status":"change_ready","linked_proposal_id":"p"}]}`
	LIST :: `"ok":true,"data":{"proposals":[{"id":"p","kind":"memory","case_id":"c","case":{"case_id":"c","status":"change_ready","links_proposal":true}}]}`
	refresh :: proc(h: ^CT_Harness, t: ^testing.T) {
		atlas_page_click({what = .Prob_Refresh})
		id, q := ct_cmd(h, "atlas_cases_list")
		testing.expect(t, strings.contains(q, `"evidence":true`), "only explicit refresh requests evidence")
		_ = ct_sent(h)
		ct_reply(h, id, CASES)
	}
	jump :: proc(h: ^CT_Harness, t: ^testing.T) -> (string, string) {
		atlas_page_click({what = .Case_Inbox, uval = atlas_cases.revision})
		focus, _ := ct_cmd(h, "focus_tab")
		list, _ := ct_cmd(h, "proposal_list")
		testing.expect(t, focus != "" && list != "" && len(ct_sent(h)) == 0, "a jump sends no Cases request")
		core.session_show_tab(core.home_session(), 811)
		return focus, list
	}
	refresh(&h, t)
	atlas_prop_ui_set("p", {broad_projects = true})
	focus, list := jump(&h, t)
	atlas_page_click({what = .Prob_Refresh})
	evidence, _ := ct_cmd(&h, "atlas_cases_list")
	_ = ct_sent(&h)
	_ = atlas_ledger_undo(9)
	undo, _ := ct_cmd(&h, "ledger_undo")
	ct_reply(&h, focus, `"ok":true`)
	ct_reply(&h, list, LIST)
	ct_reply(&h, evidence, CASES)
	atlas_page_sync()
	_ = ct_render(460, 480, .Inbox)
	_ = atlas_inbox_reveal()
	action_run("atlas_inbox_approve")
	testing.expect(t, ct_none(&h, "proposal_approve") && atlas_page.inbox_selected == -1, "no decision while Undo is pending")
	old := atlas_proposal_hit(.Proposal_Dismiss, 0)
	ct_reply(&h, undo, `"ok":false,"error":"partial restore"`)
	for msg in ct_sent(&h) do testing.expect(t, !strings.contains(msg, `"evidence":true`), "Undo never requests counts")
	atlas_page_click(old)
	testing.expect(t, ct_none(&h, "proposal_dismiss"), "a pre-Undo click must not act during the reload")

	refresh(&h, t)
	focus, list = jump(&h, t)
	ct_reply(&h, list, LIST)
	ct_reply(&h, focus, `"ok":true`)
	atlas_page_sync()
	_ = ct_render(460, 480, .Inbox)
	_ = atlas_inbox_reveal()
	testing.expect(t, atlas_page.inbox_selected_id == "p" && atlas_prop_ui_get("p").broad_projects, "explicit recovery retains edits")
	atlas_proposals_refresh()
	reload, _ := ct_cmd(&h, "proposal_list")
	ct_reply(&h, reload, `"ok":true,"data":{"proposals":[{"id":"p","kind":"memory","case_id":"other","case":{"case_id":"other","status":"change_ready","links_proposal":true}}]}`)
	action_run("atlas_inbox_dismiss_once")
	testing.expect(t, ct_none(&h, "proposal_dismiss") && atlas_page.inbox_selected == -1, "a background read cannot transfer the selection to another owner")

	// Reattach without a frame observing client.lost, as on a fast reconnect.
	focus, list = jump(&h, t)
	ct_reply(&h, list, LIST)
	old_link := Hit_Atlas{what = .Case_Inbox, uval = atlas_cases.revision}
	client.lost = true
	old_try := client_reconnect_try
	defer client_reconnect_try = old_try
	client_reconnect_try = proc() -> (why: string, final: bool) {client.lost = false; return "", false}
	client_core_tick()
	ct_reply(&h, focus, `"ok":true`)
	atlas_page_sync()
	testing.expect(t, atlas_cases.inbox_case == "" && atlas_page.inbox_selected == -1, "a previous connection's focus cannot complete a jump")
	atlas_page_click(old_link)
	testing.expect(t, len(ct_sent(&h)) == 0, "a disconnected Case cannot navigate")
	refresh(&h, t)
	focus, list = jump(&h, t)
	ct_reply(&h, focus, `"ok":true`)
	ct_reply(&h, list, LIST)
	atlas_page_sync()
	_ = ct_render(460, 480, .Inbox)
	_ = atlas_inbox_reveal()
	testing.expect(t, atlas_page.inbox_selected_id == "p" && atlas_page.inbox_expanded_id == "p", "fresh link after reconnect")

	// Even in split view a failed Cases refresh cannot strand the rest of Inbox.
	atlas_proposals_refresh()
	reload, _ = ct_cmd(&h, "proposal_list")
	ct_reply(&h, reload, `"ok":true,"data":{"proposals":[{"id":"other","kind":"memory"},{"id":"p","case_id":"c","case":{"case_id":"c","status":"change_ready","links_proposal":true}}]}`)
	stale := atlas_proposal_hit(.Proposal_Approve, 1)
	atlas_res_refresh(.Cases)
	bg, _ := ct_cmd(&h, "atlas_cases_list")
	ct_reply(&h, bg, `"ok":false,"error":"Cases unavailable"`)
	atlas_page_sync()
	atlas_page_click(stale)
	action_run("atlas_inbox_approve")
	testing.expect(t, ct_none(&h, "proposal_approve") && atlas_page.inbox_selected == -1, "failed Case refresh disarms the link and stale hit")
	atlas_page_click(atlas_proposal_hit(.Proposal_Toggle_Details, 0))
	testing.expect(t, atlas_page.inbox_expanded_id == "other", "unrelated details still work")
	action_run("atlas_inbox_dismiss")
	_, dismissal := ct_cmd(&h, "proposal_dismiss")
	testing.expect(t, strings.contains(dismissal, `"id":"other"`), "only a newly selected unrelated proposal can be dismissed")
}

@(test)
cases_inbox_interrupted_first_read_is_not_empty :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	saved := ct_home_begin()
	defer ct_home_end(saved)
	core.session_show_tab(core.home_session(), 811)
	state.settings.atlas_learns = true
	atlas_page.visible_views = {.Inbox}
	atlas_page.res[.Rules].loaded, atlas_page.res[.Mods].loaded = true, true
	atlas_proposals_refresh()
	old, _ := ct_cmd(&h, "proposal_list")
	atlas_cases_reattached()
	ct_reply(&h, old, `"ok":true,"data":{"proposals":[{"id":"old"}]}`)
	atlas_page_sync()
	text := ct_render(600, 480, .Inbox)
	testing.expect(t, !strings.contains(text, "Nothing needs you") && strings.contains(text, "Refresh Inbox"), "abandoned initial read is unknown, not empty")
	atlas_page_click({what = .Ledger_Refresh})
	fresh, _ := ct_cmd(&h, "proposal_list")
	ct_reply(&h, fresh, `"ok":true,"data":{"proposals":[{"id":"new"}]}`)
	testing.expect(t, len(atlas_page.proposals) == 1 && atlas_page.proposals[0].id == "new" && atlas_page.inbox_selected < 0, "ordinary refresh recovers without auto-selection")
	testing.expect(t, ct_none(&h, "atlas_cases_list"), "no evidence request")
}

// The inline client completes both commands before the click returns. No session is started.
@(test)
cases_inbox_inline_focus_and_read :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	defer atlas_page_cleanup()
	saved := ct_home_begin()
	defer ct_home_end(saved)
	dir := fmt.tprintf("%s/case-inbox-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	os.make_directory_all(dir)
	old := core.home_root
	core.home_root, state.settings.home_dir = dir, dir
	defer {
		core.home_root = old
		os.remove_all(dir)
	}
	cid := core.atlas_case_make_id("pc", {"deckhand", "tabs"})
	pid, _, err := core.pending_proposals_stage({kind = "fix_brief", case_id = cid, signature = core.proposal_fix_brief_signature(cid, "deckhand", "tabs"), summary = "Example", fix_target_kind = "deckhand", fix_target_name = "tabs"})
	if !testing.expect(t, err == "" && pid != "", err) do return
	_, _, err = core.atlas_cases_upsert({case_id = cid, source_kind = "papercut", severity_tier = 2, status = "change_ready", title = "Example", linked_proposal_id = pid})
	if !testing.expect(t, err == "", err) do return
	atlas_cases.list.cases = []core.Atlas_Wire_Case{{case_id = cid, status = "change_ready", linked_proposal_id = pid}}
	atlas_page_click({what = .Case_Inbox})
	atlas_case_inbox_poll()
	_ = ct_render(460, 480, .Inbox)
	_ = atlas_inbox_reveal()
	testing.expect(t, atlas_cases.inbox_case == "" && atlas_page.inbox_selected_id == pid && atlas_page.inbox_expanded_id == pid, "inline reveal")
}

@(test)
cases_view_inbox_checks_both_ids_before_selecting :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	saved := ct_home_begin()
	defer ct_home_end(saved)

	cases := []core.Atlas_Wire_Case{
		{case_id = "ready", status = "change_ready", linked_proposal_id = "p1"},
		{case_id = "other", status = "change_ready", linked_proposal_id = "p2"},
		{case_id = "empty", status = "change_ready"},
		{case_id = "old", status = "applied", linked_proposal_id = "p1"},
	}
	atlas_cases.list.cases = cases
	_ = ct_render(px(CENTRE_MIN))
	testing.expect(t, ct_found("atlas_case_inbox", 0) && !ct_found("atlas_case_inbox", 2) && !ct_found("atlas_case_inbox", 3), "only a linked, ready Case")
	hit := Hit_Atlas{what = .Case_Inbox, idx = 0}
	testing.expect(t, ct_tab_to(hit), "Tab reaches View in Inbox")
	cases[0].linked_proposal_id = "replaced"
	_ = ct_key(.ENTER)
	testing.expect(t, ct_none(&h, "proposal_list"), "a changed link is not activated")
	cases[0].linked_proposal_id = "p1"
	_ = ct_render()
	testing.expect(t, ct_tab_to(hit) && ct_key(.ENTER), "Enter checks the link")
	fid, focus := ct_cmd(&h, "focus_tab")
	testing.expect(t, strings.contains(focus, "811") && !strings.contains(focus, "ready"), "only the click focuses the existing Inbox")
	id, cmd := ct_cmd(&h, "proposal_list")
	testing.expect(t, strings.contains(cmd, `"brief":true`), cmd)
	ui_do(core.Focus_Tab{813}) // newer intent, no replica delta yet
	_ = ct_sent(&h)
	VALID :: `"ok":true,"data":{"proposals":[{"id":"p1","case_id":"ready","case":{"case_id":"ready","status":"change_ready","links_proposal":true}}]}`
	ct_reply(&h, id, VALID)
	ct_reply(&h, fid, `"ok":true`)
	atlas_page.visible_views = {.Insights}
	atlas_page_sync()
	testing.expect(t, ct_none(&h, "focus_tab") && atlas_page.inbox_expanded == -1, "no late focus or selection after newer navigation")

	// A fresh visit after interrupted navigation must still fetch the Inbox.
	core.session_show_tab(core.home_session(), 811)
	atlas_page_sync()
	ordinary, _ := ct_cmd(&h, "proposal_list")
	testing.expect(t, ordinary != "", "normal Inbox refresh not skipped")
	ct_reply(&h, ordinary, VALID)
	atlas_page_sync()
	testing.expect(t, !atlas_inbox_reveal() && atlas_page.inbox_expanded == -1, "an interrupted jump is not replayed")

	jump :: proc(h: ^CT_Harness, hit: Hit_Atlas) -> string {
		core.session_show_tab(core.home_session(), 812)
		atlas_page_click(hit)
		focus, _ := ct_cmd(h, "focus_tab")
		list, _ := ct_cmd(h, "proposal_list")
		core.session_show_tab(core.home_session(), 811)
		ct_reply(h, focus, `"ok":true`)
		return list
	}
	atlas_page_click(hit)
	testing.expect(t, ct_none(&h, "focus_tab"), "a hit from hidden Insights cannot claim focus")
	// Never use an old result under a failed read.
	atlas_inbox_set_expanded(0)
	for reply in ([]string{
		`"ok":false,"error":"offline"`,
		`"ok":true,"data":{"proposals":[{"id":"p10","case_id":"ready"},{"id":"p1","case_id":"other"}]}`,
		`"ok":true,"data":{"proposals":[{"id":"p1","case_id":"ready"}]}`,
		`"ok":true,"data":{"proposals":[{"id":"p1","case_id":"ready","case":{"case_id":"ready","status":"change_ready"}}]}`,
		`"ok":true,"data":{"proposals":[{"id":"p1","case_id":"ready","case":{"case_id":"ready","status":"change_ready","links_proposal":false}},{"id":"p2","case_id":"ready","case":{"case_id":"ready","status":"change_ready","links_proposal":true}}]}`,
		`"ok":true,"data":{"proposals":[{"id":"p1","case_id":"ready","case":{"case_id":"other","status":"change_ready","links_proposal":true}}]}`,
		`"ok":true,"data":{"proposals":[{"id":"p1","case_id":"ready","case":{"case_id":"ready","status":"applied","links_proposal":true}}]}`,
	}) {
		toast_clear()
		check := jump(&h, hit)
		ct_reply(&h, check, reply)
		atlas_page_sync()
		testing.expect(t, toast.err && !atlas_inbox_reveal() && atlas_page.inbox_selected == -1 && atlas_page.inbox_expanded == -1, "no failed, partial, orphaned, stale or conflicting join")
	}
	// A pane too short even for the header must disarm, not scroll forever.
	tiny := jump(&h, hit)
	ct_reply(&h, tiny, VALID)
	atlas_page_sync()
	_ = ct_render(460, 8, .Inbox)
	testing.expect(t, !atlas_inbox_reveal() && atlas_cases.inbox_case == "" && atlas_page.inbox_selected == -1, "no room to reveal a decision target")
	stale := jump(&h, hit)
	latest := jump(&h, {what = .Case_Inbox, idx = 1})
	ct_reply(&h, latest, `"ok":true,"data":{"proposals":[]}`)
	ct_reply(&h, stale, VALID)
	atlas_page_sync()
	testing.expect(t, ct_none(&h, "focus_tab") && atlas_page.inbox_expanded == -1, "missing or superseded")

	changed := jump(&h, hit)
	cases[0].linked_proposal_id = "replacement"
	ct_reply(&h, changed, VALID)
	atlas_page_sync()
	testing.expect(t, atlas_page.inbox_expanded == -1, "a changed Case link cancels the pending jump")
	cases[0].linked_proposal_id = "p1"

	// Leave Inbox and come back while a read is pending. The manual visit owns its own refresh.
	interrupted := jump(&h, hit)
	core.session_show_tab(core.home_session(), 812)
	atlas_page_sync()
	testing.expect(t, atlas_cases.inbox_case == "", "returning to Insights cancels the selection")
	ct_reply(&h, interrupted, VALID)
	reload, _ := ct_cmd(&h, "atlas_cases_list")
	ct_reply(&h, reload, `"ok":true,"data":{"cases":[{"case_id":"ready","status":"change_ready","linked_proposal_id":"p1"}]}`)
	atlas_page_click(hit)
	testing.expect(t, ct_none(&h, "proposal_list"), "a click from the old layout is stale")
	hit.uval = atlas_cases.revision
	core.session_show_tab(core.home_session(), 811)
	atlas_page_sync()
	manual, _ := ct_cmd(&h, "proposal_list")
	ct_reply(&h, manual, VALID)
	atlas_page_sync()
	testing.expect(t, atlas_page.inbox_expanded == -1, "no deferred reveal on a manual visit")

	atlas_prop_ui_set("p1", {broad_projects = true})
	atlas_drawer_set(Atlas_Drawer_Ledger_Bulk_Undo{window_label = "Last 1h"})
	fresh := jump(&h, hit)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `"ok":true,"data":{"proposals":[`)
	for i in 0 ..< ATLAS_INBOX_PAGE_SIZE do fmt.sbprintf(&b, `{{"id":"p1%d","case_id":"ready","summary":"Same"}},`, i)
	strings.write_string(&b, `{"id":"p1","case_id":"ready","summary":"Same","case":{"case_id":"ready","status":"change_ready","links_proposal":true}}]}`)
	ct_reply(&h, fresh, strings.to_string(b))
	atlas_page_sync()
	testing.expect_value(t, atlas_page.inbox_selected_id, "p1")
	testing.expect_value(t, atlas_page.inbox_expanded, ATLAS_INBOX_PAGE_SIZE)
	testing.expect(t, atlas_prop_ui_get("p1").broad_projects && atlas_page.drawer != nil, "keep edits and other drawers")
	testing.expect(t, atlas_page.inbox_visible_limit > ATLAS_INBOX_PAGE_SIZE, "the selected page is visible")
	_ = ct_render(460, 480, .Inbox)
	between := atlas_proposal_hit(.Proposal_Dismiss, 0)
	testing.expect(t, atlas_inbox_reveal(), "scroll to the selected card")
	for key in ([]sapp.Keycode{.UP, .K, .DOWN, .J}) {
		move := sapp.Event{type = .KEY_DOWN, key_code = key}
		testing.expect(t, atlas_page_event(&move), "consume navigation before the new layout")
		testing.expect(t, atlas_cases.inbox_proposal == "p1" && atlas_page.inbox_selected_id == "p1", "navigation cannot select an unseen row")
		for verb in ([]sapp.Keycode{.A, .D}) {
			decision := sapp.Event{type = .KEY_DOWN, key_code = verb}
			_ = atlas_page_event(&decision)
		}
		testing.expect(t, len(ct_sent(&h)) == 0, "no decision between scrolling and reveal")
	}
	e := sapp.Event{type = .KEY_DOWN, key_code = .A}
	_ = atlas_page_event(&e)
	action_run("atlas_inbox_dismiss_once")
	atlas_page_click(between)
	atlas_page_click(atlas_proposal_hit(.Proposal_Dismiss, 0))
	testing.expect(t, len(ct_sent(&h)) == 0 && atlas_cases.inbox_proposal == "p1", "scroll has not drawn the target yet")
	atlas_page_sync()
	_ = ct_render(460, 480, .Inbox)
	testing.expect(t, !atlas_inbox_reveal() && atlas_cases.inbox_case == "", "one subsequent visible layout completes the jump")
	atlas_page_click(between)
	testing.expect(t, len(ct_sent(&h)) == 0, "pre-scroll hit cannot act")
	row := clay.GetElementData(clay.ID("atlas_prop", ATLAS_INBOX_PAGE_SIZE))
	testing.expect(t, row.found && row.boundingBox.y >= 0 && row.boundingBox.y < 480, "the selected heading is on screen")
	_ = atlas_page_event(&e)
	decision, approved := ct_cmd(&h, "proposal_approve")
	testing.expect(t, strings.contains(approved, `"id":"p1"`), "a fresh decision after the visible layout acts on the exact target")
	ct_reply(&h, decision, `"ok":false,"error":"test rejection"`)
	atlas_inbox_set_expanded(-1)
	core.session_show_tab(core.home_session(), 812)
	atlas_page_click(hit)
	pre_focus, _ := ct_cmd(&h, "focus_tab")
	pre_undo, _ := ct_cmd(&h, "proposal_list")
	atlas_cases_after_undo()
	ct_reply(&h, pre_focus, `"ok":true`)
	ct_reply(&h, pre_undo, VALID)
	atlas_page_sync()
	testing.expect(t, !atlas_inbox_reveal() && atlas_page.inbox_expanded == -1 && atlas_cases.inbox_case == "", "Undo cancels the jump")
	for sent in ct_sent(&h) do testing.expect(t, !strings.contains(sent, "proposal_approve") && !strings.contains(sent, "proposal_dismiss"), "navigation only")
}

// Overlapping Draft Issue requests: only the latest one's reply opens.
@(test)
cases_overlapping_drafts_latest_wins :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	defer atlas_page_cleanup()
	cases := make([]core.Atlas_Wire_Case, 2, context.temp_allocator)
	cases[0], cases[1] = ct_case("case_aaa_000000000001", "observed"), ct_case("case_bbb_000000000002", "observed")
	for &c in cases do c.target_kind = "deckhand"
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	_ = ct_render()
	atlas_cases_click({what = .Case_Issue_Draft, idx = 0})
	aid, _ := ct_cmd(&h, "atlas_case_issue_draft")
	atlas_cases_click({what = .Case_Issue_Draft, idx = 1})
	bid, _ := ct_cmd(&h, "atlas_case_issue_draft")
	ct_reply(&h, aid, `"ok":true,"data":{"case_id":"case_aaa_000000000001","title":"A","body":"a","posted":false}`)
	testing.expect(t, atlas_page.drawer == nil, "A's late reply opens nothing")
	ct_reply(&h, bid, `"ok":true,"data":{"case_id":"case_bbb_000000000002","title":"B","body":"b","posted":false}`)
	d, is := atlas_page.drawer.(Atlas_Drawer_Case_Issue)
	testing.expect(t, is && d.case_id == "case_bbb_000000000002", "B's draft")
	atlas_cases_cleanup()
}

// The keyboard focus follows its Case, never its row: after a re-sort Enter mutes the Case it was
// on, and once that Case is gone Enter presses nothing.
@(test)
cases_kbd_focus_follows_the_case_on_reorder :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	defer atlas_page_cleanup()
	a, b, c := ct_case("case_aaa_000000000001", "observed"), ct_case("case_bbb_000000000002", "observed"), ct_case("case_ccc_000000000003", "observed")
	first := make([]core.Atlas_Wire_Case, 2, context.temp_allocator)
	first[0], first[1] = a, b
	atlas_cases.list.cases = first
	atlas_page.res[.Cases].loaded = true
	_ = ct_render()
	testing.expect(t, ct_tab_to({what = .Case_Mute, idx = 0}), "Tab reaches A's Mute")

	resorted := make([]core.Atlas_Wire_Case, 2, context.temp_allocator)
	resorted[0], resorted[1] = b, a // a reload re-sorted them: row 0 is B now
	atlas_cases.list.cases = resorted
	_ = ct_render()
	testing.expect(t, ct_key(.ENTER), "Enter")
	_, q := ct_cmd(&h, "atlas_case_mute")
	testing.expect(t, strings.contains(q, `"case_id":"case_aaa_000000000001"`), q)

	_ = ct_render()
	testing.expect(t, ct_tab_to({what = .Case_Mute, idx = 0}), "Tab reaches B's Mute")
	gone := make([]core.Atlas_Wire_Case, 1, context.temp_allocator)
	gone[0] = c // B left the list; another Case sits in its row
	atlas_cases.list.cases = gone
	_ = ct_render()
	_ = ct_key(.ENTER)
	testing.expect(t, ct_none(&h, "atlas_case_mute"), "nothing muted: its Case is gone")
	testing.expect(t, !atlas_cases.kbd.has, "the focus dropped")
	atlas_cases_cleanup()
}

// A queued investigation that can never be finished here fails instead of "Investigating now"
// forever: a queued reply without a request id, and the link it was queued on ending.
@(test)
cases_investigate_untracked_and_lost_link :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	defer atlas_page_cleanup()
	cases := make([]core.Atlas_Wire_Case, 1, context.temp_allocator)
	cases[0] = ct_case("case_cut_000000000001", "observed")
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	_ = ct_render()
	QUEUED :: `"ok":true,"pending":true,"data":{"case_id":"case_cut_000000000001","queued":true,"position":0,"busy":false}`

	atlas_cases_click({what = .Case_Investigate, idx = 0})
	id, _ := ct_cmd(&h, "atlas_investigate")
	ct_reply(&h, id, QUEUED) // no request id
	testing.expect(t, atlas_cases.invs[0].phase == .Failed, "untracked: failed, not queued")
	shown := ct_render()
	testing.expect(t, strings.contains(shown, "can't follow it") && !strings.contains(shown, "Investigating now"), shown)
	testing.expect(t, ct_found("atlas_case_inv", 0), "Investigate is offered again")

	_ = ct_sent(&h)
	atlas_cases_click({what = .Case_Investigate, idx = 0})
	id, _ = ct_cmd(&h, "atlas_investigate")
	ct_reply(&h, id, QUEUED, request_id = 91)
	testing.expect(t, atlas_cases.invs[0].phase == .Queued, "queued")
	testing.expect(t, strings.contains(ct_render(), "Investigating now"), "running")
	client.lost = true // the link ended (a lost connection, a core restart)
	_ = atlas_page_tick()
	client.lost = false
	testing.expect(t, atlas_cases.invs[0].phase == .Failed, "failed once its link ended")
	shown = ct_render()
	testing.expect(t, strings.contains(shown, "Lost track of this investigation") && !strings.contains(shown, "Investigating now"), shown)
	// a finished event for it after that goes nowhere
	ct_send(&h, `{"type":"finished","request_id":91,"result":{"ok":true,"data":{"finding":{"verdict":"benign","summary":"late"}}}}`)
	testing.expect(t, atlas_cases.invs[0].phase == .Failed, "still failed")
	atlas_cases_cleanup()
}

// A Draft Issue reply opens only into an empty drawer or that Case's own draft: one for Case A
// never replaces Case B's preview opened meanwhile.
@(test)
cases_late_draft_reply_keeps_another_drawer :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	defer atlas_page_cleanup()
	cases := make([]core.Atlas_Wire_Case, 2, context.temp_allocator)
	cases[0] = ct_case("case_aaa_000000000001", "observed")
	cases[1] = ct_case("case_bbb_000000000002", "observed")
	for &c in cases do c.target_kind, c.core_stamped = "deckhand", true
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	_ = ct_render()

	atlas_cases_click({what = .Case_Issue_Draft, idx = 0})
	did, _ := ct_cmd(&h, "atlas_case_issue_draft")
	atlas_cases_click({what = .Case_Fix_Preview, idx = 1})
	pid, _ := ct_cmd(&h, "atlas_fix_session_preview")
	ct_reply(&h, did, `"ok":true,"data":{"case_id":"case_aaa_000000000001","title":"A","body":"a","posted":false}`)
	d, is_fix := atlas_page.drawer.(Atlas_Drawer_Fix_Session)
	testing.expect(t, is_fix && d.case_id == "case_bbb_000000000002", "B's preview stays")
	ct_reply(&h, pid, `"ok":true,"data":{"case_id":"case_bbb_000000000002","prompt":"p","prompt_hash":"h","submits":false,"project_id":5,"projects":[{"project_id":5,"label":"deckhand","remembered":true}]}`)

	// Draft Issue clicked while another Case's preview is open: that one closes, the reply opens
	atlas_cases_click({what = .Case_Issue_Draft, idx = 0})
	testing.expect(t, atlas_page.drawer == nil, "the click closed B's preview")
	did, _ = ct_cmd(&h, "atlas_case_issue_draft")
	ct_reply(&h, did, `"ok":true,"data":{"case_id":"case_aaa_000000000001","title":"A","body":"a","posted":false}`)
	di, is_draft := atlas_page.drawer.(Atlas_Drawer_Case_Issue)
	testing.expect(t, is_draft && di.case_id == "case_aaa_000000000001", "A's draft")
	atlas_cases_cleanup()
}

// Mute and Unmute hold until the list reloads: a second click meanwhile sends nothing.
@(test)
cases_mute_and_unmute_hold_until_the_reload :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	defer atlas_page_cleanup()
	cases := make([]core.Atlas_Wire_Case, 2, context.temp_allocator)
	cases[0] = ct_case("case_cut_000000000001", "observed")
	cases[1] = ct_case("case_mut_000000000002", "observed")
	cases[1].muted = true
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	_ = ct_render()

	atlas_cases_click({what = .Case_Mute, idx = 0})
	id, _ := ct_cmd(&h, "atlas_case_mute")
	ct_reply(&h, id, `"ok":true,"data":{"muted":true,"case_id":"case_cut_000000000001","expires_ts":0}`)
	lid, _ := ct_cmd(&h, "atlas_cases_list") // the reload, on its way
	testing.expect(t, lid != "", "the reload")
	atlas_cases_click({what = .Case_Mute, idx = 0}) // the list still shows it open
	testing.expect(t, ct_none(&h, "atlas_case_mute"), "not sent twice before the reload")
	testing.expect(t, atlas_op_in_flight(.Case_Mute, "case_cut_000000000001"), "held")

	atlas_cases_click({what = .Case_Unmute, idx = 1})
	id, _ = ct_cmd(&h, "atlas_case_unmute")
	ct_reply(&h, id, `"ok":true,"data":{"unmuted":true,"case_id":"case_mut_000000000002"}`)
	atlas_cases_click({what = .Case_Unmute, idx = 1})
	testing.expect(t, ct_none(&h, "atlas_case_unmute"), "Unmute not sent twice either")

	// the reload lands: both let go
	ct_reply(&h, lid, `"ok":true,"data":{"cases":[]}`)
	for _ in 0 ..< 3 {
		more, _ := ct_cmd(&h, "atlas_cases_list")
		if more == "" do break
		ct_reply(&h, more, `"ok":true,"data":{"cases":[]}`)
	}
	_ = atlas_page_tick()
	testing.expect(t, !atlas_op_in_flight(.Case_Mute) && !atlas_op_in_flight(.Case_Unmute), "released after the reload")
	atlas_cases_cleanup()
}

// Tab reaches a Case's evidence chips, then the open panel's Close and Show more after them.
@(test)
cases_evidence_chips_and_panel_in_the_tab_order :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	defer atlas_page_cleanup()
	cases := make([]core.Atlas_Wire_Case, 1, context.temp_allocator)
	cases[0] = ct_case("case_cut_000000000001", "observed")
	cases[0].evidence_refs = []string{"sess_8879d3a3aaaabbbb#14", "sess_941f68ebbbbb0000#6"}
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	render :: proc() {atlas_evidence_frame_begin(); _ = ct_render()}
	where_ :: proc(what: Atlas_Hit_Kind) -> (first, last: int) {
		first, last = -1, -1
		for it, i in atlas_cases.kbd.items do if it.hit.what == what {
			if first < 0 do first = i
			last = i
		}
		return
	}
	render()
	f, l := where_(.Evidence_Open)
	testing.expect(t, f >= 0 && l == f + 1, "both chips in the Tab order")
	mute, _ := where_(.Case_Mute)
	testing.expect(t, mute > l, "the row's buttons after its chips")

	// Tab to the second chip, Enter opens the panel
	for _ in 0 ..< 32 {
		_ = ct_key(.TAB)
		if atlas_cases.kbd.focus.what == .Evidence_Open && atlas_cases.kbd.focus.idx == 1 do break
	}
	testing.expect(t, atlas_cases.kbd.focus.what == .Evidence_Open && atlas_cases.kbd.focus.idx == 1, "Tab reaches a chip")
	render()
	testing.expect(t, clay.GetElementData(clay.ID("atlas_ev_case", 1)).found, "the chip")
	_ = ct_key(.ENTER)
	id, q := ct_cmd(&h, "memory_read_session")
	testing.expect(t, strings.contains(q, `"session_id":"sess_941f68ebbbbb0000"`), q)
	ct_reply(&h, id, `"ok":true,"data":{"returned_from":6,"returned_to":8,"turn_count":30,"next_turn":9,"content":"[Turn 6]\nthe cited turn"}`)
	render()
	_, l = where_(.Evidence_Open)
	cl, _ := where_(.Evidence_Close)
	mo, _ := where_(.Evidence_More)
	testing.expect(t, cl == l + 1 && mo == cl + 1, "the panel's Close and Show more right after the chips")
	testing.expect(t, ct_tab_to({what = .Evidence_Close}), "Tab reaches Close")
	_ = ct_key(.ENTER)
	testing.expect(t, !atlas_evidence_is_open(), "Enter closed the panel")
	atlas_cases_cleanup()
}

// Preview Fix Session never discards another view's open form.
@(test)
cases_preview_keeps_another_views_drawer :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	defer atlas_page_cleanup()
	cases := make([]core.Atlas_Wire_Case, 1, context.temp_allocator)
	cases[0] = ct_case("case_cut_000000000001", "observed")
	cases[0].core_stamped, cases[0].target_kind = true, "deckhand"
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	_ = ct_render()
	atlas_drawer_set(Atlas_Drawer_Ledger_Bulk_Undo{window_label = "Last 1h", since_ts = 5})
	toast_clear()
	atlas_cases_click({what = .Case_Fix_Preview, idx = 0})
	_, kept := atlas_page.drawer.(Atlas_Drawer_Ledger_Bulk_Undo)
	testing.expect(t, kept, "the other form stays")
	testing.expect(t, ct_none(&h, "atlas_fix_session_preview"), "no preview asked")
	testing.expect(t, toast.text == "Close the open form first" && toast.err, "says why (preview)")
	toast_clear()
	atlas_cases_click({what = .Case_Issue_Draft, idx = 0})
	_, kept = atlas_page.drawer.(Atlas_Drawer_Ledger_Bulk_Undo)
	testing.expect(t, kept, "the other form stays (draft)")
	testing.expect(t, ct_none(&h, "atlas_case_issue_draft"), "no draft asked")
	testing.expect(t, toast.text == "Close the open form first" && toast.err, "says why (draft)")
	atlas_drawer_clear()
	atlas_cases_click({what = .Case_Fix_Preview, idx = 0})
	testing.expect(t, atlas_fix_drawer_open(), "with no other form: the preview")
	atlas_drawer_clear()
	atlas_cases_cleanup()
}

// Esc closes a Case drawer (not while Open runs); Tab stays in an open drawer; Enter never presses a
// button that is no longer shown.
@(test)
cases_drawer_keyboard_and_esc :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	saved_state := state^
	defer {
		atlas_drawer_clear()
		state^ = saved_state
	}
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	hs := core.Open_Session{id = 81, home = true, cwd = "/tmp"}
	append(&hs.tabs, core.Tab{id = 811, title = "Chat", kind = core.Pi_Tab{}, pinned = true, status = .Running})
	append(&hs.tabs, core.Tab{id = 812, title = "Insights", kind = core.Atlas_View_Tab{view = .Insights}, pinned = true})
	hs.active_tab = 812
	core.session_panes_init(&hs)
	append(&state.open_sessions, hs)
	state.home, state.current_session, state.home_open = 81, 81, true
	esc :: proc() {e := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}; _ = atlas_page_event(&e)}

	cases := make([]core.Atlas_Wire_Case, 1, context.temp_allocator)
	cases[0] = ct_case("case_cut_000000000001", "observed")
	cases[0].core_stamped = true
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true

	atlas_cases_click({what = .Case_Fix_Preview, idx = 0})
	id, _ := ct_cmd(&h, "atlas_fix_session_preview")
	ct_reply(&h, id, `"ok":true,"data":{"case_id":"case_cut_000000000001","prompt":"p","prompt_hash":"h1","submits":false,"core_stamped":true,"target_kind":"deckhand","target_name":"pi","project_id":0,"suggested_project_id":5,"projects":[{"project_id":5,"label":"deckhand","remembered":true}]}`)
	_ = ct_render()
	for it in atlas_cases.kbd.items do testing.expectf(t, it.hit.what == .Case_Fix_Project_Pick || it.hit.what == .Case_Fix_Open || it.hit.what == .Case_Drawer_Close, "Tab stays in the drawer: %v", it.hit.what)
	testing.expect(t, ct_tab_to({what = .Case_Fix_Open}), "Tab reaches Open Fix Session")
	_ = ct_key(.ENTER)
	oid, _ := ct_cmd(&h, "atlas_fix_session_open")
	esc()
	testing.expect(t, atlas_fix_drawer_open(), "Esc keeps it while Open runs")
	ct_reply(&h, oid, `"ok":false,"error":"refused"`)
	_, _ = ct_cmd(&h, "atlas_fix_session_preview") // a refusal previews again (its reply goes nowhere once closed)
	esc()
	testing.expect(t, !atlas_fix_drawer_open(), "Esc closes it")

	// the focus was on a drawer button: once the drawer is gone, Enter presses nothing
	_ = ct_render()
	testing.expect(t, atlas_cases.kbd.has, "the focus is still on the hidden button")
	_ = ct_key(.ENTER)
	testing.expect(t, !atlas_cases.kbd.has, "dropped")
	testing.expect_value(t, len(ct_sent(&h)), 0)
	atlas_cases = {}
}

// Settings › Atlas & Learning: Auto-investigate (off by default) is the core's setting; a click sends
// set_atlas_auto_investigate and the switch moves only when the core's state says so.
@(test)
cases_auto_investigate_switch_follows_the_core :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	saved_state := state^
	defer {
		settings_page_off()
		state^ = saved_state
	}
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	state.home_open = true // Atlas is offered: its Settings page shows
	s := core.setting_by_id("atlas_auto_investigate")
	if !testing.expect(t, s != nil, "the registry row") do return
	testing.expect_value(t, s.label, "Auto-investigate")
	find :: proc() -> int {
		for it, k in spage.items do if it.do_ == .Toggle_Setting && it.action == "atlas_auto_investigate" do return k
		return -1
	}
	settings_page_open(.Atlas)
	shown := ct_texts(ui_layout(1600, 2400))
	testing.expectf(t, strings.contains(shown, "Auto-investigate") && strings.contains(shown, "At most one budgeted background"), "the row in Learning switches: %s", shown)
	k := find()
	if !testing.expect(t, k >= 0, "its switch") do return
	testing.expect(t, !state.settings.atlas_auto_investigate, "off by default")
	settings_page_click(k)
	_, q := ct_cmd(&h, "set_atlas_auto_investigate")
	testing.expect(t, strings.contains(q, `"on":true`), q)
	testing.expect(t, !state.settings.atlas_auto_investigate, "no change before the core's state")
	state.settings.atlas_auto_investigate = true // the core's state (a separate core's: its state stream)
	_ = ui_layout(1600, 2400)
	settings_page_click(find())
	_, q = ct_cmd(&h, "set_atlas_auto_investigate")
	testing.expect(t, strings.contains(q, `"on":false`), q)
}

// No overlap or clipping at the smallest window and wide: open, muted and closed rows, a finding
// and the Fix Session drawer, with long words.
@(test)
cases_layout_audit_narrow_and_wide :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	defer atlas_page_cleanup()
	long := "A very long Case title that keeps going so it has to wrap at the narrowest pane: Averyveryverylongwordwithoutanyspaces"
	cases := make([]core.Atlas_Wire_Case, 4, context.temp_allocator)
	cases[0] = {case_id = "case_mcp_000000000001", source_kind = "tool_problem", severity_tier = 1, status = "change_ready", linked_proposal_id = "p1", title = long, target_kind = "mcp", target_name = "blender-mcp-server-with-a-long-name", friction_minutes = 52, distinct_root_sessions = 3, distinct_projects = 2, counter_query = "detector=recurring_failure;key=mcp:blender:a-long-group-key", baseline_hits = 12, baseline_uses = 18, evidence_refs = []string{"sess_8879d3a3aaaa0000#14", "sess_941f68ebbbbb0000#6", "sess_3f21a904cccc0000#9"}, cause = long, last_finding_summary = long, last_confidence = "high", last_investigated_ts = 1}
	cases[1] = {case_id = "case_cut_000000000002", source_kind = "papercut", severity_tier = 2, status = "applied", title = long, target_kind = "deckhand", target_name = "pi-subagents", friction_minutes = 38, distinct_root_sessions = 2, core_stamped = true}
	cases[2] = {case_id = "case_mut_000000000003", source_kind = "papercut", severity_tier = 3, status = "observed", title = long, muted = true, mute_reason = long, mute_expires_ts = time.now()._nsec / 1_000_000_000 + 86400 * 5}
	cases[3] = {case_id = "case_ver_000000000004", source_kind = "skill_friction", severity_tier = 2, status = "verified", title = long, verified_summary = long}
	atlas_cases.list.cases = cases
	atlas_cases.list.curator_inventory = {skills = 140, agent_skills = 30, papercuts = 5, ts = 1}
	atlas_page.res[.Cases].loaded = true
	atlas_cases.show_muted, atlas_cases.show_closed = true, true
	atlas_drawer_set(Atlas_Drawer_Fix_Session{case_id = strings.clone("case_cut_000000000002")})
	atlas_cases.fix.has_preview = true
	atlas_cases.fix.project_id = 5
	projects := make([]core.Atlas_Wire_Fix_Session_Project, 1, context.temp_allocator)
	projects[0] = {project_id = 5, label = "a-project-with-a-rather-long-name", remembered = true}
	atlas_cases.fix.preview = {prompt = strings.concatenate({long, "\n", long, "\nshort line"}, context.temp_allocator), projects = projects}
	invs := make([dynamic]Atlas_Case_Inv, 0, 1, runtime.heap_allocator())
	refs := make([]core.Atlas_Wire_Investigation_Ref, 1, context.temp_allocator)
	refs[0] = {session_id = "sess_8879d3a3aaaa0000", from_turn = 14, to_turn = 15, verified = true}
	append(&invs, Atlas_Case_Inv{case_id = strings.clone("case_mcp_000000000001"), phase = .Done, result = {finding = {verdict = "real_problem", confidence = "high", summary = long, cause = long, evidence_refs = refs, fix = {kind = "fix_brief", target = "deckhand", content = long}}, routing = {outcome = "staged", kind = "fix_brief"}, finding_md_path = "/tmp/f.md", verified_citations = 1, total_citations = 1}})
	atlas_cases.invs = invs
	for w in ([]f32{px(CENTRE_MIN), 800, 2000}) {
		hgt: f32 = 9000
		ui_hit_reset()
		clay.SetLayoutDimensions({w, hgt})
		clay.BeginLayout()
		if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(hgt)}, layoutDirection = .TopToBottom}}) {
			atlas_view_pane_layout(.Insights, w)
		}
		cmds := clay.EndLayout(0)
		for b in audit(cmds, fmt.tprintf("insights cases %.0f", w), w, h = hgt) do testing.expectf(t, false, "%s", b)
		col := clay.GetElementData(clay.ID("atlas_content_col", u32(core.Atlas_View.Insights)))
		for name in ([]string{"atlas_case_card", "atlas_case_closed", "atlas_case_find"}) {
			for i in 0 ..< 4 {
				d := clay.GetElementData(clay.ID(name, u32(i)))
				if !d.found do continue
				testing.expectf(t, d.boundingBox.x >= col.boundingBox.x - 0.5 && d.boundingBox.x + d.boundingBox.width <= col.boundingBox.x + col.boundingBox.width + 0.5, "%s %d inside the column at %.0f", name, i, w)
			}
		}
		fd := clay.GetElementData(clay.ID("atlas_fix_drawer"))
		testing.expectf(t, fd.found && fd.boundingBox.x + fd.boundingBox.width <= col.boundingBox.x + col.boundingBox.width + 0.5, "the Fix Session drawer inside at %.0f", w)
	}
	atlas_drawer_clear()
	atlas_cases_cleanup()
}

@(test)
cases_observation_socket_lifecycle :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	old := core.state
	core.state = {current_session = 1, home = 1, home_open = true}
	s := core.Open_Session{id = 1, home = true, active_tab = 2}
	append(&s.tabs, core.Tab{id = 2, kind = core.Atlas_View_Tab{view = .Insights}})
	append(&core.state.open_sessions, s)
	defer { delete(s.tabs); delete(core.state.open_sessions); core.state = old }
	atlas_page.res[.Overview].loaded = true
	atlas_page.visible_views = {.Insights}
	reject := proc(h: ^CT_Harness, through: i64) {
		ct_send(h, fmt.tprintf(`{{"type":"case.reject","through_ns":%d}}`, through))
		atlas_page_sync()
	}
	result := proc(tick: i64, hits, step: int, fallback: bool) -> string {
		return fmt.tprintf(`"ok":true,"data":{{"observed_at":%d,"observed_tick_ns":%d,"step_s":%d,"step_fallback":%v,"cases":[{{"case_id":"case_err_000000000001","source_kind":"tool_problem","title":"Recurring error","status":"observed","severity_tier":2,"observed_hits":%d,"observed_days":2}}]}}`, time.time_to_unix(time.now()), tick, step, fallback, hits)
	}
	atlas_res_refresh(.Cases)
	initial, plain := ct_cmd(&h, "atlas_cases_list")
	testing.expect(t, !strings.contains(plain, `"evidence":true`))
	atlas_page.visible_views = {}
	atlas_page_sync() // opening coalesces behind the ordinary request
	ct_reply(&h, initial, `"ok":true,"data":{"cases":[]}`)
	id, opening := ct_cmd(&h, "atlas_cases_list")
	testing.expect(t, id != "" && strings.contains(opening, `"evidence":true`), "coalesced opening lost intent")
	held := time.tick_now()._nsec
	reject(&h, held) // scope changed while the old reply was outstanding
	ct_reply(&h, id, result(held, 99, 30, true))
	testing.expect(t, !strings.contains(ct_render(), "Case evidence") && len(ct_sent(&h)) == 0)
	atlas_insights_click({what = .Prob_Refresh})
	next, explicit := ct_cmd(&h, "atlas_cases_list")
	testing.expect(t, strings.contains(explicit, `"evidence":true`))
	_ = ct_sent(&h) // Rules and overview
	fresh := time.tick_now()._nsec
	ct_reply(&h, next, result(fresh, 4, 3, false))
	text := ct_render()
	for part in ([]string{"Case evidence", "4 indexed hits on 2 days", "14 days through", "all projects, default accounts at cutoff + pi", "Estimated step cost: 12.0 s total", "3.00 s/hit"}) {
		testing.expectf(t, strings.contains(text, part), "missing %s: %s", part, text)
	}
	reject(&h, held)
	testing.expect(t, strings.contains(ct_render(), "Case evidence") && len(ct_sent(&h)) == 0, "older rejection cannot revoke a successor")
	reject(&h, fresh)
	testing.expect(t, !strings.contains(ct_render(), "Case evidence") && len(ct_sent(&h)) == 0, "revoke an already visible snapshot without polling")
	core.state.atlas_pending += 1
	atlas_page_sync()
	auto, payload := ct_cmd(&h, "atlas_cases_list")
	testing.expect(t, auto != "" && !strings.contains(payload, `"evidence":true`), "automatic refresh requested evidence")
	ct_reply(&h, auto, result(time.tick_now()._nsec, 4, 3, false))
	testing.expect(t, !strings.contains(ct_render(), "Case evidence"), "ordinary reply must not opt in")
	atlas_res_refresh(.Cases, evidence = true)
	bound, _ := ct_cmd(&h, "atlas_cases_list")
	ct_reply(&h, bound, result(time.tick_now()._nsec, 4, 3, false))
	testing.expect(t, strings.contains(ct_render(), "4 indexed hits on 2 days"))
	// Hold an explicit request over the first native fallback read. A new
	// capture could arrive from a core that did not see the missing choice.
	atlas_res_refresh(.Cases, evidence = true)
	pending, _ := ct_cmd(&h, "atlas_cases_list")
	old_replica, old_frames := core.replica_process, core.app_frames_called
	core.replica_process = true
	defer {core.replica_process, core.app_frames_called = old_replica, old_frames}
	core.state.settings.claude_account_default = "/missing-synthetic-account"
	_ = core.claude_accounts(.Claude)
	fallback := core.atlas_case_rejected_through()
	testing.expect(t, fallback > fresh && !strings.contains(ct_render(), "Case evidence"))
	client_facts()
	facts := strings.join(ct_sent(&h), "", context.temp_allocator)
	testing.expect(t, strings.contains(facts, fmt.tprintf(`"case_reject_ns":%d`, fallback)) && !strings.contains(facts, "missing-synthetic-account"))
	during := time.tick_now()._nsec
	ct_reply(&h, pending, result(during, 77, 3, false))
	core.app_frames_called += 1
	_ = core.claude_accounts(.Claude)
	testing.expect(t, !strings.contains(ct_render(), "Case evidence"), "repeated fallback straddled a new core capture")
	client_facts()
	testing.expect(t, core.atlas_case_rejected_through() == fallback && len(ct_sent(&h)) == 0, "stable fallback sent another rejection")
	// Overlapping explicit requests still load ordinary Cases. Clearing one
	// unresolved choice must not lift the other harness's fallback.
	atlas_insights_click({what = .Prob_Refresh})
	first, first_payload := ct_cmd(&h, "atlas_cases_list")
	testing.expect(t, first != "" && !strings.contains(first_payload, `"evidence":true`), "requested evidence during Claude fallback")
	core.state.settings.codex_account_default = "/missing-synthetic-codex"
	_ = core.claude_accounts(.Codex)
	core.state.settings.claude_account_default = ""
	_ = core.claude_accounts(.Claude)
	atlas_insights_click({what = .Prob_Refresh})
	second, second_payload := ct_cmd(&h, "atlas_cases_list")
	testing.expect(t, second != "" && second != first && !strings.contains(second_payload, `"evidence":true`), "requested evidence during Codex fallback")
	ct_reply(&h, first, result(time.tick_now()._nsec, 78, 3, false))
	ct_reply(&h, second, result(time.tick_now()._nsec, 79, 3, false))
	testing.expect(t, len(atlas_cases.list.cases) == 1 && !strings.contains(ct_render(), "Case evidence"), "ordinary Cases without ambiguous counts")
	// The replica's settings can recover without its account list being read.
	// Cases Refresh alone must not clear either remembered fallback.
	core.state.settings.claude_account_default = "/missing-synthetic-account"
	_ = core.claude_accounts(.Claude)
	core.state.settings.claude_account_default, core.state.settings.codex_account_default = "", ""
	atlas_insights_click({what = .Prob_Refresh})
	still, cached := ct_cmd(&h, "atlas_cases_list")
	testing.expect(t, still != "" && !strings.contains(cached, `"evidence":true`))
	ct_reply(&h, still, result(time.tick_now()._nsec, 79, 3, false))
	testing.expect(t, strings.contains(ct_render(), "Refresh settings files"), "missing recovery action while the window still sees fallback")
	before_exit := time.tick_now()._nsec
	// Run the actual palette action. The Settings layout rebuilds account rows
	// for Claude and for detected Codex; never probe a real installation.
	{
		old_probe, old_facts := core.harness_installed_probe[.Codex], core.harness_facts_probe
		core.harness_installed_probe[.Codex] = proc() -> bool {return true}
		core.harness_facts_probe = proc() -> core.Harness_Facts {return {}}
		defer {
			core.harness_installed_probe[.Codex], core.harness_facts_probe = old_probe, old_facts
			core.harness_checklist_forget()
			sp_rows.built = false
		}
		action_run("settings_refresh")
		if !testing.expect(t, spage.open_op.active, "palette asked to show Settings") do return
		core.state.current_session = 0
		ct_reply(&h, spage.open_op.req_id, `"ok":true`)
		_ = settings_page_tick()
		testing.expect(t, settings_page_shown())
		core.app_frames_called += 1
		_ = ui_layout(1280, 900)
		testing.expect(t, !core.atlas_case_fallback_active() && core.atlas_case_rejected_through() > before_exit, "Settings did not recheck both defaults")
		settings_page_off()
		core.state.current_session = 1
	}
	// Reopening Cases cannot reuse a capture from before recovery.
	atlas_page_sync()
	retry, retry_payload := ct_cmd(&h, "atlas_cases_list")
	testing.expect(t, strings.contains(retry_payload, `"evidence":true`))
	ct_reply(&h, retry, result(before_exit, 80, 3, false))
	testing.expect(t, !strings.contains(ct_render(), "Case evidence"), "reused pre-recovery capture")
	testing.expect(t, !strings.contains(ct_render(), "Refresh settings files"), "recovery hint remained after verification")
	// Hold a genuinely opted-in reply across entry and recovery without a
	// change of effective directory. Neither old reply nor its capture revives.
	atlas_res_refresh(.Cases, evidence = true)
	aba_id, aba_cmd := ct_cmd(&h, "atlas_cases_list")
	testing.expect(t, strings.contains(aba_cmd, `"evidence":true`))
	core.state.settings.claude_account_default = "/missing-synthetic-account"
	_ = core.claude_accounts(.Claude)
	aba_tick := time.tick_now()._nsec
	core.state.settings.claude_account_default = ""
	_ = core.claude_accounts(.Claude)
	ct_reply(&h, aba_id, result(aba_tick, 81, 3, false))
	testing.expect(t, !strings.contains(ct_render(), "Case evidence"), "held reply escaped fallback ABA")
	atlas_res_refresh(.Cases, evidence = true)
	show, _ := ct_cmd(&h, "atlas_cases_list")
	ct_reply(&h, show, result(time.tick_now()._nsec, 4, 3, false))
	testing.expect(t, strings.contains(ct_render(), "4 indexed hits on 2 days"))
	core.replica_process = old_replica
	atlas_res_refresh(.Cases, evidence = true)
	_, _ = ct_cmd(&h, "atlas_cases_list")
	// Swap the transport without resetting the page. Stub only the dial, leaving
	// the reconnect success path and the native list load on the real client.
	client.lost = true
	cw.sock_destroy(&h.sock_win)
	cw.sock_destroy(&h.sock_core)
	if !testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &h.fds) == .OK) do return
	cw.sock_open(&h.sock_win, h.fds[0])
	cw.sock_open(&h.sock_core, h.fds[1])
	old_try := client_reconnect_try
	defer client_reconnect_try = old_try
	client_reconnect_try = proc() -> (why: string, final: bool) {client.lost = false; return "", false}
	client_core_tick()
	testing.expect(t, !atlas_page.res[.Cases].load.async.active && !strings.contains(ct_render(), "Case evidence"))
	reject(&h, held) // no automatic reload on reconnect
	testing.expect(t, !strings.contains(ct_render(), "Case evidence") && len(ct_sent(&h)) == 0)
	atlas_res_refresh(.Cases, evidence = true)
	new_id, _ := ct_cmd(&h, "atlas_cases_list")
	ct_reply(&h, new_id, result(time.tick_now()._nsec, 3, 30, true))
	text = ct_render()
	testing.expect(t, strings.contains(text, "90.0 s total") && strings.contains(text, "30 s/hit fallback"))
	atlas_cases_click({what = .Case_Investigate, idx = 0})
	_, q := ct_cmd(&h, "atlas_investigate")
	testing.expect(t, strings.contains(q, `"case_id":"case_err_000000000001"`) && !strings.contains(q, "observed") && !strings.contains(q, "account"))
	atlas_res_refresh(.Cases, evidence = true)
	expired, _ := ct_cmd(&h, "atlas_cases_list")
	ct_reply(&h, expired, fmt.tprintf(`"ok":true,"data":{{"observed_at":%d,"observed_tick_ns":%d,"step_s":30,"cases":[{{"status":"observed","observed_hits":3,"observed_days":2}}]}}`, time.time_to_unix(time.now()), time.tick_add(time.tick_now(), -15 * time.Minute)._nsec))
	testing.expect(t, !strings.contains(ct_render(), "Case evidence") && len(ct_sent(&h)) == 0)
}

// A rejected predecessor (even with a matching request id) cannot clear or
// replace a newer observation. The next genuinely empty sync does clear it.
@(test)
cases_observation_preserves_successor :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui()) do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h)) do return
	defer ct_end(&h)
	saved := ct_home_begin()
	defer ct_home_end(saved)
	state.settings.atlas_learns = true
	atlas_page.visible_views = {.Insights}
	atlas_res_refresh(.Cases, evidence = true)
	id, cmd := ct_cmd(&h, "atlas_cases_list")
	watch := atlas_cases.watch.id
	if !testing.expect(t, watch > 0 && strings.contains(cmd, `"case_watch"`)) do return
	ct_reply(&h, id, `"ok":true,"data":{"cases":[]}`)
	old := time.tick_now()._nsec
	ct_send(&h, fmt.tprintf(`{{"type":"case.reject","through_ns":%d}}`, old))
	for n in 1 ..= 3 {
		ct_send(&h, fmt.tprintf(`{{"type":"case.offer","watch":%d,"nonce":%d}}`, watch, n))
		reads := ct_sent(&h)
		if !testing.expect(t, len(reads) == 1 && reads[0] == core.window_msg_case(watch, i64(n))) do return
		tick := n == 2 ? old : time.tick_now()._nsec
		hits := n == 1 ? 4 : 0
		ct_send(&h, fmt.tprintf(`{{"type":"case.snapshot","watch":%d,"nonce":%d,"data":{{"observed_at":%d,"observed_tick_ns":%d,"step_s":3,"count":1,"total":1,"cases":[{{"case_id":"c","source_kind":"tool_problem","status":"observed","observed_hits":%d,"observed_days":2}}]}}}}`, watch, n, time.time_to_unix(time.now()), tick, hits))
		testing.expect(t, strings.contains(ct_render(), "4 indexed hits") == (n != 3))
	}
}

@(test)
cases_watch_recovery :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui()) do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h)) do return
	defer ct_end(&h)
	saved := ct_home_begin()
	defer ct_home_end(saved)
	state.settings.atlas_learns = true
	atlas_page.visible_views = {.Insights}
	atlas_res_refresh(.Cases, evidence = true)
	id, _ := ct_cmd(&h, "atlas_cases_list")
	ct_reply(&h, id, `"ok":true,"data":{"cases":[]}`)
	watch := atlas_cases.watch.id
	// The core resumed and synced before the replica observed the change.
	state.settings.learning_paused = true
	_ = atlas_page_tick()
	cutoff := time.tick_now()._nsec
	ct_send(&h, fmt.tprintf(`{{"type":"case.reject","through_ns":%d}}`, cutoff))
	tick := time.tick_now()._nsec
	state.settings.learning_paused = false
	_ = atlas_page_tick()
	ct_send(&h, fmt.tprintf(`{{"type":"case.offer","watch":%d,"nonce":1}}`, watch))
	reads := ct_sent(&h)
	if !testing.expect(t, len(reads) == 1 && reads[0] == core.window_msg_case(watch, 1)) do return
	sample :: proc(tick: i64, id := "c", hits := 5) -> string {
		return fmt.tprintf(`{{"observed_at":%d,"observed_tick_ns":%d,"step_s":3,"count":1,"total":1,"cases":[{{"case_id":"%s","source_kind":"tool_problem","status":"observed","observed_hits":%d,"observed_days":2}}]}}`, time.time_to_unix(time.now()), tick, id, hits)
	}
	data := sample(tick)
	ct_send(&h, fmt.tprintf(`{{"type":"case.snapshot","watch":%d,"nonce":1,"data":%s}}`, watch, data))
	testing.expect(t, strings.contains(ct_render(), "5 indexed hits"), "a post-resume capture predates replica receipt")
	// Refusal is not a scope change. Explicit Refresh may show the same capture.
	data = sample(time.tick_now()._nsec)
	atlas_res_refresh(.Cases, evidence = true)
	first, _ := ct_cmd(&h, "atlas_cases_list")
	ct_reply(&h, first, fmt.tprintf(`"ok":true,"data":%s`, data))
	testing.expect(t, strings.contains(ct_render(), "5 indexed hits"), "explicit after resume")
	atlas_cases_click({what = .Case_Investigate, idx = 0})
	inv, _ := ct_cmd(&h, "atlas_investigate")
	ct_reply(&h, inv, `"ok":false,"error":"refused"`)
	atlas_res_refresh(.Cases, evidence = true)
	second, _ := ct_cmd(&h, "atlas_cases_list")
	ct_reply(&h, second, fmt.tprintf(`"ok":true,"data":%s`, data))
	testing.expect(t, inv != "" && strings.contains(ct_render(), "5 indexed hits"), "refusal must not reject a valid capture")
	// A Refresh already on the wire may finish either side of a refusal.
	// It must show its own count, never the prior list or a retry.
	hits := 5
	for mute in ([]bool{false, true}) {
		for list_first in ([]bool{false, true}) {
			hits += 1
			atlas_res_refresh(.Cases, evidence = true)
			read, _ := ct_cmd(&h, "atlas_cases_list")
			fresh := fmt.tprintf(`"ok":true,"data":%s`, sample(time.tick_now()._nsec, hits = hits))
			atlas_cases_click({what = mute ? .Case_Mute : .Case_Investigate, idx = 0})
			action, _ := ct_cmd(&h, mute ? "atlas_case_mute" : "atlas_investigate")
			if !testing.expect(t, read != "" && action != "") do return
			if list_first do ct_reply(&h, read, fresh)
			testing.expect(t, !strings.contains(ct_render(), "Case evidence"), "pending action")
			ct_reply(&h, action, `"ok":false,"error":"refused"`)
			if !list_first do ct_reply(&h, read, fresh)
			testing.expectf(t, strings.contains(ct_render(), fmt.tprintf("%d indexed hits", hits)), "mute=%v list_first=%v", mute, list_first)
			testing.expect(t, len(ct_sent(&h)) == 0, "no extra read on refusal")
		}
	}
	// An unexpected pending result is not a definitive refusal. A successful
	// Mute must also revoke the overlapping list even if its reload fails.
	for accepted in ([]bool{false, true}) {
		atlas_res_refresh(.Cases, evidence = true)
		read, _ := ct_cmd(&h, "atlas_cases_list")
		atlas_cases_click({what = .Case_Mute, idx = 0})
		action, _ := ct_cmd(&h, "atlas_case_mute")
		ct_reply(&h, read, fmt.tprintf(`"ok":true,"data":%s`, sample(time.tick_now()._nsec)))
		ct_reply(&h, action, accepted ? `"ok":true,"data":{}` : `"ok":false,"pending":true`)
		if accepted {
			status, _ := ct_cmd(&h, "atlas_cases_list")
			testing.expect(t, status != "" && !strings.contains(ct_render(), "Case evidence"))
			ct_reply(&h, status, `"ok":false,"error":"unavailable"`)
		}
		testing.expect(t, !atlas_op_in_flight(.Case_Mute) && !strings.contains(ct_render(), "Case evidence"))
	}
	// The queued run loses its finished event. This must not block the list.
	atlas_res_refresh(.Cases, evidence = true)
	overlap, _ := ct_cmd(&h, "atlas_cases_list")
	atlas_cases_click({what = .Case_Investigate, idx = 0})
	pending, _ := ct_cmd(&h, "atlas_investigate")
	ct_reply(&h, pending, `"ok":true,"pending":true`, 100)
	ct_reply(&h, overlap, fmt.tprintf(`"ok":true,"data":%s`, sample(time.tick_now()._nsec)))
	reload, _ := ct_cmd(&h, "atlas_cases_list")
	testing.expect(t, reload != "" && !strings.contains(ct_render(), "Case evidence"), "queued run, stalled reload")
	ct_reply(&h, reload, `"ok":true,"data":{"cases":[]}`)
	for i in 0 ..= ATLAS_CASES_EARLY_MAX do atlas_cases_on_event(core.Finished_Event{request_id = 100 + u64(i)})
	watch = atlas_cases.watch.id
	ct_send(&h, fmt.tprintf(`{{"type":"case.offer","watch":%d,"nonce":2}}`, watch))
	reads = ct_sent(&h)
	testing.expect(t, len(reads) == 1 && reads[0] == core.window_msg_case(watch, 2), "lost completion blocked other Cases")
	ct_send(&h, fmt.tprintf(`{{"type":"case.snapshot","watch":%d,"nonce":2,"data":%s}}`, watch, sample(time.tick_now()._nsec, "other")))
	testing.expect(t, strings.contains(ct_render(), "5 indexed hits"), "the unrelated Case is shown")
}

@(test)
cases_watch_rapid_remount :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui()) do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h)) do return
	defer ct_end(&h)
	saved := ct_home_begin()
	deferred_init(&client.deferred)
	defer {
		core.replica_free(state, deferred_allocator(&client.deferred))
		deferred_release(&client.deferred)
		deferred_release(&client.deferred)
		for r in client.deferred.retired do delete(r)
		state^ = saved
	}
	state.settings.atlas_learns = true
	atlas_page.visible_views = {.Insights}
	atlas_res_refresh(.Cases, evidence = true)
	id, _ := ct_cmd(&h, "atlas_cases_list")
	ct_reply(&h, id, `"ok":true,"data":{"cases":[]}`)
	watch := atlas_cases.watch.id
	// Two replica frames before a single layout: leave Insights and return.
	away := state^
	away.current_session = 0
	for text in ([]string{core.state_full_json(&away), core.state_full_json(state)}) {
		_ = cw.sock_send(&h.sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)text)
	}
	_, _ = cw.sock_flush(&h.sock_core)
	client_io(50)
	atlas_page_sync()
	fresh, cmd := ct_cmd(&h, "atlas_cases_list")
	testing.expect(t, fresh != "" && strings.contains(cmd, `"case_watch"`) && atlas_cases.watch.id > watch, "visible again without a watch")
}

@(test)
cases_fix_investigation_is_private_and_transient :: proc(t: ^testing.T) {
	when ODIN_OS != .Darwin do return
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui()) do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h)) do return
	defer ct_end(&h)
	saved := ct_home_begin()
	defer ct_home_end(saved)
	state.settings.atlas_learns = true
	atlas_page.visible_views = {.Insights}
	fresh :: proc(h: ^CT_Harness, uses: int) -> i64 {
		atlas_res_refresh(.Cases, evidence = true)
		id, _ := ct_cmd(h, "atlas_cases_list")
		tick := time.tick_now()._nsec
		ct_reply(h, id, fmt.tprintf(`"ok":true,"data":{{"observed_at":%d,"observed_tick_ns":%d,"step_s":3,"count":2,"total":2,"cases":[{{"case_id":"case_err_000000000001","source_kind":"tool_problem","target_kind":"recurring_failure","status":"observed","observed_hits":3,"observed_days":2,"observed_opportunities":%d}},{{"case_id":"case_err_000000000002","source_kind":"tool_problem","target_kind":"recurring_failure","status":"observed","observed_hits":3,"observed_days":2,"observed_opportunities":4}}]}}`, time.time_to_unix(time.now()), tick, uses))
		return tick
	}
	_ = fresh(&h, 0)
	_ = ct_render()
	testing.expect(t, !ct_found("atlas_case_inv_fix", 0) && ct_found("atlas_case_inv", 0))
	old := Hit_Atlas{what = .Case_Investigate_Fix, idx = 0, uval = atlas_cases.revision}
	tick := fresh(&h, 6)
	text := ct_render()
	testing.expectf(t, strings.contains(text, "3 observed hits / 6 eligible calls") && ct_found("atlas_case_inv_fix", 0), "not offered: %s", text)
	atlas_cases_click(old)
	testing.expect(t, ct_none(&h, "case.investigate"))
	old.uval = atlas_cases.revision
	atlas_cases_click(old)
	id, payload := ct_cmd(&h, "case.investigate")
	if !testing.expect(t, id != "" && payload == core.window_msg_case_fix(id, "case_err_000000000001", atlas_cases.watch.id, tick)) do return
	atlas_cases_click(old)
	ct_send(&h, fmt.tprintf(`{{"type":"case.result","watch":%d,"id":%q,"request_id":91,"result":{{"ok":true,"pending":true,"data":{{"case_id":"case_err_000000000001","position":0}}}}}}`, atlas_cases.watch.id, id))
	testing.expect(t, len(ct_sent(&h)) == 0, "no duplicate submit or implicit list reload")
	answer := strings.concatenate({fmt.tprintf(`{{"type":"case.finished","watch":%d,`, atlas_cases.watch.id), `"request_id":91,"result":{"ok":true,"data":{"case_id":"case_err_000000000001","finding":{"verdict":"real_problem","summary":"Scoped diagnosis","evidence_refs":[{"session_id":"sess_8879d3a3aaaa0000","from_turn":2,"to_turn":2,"why":"matched failure","verified":true}],"fix":{"kind":"fix_brief","content":"Suggested change"}},"routing":{"outcome":"unverified"}}}}`}, context.temp_allocator)
	append(&atlas_cases.invs, Atlas_Case_Inv{case_id = strings.clone("case_err_000000000002"), phase = .Queued, request_id = 92, fix_capture = tick, fix_revision = atlas_cases.revision, fix_watch = atlas_cases.watch.id})
	ct_send(&h, fmt.tprintf(`{{"type":"case.finished","watch":%d,"request_id":92,"result":{{"ok":false,"error":"uncited"}}}}`, atlas_cases.watch.id))
	testing.expect(t, ct_none(&h, "atlas_cases_list"), "failed Fix A reloaded B")
	ct_send(&h, answer)
	shown := ct_render()
	for part in ([]string{"Temporary Fix investigation", "unverified", "not tracked", "Scoped diagnosis", "Suggested change", "Hit at turn 2: matched failure", "sess_8879d3a3#2"}) do testing.expectf(t, strings.contains(shown, part), "missing %s: %s", part, shown)
	testing.expect(t, !strings.contains(shown, "Open finding"))
	atlas_cases.invs[1].phase = .Queued
	ct_send(&h, fmt.tprintf(`{{"type":"case.finished","watch":%d,"request_id":92,"result":{{"ok":false,"error":"uncited"}}}}`, atlas_cases.watch.id))
	testing.expect(t, ct_none(&h, "atlas_cases_list") && strings.contains(ct_render(), "Scoped diagnosis"), "failure invalidated a completed sibling")
	testing.expect(t, !ct_found("atlas_case_admit", 0), "older Core: no token")
	// Without a separate Core even a token alone must never select ordinary Investigate.
	client.sock = nil
	a: Client_Async
	_, ready, why := client_async_start(&a, core.Atlas_Investigate{case_id = "case_err_000000000001"}, admit_token = 73)
	client.sock = &h.sock_win
	testing.expect(t, !ready && !a.active && why == LOST_NOTE)
	for trial, j in ([]string{"nothing_to_do", "benign", "revision", "expire", "reconnect", "wrong watch", "refuse", "save", "offer", "burst", "sibling", "watch", "lost", "timeout", "focus"}) {
		tick = fresh(&h, 6)
		watch := atlas_cases.watch.id
		rid := 101 + j
		atlas_cases_click({what = .Case_Investigate_Fix, idx = 0, uval = atlas_cases.revision})
		id, _ = ct_cmd(&h, "case.investigate")
		if !testing.expectf(t, id != "", "missing investigation: %s", trial) do return
		if trial == "wrong watch" {
			ct_send(&h, fmt.tprintf(`{{"type":"case.result","watch":%d,"id":%q,"request_id":%d,"result":{{"ok":true,"pending":true}}}}`, watch+1, id, rid))
			testing.expect(t, atlas_cases.invs[0].phase == .Failed, "a mismatched investigation reply cannot queue a run")
			continue
		}
		ct_reply(&h, id, `"ok":true,"pending":true`, u64(rid))
		verdict := trial == "benign" ? trial : "real_problem"
		kind := trial == "nothing_to_do" ? trial : "fix_brief"
		ct_send(&h, fmt.tprintf(`{{"type":"case.finished","watch":%d,"request_id":%d,"result":{{"ok":true,"data":{{"case_id":"case_err_000000000001","admit_token":73,"finding":{{"verdict":%q,"summary":"Diagnosis","fix":{{"kind":%q,"content":"Suggestion"}}}},"routing":{{"outcome":"unverified"}}}}}}}}`, watch, rid, verdict, kind))
		shown = ct_render()
		if trial == "nothing_to_do" || trial == "benign" {
			testing.expect(t, !ct_found("atlas_case_admit", 0) && strings.contains(shown, "Diagnosis"))
			continue
		}
		if !testing.expectf(t, ct_found("atlas_case_admit", 0) && strings.contains(shown, "Save as Finding"), "missing action: %s", shown) do return
		click := Hit_Atlas{what = .Case_Admit, idx = 0, sub = rid, uval = atlas_cases.revision}
		stale := click
		stale.uval -= 1
		atlas_cases_click(stale)
		stale = click
		stale.sub -= 1
		atlas_cases_click(stale)
		testing.expect(t, ct_none(&h, "case.admit"), "no automatic or stale admission")
		if trial == "revision" || trial == "expire" || trial == "reconnect" {
			if trial == "revision" do atlas_cases.revision += 1
			if trial == "expire" do atlas_cases.list.observed_at -= 901
			if trial == "reconnect" do atlas_cases_reattached()
			_ = atlas_cases_tick()
			atlas_cases_click(click)
			testing.expect(t, atlas_cases.invs[0].result.admit_token == 0 && ct_none(&h, "case.admit"))
			continue
		}
		if !testing.expectf(t, ct_tab_to(click), "Tab missed Save as Finding: %s", trial) do return
		if trial == "focus" {
			// A restarted Core can reuse the run id on another Case. The
			// previous layout's keyboard focus must not become its consent.
			atlas_cases_reattached()
			_ = fresh(&h, 6)
			atlas_cases_click({what = .Case_Investigate_Fix, idx = 1, uval = atlas_cases.revision})
			id, _ = ct_cmd(&h, "case.investigate")
			ct_reply(&h, id, `"ok":true,"pending":true`, u64(rid))
			ct_send(&h, fmt.tprintf(`{{"type":"case.finished","watch":%d,"request_id":%d,"result":{{"ok":true,"data":{{"case_id":"case_err_000000000002","admit_token":74,"finding":{{"verdict":"real_problem","fix":{{"kind":"fix_brief","content":"Another change"}}}},"routing":{{"outcome":"unverified"}}}}}}}}`, atlas_cases.watch.id, rid))
			_ = ct_render()
			testing.expect(t, ct_found("atlas_case_admit", 1) && ct_key(.SPACE) && ct_none(&h, "case.admit") && !atlas_cases.kbd.has, "focus transferred to another Case after restart")
			continue
		}
		testing.expect(t, ct_key(trial == "save" ? .SPACE : .ENTER))
		id, payload = ct_cmd(&h, "case.admit")
		atlas_cases_click(click)
		if !testing.expectf(t, id != "" && payload == core.window_msg_case_admit(id, "case_err_000000000001", watch, tick, 73) && ct_none(&h, "case.admit"), "single flight: %s", payload) do return
		result := trial == "refuse" ? `"ok":false,"error":"Finding already exists"` : `"ok":true,"data":{"case_id":"case_err_000000000001","finding_id":"f_0123456789ab"}`
		reply := fmt.tprintf(`{{"type":"case.result","id":%q,"watch":%d,"result":{{%s}}}}`, id, watch, result)
		offer := fmt.tprintf(`{{"type":"case.offer","watch":%d,"nonce":1}}`, watch)
		switch trial {
		case "offer": ct_send(&h, offer)
		case "burst":
			// One receive turn: the success is buffered before the new offer.
			_ = cw.sock_send(&h.sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)reply)
			ct_send(&h, offer)
		case "sibling":
			atlas_cases_click({what = .Case_Investigate, idx = 1})
			sibling, _ := ct_cmd(&h, "atlas_investigate")
			testing.expect(t, sibling != "")
			ct_reply(&h, sibling, `"ok":false,"error":"busy"`)
		case "watch":
			_ = fresh(&h, 6)
			testing.expect(t, watch != atlas_cases.watch.id)
		case "lost", "timeout":
			if trial == "lost" do client.lost = true
			else do atlas_cases.invs[0].async.sent_at = time.tick_add(time.tick_now(), -ATLAS_ACTION_TIMEOUT)
			_ = atlas_page_tick()
			client.lost = false
			if trial == "timeout" do ct_send(&h, reply) // late success must be ignored
			unconfirmed :: "Save not confirmed. Refresh Findings to check."
			testing.expectf(t, !atlas_cases.invs[0].async.active && atlas_cases.invs[0].err == unconfirmed && strings.contains(ct_render(), unconfirmed) && ct_none(&h, "loop_findings_list"), "%s: missing unconfirmed-save warning", trial)
			continue
		}
		if trial != "burst" {
			testing.expectf(t, strings.contains(ct_render(), "Saving Finding…"), "%s: lost in-flight save", trial)
			ct_send(&h, reply)
		}
		shown = ct_render()
		testing.expect(t, !ct_found("atlas_case_admit", 0))
		if trial == "refuse" {
			testing.expect(t, ct_none(&h, "loop_findings_list") && !strings.contains(shown, "Saved as Finding"))
			testing.expect(t, strings.contains(shown, "Finding already exists") && strings.contains(shown, "Diagnosis"))
			continue
		}
		confirmed :: "Saved as Finding f_0123456789ab"
		read, _ := ct_cmd(&h, "loop_findings_list")
		testing.expectf(t, read != "" && atlas_cases.invs[0].admitted_finding_id == "f_0123456789ab" && strings.contains(shown, confirmed) && !strings.contains(shown, "not tracked"), "%s: missing confirmation or Findings refresh", trial)
		if read != "" do ct_reply(&h, read, `"ok":true,"data":{"findings":[]}`)
		if trial == "save" {
			atlas_cases.list.observed_at -= 901
			_ = atlas_page_tick()
			testing.expect(t, strings.contains(ct_render(), confirmed) && atlas_cases.invs[0].phase == .Done, "expiry turned a saved Finding into a failure")
			_ = fresh(&h, 6)
			shown = ct_render()
			testing.expect(t, strings.contains(shown, confirmed) && !strings.contains(shown, "Observation changed") && !strings.contains(shown, "Diagnosis"), "refresh must preserve only the receipt, not stale evidence")
		}
	}
	_ = fresh(&h, 4)
	testing.expect(t, !strings.contains(ct_render(), "Scoped diagnosis"))
	old.uval = atlas_cases.revision
	atlas_cases_click(old)
	id, _ = ct_cmd(&h, "case.investigate")
	ct_reply(&h, id, `"ok":true,"pending":true`, 91)
	_ = fresh(&h, 6)
	ct_send(&h, answer)
	testing.expect(t, !strings.contains(ct_render(), "Scoped diagnosis"), "late completion attached to a different observation")
	client.hidden = true
	atlas_cases_watch_check()
	_ = ct_render()
	testing.expect(t, !ct_found("atlas_case_inv_fix", 0) && ct_found("atlas_case_inv", 0))
}

@(test)
cases_findings_reconnect_preserves_failed_and_interrupted_reads :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	atlas_res_refresh(.Findings)
	id, _ := ct_cmd(&h, "loop_findings_list")
	ct_reply(&h, id, `"ok":false,"error":"cannot read findings.json"`)
	testing.expect(t, strings.contains(ct_render(), "cannot read findings.json"))
	atlas_cases_reattached()
	testing.expect(t, strings.contains(ct_render(), "connection changed"), "a failed load is not an empty list")
	atlas_insights_click({what = .Prob_Refresh})
	id, _ = ct_cmd(&h, "loop_findings_list")
	testing.expect(t, id != "", "Refresh retries the load")
	atlas_cases_reattached()
	testing.expect(t, strings.contains(ct_render(), "connection changed"), "an interrupted load is not an empty list")
}

@(test)
cases_finding_diff_links :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	@(static) opened: string
	opened = ""
	old := win_os.open_url
	defer win_os.open_url = old
	win_os.open_url = proc(url: string) -> bool {opened = url; return true}
	atlas_res_refresh(.Findings)
	id, _ := ct_cmd(&h, "loop_findings_list")
	ct_reply(&h, id, `"ok":true,"data":{"findings":[{"id":"f_0123456789ab","v":4,"title":"Retry loop","group":"active","attempts":[
		{"n":1,"pr":{"number":7,"url":"https://github.com/o/r/pull/7"}},
		{"n":2,"pr":{"number":8,"url":"https://github.com/o/../pull/8"}},
		{"n":3,"pr":{"number":9,"url":"javascript:alert(1)"}}]}]}`)
	rev := atlas_cases.findings.revision
	atlas_page_click({what = .Finding_Details, uval = rev})
	_ = ct_render()
	testing.expect(t, ct_found("finding_diff", 0))
	atlas_page_click({what = .Finding_Diff, uval = rev})
	testing.expect_value(t, opened, "https://github.com/o/r/pull/7/files")
	opened = ""
	for i in 1 ..= 2 {
		testing.expect(t, !ct_found("finding_diff", i), "no unsafe link rendered")
		atlas_page_click({what = .Finding_Diff, sub = i, uval = rev})
		testing.expect_value(t, opened, "")
	}
}

@(test)
cases_finding_owner_decisions :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	atlas_insights_click({what = .Prob_Refresh})
	id, read := ct_cmd(&h, "loop_findings_list")
	if !testing.expect(t, id != "" && strings.contains(read, `"include_closed":true`), read) do return
	ct_reply(&h, id, `"ok":true,"data":{"reasons":["wrong_fix"],"findings":[
		{"id":"f_0123456789ab","case_id":"case_test_0123456789ab","v":2,"group":"active","status":"found","title":"Retry loop","cause":"Timeout","change":"Back off","target":{"key":"poll:build","tools":["build"],"filters":{"role":"worker"}},"actions":["later","not_this"]},
		{"id":"f_abcde0123456","v":4,"title":"Already handled","group":"dismissed","actions":["restore"]}]}`)
	shown := ct_render()
	for text in ([]string{"Retry loop", "Later", "Not this", "Dismissed (1)"}) do testing.expect(t, strings.contains(shown, text), text)
	for text in ([]string{"Already handled", "Fix it", "Merge", "Keep", "End tracking"}) do testing.expect(t, !strings.contains(shown, text), text)
	rev := atlas_cases.findings.revision
	atlas_page_click({what = .Finding_Details, uval = rev})
	shown = ct_render()
	for text in ([]string{"Timeout", "poll:build", "worker", "Back off"}) do testing.expect(t, strings.contains(shown, text), text)
	atlas_page_click({what = .Finding_Action, sub = 1, uval = rev})
	testing.expect(t, strings.contains(ct_render(), "wrong fix"))
	testing.expect(t, ct_none(&h, "loop_finding_decide"), "inspection and opening a picker are read only")
	atlas_page_click({what = .Finding_Note, uval = rev})
	_, focus := ct_cmd(&h, "set_focus")
	if !testing.expect(t, strings.contains(focus, `"atlas_input"`), focus) do return
	old_focus := state.focus_widget
	defer state.focus_widget = old_focus
	state.focus_widget = "atlas_input" // the separate core's focus echo
	field, _, _ := focused_field()
	if !testing.expect(t, field != nil, "the optional note takes keyboard input") do return
	tf_insert(field, "try caching")
	hit := Hit_Atlas{what = .Finding_Reason, uval = rev}
	atlas_page_click(hit)
	sent: string
	id, sent = ct_cmd(&h, "loop_finding_decide")
	for arg in ([]string{`"v":2`, `"id":"f_0123456789ab"`, `"kind":"not_this"`, `"reason":"wrong_fix"`, `"note":"try caching"`}) do testing.expect(t, strings.contains(sent, arg), sent)
	atlas_page_click(hit)
	testing.expect(t, ct_none(&h, "loop_finding_decide"), "one pending decision")
	ct_reply(&h, id, `"ok":false,"error":"changed since you looked"`)
	testing.expect(t, strings.contains(toast.text, "changed since you looked"), toast.text)
	id, _ = ct_cmd(&h, "loop_findings_list")
	ct_reply(&h, id, `"ok":true,"data":{"findings":[{"id":"f_0123456789ab","v":3,"title":"Retry loop","group":"put_off","actions":["restore"]}]}`)
	atlas_page_click({what = .Finding_Action, uval = rev})
	testing.expect(t, ct_none(&h, "loop_finding_decide"), "old controls cannot act on a refreshed row")
	rev = atlas_cases.findings.revision
	atlas_page_click({what = .Finding_Group, uval = rev})
	testing.expect(t, strings.contains(ct_render(), "Restore"))
	atlas_page_click({what = .Finding_Action, uval = rev})
	id, sent = ct_cmd(&h, "loop_finding_decide")
	testing.expect(t, strings.contains(sent, `"kind":"restore"`) && strings.contains(sent, `"v":3`), sent)
	ct_reply(&h, id, `"ok":true`)
	id, _ = ct_cmd(&h, "loop_findings_list")
	testing.expect(t, id != "", "reload after decision")
	atlas_cases_reattached()
	atlas_page_click({what = .Finding_Action, uval = rev})
	testing.expect(t, !strings.contains(ct_render(), "Retry loop") && ct_none(&h, "loop_finding_decide"), "reconnect drops old cards")
}

// 1) .Proposal_Triage .Timed_Out disarms the selected linked patch so Apply patch is not left armed.
// 2) Split-pane visible-but-unfocused Inbox reloads .Proposals when triage returns {approved:true, warning:"..."}.
@(test)
cases_inbox_patch_triage_timeout_and_split_reload :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	saved := ct_home_begin()
	defer ct_home_end(saved)
	hs := core.home_session()
	side := core.pane_split(hs, hs.focused_pane, .Right)
	_ = core.pane_move_tab(hs, 812, side)
	core.session_show_tab(hs, 811)
	atlas_page.tab = .Inbox
	atlas_page.visible_views = {.Inbox, .Insights}
	LINKED :: `{"proposals":[{"id":"p","case_id":"case","kind":"skill_patch","skill_name":"widget","skill_op":"append_step","current_body_hash":"base","patch_review":"pin1","patch_diff":["+ 2. Run test."],"case":{"case_id":"case","status":"change_ready","links_proposal":true}}]}`

	// (a) Timeout disarms the selected linked patch.
	atlas_proposals_apply({ok = true, data = LINKED})
	atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
	testing.expect_value(t, atlas_page.inbox_selected_id, "p")
	atlas_page_click(atlas_proposal_hit(.Proposal_Approve, 0))
	id, _ := ct_cmd(&h, "proposal_approve")
	if !testing.expect(t, id != "" && len(atlas_page.ops) == 1, "approve in flight") do return
	atlas_page.ops[0].async.sent_at = time.Tick{_nsec = time.tick_now()._nsec - i64(ATLAS_ACTION_TIMEOUT + time.Second)}
	_ = atlas_page_tick()
	testing.expect(t, atlas_page.inbox_selected == -1 && atlas_page.inbox_selected_id == "", "timeout must disarm linked patch")
	_ = ct_sent(&h)

	// (b) Split-pane visible-but-unfocused Inbox reloads .Proposals on partial-outcome warning.
	atlas_load_clear(&atlas_page.res[.Proposals].load)
	atlas_load_clear(&atlas_page.res[.Cases].load)
	atlas_proposals_apply({ok = true, data = LINKED})
	atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
	atlas_page_click(atlas_proposal_hit(.Proposal_Approve, 0))
	id, _ = ct_cmd(&h, "proposal_approve")
	if !testing.expect(t, id != "", "second approve in flight") do return
	// User focuses Insights pane while Inbox remains visible in the split pane.
	core.pane_focus(hs, side)
	atlas_page.tab = .Insights
	atlas_page.visible_views = {.Inbox, .Insights}
	ct_reply(&h, id, `"ok":true,"data":{"approved":true,"id":"p","kind":"skill_patch","warning":"Skill saved (change #7), but Case not updated."}`)
	reload_id, _ := ct_cmd(&h, "proposal_list")
	testing.expect(t, reload_id != "", "visible-but-unfocused Inbox must reload .Proposals after partial-outcome warning")
	testing.expect(t, atlas_page.inbox_selected == -1 && atlas_page.inbox_selected_id == "", "partial-outcome warning disarms linked patch")
}

// Blocked skill_patch recovery instructions (PATCH_INTERRUPTED / PATCH_CONFLICT) must not be
// truncated at 2 lines on narrow split panes (360pt).
@(test)
cases_inbox_patch_error_untruncated_narrow_pane :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	saved := ct_home_begin()
	defer ct_home_end(saved)
	core.session_show_tab(core.home_session(), 811)
	atlas_page.tab = .Inbox
	atlas_page.visible_views = {.Inbox}

	cases := []string{
		"Interrupted patch: cannot verify the saved change. Check the skill and Activity & Audit before choosing Not now.",
		"A matching skill edit is already waiting. Review the existing card or choose Not now before investigating again.",
	}
	for msg in cases {
		atlas_proposals_apply({ok = true, data = fmt.tprintf(`{{"proposals":[{{"id":"p","case_id":"case","kind":"skill_patch","skill_name":"widget","patch_error":%q,"stale":true}}]}}`, msg)})
		shown := ct_render(360, 1600, .Inbox)
		flat, _ := strings.replace_all(shown, "\n", " ", context.temp_allocator)
		testing.expectf(t, strings.contains(flat, msg) && !strings.contains(shown, "…"), "360pt narrow pane must show full recovery text %q without truncation; got:\n%s", msg, shown)
	}
}

// An intervening proposal_list reply bumping inbox_revision with the unchanged pre-decision card
// still selected must not skip disarming when the in-flight Proposal_Triage reply lands.
@(test)
cases_inbox_patch_triage_disarms_after_intervening_list :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: CT_Harness
	if !testing.expect(t, ct_begin(&h), "socketpair") do return
	defer ct_end(&h)
	saved := ct_home_begin()
	defer ct_home_end(saved)
	core.session_show_tab(core.home_session(), 811)
	atlas_page.tab = .Inbox
	atlas_page.visible_views = {.Inbox}

	LINKED :: `{"proposals":[{"id":"p","case_id":"case","kind":"skill_patch","skill_name":"widget","skill_op":"append_step","current_body_hash":"base","patch_review":"pin1","patch_diff":["+ 2. Run test."],"case":{"case_id":"case","status":"change_ready","links_proposal":true}}]}`
	atlas_proposals_apply({ok = true, data = LINKED})
	atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
	testing.expect_value(t, atlas_page.inbox_selected_id, "p")
	rev_before := atlas_page.inbox_revision
	atlas_page_click(atlas_proposal_hit(.Proposal_Approve, 0))
	id, _ := ct_cmd(&h, "proposal_approve")
	if !testing.expect(t, id != "", "approve in flight") do return

	// Intervening proposal_list arrives with the exact same unchanged card, bumping inbox_revision
	// while keeping the linked patch selected.
	atlas_proposals_apply({ok = true, data = LINKED})
	testing.expect(t, atlas_page.inbox_revision != rev_before && atlas_page.inbox_selected_id == "p", "intervening list bumped revision with unchanged card selected")

	// Triage completes cleanly; even though revision changed, the card must be disarmed.
	ct_reply(&h, id, `"ok":true,"data":{"approved":true,"id":"p","kind":"skill_patch","case_id":"case"}`)
	testing.expect(t, atlas_page.inbox_selected == -1 && atlas_page.inbox_selected_id == "", "triage completion must disarm even after intervening proposal_list bumped revision")
}
