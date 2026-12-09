package main

// Harness v3 (PR 7b), the window's Inbox side:
//   - the Harness Health banner (only while paused, above every Atlas tab) and its Retry reply;
//   - the Receipts strip (only with a measured receipt);
//   - one card shape for every proposal kind, with evidence chips that read the cited turns;
//   - what an Approve's reply says (a fix brief has no undo; a cleanup with nothing left is not an error);
//   - the honest empty state;
//   - no overlap or clipping at the smallest window and a wide one.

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

// ---- fixtures ----

@(private = "file")
V3_REFS := []string{"sess_8879d3a3aaaabbbb#14", "sess_941f68ebccccdddd#6"}
@(private = "file")
V3_ITEMS := []string{"skill:old-one:3:", "archive:mem_55555555:1:recall/lesson.md"} // as curator_sweep writes them
@(private = "file")
V3_DIFF := []string{"  ## Error Recovery", "+ - Unresolved MCP selector: verify live server metadata first."}

@(private = "file")
V3_FIX_DELIVERY :: "Fix Brief ready: open a pre-filled Fix Session (never auto-submitted). Approve once it is fixed: Deckhand verifies it over 7-14 days and may reopen it." // the core's (pending_proposals.odin)

@(private = "file")
v3_case :: proc() -> core.Atlas_Wire_Proposal_Case {
	return {
		case_id = "case_pc_0123456789ab", status = "change_ready", title = "Adopted agents disappear", friction_minutes = 38.2,
		distinct_root_sessions = 2, distinct_projects = 2, evidence_refs = V3_REFS, target_kind = "deckhand", target_name = "pi-subagents",
		core_stamped = true, counter_query = "bash:git push", baseline_hits = 9, baseline_uses = 20, watching = "bash:git push (baseline: 9 in 20 runs)",
	}
}

// One card of every kind the Inbox shows.
@(private = "file")
v3_fill_proposals :: proc() {
	_ = atlas_prop_reset_arena()
	now := time.time_to_unix(time.now())
	add :: proc(p: core.Atlas_Wire_Proposal) {append(&atlas_page.proposals, p)}
	add({id = "p-fix", kind = "fix_brief", case_id = "case_pc_0123456789ab", summary = "Adopted custom subagents disappear from pi-subagents", seen_sessions = 1, created_ts = now - 3 * 3600,
		delivery = V3_FIX_DELIVERY,
		payload = {fix_target_kind = "deckhand", fix_target_name = "deckhand", fix_core_stamped = true, fix_cause = "Deckhand moved blender-artist.md out of the agents folder",
			fix_suggested_data = "Load custom agents from agents/ too", fix_evidence_refs = V3_REFS},
		linked_case = v3_case()})
	add({id = "p-patch", kind = "skill_patch", summary = "Add recovery step for blender MCP selector cache mismatch", seen_sessions = 3, created_ts = now - 86400,
		skill_name = "art-studio", skill_op = "append_recovery", skill_base_version = 6, current_body_hash = "abc123", patch_diff = V3_DIFF,
		payload = {skill_name = "art-studio", skill_base_version = 6}})
	add({id = "p-rule", kind = "rule_proposal", summary = "Allow force-push to feature branches", why = "You force-pushed after a rebase twice.", seen_sessions = 1, created_ts = now - 600,
		payload = {rule_text = "- Force-push is fine on your own feature branches.", rule_target = "global:AGENTS.md", rule_safety_loosening = true}})
	add({id = "p-lesson", kind = "triggered_lesson", summary = "Lesson on a git push error", seen_sessions = 2, created_ts = now - 7200,
		payload = {trigger_kind = "err_sig", trigger_key = "git-push-rejected", mem_text = "Pull before pushing.", project_tag = "deckhand"}})
	add({id = "p-hyg", kind = "hygiene_cleanup", summary = "Archive 2 of 5 unused item(s) (60 days, 0 uses)", seen_sessions = 1, created_ts = now - 60,
		payload = {cleanup_op = "archive_stale", cleanup_preview = "2 of 5 unused items on this card", cleanup_items = V3_ITEMS}})
	add({id = "p-mem", kind = "memory", summary = "Prefer 2-space indentation", why = "You corrected indentation twice.", mem_text = "Prefer 2-space indentation",
		mem_kind = "preference", mem_target = "user", seen_sessions = 3, target_file = "USER.md", delivery = "If you turn this on: every agent reads this note at the start of each session, in all projects.", created_ts = now - 300})
	atlas_page.res[.Proposals].loaded = true
	atlas_page.res[.Rules].loaded = true
	atlas_page.res[.Mods].loaded = true
}

@(private = "file")
v3_texts :: proc(cmds_in: clay.ClayArray(clay.RenderCommand)) -> string {
	cmds := cmds_in
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< cmds.length {
		rc := clay.RenderCommandArray_Get(&cmds, i)
		if rc.commandType != .Text do continue
		strings.write_string(&b, string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length]))
		strings.write_byte(&b, ' ')
	}
	return strings.to_string(b)
}

// The Inbox view alone, laid out at width w (no window chrome).
@(private = "file")
v3_inbox_layout :: proc(w: f32) -> string {
	clay.SetLayoutDimensions({w, 4000})
	clay.BeginLayout()
	if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(4000)}}}) {
		atlas_view_pane_layout(.Inbox, w)
	}
	return v3_texts(clay.EndLayout(0))
}

// ---- a fake separate core (a socketpair), as ui_pr6_test.odin's ----

@(private = "file")
V3_Harness :: struct {
	fds:          [2]posix.FD,
	sock_win:     cw.Sock_Transport,
	sock_core:    cw.Sock_Transport,
	saved_client: Client,
	saved_toast:  type_of(toast),
}

@(private = "file")
v3_begin :: proc(h: ^V3_Harness) -> bool {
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
v3_end :: proc(h: ^V3_Harness) {
	heap := runtime.heap_allocator()
	atlas_page_cleanup()
	picker_close()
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

@(private = "file")
v3_cmd :: proc(h: ^V3_Harness, want: string) -> (id, payload: string) {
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

@(private = "file")
v3_none :: proc(h: ^V3_Harness, want: string) -> bool {
	needle := fmt.tprintf(`"type":"%s"`, want)
	for _ in 0 ..< 8 {
		cw.sock_wait(&h.sock_core, 20)
		f, err := cw.sock_recv(&h.sock_core, context.temp_allocator)
		if err != .None do break
		if strings.contains(string(f.payload), needle) do return false
	}
	return true
}

// Replies to id with result's members (`"ok":true,"data":{…}`), plus a request id when not 0.
@(private = "file")
v3_reply :: proc(h: ^V3_Harness, id, result: string, request_id: u64 = 0) {
	rq := request_id != 0 ? fmt.tprintf(`,"request_id":%d`, request_id) : ""
	payload := fmt.tprintf(`{{"type":"result","id":"%s"%s,"result":{{%s}}}}`, id, rq, result)
	_ = cw.sock_send(&h.sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload)
	_, _ = cw.sock_flush(&h.sock_core)
	client_io(50)
	_ = atlas_page_tick()
}

// ---- the card, per kind ----

@(test)
atlas_v3_cards_render_every_kind :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	defer atlas_page_cleanup()
	v3_fill_proposals()
	text := v3_inbox_layout(2000)
	for want in ([]string{
		// kind tags (the browser's words)
		"Fix brief", "Skill patch", "Rule", "Triggered lesson", "Hygiene cleanup", "Memory note",
		// header: target · cost · age
		"deckhand · 38 min across 2 sessions (2 repos)", "3h ago", "art-studio (v6 → v7) · came up in 3 sessions", "global AGENTS.md",
		// title, cause and the kind's body
		"Adopted custom subagents disappear from pi-subagents", "Cause: Deckhand moved blender-artist.md out of the agents folder",
		"Suggested fix (from the investigation, not verified):", "Load custom agents from agents/ too",
		"+ - Unresolved MCP selector: verify live server metadata first.",
		"⚠ Loosens a safety rule", "+ - Force-push is fine on your own feature branches.",
		"Shown when an error matches git-push-rejected:", "+ Pull before pushing.",
		"Archive 2 of 5 unused item(s)", "• Archive unused skill old-one", "• Archive note ^mem_55555555 (recall/lesson.md)",
		// evidence and what is watched
		"Evidence:", "sess_8879d3a3#14", "sess_941f68eb#6", "Watching: bash:git push (baseline: 9 in 20 runs)",
		// what each button does, and the buttons
		"Fix Brief ready: open a pre-filled Fix Session (never auto-submitted).",
		"Apply patch adds these lines to art-studio.", "Clean up applies every item that is still as listed",
		"Dismiss: never suggest it again", "Approve  A", "Apply patch  A", "Save lesson  A", "Clean up  A", "Turn on  A", "Dismiss  D", "Not now  X",
	}) {
		testing.expectf(t, strings.contains(text, want), "the Inbox shows %q", want)
	}
	// the fix brief: the core's delivery once (it already ends with the Approve sentence), and no Undo anywhere on its card
	fix_only := v3_card_text(t, 0)
	testing.expect(t, !strings.contains(strings.to_lower(fix_only, context.temp_allocator), "undo"), fix_only)
	testing.expect_value(t, strings.count(fix_only, "Approve once it is fixed"), 1)
}

// The text of card i alone (by its element box).
@(private = "file")
v3_card_text :: proc(t: ^testing.T, i: int) -> string {
	atlas_page_cleanup()
	v3_fill_proposals()
	keep := atlas_page.proposals[i]
	_ = atlas_prop_reset_arena()
	append(&atlas_page.proposals, keep)
	return v3_inbox_layout(2000)
}

// ---- evidence chips: the cited turns, Show more, a pending read, errors ----

@(test)
atlas_v3_evidence_chip_reads_the_cited_turns :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	h: V3_Harness
	if !testing.expect(t, v3_begin(&h), "socketpair") do return
	defer v3_end(&h)
	v3_fill_proposals()
	_ = v3_inbox_layout(1200)
	testing.expect(t, len(atlas_ev.chips) >= 2, "chips registered at layout")
	if len(atlas_ev.chips) < 2 do return
	testing.expect_value(t, atlas_ev.chips[0].ref, "sess_8879d3a3aaaabbbb#14")

	// click: turns 12-16 of that session, nothing shown until the reply
	atlas_page_click({what = .Evidence_Open, idx = 0})
	id, payload := v3_cmd(&h, "memory_read_session")
	testing.expect(t, id != "", "memory_read_session sent")
	testing.expect(t, strings.contains(payload, `"session_id":"sess_8879d3a3aaaabbbb"`) && strings.contains(payload, `"from_turn":12`) && strings.contains(payload, `"to_turn":16`), payload)
	testing.expect(t, atlas_ev.loading && atlas_ev.owner == "p-fix", "loading under the fix brief's card")
	text := v3_inbox_layout(1200)
	testing.expect(t, strings.contains(text, "Reading the session…"), "a loading line while it reads")
	content := `<<<MEMORY_DATA_START>>>\n[Turn 12]\nfirst turn\n\n[Turn 14]\nthe cited turn's text\n<<<MEMORY_DATA_END>>>`
	v3_reply(&h, id, fmt.tprintf(`"ok":true,"data":{{"session_id":"sess_8879d3a3aaaabbbb","harness":"pi","date":"2026-12-01","project":"deckhand","from_turn":12,"to_turn":16,"returned_from":12,"returned_to":14,"turn_count":30,"truncated":false,"next_turn":17,"fenced":true,"note":"data","content":"%s"}}`, content))
	text = v3_inbox_layout(1200)
	for want in ([]string{"Evidence · sess_8879d3a3#14", "pi · 2026-12-01 · deckhand", "Turn 12", "first turn", "Turn 14 · cited", "the cited turn's text", "Show more", "Close"}) {
		testing.expectf(t, strings.contains(text, want), "the panel shows %q", want)
	}
	testing.expect(t, !strings.contains(text, "MEMORY_DATA"), "the fence markers are not shown")
	testing.expect(t, clay.GetElementData(clay.ID("atlas_ev_panel")).found, "one panel, under its card")

	// Show more: the next turns, a pending read whose Finished_Event carries them
	atlas_page_click({what = .Evidence_More})
	id2, p2 := v3_cmd(&h, "memory_read_session")
	testing.expect(t, strings.contains(p2, `"from_turn":17`) && strings.contains(p2, `"to_turn":21`), p2)
	v3_reply(&h, id2, `"ok":true,"pending":true`, request_id = 77)
	testing.expect(t, atlas_ev.loading && atlas_ev.wait_req == 77, "waiting for the read's end")
	atlas_evidence_on_event(core.Finished_Event{request_id = 77, result = {ok = true, data = `{"returned_from":17,"returned_to":17,"turn_count":30,"content":"[Turn 17]\nlater turn"}`}})
	_ = atlas_page_tick()
	text = v3_inbox_layout(1200)
	testing.expect(t, strings.contains(text, "Turn 17") && strings.contains(text, "later turn") && strings.contains(text, "the cited turn's text"), "appended")

	// another ref replaces it; the core's errors in plain words
	_ = v3_inbox_layout(1200)
	atlas_page_click({what = .Evidence_Open, idx = 1})
	id3, _ := v3_cmd(&h, "memory_read_session")
	v3_reply(&h, id3, `"ok":false,"error":"not found or out of scope"`)
	text = v3_inbox_layout(1200)
	testing.expect(t, strings.contains(text, "Evidence · sess_941f68eb#6"), "the second ref's panel")
	testing.expect(t, strings.contains(text, "not in Deckhand's search index on this Mac"), "plain copy for a missing session")
	testing.expect(t, !strings.contains(text, "first turn"), "the earlier ref's turns are gone")

	// Close
	atlas_page_click({what = .Evidence_Close})
	testing.expect(t, !atlas_evidence_is_open(), "closed")
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_ev_panel")).found || !strings.contains(v3_inbox_layout(1200), "Evidence ·"), "no panel")
}

@(test)
atlas_v3_evidence_ref_parsing :: proc(t: ^testing.T) {
	sid, a, b, ok := atlas_evidence_parse("sess_0123456789abcdef#14")
	testing.expect(t, ok && sid == "sess_0123456789abcdef" && a == 14 && b == 14, "a turn")
	_, a, b, ok = atlas_evidence_parse("sess_0123456789abcdef#3-7")
	testing.expect(t, ok && a == 3 && b == 7, "a range")
	_, a, b, ok = atlas_evidence_parse("sess_0123456789abcdef#9@a1b2c3")
	testing.expect(t, ok && a == 9 && b == 9, "a hashed turn")
	_, a, _, ok = atlas_evidence_parse("sess_0123456789abcdef")
	testing.expect(t, ok && a == 0, "a whole session")
	_, _, _, ok = atlas_evidence_parse("not a ref")
	testing.expect(t, !ok, "not a ref")
	_, _, _, ok = atlas_evidence_parse("sess_0123456789ABCDEF#1")
	testing.expect(t, !ok, "upper-case hex is not a handle")
	testing.expect_value(t, atlas_evidence_label("sess_0123456789abcdef#3-7"), "sess_01234567#3-7")
	testing.expect_value(t, len(atlas_evidence_split_csv("sess_0123456789abcdef#1, junk ,sess_fedcba9876543210")), 2)
}

// ---- Harness Health: the banner's words, Retry's reply, Switch Model ----

@(test)
atlas_v3_health_message_and_receipts_copy :: proc(t: ^testing.T) {
	now := time.time_to_unix(time.now())
	m := atlas_health_message({paused = true, model = "claude-bridge-work/claude-opus-5-5", kind = "auth", reason = "401 token expired.", since_ts = now - 3 * 3600}, "")
	testing.expect_value(t, m, "Auth expired on claude-bridge-work/claude-opus-5-5 · 401 token expired · paused 3h ago")
	m = atlas_health_message({paused = true, kind = "failures", consecutive_failures = 3}, "test/m")
	testing.expect_value(t, m, "Repeated failures on test/m")
	m = atlas_health_message({paused = true, model = "x/y", kind = "provider", since_ts = now}, "")
	testing.expect_value(t, m, "Provider error on x/y · paused just now")

	rc := core.Atlas_Wire_Receipts{window_days = 14, verified_count = 2}
	testing.expect_value(t, atlas_receipts_message(rc), "") // counted, but none measured: nothing shown
	items := []core.Atlas_Wire_Receipt{
		{title = "MCP launch errors", baseline_hits = 12, post_hits = 0, post_uses = 18},
		{title = "too few runs", baseline_hits = 4, post_hits = 0, post_uses = 3},
		{title = "art-studio skill recovery errors", baseline_hits = 7, post_hits = 1, post_uses = 14},
		{title = "lint loop", baseline_hits = 5, post_hits = 1, post_uses = 6},
		{title = "git push retried", baseline_hits = 9, post_hits = 1, post_uses = 8},
	}
	rc.items = items
	testing.expect_value(t, atlas_receipts_message(rc), "✓ Receipts (last 14d): 4 fixes verified · MCP launch errors 12 → 0 (18 runs) · art-studio skill recovery errors 7 → 1 (14 runs) · lint loop 5 → 1 (6 runs) · +1 more")
}

@(test)
atlas_v3_health_retry_reports_the_reply :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: V3_Harness
	if !testing.expect(t, v3_begin(&h), "socketpair") do return
	defer v3_end(&h)
	atlas_page.res[.Overview].loaded = true
	atlas_page.overview.harness_health = {paused = true, model = "test/model", kind = "auth"}

	// paused, Retry: nothing said until the reply; a second click while it runs sends nothing
	atlas_page_click({what = .Health_Retry})
	id, _ := v3_cmd(&h, "atlas_health_retry")
	testing.expect(t, id != "", "atlas_health_retry sent")
	testing.expect_value(t, toast.text, "")
	testing.expect(t, atlas_op_in_flight(.Health_Retry), "Retrying…")
	atlas_page_click({what = .Health_Retry})
	testing.expect(t, v3_none(&h, "atlas_health_retry"), "no second retry while one runs")
	v3_reply(&h, id, `"ok":true,"data":{"retried":true,"was_paused":true,"model":"test/model","kind":"auth"}`)
	testing.expect_value(t, toast.text, "Pause cleared: the next background run tries test/model again")
	testing.expect(t, !toast.err, "not an error")
	ov_id, _ := v3_cmd(&h, "atlas_overview")
	testing.expect(t, ov_id != "", "the overview again, for the banner")

	// nothing was paused (it cleared meanwhile): said so
	toast_clear()
	atlas_page_click({what = .Health_Retry})
	id, _ = v3_cmd(&h, "atlas_health_retry")
	v3_reply(&h, id, `"ok":true,"data":{"retried":true,"was_paused":false,"model":"test/model","kind":"ok"}`)
	testing.expect_value(t, toast.text, "Nothing to retry: test/model was not paused")

	// refused: the core's words, as an error
	toast_clear()
	atlas_page_click({what = .Health_Retry})
	id, _ = v3_cmd(&h, "atlas_health_retry")
	v3_reply(&h, id, `"ok":false,"error":"atlas_health_retry requires the local user"`)
	testing.expect(t, toast.err && toast.text == "atlas_health_retry requires the local user", toast.text)

	// Switch Model: the model picker; a pick is set_atlas_model
	atlas_page_click({what = .Health_Switch_Model})
	testing.expect(t, picker_open() && picker_is(.Review_Model), "the model picker")
	if picker.cb.on_pick != nil do picker.cb.on_pick("test/other", false, {}, nil)
	sent := ""
	for _ in 0 ..< 20 {
		cw.sock_wait(&h.sock_core, 50)
		f, err := cw.sock_recv(&h.sock_core, context.temp_allocator)
		if err != .None do break
		if text := string(f.payload); strings.contains(text, `"type":"set_atlas_model"`) {
			sent = strings.clone(text, context.temp_allocator)
			break
		}
	}
	testing.expect(t, strings.contains(sent, `"model":"test/other"`), sent)
}

// ---- what an Approve's reply says ----

@(test)
atlas_v3_approve_replies_fix_brief_hygiene_and_held_rule :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: V3_Harness
	if !testing.expect(t, v3_begin(&h), "socketpair") do return
	defer v3_end(&h)

	approve :: proc(t: ^testing.T, h: ^V3_Harness, id, reply: string) -> (sent: string) {
		toast_clear()
		for p, i in atlas_page.proposals do if p.id == id do atlas_inbox_set_selected(i)
		testing.expect(t, atlas_inbox_triage("approve"), "approve dispatched")
		cid, payload := v3_cmd(h, "proposal_approve")
		testing.expect_value(t, toast.text, "") // nothing before the reply
		v3_reply(h, cid, reply)
		return payload
	}

	// a fix brief: verified over 7-14 days; no change id, so no undo is offered
	v3_fill_proposals()
	approve(t, &h, "p-fix", `"ok":true,"data":{"approved":true,"id":"p-fix","kind":"fix_brief","case_id":"case_pc_0123456789ab","scope_projects":"","scope_harnesses":"","scope_models":"","detail":"{\"acknowledged\":true,\"target\":\"deckhand/deckhand\",\"commands_executed\":0}"}`)
	testing.expect_value(t, toast.text, "Marked as fixed: Deckhand verifies it over the next 7-14 days and may reopen it")
	testing.expect(t, !strings.contains(strings.to_lower(toast.text, context.temp_allocator), "undo") && !toast.err, toast.text)

	// a cleanup whose items were all skipped: nothing left to clean, not an error
	v3_fill_proposals()
	approve(t, &h, "p-hyg", `"ok":true,"data":{"approved":true,"id":"p-hyg","kind":"hygiene_cleanup","scope_projects":"","scope_harnesses":"","scope_models":"","detail":"{\"applied\":false,\"op\":\"archive_stale\",\"archived\":0,\"already_archived\":0,\"skipped\":[\"skill old-one: pinned\",\"^mem_55555555: edited since the card (v1 -> v2)\"],\"skills_archived\":0}"}`)
	testing.expect_value(t, toast.text, "Nothing left to clean: skipped skill old-one: pinned and 1 more")
	testing.expect(t, !toast.err, "not an error")
	v3_fill_proposals()
	approve(t, &h, "p-hyg", `"ok":true,"data":{"approved":true,"id":"p-hyg","kind":"hygiene_cleanup","scope_projects":"","scope_harnesses":"","scope_models":"","detail":"{\"applied\":false,\"op\":\"archive_stale\",\"archived\":0,\"already_archived\":0,\"skipped\":[]}"}`)
	testing.expect_value(t, toast.text, "Nothing left to clean: these items were already gone")
	v3_fill_proposals()
	approve(t, &h, "p-hyg", `"ok":true,"data":{"approved":true,"id":"p-hyg","kind":"hygiene_cleanup","scope_projects":"","scope_harnesses":"","scope_models":"","detail":"{\"applied\":true,\"op\":\"archive_stale\",\"archived\":1,\"already_archived\":0,\"change_id\":41,\"skipped\":[\"skill old-one: pinned\"],\"skills_archived\":0}"}`)
	testing.expect_value(t, toast.text, "Cleaned up 1 item · skipped skill old-one: pinned (undo in Activity & Audit)")

	// a rule held for a final yes: rule_propose's reply, unwrapped
	v3_fill_proposals()
	approve(t, &h, "p-rule", `"ok":true,"data":{"proposal_id":"rp_1","status":"pending","rel_key":"global:AGENTS.md","safety_loosening":true,"line_delta":1,"applied":false,"change_id":0}`)
	testing.expect_value(t, toast.text, "Moved to Project Rules for a final yes: it loosens a safety rule")
	testing.expect(t, !toast.err, "not an error")

	// a skill patch pins the previewed body (its base hash)
	v3_fill_proposals()
	sent := approve(t, &h, "p-patch", `"ok":true,"data":{"approved":true,"id":"p-patch","kind":"skill_patch","scope_projects":"","scope_harnesses":"","scope_models":"","detail":"{\"change_id\":9}"}`)
	testing.expect(t, strings.contains(sent, `"base_hash":"abc123"`), sent)
	testing.expect_value(t, toast.text, "Patch applied: Add recovery step for blender MCP selector cache mismatch (undo in Activity & Audit)")
}

// ---- the honest empty state ----

@(test)
atlas_v3_empty_state_says_what_is_being_verified :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	saved_learns := state.settings.atlas_learns
	state.settings.atlas_learns = true
	defer {
		state.settings.atlas_learns = saved_learns
		atlas_page_cleanup()
	}
	atlas_page.res[.Proposals].loaded = true
	atlas_page.res[.Rules].loaded = true
	atlas_page.res[.Mods].loaded = true
	atlas_page.res[.Overview].loaded = true

	text := v3_inbox_layout(1200)
	testing.expect(t, strings.contains(text, "Nothing needs you"), text)
	testing.expect(t, !strings.contains(text, "being verified") && !strings.contains(text, "will appear here"), "no filler")

	items := []core.Atlas_Wire_Verifying{
		{case_id = "c1", title = "lint loop", days_left = 5},
		{case_id = "c2", title = "git push retried", days_left = 0, awaiting_sweep = true},
	}
	atlas_page.overview.verifying = items
	text = v3_inbox_layout(1200)
	testing.expect(t, strings.contains(text, "Nothing needs you · 2 fixes being verified (5d left)"), text)
	testing.expect(t, strings.contains(text, "• lint loop · 5d left") && strings.contains(text, "• git push retried · awaiting the weekly check"), text)
	atlas_page.overview.verifying = items[1:]
	text = v3_inbox_layout(1200)
	testing.expect(t, strings.contains(text, "Nothing needs you · 1 fix being verified (awaiting the weekly check)"), text)
	atlas_page.overview.verifying = nil
}

// ---- the whole window: banner and Receipts above every Atlas tab; no overlap at either size ----

@(private = "file")
v3_window_reset :: proc(dir: string) {
	for _, x in core.terms {
		core.term_free(x)
		free(x)
	}
	clear(&core.terms)
	core.inbox_drain()
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, right_open = true}}
	core.persist = {}
	menu = {}
	core.home_root = dir
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}}
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
}

// The test's overview and cards, again after a sync loaded the real (empty) ones in process.
@(private = "file")
v3_window_data :: proc(paused, receipts, cards: bool) {
	now := time.time_to_unix(time.now())
	@(static) receipt_items := []core.Atlas_Wire_Receipt{{title = "MCP launch errors", baseline_hits = 12, post_hits = 0, post_uses = 18}, {title = "art-studio skill recovery errors with a much longer title than usual", baseline_hits = 7, post_hits = 1, post_uses = 14}}
	atlas_page.res[.Overview].loaded = true
	atlas_page.overview.harness_health = paused ? {paused = true, model = "claude-bridge-work/claude-opus-5-5", kind = "auth", reason = "401 from the provider: the token expired and must be refreshed", since_ts = now - 3 * 3600} : {kind = "ok"}
	atlas_page.overview.receipts = receipts ? {window_days = 14, verified_count = 2, items = receipt_items} : {window_days = 14}
	if cards do v3_fill_proposals()
}

@(test)
atlas_v3_window_banner_receipts_and_cards_layout :: proc(t: ^testing.T) {
	dir := fmt.aprintf("%s/pd-v3-inbox-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(dir)
	context.allocator = runtime.heap_allocator()
	v3_window_reset(dir)
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer {
		for _, x in core.terms do core.reader_stop_and_close(x)
		state.home_open = false
		atlas_page_cleanup()
		os.remove_all(dir)
	}
	state.layout.left_open = true
	state.layout.right_open = true
	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)

	open_tab :: proc(tab: Atlas_Tab, paused, receipts, cards: bool) {
		atlas_page_open(tab)
		core.inbox_drain()
		atlas_page_sync()
		v3_window_data(paused, receipts, cards)
	}

	// healthy, no receipts: neither bar
	open_tab(.Inbox, false, false, false)
	_ = ui_layout(1280, AUDIT_H)
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_hh_banner")).found, "no banner while not paused")
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_receipts")).found, "no Receipts without a receipt")

	// paused, with receipts: both, above every Atlas tab, the tab's content below them
	sizes := [2][2]f32{{WINDOW_MIN_W, WINDOW_MIN_H}, {2000, AUDIT_H}}
	for tab in ([]Atlas_Tab{.Chat, .Inbox, .Memory, .Insights, .History_Safety}) {
		for sz in sizes {
			open_tab(tab, true, true, tab == .Inbox)
			cmds := ui_layout(sz.x, sz.y)
			where_ := fmt.tprintf("atlas v3 %v %.0fx%.0f", tab, sz.x, sz.y)
			for b in audit(cmds, where_, sz.x, h = sz.y) do testing.expectf(t, false, "%s", b)
			hb := clay.GetElementData(clay.ID("atlas_hh_banner"))
			rs := clay.GetElementData(clay.ID("atlas_receipts"))
			testing.expectf(t, hb.found && rs.found, "%s: banner and Receipts drawn", where_)
			testing.expectf(t, clay.GetElementData(clay.ID("atlas_hh_retry")).found, "%s: Retry is on the bar", where_)
			pane := clay.GetElementData(clay.ID("panes"))
			testing.expectf(t, pane.found && rs.boundingBox.y + rs.boundingBox.height <= pane.boundingBox.y + 0.5 && hb.boundingBox.y + hb.boundingBox.height <= rs.boundingBox.y + 0.5, "%s: the bars sit above the tab's content", where_)
			testing.expectf(t, pane.boundingBox.height >= 200, "%s: the tab keeps room (%.0f)", where_, pane.boundingBox.height)
			text := v3_texts(cmds)
			testing.expectf(t, strings.contains(text, "⚠ Atlas paused"), "%s: the banner's tag", where_)
			testing.expectf(t, strings.contains(text, "Receipts (last 14d)"), "%s: the Receipts strip", where_)
		}
	}

	// the Inbox at both sizes: every card collapsed, then expanded with the evidence panel open
	for sz in sizes {
		open_tab(.Inbox, true, true, true)
		for i in 0 ..< len(atlas_page.proposals) {
			atlas_page.inbox_expanded = i
			_ = ui_layout(sz.x, sz.y)
			scroll_keep_visible(atlas_scroll_id(.Inbox), clay.ID("atlas_prop", u32(i))) // each card in view in turn
			_ = ui_layout(sz.x, sz.y)
			cmds := ui_layout(sz.x, sz.y)
			testing.expectf(t, clay.GetElementData(clay.ID("atlas_prop", u32(i))).found, "card %d laid out", i)
			for b in audit(cmds, fmt.tprintf("atlas v3 inbox card %d expanded %.0fx%.0f", i, sz.x, sz.y), sz.x, h = sz.y) do testing.expectf(t, false, "%s", b)
		}
		atlas_page.inbox_expanded = -1
		// in process the read answers at once: this test core has no index, so the plain error shows
		atlas_evidence_open("p-fix", "sess_8879d3a3aaaabbbb#14")
		cmds := ui_layout(sz.x, sz.y)
		for b in audit(cmds, fmt.tprintf("atlas v3 evidence error %.0fx%.0f", sz.x, sz.y), sz.x, h = sz.y) do testing.expectf(t, false, "%s", b)
		testing.expectf(t, clay.GetElementData(clay.ID("atlas_ev_panel")).found, "%.0f: the panel under its card", sz.x)
		// with turns read
		atlas_ev.loading = false
		atlas_load_str_set(&atlas_ev.err, "")
		atlas_load_str_set(&atlas_ev.body, fmt.tprintf("[Turn 12]\n%s\n\n[Turn 14]\n%s", strings.repeat("words that wrap ", 40, context.temp_allocator), strings.repeat("an_unbroken_token_", 12, context.temp_allocator)))
		atlas_ev.next_turn = 17
		_ = ui_layout(sz.x, sz.y)
		scroll_keep_visible(atlas_scroll_id(.Inbox), clay.ID("atlas_ev_panel")) // the smallest window: scrolled to it
		_ = ui_layout(sz.x, sz.y)
		cmds = ui_layout(sz.x, sz.y)
		for b in audit(cmds, fmt.tprintf("atlas v3 evidence turns %.0fx%.0f", sz.x, sz.y), sz.x, h = sz.y) do testing.expectf(t, false, "%s", b)
		testing.expectf(t, strings.contains(v3_texts(cmds), "Turn 14 · cited"), "%.0f: the cited turn", sz.x)
		// Esc closes it (and nothing else)
		esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
		testing.expect(t, atlas_page_event(&esc), "Esc handled")
		testing.expect(t, !atlas_evidence_is_open(), "Esc closed the Evidence panel")
		testing.expect(t, core.cur_view() != nil && core.cur_view().home, "Atlas is still open")
	}
}


// ---- review follow-ups: skill patch states, a stale rule, cleanup items, the banner's reason and refresh, a failed load ----

@(test)
atlas_v3_skill_patch_states_and_stale_rule :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	defer atlas_page_cleanup()
	one :: proc(p: core.Atlas_Wire_Proposal) -> string {
		_ = atlas_prop_reset_arena()
		append(&atlas_page.proposals, p)
		atlas_page.res[.Proposals].loaded = true
		atlas_page.res[.Rules].loaded = true
		atlas_page.res[.Mods].loaded = true
		return v3_inbox_layout(2000)
	}
	patch := core.Atlas_Wire_Proposal{id = "p-patch", kind = "skill_patch", summary = "Add a recovery step", skill_name = "art-studio", skill_op = "append_recovery",
		current_body_hash = "abc123", patch_diff = V3_DIFF, payload = {skill_name = "art-studio", skill_base_version = 6}}

	// changed since proposed, locked, yours: each said; the diff is against the current text
	p := patch
	p.stale, p.skill_locked, p.skill_created_by = true, true, "user"
	text := one(p)
	for want in ([]string{"You wrote this skill.", "⚠ This skill is locked: unlock it before applying the patch.", "The skill changed since this was proposed", "+ - Unresolved MCP selector", "Apply patch (unavailable)"}) {
		testing.expectf(t, strings.contains(text, want), "a stale, locked skill of yours shows %q", want)
	}

	// a patch that cannot apply: the core's reason as a warning, and no diff at all (not even the raw patch text)
	p = patch
	p.patch_error = `Target skill "art-studio" no longer exists.`
	p.skill_patch_text = "- the raw patch line"
	text = one(p)
	testing.expect(t, strings.contains(text, `⚠ Target skill "art-studio" no longer exists.`), text)
	testing.expect(t, !strings.contains(text, "Unresolved MCP selector") && !strings.contains(text, "the raw patch line"), "no diff with a patch error")
	testing.expect(t, strings.contains(text, "Apply patch (unavailable)"), "Apply patch is off")
	testing.expect(t, !strings.contains(text, "You wrote this skill"), "an agent's skill says nothing")

	// a rule whose pending proposal was decided meanwhile: its reason
	text = one({id = "p-rule", kind = "rule_proposal", summary = "Allow force-push", stale = true, delivery = "Rule proposal rp_1 is already applied.",
		conflict_note = `Referenced rule proposal "rp_1" is already applied.`, payload = {rule_text = "- Force-push is fine."}})
	testing.expect(t, strings.contains(text, `⚠ Referenced rule proposal "rp_1" is already applied.`), text)
	text = one({id = "p-rule", kind = "rule_proposal", summary = "Allow force-push", stale = true, delivery = "Pending rule proposal rp_2 is no longer available.", payload = {rule_text = "- x"}})
	testing.expect(t, strings.contains(text, "⚠ Pending rule proposal rp_2 is no longer available."), text)
	text = one({id = "p-rule", kind = "rule_proposal", summary = "Allow force-push", payload = {rule_text = "- x"}})
	testing.expect(t, !strings.contains(text, "⚠"), "a live rule shows no warning")
}

@(test)
atlas_v3_cleanup_items_in_plain_words :: proc(t: ^testing.T) {
	// the five actions curator_sweep writes ("action:id:version:arg")
	testing.expect_value(t, atlas_cleanup_item_text("file::0:recall/lesson.md"), "In recall/lesson.md:")
	testing.expect_value(t, atlas_cleanup_item_text("keep:mem_11111111:2:recall/lesson.md"), "Keep note ^mem_11111111 (the copy that stays)")
	testing.expect_value(t, atlas_cleanup_item_text("archive:mem_22222222:1:mem_11111111"), "Archive note ^mem_22222222 (a copy of ^mem_11111111)")
	testing.expect_value(t, atlas_cleanup_item_text("archive:mem_33333333:4:recall/fact.md"), "Archive note ^mem_33333333 (recall/fact.md)")
	testing.expect_value(t, atlas_cleanup_item_text("promote:mem_44444444:1:user"), "Move note ^mem_44444444 to USER.md (read every session)")
	testing.expect_value(t, atlas_cleanup_item_text("promote:mem_55555555:1:memory"), "Move note ^mem_55555555 to MEMORY.md (read every session)")
	testing.expect_value(t, atlas_cleanup_item_text("skill:old-one:3:"), "Archive unused skill old-one")

	// a dedup card: the file as a heading, its notes as items
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	defer atlas_page_cleanup()
	@(static) items := []string{"file::0:recall/lesson.md", "keep:mem_11111111:2:recall/lesson.md", "archive:mem_22222222:1:mem_11111111"}
	_ = atlas_prop_reset_arena()
	append(&atlas_page.proposals, core.Atlas_Wire_Proposal{id = "p-dd", kind = "hygiene_cleanup", summary = "Merge 1 duplicate note", payload = {cleanup_op = "dedup_merge", cleanup_items = items}})
	atlas_page.res[.Proposals].loaded = true
	text := v3_inbox_layout(2000)
	testing.expect(t, strings.contains(text, "In recall/lesson.md:") && !strings.contains(text, "• In "), text)
	testing.expect(t, strings.contains(text, "• Keep note ^mem_11111111 (the copy that stays)") && strings.contains(text, "• Archive note ^mem_22222222 (a copy of ^mem_11111111)"), text)
}

@(test)
atlas_v3_banner_reason_drops_the_cores_prefix :: proc(t: ^testing.T) {
	// the core's reason is "Atlas paused (<model>): <why>"; the headline already says paused and the model
	m := atlas_health_message({paused = true, model = "x/y", kind = "auth", reason = "Atlas paused (x/y): 401 token expired"}, "")
	testing.expect_value(t, m, "Auth expired on x/y · 401 token expired")
	m = atlas_health_message({paused = true, model = "x/y", kind = "failures", reason = "Atlas paused (x/y): repeated failures"}, "")
	testing.expect_value(t, m, "Repeated failures on x/y · repeated failures")
	m = atlas_health_message({paused = true, model = "x/y", kind = "auth", reason = "Atlas paused (x/y): "}, "")
	testing.expect_value(t, m, "Auth expired on x/y")
}

@(private = "file")
v3_drain :: proc(h: ^V3_Harness) {
	for _ in 0 ..< 20 {
		cw.sock_wait(&h.sock_core, 20)
		if _, err := cw.sock_recv(&h.sock_core, context.temp_allocator); err != .None do break
	}
}

@(test)
atlas_v3_banner_follows_the_pause_state :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: V3_Harness
	if !testing.expect(t, v3_begin(&h), "socketpair") do return
	saved_err, saved_apm := state.review_provider_error, state.auth_paused_model
	defer {
		state.review_provider_error, state.auth_paused_model = saved_err, saved_apm
		v3_end(&h)
	}
	state.review_provider_error, state.auth_paused_model = "", ""
	atlas_page.res[.Overview].loaded = true
	atlas_banner_sync() // the facts as they are now
	v3_drain(&h)

	// a new pause in the state snapshot: the overview again, and the banner from its reply
	state.auth_paused_model = "test/model"
	atlas_banner_sync()
	id, _ := v3_cmd(&h, "atlas_overview")
	testing.expect(t, id != "", "a pause re-reads the overview")
	v3_reply(&h, id, `"ok":true,"data":{"harness_health":{"paused":true,"model":"test/model","auth_paused_model":"test/model","kind":"auth","reason":"Atlas paused (test/model): 401","consecutive_failures":1}}`)
	testing.expect(t, atlas_health_paused(), "the banner shows")
	atlas_banner_sync()
	testing.expect(t, v3_none(&h, "atlas_overview"), "nothing changed: no second read")

	// the pause cleared (Retry, or the core's own success): the overview again; the banner goes
	state.auth_paused_model = ""
	atlas_banner_sync()
	id, _ = v3_cmd(&h, "atlas_overview")
	testing.expect(t, id != "", "a cleared pause re-reads the overview")
	v3_reply(&h, id, `"ok":true,"data":{"harness_health":{"paused":false,"model":"","auth_paused_model":"","kind":"ok","reason":"","consecutive_failures":0}}`)
	testing.expect(t, !atlas_health_paused(), "the banner is gone")

	// a provider error appearing: the overview again
	state.review_provider_error = "provider returned 500"
	atlas_banner_sync()
	id, _ = v3_cmd(&h, "atlas_overview")
	testing.expect(t, id != "", "a provider error re-reads the overview")
}

@(test)
atlas_v3_empty_state_not_claimed_after_a_failed_load :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	saved_learns := state.settings.atlas_learns
	state.settings.atlas_learns = true
	defer {
		state.settings.atlas_learns = saved_learns
		atlas_page_cleanup()
	}
	for r in ([]Atlas_Resource{.Proposals, .Rules, .Mods, .Overview}) do atlas_page.res[r].loaded = true

	// the overview failed (loaded before, or never): the error, not "Nothing needs you"
	atlas_load_set_err(&atlas_page.res[.Overview].load, "timed out")
	text := v3_inbox_layout(1200)
	testing.expect(t, strings.contains(text, "Could not load Atlas overview: timed out"), text)
	testing.expect(t, !strings.contains(text, "Nothing needs you"), "no claim without the overview")
	atlas_load_set_err(&atlas_page.res[.Overview].load, "")

	// the proposal list failed
	atlas_load_set_err(&atlas_page.res[.Proposals].load, "the core is busy")
	text = v3_inbox_layout(1200)
	testing.expect(t, strings.contains(text, "Could not load proposals: the core is busy"), text)
	testing.expect(t, !strings.contains(text, "Nothing needs you"), "no claim without the list")
	atlas_load_set_err(&atlas_page.res[.Proposals].load, "")

	// both loaded: the claim is back
	testing.expect(t, strings.contains(v3_inbox_layout(1200), "Nothing needs you"), "loaded: nothing needs you")
}

// ---- review round 2 ----

@(private = "file")
v3_one_card :: proc(p: core.Atlas_Wire_Proposal) -> string {
	_ = atlas_prop_reset_arena()
	append(&atlas_page.proposals, p)
	for r in ([]Atlas_Resource{.Proposals, .Rules, .Mods, .Overview}) do atlas_page.res[r].loaded = true
	return v3_inbox_layout(2000)
}

// The core marks every unstamped brief fix_unverified_source (a detector Case's and /learn's too);
// only the Case join says the report itself came from outside Deckhand.
@(test)
atlas_v3_unverified_warning_only_from_the_case :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	defer atlas_page_cleanup()
	brief := core.Atlas_Wire_Proposal{id = "p-fix", kind = "fix_brief", case_id = "case_pc_0123456789ab", summary = "Fix: lint loop",
		payload = {fix_target_kind = "deckhand", fix_target_name = "deckhand", fix_unverified_source = true, fix_cause = "the linter reruns"}}

	// a detector Case's brief: the Case is Deckhand's own
	b := brief
	b.linked_case = v3_case()
	b.linked_case.core_stamped = false
	b.linked_case.unverified_source = false
	text := v3_one_card(b)
	testing.expect(t, strings.contains(text, "Fix: lint loop"), text)
	testing.expect(t, !strings.contains(text, "Unverified source"), "no warning for a detector Case's brief")

	// /learn's brief, no Case joined: no warning either
	text = v3_one_card(brief)
	testing.expect(t, !strings.contains(text, "Unverified source"), "no warning without a Case")

	// an unstamped papercut's Case: warned
	b.linked_case.unverified_source = true
	text = v3_one_card(b)
	testing.expect(t, strings.contains(text, "Unverified source: Deckhand did not stamp this report itself."), text)
}

// A refused Retry re-reads the overview, so the banner shows the core's state after the refusal.
@(test)
atlas_v3_refused_retry_rereads_the_overview :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	h: V3_Harness
	if !testing.expect(t, v3_begin(&h), "socketpair") do return
	defer v3_end(&h)
	atlas_page.res[.Overview].loaded = true
	atlas_page.overview.harness_health = {paused = true, model = "test/model", kind = "auth"}
	atlas_page_click({what = .Health_Retry})
	id, _ := v3_cmd(&h, "atlas_health_retry")
	testing.expect(t, id != "", "atlas_health_retry sent")
	v3_reply(&h, id, `"ok":false,"error":"atlas_health_retry requires the local user"`)
	testing.expect(t, toast.err, "the refusal is an error")
	ov, _ := v3_cmd(&h, "atlas_overview")
	testing.expect(t, ov != "", "the overview again after a refusal")
}

// The overview's first read still running: Loading…, not "Nothing needs you" before the verifying list.
@(test)
atlas_v3_empty_state_waits_for_the_overview :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	saved_learns := state.settings.atlas_learns
	state.settings.atlas_learns = true
	defer {
		atlas_page.res[.Overview].load.async.active = false
		state.settings.atlas_learns = saved_learns
		atlas_page_cleanup()
	}
	for r in ([]Atlas_Resource{.Proposals, .Rules, .Mods}) do atlas_page.res[r].loaded = true
	atlas_page.res[.Overview].loaded = false
	atlas_page.res[.Overview].load.async.active = true
	text := v3_inbox_layout(1200)
	testing.expect(t, strings.contains(text, "Loading…"), text)
	testing.expect(t, !strings.contains(text, "Nothing needs you"), "no claim before the overview")

	atlas_page.res[.Overview].load.async.active = false
	atlas_page.res[.Overview].loaded = true
	testing.expect(t, strings.contains(v3_inbox_layout(1200), "Nothing needs you"), "loaded: the claim")
}

// The keyboard hint names what A does on every card (atlas_inbox_triage("approve")).
@(test)
atlas_v3_inbox_hint_says_approve :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	atlas_page_cleanup()
	defer atlas_page_cleanup()
	v3_fill_proposals()
	text := v3_inbox_layout(2000)
	testing.expect(t, strings.contains(text, "↑/↓ select · Enter details · A Approve · D Dismiss · X Not now"), text)
	testing.expect(t, !strings.contains(text, "A Turn on"), "not Turn on")
}

// Esc closes the Evidence panel only while it is drawn (its card on the current Atlas tab); a panel
// left on another tab does not swallow Esc.
@(test)
atlas_v3_esc_skips_a_hidden_evidence_panel :: proc(t: ^testing.T) {
	dir := fmt.aprintf("%s/pd-v3-esc-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(dir)
	context.allocator = runtime.heap_allocator()
	v3_window_reset(dir)
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer {
		for _, x in core.terms do core.reader_stop_and_close(x)
		state.home_open = false
		atlas_page_cleanup()
		os.remove_all(dir)
	}
	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	open_tab :: proc(tab: Atlas_Tab) {
		atlas_page_open(tab)
		core.inbox_drain()
		atlas_page_sync()
		v3_window_data(false, false, true)
	}
	esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}

	// on the Inbox, drawn: Esc closes the panel alone (a drawer stays)
	open_tab(.Inbox)
	atlas_evidence_open("p-fix", "sess_8879d3a3aaaabbbb#14")
	atlas_page.drawer = Atlas_Drawer_Ledger_Bulk_Undo{window_label = "Last 1h"}
	_ = ui_layout(1600, AUDIT_H)
	testing.expect(t, clay.GetElementData(clay.ID("atlas_ev_panel")).found, "the panel is drawn")
	testing.expect(t, atlas_page_event(&esc), "Esc handled")
	testing.expect(t, !atlas_evidence_is_open(), "closed")
	testing.expect(t, atlas_page.drawer != nil, "the drawer stays: the panel went first, alone")

	// open on the Inbox, then Memory: hidden; Esc does what it would without it
	atlas_evidence_open("p-fix", "sess_8879d3a3aaaabbbb#14")
	_ = ui_layout(1600, AUDIT_H)
	open_tab(.Memory)
	_ = ui_layout(1600, AUDIT_H)
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_ev_panel")).found, "not drawn on Memory")
	testing.expect(t, atlas_evidence_is_open(), "still open for the Inbox")
	testing.expect(t, atlas_page_event(&esc), "Esc handled")
	testing.expect(t, atlas_page.drawer == nil, "the drawer cleared, as without a panel")
	testing.expect(t, atlas_evidence_is_open(), "the hidden panel stays open")

	// back on the Inbox it is drawn again, and Esc closes it
	open_tab(.Inbox)
	_ = ui_layout(1600, AUDIT_H)
	testing.expect(t, clay.GetElementData(clay.ID("atlas_ev_panel")).found, "drawn again")
	testing.expect(t, atlas_page_event(&esc) && !atlas_evidence_is_open(), "Esc closes it")
}
