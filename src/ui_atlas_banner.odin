package main

// The Atlas session's two pinned bars, drawn above whichever tab it shows (centre(), ui.odin):
//   - Harness Health, only while the Atlas model is paused (atlas_overview.harness_health):
//     what happened, which model and since when, with Switch Model and Retry;
//   - Receipts, only while verified fixes exist (atlas_overview.receipts: post_uses >= 5).

import "core:fmt"
import "core:hash"
import "core:strings"
import "core"
import clay "../build/clay-odin"

ATLAS_RECEIPT_TITLE_MAX :: 60 // bytes of one receipt's title in the strip
ATLAS_RECEIPTS_MAX :: 3 // receipts named in the strip (then "+N more")

// The live pause facts and the model last seen (atlas_banner_sync): a change refreshes the overview.
@(private = "file")
atlas_banner_last_sig: u64

@(private = "file")
atlas_banner_sig :: proc() -> u64 {
	h := hash.fnv64a(transmute([]u8)string("hh"))
	for s in ([]string{state.review_provider_error, state.auth_paused_model, state.settings.review_model, state.settings.atlas_model}) {
		h = hash.fnv64a(transmute([]u8)s, h)
		sep := [1]u8{0}
		h = hash.fnv64a(sep[:], h)
	}
	return h
}

// Before each layout (atlas_page_sync, overview loaded): a pause that starts or ends, or a model
// switch, refreshes the overview so the banner follows within a frame or two on any tab.
atlas_banner_sync :: proc() {
	sig := atlas_banner_sig()
	if sig == atlas_banner_last_sig do return
	first := atlas_banner_last_sig == 0
	atlas_banner_last_sig = sig
	if !first do atlas_overview_refresh()
}

atlas_health_paused :: proc() -> bool {
	return atlas_page.res[.Overview].loaded && atlas_page.overview.harness_health.paused
}

// The browser's words: "Auth expired on <model>", then "<reason> · paused 3h ago" (the browser's
// second line; ui_banner wraps one paragraph, so here it follows after " · ").
atlas_health_message :: proc(hh: core.Atlas_Wire_Harness_Health, auth_paused_model: string) -> string {
	model := hh.model
	if model == "" do model = hh.auth_paused_model
	if model == "" do model = auth_paused_model
	if model == "" do model = "the Atlas model"
	what := "Paused"
	switch hh.kind {
	case "auth":     what = "Auth expired"
	case "failures": what = "Repeated failures"
	case "provider": what = "Provider error"
	}
	line2 := make([dynamic]string, 0, 2, context.temp_allocator)
	reason := strings.trim_space(core.one_line(hh.reason, context.temp_allocator))
	if strings.has_prefix(reason, "Atlas paused (") { // the core's "Atlas paused (<model>): <why>": the headline says the rest
		if i := strings.index(reason, "):"); i >= 0 do reason = strings.trim_space(reason[i + 2:])
	}
	if reason != "" do append(&line2, strings.trim_right(reason, "."))
	if since := atlas_rel_ts(hh.since_ts); since != "" do append(&line2, since == "now" ? "paused just now" : fmt.tprintf("paused %s", since))
	if len(line2) == 0 do return fmt.tprintf("%s on %s", what, model)
	return fmt.tprintf("%s on %s · %s", what, model, strings.join(line2[:], " · ", context.temp_allocator))
}

// The receipts worth showing: measured wins only (the core sends post_uses >= 5; checked again).
atlas_receipts_shown :: proc(rc: core.Atlas_Wire_Receipts) -> int {
	n := 0
	for it in rc.items do if it.post_uses >= 5 do n += 1
	return n
}

atlas_receipts_message :: proc(rc: core.Atlas_Wire_Receipts) -> string {
	n := atlas_receipts_shown(rc)
	if n == 0 do return ""
	count := max(rc.verified_count, n)
	days := rc.window_days > 0 ? rc.window_days : 14
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, "✓ Receipts (last %dd): %d %s verified", days, count, count == 1 ? "fix" : "fixes")
	shown := 0
	for it in rc.items {
		if it.post_uses < 5 do continue
		if shown == ATLAS_RECEIPTS_MAX {
			fmt.sbprintf(&b, " · +%d more", n - shown)
			break
		}
		shown += 1
		title := strings.trim_space(core.one_line(it.title != "" ? it.title : it.counter_query, context.temp_allocator))
		if len(title) > ATLAS_RECEIPT_TITLE_MAX do title = fmt.tprintf("%s…", core.cut_utf8(title, ATLAS_RECEIPT_TITLE_MAX - 3))
		fmt.sbprintf(&b, " · %s %d → %d (%d runs)", title, it.baseline_hits, it.post_hits, it.post_uses)
	}
	return strings.to_string(b)
}

// Under the title bar, in the Atlas session only (any of its tabs).
atlas_session_bars :: proc(w: f32) {
	if !atlas_session_active() do return
	th := theme()
	ov := &atlas_page.overview
	if atlas_health_paused() {
		retrying := atlas_op_in_flight(.Health_Retry)
		actions := [2]UI_Banner_Action{
			{
				id          = clay.ID("atlas_hh_switch"),
				label       = "Switch Model",
				short_label = "Switch",
				hit   = Hit_Atlas{what = .Health_Switch_Model},
				tip   = "Choose another model for Atlas's background work",
			},
			{
				id       = clay.ID("atlas_hh_retry"),
				label    = retrying ? "Retrying…" : "Retry",
				hit      = Hit_Atlas{what = .Health_Retry},
				tip      = "Clear the pause: the next background run tries this model again",
				primary  = true,
				disabled = retrying,
			},
		}
		ui_banner({
			id         = clay.ID("atlas_hh_banner"),
			has_dot    = true,
			dot_col    = th.error,
			msg        = fmt.tprintf("⚠ Atlas paused · %s", atlas_health_message(ov.harness_health, ov.auth_paused_model)), // in the text, not a badge: it wraps in a narrow window
			msg_col    = th.text,
			bg_col     = mix(th.bg_elevated, th.error, 0.08),
			width      = w,
			max_lines  = 4,
			actions    = actions[:],
		})
	}
	if atlas_page.res[.Overview].loaded {
		if msg := atlas_receipts_message(ov.receipts); msg != "" {
			ui_banner({
				id        = clay.ID("atlas_receipts"),
				msg       = msg,
				msg_col   = th.text_secondary,
				bg_col    = mix(th.bg_elevated, th.done, 0.06),
				font      = FONT_UI_SMALL,
				width     = w,
				max_lines = 2,
				min_h     = ROW_H,
			})
		}
	}
}

// ---- Retry: atlas_health_retry's reply, as it is ----

atlas_health_retry_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	wire: core.Atlas_Wire_Health_Retry
	if !atlas_decode_temp(r.data, &wire) {
		toast_show("Retry ran, but its reply could not be read. The banner shows whether Atlas is still paused.", err = true)
		return true
	}
	model := wire.model != "" ? wire.model : "the Atlas model"
	if wire.was_paused {
		toast_show(fmt.tprintf("Pause cleared: the next background run tries %s again", model))
	} else {
		toast_show(fmt.tprintf("Nothing to retry: %s was not paused", model))
	}
	return true
}

atlas_banner_click :: proc(h: Hit_Atlas) -> bool {
	#partial switch h.what {
	case .Health_Switch_Model:
		atlas_open_review_model_picker(anchor_of(clay.ID("atlas_hh_switch"), app.pointer))
	case .Health_Retry:
		if !atlas_op_in_flight(.Health_Retry) do _ = atlas_op_start(.Health_Retry, core.Atlas_Health_Retry{})
	case:
		return false
	}
	return true
}
