package main

// The full Usage page (palette "Usage", or clicking a row / Details in the right sidebar's USAGE
// section): every coding-agent account's plan limits (Codex, Claude Code — including per-model
// windows, credits, and extra spend) and local token/cost totals across every provider used in pi
// and Antigravity (Today / 7 days / 30 days, with per-model breakdowns).
//
// Like the Settings page (ui_settings_page.odin) and the Deck view (ui_deck.odin), this renders in
// the centre with no session shown (Show_No_Session), so no terminal pane is laid out or hit under
// it. Esc, Close, or selecting any session returns cleanly.

import "core:fmt"
import "core:hash"
import "core:math"
import "core:strings"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

Hit_Upage :: distinct int
Hit_Usage_Open :: struct {} // right sidebar USAGE header's "Details" button

UP_HIT_REFRESH      :: 1
UP_HIT_CLOSE        :: 2
UP_HIT_PERIOD_TODAY :: 3
UP_HIT_PERIOD_WEEK  :: 4
UP_HIT_PERIOD_MONTH :: 5
UP_HIT_SETTINGS     :: 6

UP_MAX_W :: 720 // centered content column, at most
UP_BAR_W :: 180 // wide progress bar on the full Usage page
UP_BAR_MIN_W :: 48
UP_BAR_H :: 8
UP_ROW_H :: 22

Usage_Page_Period :: enum u8 {
	Today,
	Week,
	Month,
}

USAGE_REFRESH_TIMEOUT :: 8 * time.Second

Usage_Page :: struct {
	on:          bool,
	period:      Usage_Page_Period,
	top:         bool, // reset scroll to top on open
	refreshing:  bool,
	refresh_at:  time.Tick,
	refresh_sig: u64,
	refresh_op:  Client_Async,
}

upage: Usage_Page = {period = .Week}

usage_page_shown :: proc() -> bool {return upage.on && core.cur_view() == nil}

usage_page_open :: proc() {
	peek_close()
	if !usage_page_shown() {
		ui_hover = nil
		deck.on = false
		settings_page_off()
		project_search_off()
		upage.top = true
		if core.cur_view() != nil do ui_run(core.Show_No_Session{})
		upage.on = true
	}
	if state.focus_widget != "" do ui_do(core.Set_Focus{""})
	app.redraw = true
}

usage_page_off :: proc() {
	upage.on = false
}

usage_page_close :: proc() {
	back := deck_under()
	upage.on = false
	if back != 0 do ui_do(core.Focus_Session{session = back})
	app.redraw = true
}

usage_page_sync :: proc() {
	if upage.on && core.cur_view() != nil do upage.on = false
}

@(private = "file")
usage_snapshot_sig :: proc() -> u64 {
	h: u64 = 0xcbf29ce484222325
	feed_i64 :: proc(h: ^u64, v: i64) {
		x := v
		b := (^[8]u8)(&x)
		h^ = hash.fnv64a(b[:], h^)
	}
	feed_i64(&h, i64(len(state.usage)))
	for &e in state.usage {
		feed_i64(&h, e.read_at)
		feed_i64(&h, i64(e.status))
		feed_i64(&h, e.today.turns)
		feed_i64(&h, e.week.turns)
		feed_i64(&h, e.month.turns)
		if e.error != "" do h = hash.fnv64a(transmute([]u8)e.error, h)
	}
	return h
}

usage_page_refresh :: proc() {
	if len(state.usage) == 0 || upage.refreshing do return
	upage.refreshing = true
	upage.refresh_at = time.tick_now()
	upage.refresh_sig = usage_snapshot_sig()
	r, ready, err := client_async_start(&upage.refresh_op, core.Refresh_Usage{})
	if err != "" {
		upage.refreshing = false
		toast_show(fmt.tprintf("Refresh usage: %s", err), err = true)
		app.redraw = true
		return
	}
	if ready {
		if !r.ok {
			upage.refreshing = false
			why := r.error != "" ? r.error : "could not refresh usage"
			toast_show(fmt.tprintf("Refresh usage: %s", why), err = true)
		}
	}
	app.redraw = true
}

usage_page_tick :: proc(timeout := CLIENT_ASYNC_DEFAULT_TIMEOUT) -> bool {
	changed := false
	if status, r := client_async_poll(&upage.refresh_op, timeout); status != .Idle && status != .Pending {
		changed = true
		#partial switch status {
		case .Done:
			if !r.ok {
				upage.refreshing = false
				why := r.error != "" ? r.error : "could not refresh usage"
				toast_show(fmt.tprintf("Refresh usage: %s", why), err = true)
			}
		case .Lost:
			upage.refreshing = false
			toast_show(LOST_NOTE, err = true)
		case .Timed_Out:
			upage.refreshing = false
			toast_show("Refresh usage: timed out waiting for Deckhand's background core", err = true)
		}
	}
	if upage.refreshing && !upage.refresh_op.active {
		if usage_snapshot_sig() != upage.refresh_sig || time.tick_since(upage.refresh_at) >= USAGE_REFRESH_TIMEOUT {
			upage.refreshing = false
			changed = true
		}
	}
	return changed
}

usage_page_async_clear :: proc(abandon := false) {
	client_async_drop(&upage.refresh_op, abandon = abandon)
	upage.refreshing = false
}

usage_page_event :: proc(e: ^sapp.Event) -> bool {
	if !usage_page_shown() do return false
	#partial switch e.type {
	case .KEY_DOWN:
		if e.key_code == .ESCAPE {
			usage_page_close()
			return true
		}
		if e.key_code == .R && (e.modifiers & sapp.MODIFIER_SUPER != 0 || e.modifiers == 0) {
			usage_page_refresh()
			return true
		}
	}
	return false
}

usage_page_hit :: proc() -> Hit {
	if !usage_page_shown() do return nil
	if clay.PointerOver(clay.ID("up_refresh")) do return Hit_Upage(UP_HIT_REFRESH)
	if clay.PointerOver(clay.ID("up_close")) do return Hit_Upage(UP_HIT_CLOSE)
	if clay.PointerOver(clay.ID("up_p0")) do return Hit_Upage(UP_HIT_PERIOD_TODAY)
	if clay.PointerOver(clay.ID("up_p1")) do return Hit_Upage(UP_HIT_PERIOD_WEEK)
	if clay.PointerOver(clay.ID("up_p2")) do return Hit_Upage(UP_HIT_PERIOD_MONTH)
	if clay.PointerOver(clay.ID("up_settings")) do return Hit_Upage(UP_HIT_SETTINGS)
	return nil
}

usage_page_click :: proc(k: int) {
	switch k {
	case UP_HIT_REFRESH:
		usage_page_refresh()
	case UP_HIT_CLOSE:
		usage_page_close()
	case UP_HIT_PERIOD_TODAY:
		upage.period = .Today
		app.redraw = true
	case UP_HIT_PERIOD_WEEK:
		upage.period = .Week
		app.redraw = true
	case UP_HIT_PERIOD_MONTH:
		upage.period = .Month
		app.redraw = true
	case UP_HIT_SETTINGS:
		settings_page_open(.Agents)
	}
}

@(private = "file")
up_period_of :: proc(today, week, month: core.Usage_Period, p: Usage_Page_Period) -> core.Usage_Period {
	switch p {
	case .Today: return today
	case .Week:  return week
	case .Month: return month
	}
	return week
}

@(private = "file")
up_period_label :: proc(p: Usage_Page_Period) -> string {
	switch p {
	case .Today: return "Today"
	case .Week:  return "7 days"
	case .Month: return "30 days"
	}
	return "7 days"
}

@(private = "file")
up_button :: proc(id: clay.ElementId, hit_k: int, label: string, primary := false, disabled := false) {
	th := theme()
	hov := !disabled && ui_hover == Hit(Hit_Upage(hit_k))
	bg := disabled ? mix(th.bg_elevated, th.text, 0.03) : (primary ? th.accent : th.bg_elevated)
	if hov do bg = primary ? mix(th.accent, th.text, 0.14) : mix(th.bg_elevated, th.text, 0.08)
	fg := disabled ? with_alpha(th.text_muted, DISABLED_ALPHA + 0.2) : (primary ? th.text_on_accent : th.text)
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(BUTTON_H))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(bg),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = {color = cc(primary && !disabled ? bg : th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		clay.TextDynamic(label, txt_single(fg, FONT_UI_SMALL | (primary && !disabled ? WEIGHT_BOLD : WEIGHT_REGULAR)))
	}
}

usage_page_layout :: proc() {
	th := theme()
	now := core.usage_now()
	if upage.top {
		upage.top = false
		if sc := clay.GetScrollContainerData(clay.ID("upbody")); sc.found do sc.scrollPosition^ = {}
	}
	// Partition entries into plan-limit accounts (Codex, Claude Code) and local providers (Antigravity, pi).
	plan_accts := make([dynamic]int, context.temp_allocator)
	local_accts := make([dynamic]int, context.temp_allocator)
	total_today_cost, total_week_cost, total_month_cost: f64
	total_today_tok, total_week_tok, total_month_tok: i64
	for &e, i in state.usage {
		if e.source == .Codex || e.source == .Claude {
			append(&plan_accts, i)
		} else {
			append(&local_accts, i)
			total_today_cost += e.today.cost
			total_week_cost += e.week.cost
			total_month_cost += e.month.cost
			total_today_tok += core.usage_period_tokens(e.today)
			total_week_tok += core.usage_period_tokens(e.week)
			total_month_tok += core.usage_period_tokens(e.month)
		}
	}

	// Centre width estimate for clipping text safely inside cards.
	left_w, right_w := column_widths()
	avail_w := max(ui_win_w - (left_w + right_w) * app.dpi - px(2 * SP_4), px(180))
	col_w := min(avail_w, px(UP_MAX_W))
	card_inner_w := max(col_w - px(2 * SP_3), px(120))

	if clay.UI(clay.ID("upage"))({
		layout = {
			sizing = {clay.SizingGrow(), clay.SizingGrow()},
			layoutDirection = .TopToBottom,
			childAlignment = {x = .Center},
			padding = {pu(SP_4), pu(SP_4), pu(SP_4), pu(SP_4)},
		},
		backgroundColor = cc(th.bg_app),
	}) {
		if clay.UI(clay.ID("upbody"))({
			layout = {sizing = {clay.SizingFixed(col_w), clay.SizingGrow()}, layoutDirection = .TopToBottom, childGap = pu(SP_3)},
			clip = {vertical = true, childOffset = clay.GetScrollOffset()},
		}) {
			// Header: title + summary on the left, Refresh + Close on the right.
			if clay.UI()({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}},
			}) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(2)}}) {
					clay.Text("Usage", txt(th.text, WEIGHT_BOLD))
					sum := up_summary_line(len(plan_accts), len(local_accts), total_today_cost, total_week_cost, total_month_cost, total_today_tok, total_week_tok, total_month_tok)
					if sum != "" do clay.TextDynamic(clip(sum, max(col_w - px(160), px(80)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
				}
				if len(state.usage) > 0 do up_button(clay.ID("up_refresh"), UP_HIT_REFRESH, upage.refreshing ? "Refreshing…" : "Refresh", disabled = upage.refreshing)
				up_button(clay.ID("up_close"), UP_HIT_CLOSE, "Close")
			}

			if len(state.usage) == 0 {
				gap(SP_4)
				if clay.UI()({
					layout = {
						sizing = {clay.SizingGrow(), clay.SizingFit()},
						layoutDirection = .TopToBottom,
						padding = clay.PaddingAll(pu(SP_4)),
						childGap = pu(SP_2),
						childAlignment = {x = .Center},
					},
					backgroundColor = cc(th.bg_panel),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
					border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
				}) {
					clay.Text("No usage data yet", txt_single(th.text, WEIGHT_BOLD))
					desc_w, _ := wrap_clip("Install Codex or Claude Code for plan-limit bars, or run pi / Antigravity sessions for local token and cost totals.", max(col_w - px(2 * SP_4), px(80)), 4, FONT_UI_SMALL)
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childAlignment = {x = .Center}}}) {
						clay.TextDynamic(desc_w, txt_wrap(th.text_muted, FONT_UI_SMALL, .Newlines, .Center))
					}
					gap(SP_1)
					up_button(clay.ID("up_settings"), UP_HIT_SETTINGS, "Coding agents settings…")
				}
				return
			}

			// Section 1: Plan limits (Codex & Claude Code)
			if len(plan_accts) > 0 {
				up_section_head("PLAN LIMITS", fmt.tprintf("%d account%s", len(plan_accts), len(plan_accts) == 1 ? "" : "s"))
				for idx in plan_accts {
					up_plan_card(state.usage[idx], now, card_inner_w)
				}
			}

			// Section 2: Local providers (Antigravity & all pi providers)
			if len(local_accts) > 0 {
				if len(plan_accts) > 0 do gap(SP_2)
				// Header + Today / 7d / 30d period pills (clipped left title so pills stay inside col_w)
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(HEADER_H))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					pills_w := text_w("Today", FONT_UI_SMALL) + text_w("7d", FONT_UI_SMALL) + text_w("30d", FONT_UI_SMALL) + px(6 * SP_2 + 3 * SP_2)
					clay.TextDynamic(clip("PROVIDERS (PI & ANTIGRAVITY)", max(col_w - pills_w, px(40)), FONT_UI_SMALL | WEIGHT_HEADER), txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
					spacer()
					up_period_pill(clay.ID("up_p0"), UP_HIT_PERIOD_TODAY, "Today", upage.period == .Today)
					up_period_pill(clay.ID("up_p1"), UP_HIT_PERIOD_WEEK, "7d", upage.period == .Week)
					up_period_pill(clay.ID("up_p2"), UP_HIT_PERIOD_MONTH, "30d", upage.period == .Month)
				}
				for idx in local_accts {
					up_local_card(state.usage[idx], upage.period, card_inner_w)
				}
			}

			// Section 3: Subagents breakdown (Parent vs Subagents & By Role) — hidden cleanly when zero subagent spend exists.
			if state.usage_subagents.subagent_month.turns > 0 || len(state.usage_subagents.roles) > 0 {
				gap(SP_2)
				up_section_head("SUBAGENTS BREAKDOWN", up_period_label(upage.period))
				up_subagents_card(state.usage_subagents, upage.period, card_inner_w)
			}
			gap(SP_4)
		}
	}
}

@(private = "file")
up_summary_line :: proc(n_plan, n_local: int, c_day, c_wk, c_mo: f64, t_day, t_wk, t_mo: i64) -> string {
	parts := make([dynamic]string, context.temp_allocator)
	if n_plan > 0 do append(&parts, fmt.tprintf("%d plan account%s", n_plan, n_plan == 1 ? "" : "s"))
	if n_local > 0 do append(&parts, fmt.tprintf("%d provider%s", n_local, n_local == 1 ? "" : "s"))
	if c_day > 0 do append(&parts, fmt.tprintf("Today %s", core.usage_cost_text(c_day)))
	else if t_day > 0 do append(&parts, fmt.tprintf("Today %s tok", core.usage_tokens_text(t_day)))
	if c_wk > 0 do append(&parts, fmt.tprintf("7d %s", core.usage_cost_text(c_wk)))
	else if t_wk > 0 do append(&parts, fmt.tprintf("7d %s tok", core.usage_tokens_text(t_wk)))
	if len(parts) == 0 && t_mo > 0 {
		if c_mo > 0 do append(&parts, fmt.tprintf("30d %s", core.usage_cost_text(c_mo)))
		else do append(&parts, fmt.tprintf("30d %s tok", core.usage_tokens_text(t_mo)))
	}
	return strings.join(parts[:], " · ", context.temp_allocator)
}

@(private = "file")
up_section_head :: proc(title, meta: string) {
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(HEADER_H))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.TextDynamic(title, txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
		spacer()
		if meta != "" do clay.TextDynamic(meta, txt_single(th.text_muted, FONT_UI_SMALL))
	}
}

@(private = "file")
up_period_pill :: proc(id: clay.ElementId, hit_k: int, label: string, active: bool) {
	th := theme()
	hov := ui_hover == Hit(Hit_Upage(hit_k))
	bg := active ? th.accent : (hov ? mix(th.bg_panel, th.text, 0.08) : th.bg_panel)
	fg := active ? th.text_on_accent : th.text_secondary
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(22))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(bg),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = {color = cc(active ? bg : th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		clay.TextDynamic(label, txt_single(fg, FONT_UI_SMALL | (active ? WEIGHT_BOLD : WEIGHT_REGULAR)))
	}
}

@(private = "file")
up_plan_card :: proc(e: core.Usage_Account, now: i64, inner_w: f32) {
	th := theme()
	r := core.usage_row(e, now)
	k: f32 = r.stale ? USAGE_STALE_ALPHA : 1
	if clay.UI()({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_1)},
		backgroundColor = cc(th.bg_panel),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		// Card header: account name + plan badge on left, source + age on right
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(UP_ROW_H))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			src_text := e.via != .None ? core.USAGE_VIA_FROM[e.via] : core.USAGE_SOURCE_FROM[e.source]
			age_text := r.reading ? "reading…" : r.age
			right_meta := age_text != "" ? fmt.tprintf("%s · %s", src_text, age_text) : src_text
			rw := min(text_w(right_meta, FONT_UI_SMALL), inner_w * 0.45)
			lw := max(inner_w - rw - px(SP_2), px(32))
			title_str := e.plan != "" ? fmt.tprintf("%s  (%s)", r.title, core.usage_plan_name(e.plan)) : r.title
			clay.TextDynamic(clip(title_str, lw, WEIGHT_BOLD), txt_single(with_alpha(th.text, k), WEIGHT_BOLD))
			spacer()
			clay.TextDynamic(clip(right_meta, rw, FONT_UI_SMALL), txt_single(with_alpha(th.text_muted, k), FONT_UI_SMALL))
		}

		if r.note != "" {
			col := len(r.bars) > 0 ? th.error : th.text_muted
			clay.TextDynamic(clip(r.note, inner_w, FONT_UI_SMALL), txt(with_alpha(col, k), FONT_UI_SMALL))
		}

		// Every window — both main windows (5h, wk) AND per-model windows (Opus, Sonnet, extra buckets)!
		if e.status == .Ok {
			for w in e.windows {
				wlabel := core.usage_window_label(w.window_mins)
				if w.name != "" do wlabel = fmt.tprintf("%s %s", w.name, wlabel)
				pct := w.used_percent < 0 ? -1 : int(math.round(w.used_percent))
				passed := core.usage_reset_passed(w, e.read_at, now)
				reset := ""
				if w.resets_at > 0 do reset = w.resets_at <= e.read_at ? "reset passed" : fmt.tprintf("resets %s", core.usage_clock_text(w.resets_at, now))
				note := passed ? fmt.tprintf("reset at %s, no new data", core.usage_clock_text(w.resets_at, now)) : ""
				lvl := passed || pct < 0 ? core.Usage_Level.Normal : core.usage_level(f64(pct), e.limit_hit && w.name == "" || pct >= 100)
				up_window_bar(wlabel, pct, lvl, reset, passed, note, inner_w, k)
			}
		}

		// Footer metadata: credits, folder(s), live note, or last error
		foot := make([dynamic]string, context.temp_allocator)
		if e.credits != "" do append(&foot, fmt.tprintf("credits: %s", e.credits))
		home := core.path_tilde(e.home)
		for h in e.also do home = fmt.tprintf("%s + %s", home, core.path_tilde(h))
		if home != "" do append(&foot, home)
		if e.live_note != "" do append(&foot, e.live_note)
		if e.error != "" && e.status == .Ok do append(&foot, fmt.tprintf("last read failed: %s", e.error))
		if len(foot) > 0 {
			line := strings.join(foot[:], " · ", context.temp_allocator)
			clay.TextDynamic(clip(line, inner_w, FONT_UI_SMALL), txt(with_alpha(th.text_muted, k), FONT_UI_SMALL))
		}
	}
}

@(private = "file")
up_window_bar :: proc(label: string, percent: int, level: core.Usage_Level, reset: string, passed: bool, note: string, inner_w: f32, k: f32) {
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(UP_ROW_H))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		lw := max(px(72), min(text_w(label, FONT_UI_SMALL), inner_w * 0.35))
		if clay.UI()({layout = {sizing = {clay.SizingFixed(lw), clay.SizingFit()}}}) {
			clay.TextDynamic(clip(label, lw, FONT_UI_SMALL), txt(with_alpha(th.text_secondary, k), FONT_UI_SMALL))
		}
		if passed {
			clay.TextDynamic(clip(note, max(inner_w - lw - px(SP_2), px(40)), FONT_UI_SMALL), txt(with_alpha(th.text_muted, k), FONT_UI_SMALL))
			return
		}
		pct_str := percent >= 0 ? fmt.tprintf("%d%%", percent) : "?"
		pw := text_w("100%", FONT_UI_SMALL)
		rw := reset != "" ? text_w(reset, FONT_UI_SMALL) + px(SP_2) : 0
		room := inner_w - lw - pw - 2 * px(SP_2)
		bar_w := min(px(UP_BAR_W), room - rw)
		if bar_w < px(UP_BAR_MIN_W) {
			reset_shown := ""
			bar_w = min(px(UP_BAR_W), room)
			_ = reset_shown
			rw = 0
		}
		if bar_w >= px(UP_BAR_MIN_W) / 2 {
			if clay.UI()({
				layout = {sizing = {clay.SizingFixed(bar_w), clay.SizingFixed(px(UP_BAR_H))}},
				backgroundColor = cc(with_alpha(th.border, k)),
				cornerRadius = clay.CornerRadiusAll(px(UP_BAR_H / 2)),
			}) {
				fill := percent > 0 ? bar_w * f32(min(percent, 100)) / 100 : 0
				if fill > 0 {
					if clay.UI()({
						layout = {sizing = {clay.SizingFixed(max(fill, px(UP_BAR_H))), clay.SizingGrow()}},
						backgroundColor = cc(with_alpha(usage_level_col(level), k)),
						cornerRadius = clay.CornerRadiusAll(px(UP_BAR_H / 2)),
					}) {}
				}
			}
		}
		if clay.UI()({layout = {sizing = {clay.SizingFixed(pw), clay.SizingFit()}, childAlignment = {x = .Right}}}) {
			clay.TextDynamic(pct_str, txt_single(with_alpha(usage_pct_col(level), k), FONT_UI_SMALL))
		}
		if rw > 0 && reset != "" do clay.TextDynamic(reset, txt_single(with_alpha(th.text_muted, k), FONT_UI_SMALL))
	}
}

@(private = "file")
up_local_card :: proc(e: core.Usage_Account, period: Usage_Page_Period, inner_w: f32) {
	th := theme()
	sel := up_period_of(e.today, e.week, e.month, period)
	sel_tok := core.usage_period_tokens(sel)

	if clay.UI()({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_1)},
		backgroundColor = cc(th.bg_panel),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		// Header: Provider name on left, selected period summary on right
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(UP_ROW_H))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			right_str := "no activity"
			if sel.turns > 0 {
				if sel.cost > 0 do right_str = fmt.tprintf("%s · %s tok · %d turn%s", core.usage_cost_text(sel.cost), core.usage_tokens_text(sel_tok), sel.turns, sel.turns == 1 ? "" : "s")
				else do right_str = fmt.tprintf("%s tok · %d turn%s", core.usage_tokens_text(sel_tok), sel.turns, sel.turns == 1 ? "" : "s")
			}
			rw := min(text_w(right_str, FONT_UI_SMALL), inner_w * 0.55)
			lw := max(inner_w - rw - px(SP_2), px(32))
			clay.TextDynamic(clip(e.label != "" ? e.label : e.provider, lw, WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
			spacer()
			clay.TextDynamic(clip(right_str, rw, FONT_UI_SMALL), txt_single(sel.turns > 0 ? th.text_secondary : th.text_muted, FONT_UI_SMALL))
		}

		// 3-period overview + token split for selected period
		p_str :: proc(lbl: string, p: core.Usage_Period) -> string {
			if p.turns <= 0 do return fmt.tprintf("%s 0", lbl)
			if p.cost > 0 do return fmt.tprintf("%s %s (%s)", lbl, core.usage_cost_text(p.cost), core.usage_tokens_text(core.usage_period_tokens(p)))
			return fmt.tprintf("%s %s", lbl, core.usage_tokens_text(core.usage_period_tokens(p)))
		}
		overview := fmt.tprintf("%s · %s · %s", p_str("Today", e.today), p_str("7d", e.week), p_str("30d", e.month))
		clay.TextDynamic(clip(overview, inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))

		if sel.turns > 0 {
			split := fmt.tprintf("%s tokens: in %s · out %s · cache read %s%s",
				up_period_label(period),
				core.usage_tokens_text(sel.input),
				core.usage_tokens_text(sel.output),
				core.usage_tokens_text(sel.cache_read),
				sel.cache_write > 0 ? fmt.tprintf(" · cache write %s", core.usage_tokens_text(sel.cache_write)) : "",
			)
			clay.TextDynamic(clip(split, inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		}

		// Per-model breakdown rows for the selected period (or 30d fallback if selected period is empty)
		if len(e.models) > 0 {
			any_in_period := false
			for m in e.models do if up_period_of(m.today, m.week, m.month, period).turns > 0 {
				any_in_period = true
				break
			}
			if any_in_period {
				gap(SP_1)
				for m in e.models {
					mp := up_period_of(m.today, m.week, m.month, period)
					if mp.turns <= 0 do continue
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(USAGE_LINE_H))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						mstat := mp.cost > 0 ? fmt.tprintf("%s · %s tok · %d", core.usage_cost_text(mp.cost), core.usage_tokens_text(core.usage_period_tokens(mp)), mp.turns) : fmt.tprintf("%s tok · %d", core.usage_tokens_text(core.usage_period_tokens(mp)), mp.turns)
						mw := min(text_w(mstat, FONT_UI_SMALL), inner_w * 0.52)
						lw := max(inner_w - mw - px(SP_2), px(32))
						clay.TextDynamic(clip(m.model, lw, FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
						spacer()
						clay.TextDynamic(clip(mstat, mw, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
					}
				}
			}
		}
	}
}

@(private = "file")
up_duration_text :: proc(ms: i64) -> string {
	if ms <= 0 do return ""
	if ms < 1000 do return fmt.tprintf("%dms", ms)
	secs := ms / 1000
	if secs < 60 do return fmt.tprintf("%ds", secs)
	mins := secs / 60
	rem_s := secs % 60
	if mins < 60 do return rem_s > 0 ? fmt.tprintf("%dm%02ds", mins, rem_s) : fmt.tprintf("%dm", mins)
	hrs := mins / 60
	return fmt.tprintf("%dh%02dm", hrs, mins % 60)
}

@(private = "file")
up_subagents_card :: proc(sub: core.Usage_Subagent_Summary, period: Usage_Page_Period, inner_w: f32) {
	th := theme()
	parent_p := up_period_of(sub.parent_today, sub.parent_week, sub.parent_month, period)
	sub_p := up_period_of(sub.subagent_today, sub.subagent_week, sub.subagent_month, period)
	parent_tok := core.usage_period_tokens(parent_p)
	sub_tok := core.usage_period_tokens(sub_p)
	total_tok := parent_tok + sub_tok
	total_cost := parent_p.cost + sub_p.cost

	sub_share_pct := 0
	if total_cost > 0 {
		sub_share_pct = int(math.round(sub_p.cost * 100.0 / total_cost))
	} else if total_tok > 0 {
		sub_share_pct = int(math.round(f64(sub_tok) * 100.0 / f64(total_tok)))
	}
	parent_share_pct := (total_cost > 0 || total_tok > 0) ? (100 - sub_share_pct) : 0

	if clay.UI(clay.ID("up_subagents"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_1)},
		backgroundColor = cc(th.bg_panel),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		// Parent vs Subagents header
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(UP_ROW_H))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			right_str := "no activity in period"
			if sub_p.turns > 0 {
				if sub_p.cost > 0 do right_str = fmt.tprintf("%s · %s tok · %d%% of spend", core.usage_cost_text(sub_p.cost), core.usage_tokens_text(sub_tok), sub_share_pct)
				else do right_str = fmt.tprintf("%s tok · %d%% of tokens", core.usage_tokens_text(sub_tok), sub_share_pct)
			}
			rw := min(text_w(right_str, FONT_UI_SMALL), inner_w * 0.55)
			lw := max(inner_w - rw - px(SP_2), px(32))
			clay.TextDynamic(clip("Parent vs Subagents", lw, WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
			spacer()
			clay.TextDynamic(clip(right_str, rw, FONT_UI_SMALL), txt_single(sub_p.turns > 0 ? th.text_secondary : th.text_muted, FONT_UI_SMALL))
		}

		// Summary split line + horizontal split bar
		fmt_side :: proc(lbl: string, p: core.Usage_Period, tok: i64, pct: int) -> string {
			if p.turns <= 0 do return fmt.tprintf("%s 0", lbl)
			if p.cost > 0 do return fmt.tprintf("%s %s (%s · %d%%)", lbl, core.usage_cost_text(p.cost), core.usage_tokens_text(tok), pct)
			return fmt.tprintf("%s %s tok (%d%%)", lbl, core.usage_tokens_text(tok), pct)
		}
		split_line := fmt.tprintf("%s  ·  %s", fmt_side("Parent", parent_p, parent_tok, parent_share_pct), fmt_side("Subagents", sub_p, sub_tok, sub_share_pct))
		clay.TextDynamic(clip(split_line, inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))

		if total_tok > 0 || total_cost > 0 {
			bar_w := max(inner_w, px(80))
			sub_w := bar_w * f32(clamp(sub_share_pct, 0, 100)) / 100.0
			if clay.UI()({
				layout = {sizing = {clay.SizingFixed(bar_w), clay.SizingFixed(px(UP_BAR_H))}},
				backgroundColor = cc(th.border),
				cornerRadius = clay.CornerRadiusAll(px(UP_BAR_H / 2)),
			}) {
				if sub_w > 0 {
					if clay.UI()({
						layout = {sizing = {clay.SizingFixed(max(sub_w, px(UP_BAR_H))), clay.SizingGrow()}},
						backgroundColor = cc(th.accent),
						cornerRadius = clay.CornerRadiusAll(px(UP_BAR_H / 2)),
					}) {}
				}
			}
		}

		// By Role table
		if len(sub.roles) > 0 {
			gap(SP_1)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(USAGE_LINE_H))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.Text("BY ROLE", txt(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
				spacer()
				clay.Text("Runs · Tokens · Cost", txt(th.text_muted, FONT_UI_SMALL))
			}
			any_role_in_period := false
			for sr in sub.roles {
				if up_period_of(sr.today, sr.week, sr.month, period).turns > 0 {
					any_role_in_period = true
					break
				}
			}
			if !any_role_in_period {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(USAGE_LINE_H))}, childAlignment = {y = .Center}}}) {
					clay.Text("No subagent activity in period", txt(th.text_muted, FONT_UI_SMALL))
				}
			} else {
				for sr in sub.roles {
					rp := up_period_of(sr.today, sr.week, sr.month, period)
					if rp.turns <= 0 do continue
					rruns: i64
					switch period {
					case .Today: rruns = sr.today_runs
					case .Week:  rruns = sr.week_runs
					case .Month: rruns = sr.runs
					}
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(USAGE_LINE_H))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						parts := make([dynamic]string, 0, 4, context.temp_allocator)
						if rruns > 0 do append(&parts, fmt.tprintf("%d run%s", rruns, rruns == 1 ? "" : "s"))
						append(&parts, fmt.tprintf("%s tok", core.usage_tokens_text(core.usage_period_tokens(rp))))
						if rp.cost > 0 do append(&parts, core.usage_cost_text(rp.cost))
						if dstr := up_duration_text(sr.avg_duration_ms); dstr != "" do append(&parts, fmt.tprintf("avg %s", dstr))
						rstat := strings.join(parts[:], " · ", context.temp_allocator)
						rw := min(text_w(rstat, FONT_UI_SMALL), inner_w * 0.55)
						lw := max(inner_w - rw - px(SP_2), px(32))
						clay.TextDynamic(clip(sr.role, lw, FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
						spacer()
						clay.TextDynamic(clip(rstat, rw, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
					}
				}
			}
		}
	}
}
