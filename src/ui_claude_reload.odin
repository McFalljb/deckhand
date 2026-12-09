package main

// The Claude Code bars over the centre (claude_reload.odin has the model), beside pi's
// (ui_reload.odin) and in the same look: one for changed Claude files a running session reads
// only at start ("Claude Code settings changed — Restart N idle Claude tabs") and one for a
// Claude Code update ("Claude Code updated to X — Restart N idle Claude tabs"). Each has
// Details (which files changed, what each Claude tab does), Later and Restart; and Restart anyway
// while a waiting restart is held only by a subagent silent for hours (claude_restart_anyway).
// Codex's bar (changed Codex files a running Codex reads only at start: "Codex settings changed —
// Restart N idle Codex tabs") is the settings bar's twin for Codex tabs (harness codex).

import "core:fmt"
import "core:os"
import "core:strings"
import "core"
import clay "../build/clay-odin"

Claude_Reload_Part :: enum u8 {
	Restart,
	Details,
	Later,
	Update_Restart,
	Update_Details,
	Update_Later,
	Anyway,
	Update_Anyway,
	Codex_Restart,
	Codex_Details,
	Codex_Later,
	Copilot_Restart,
	Copilot_Details,
	Copilot_Later,
}

// Which bar: Claude's update and settings bars, Codex's and Copilot's settings bars.
@(private = "file")
Bar_Kind :: enum u8 {
	Settings,
	Update,
	Codex,
	Copilot,
}

Hit_Claude_Reload :: struct {
	part: Claude_Reload_Part,
}

@(private = "file")
IDS := [Claude_Reload_Part]string {
	.Restart         = "creload_go",
	.Details         = "creload_details",
	.Later           = "creload_later",
	.Update_Restart  = "cupdate_go",
	.Update_Details  = "cupdate_details",
	.Update_Later    = "cupdate_later",
	.Anyway          = "creload_anyway",
	.Update_Anyway   = "cupdate_anyway",
	.Codex_Restart   = "xreload_go",
	.Codex_Details   = "xreload_details",
	.Codex_Later     = "xreload_later",
	.Copilot_Restart = "kreload_go",
	.Copilot_Details = "kreload_details",
	.Copilot_Later   = "kreload_later",
}

// UI state: the Details lists that are open.
@(private = "file")
open_details: [Bar_Kind]bool

// The bars' model is the core's (reload_bars.odin): a browser shows the same text.
claude_reload_counts :: core.claude_reload_counts
claude_bar_shows :: core.claude_bar_shows
claude_reload_message :: core.claude_reload_message

claude_reload_silent_tab :: core.claude_reload_silent_tab

// ~ for the home folder.
@(private = "file")
short_path :: proc(p: string) -> string {
	h := os.get_env("HOME", context.temp_allocator)
	if h != "" && strings.has_prefix(p, h) && (len(p) == len(h) || p[len(h)] == '/') do return strings.concatenate({"~", p[len(h):]}, context.temp_allocator)
	return p
}

// What one Claude tab does about it, for Details ("" = not concerned).
@(private = "file")
tab_line :: proc(s: ^core.Open_Session, t: ^core.Tab, update: bool) -> string {
	what: string
	switch {
	case t.reload.queued == .Restart:
		what = t.reload.note != "" ? t.reload.note : "restarts when idle"
	case update ? core.claude_reload_outdated(t) : t.reload.stale:
		switch core.claude_restart_class(t) {
		case .Idle:      what = update ? fmt.tprintf("idle, on %s", core.claude_version_label(t.reload.version)) : "idle"
		case .Busy:      what = "busy: restarts once idle"
		case .Blocked:   what = "a subagent runs"
		case .No_Bridge:
			ct, _ := t.kind.(core.Claude_Tab)
			switch ct.harness {
			case .Codex, .Agy, .Copilot: what = "no conversation yet: new settings apply when you restart it"
			case .Claude, .Pi: what = "never reported its conversation (its hooks did not run)"
			}
		}
	case t.reload.note != "":
		what = t.reload.note
	case:
		return ""
	}
	return fmt.tprintf("%s · %s — %s", core.session_where(s), t.title, what)
}

// The bars and their Details, at the top of the centre (ui.odin), under pi's.
claude_reload_bars :: proc() {
	if claude_bar_shows(true) do bar(.Update)
	if claude_bar_shows(false) do bar(.Settings)
	if claude_bar_shows(false, .Codex) do bar(.Codex)
	if claude_bar_shows(false, .Copilot) do bar(.Copilot)
}

@(private = "file")
bar :: proc(kind: Bar_Kind) {
	th := theme()
	update := kind == .Update
	codex := kind == .Codex
	copilot := kind == .Copilot
	h := codex ? core.Harness.Codex : copilot ? core.Harness.Copilot : core.Harness.Claude
	msg, can := claude_reload_message(update, h)
	go := update ? Claude_Reload_Part.Update_Restart : codex ? .Codex_Restart : copilot ? .Copilot_Restart : .Restart
	details := update ? Claude_Reload_Part.Update_Details : codex ? .Codex_Details : copilot ? .Copilot_Details : .Details
	later := update ? Claude_Reload_Part.Update_Later : codex ? .Codex_Later : copilot ? .Copilot_Later : .Later
	anyway := update ? Claude_Reload_Part.Update_Anyway : .Anyway
	open := open_details[kind]
	silent: ^core.Tab
	why: string
	if !codex && !copilot do silent, why = claude_reload_silent_tab(update)
	if silent != nil do msg = fmt.tprintf("%s · %s: %s", msg, silent.title, why)
	bar_id := update ? "claude_update_bar" : codex ? "codex_reload_bar" : copilot ? "copilot_reload_bar" : "claude_reload_bar"
	actions := make([dynamic]UI_Banner_Action, 0, 4, context.temp_allocator)
	td, _ := claude_reload_tip(Hit_Claude_Reload{details})
	tl, _ := claude_reload_tip(Hit_Claude_Reload{later})
	ta, _ := claude_reload_tip(Hit_Claude_Reload{anyway})
	tg, _ := claude_reload_tip(Hit_Claude_Reload{go})
	append(&actions, UI_Banner_Action{id = clay.ID(IDS[details]), label = open ? "Hide details" : "Details", short_label = open ? "Hide" : "Details", hit = Hit_Claude_Reload{details}, tip = td})
	append(&actions, UI_Banner_Action{id = clay.ID(IDS[later]), label = "Later", hit = Hit_Claude_Reload{later}, tip = tl})
	if silent != nil do append(&actions, UI_Banner_Action{id = clay.ID(IDS[anyway]), label = "Restart anyway", short_label = "Anyway", hit = Hit_Claude_Reload{anyway}, tip = ta})
	if can do append(&actions, UI_Banner_Action{id = clay.ID(IDS[go]), label = "Restart", hit = Hit_Claude_Reload{go}, tip = tg, primary = true})
	ui_banner({
		id        = clay.ID(bar_id),
		has_dot   = true,
		dot_col   = update ? th.done : th.accent,
		msg       = msg,
		width     = centre_width(),
		max_lines = 2,
		actions   = actions[:],
	})
	if open do details_list(kind)
}

@(private = "file")
details_list :: proc(kind: Bar_Kind) {
	th := theme()
	update := kind == .Update
	codex := kind == .Codex
	copilot := kind == .Copilot
	want_h := codex ? core.Harness.Codex : copilot ? core.Harness.Copilot : core.Harness.Claude
	info := codex ? &state.reload.codex : copilot ? &state.reload.copilot : &state.reload.claude
	lines := make([dynamic]string, context.temp_allocator)
	if !update {
		ch := info.changed[:]
		for p, i in ch {
			if i == RELOAD_DETAIL_ROWS {
				append(&lines, fmt.tprintf("+%d more", len(ch) - i + info.changed_more))
				break
			}
			append(&lines, short_path(p))
		}
		if len(ch) <= RELOAD_DETAIL_ROWS && info.changed_more > 0 do append(&lines, fmt.tprintf("+%d more", info.changed_more))
	}
	tabs := make([dynamic]string, context.temp_allocator)
	for &s in state.open_sessions {
		if s.machine != 0 do continue // another machine's tabs are its core's
		for &t in s.tabs {
			if ct, is := t.kind.(core.Claude_Tab); !is || t.machine != 0 || t.status != .Running || core.claude_kind_harness(ct.harness) != want_h do continue
			if l := tab_line(&s, &t, update); l != "" do append(&tabs, l)
		}
	}
	list_id := update ? "claude_update_list" : codex ? "codex_reload_list" : copilot ? "copilot_reload_list" : "claude_reload_list"
	if clay.UI(clay.ID(list_id))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(TERM_PAD + DOT + SP_2), pu(TERM_PAD), pu(SP_1), pu(SP_2)}, childGap = pu(SP_1 / 2), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		room := centre_width() - px(2 * TERM_PAD + DOT + SP_2)
		if len(lines) > 0 {
			hdr := codex ? "Changed (read when Codex starts)" : copilot ? "Changed (read when Copilot starts)" : "Changed (read when Claude starts)"
			hw, _ := wrap_clip(hdr, max(px(60), room), 2, FONT_UI_SMALL)
			clay.TextDynamic(hw, txt_wrap(th.text_secondary, FONT_UI_SMALL))
			for l in lines do clay.TextDynamic(clip(l, room, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		}
		if len(tabs) > 0 {
			thdr := codex ? "Codex tabs (each resumes its conversation; what it runs stops)" : copilot ? "Copilot tabs (each resumes its conversation; what it runs stops)" : "Claude tabs (each resumes its conversation; its background work stops)"
			tw, _ := wrap_clip(thdr, max(px(60), room), 2, FONT_UI_SMALL)
			clay.TextDynamic(tw, txt_wrap(th.text_secondary, FONT_UI_SMALL))
			for l, i in tabs {
				if i == RELOAD_DETAIL_ROWS {
					clay.TextDynamic(fmt.tprintf("+%d more", len(tabs) - i), txt_single(th.text_muted, FONT_UI_SMALL))
					break
				}
				clay.TextDynamic(clip(l, room, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
			}
		}
		if len(lines) == 0 && len(tabs) == 0 {
			none_s := codex ? "No Codex tab is running" : copilot ? "No Copilot tab is running" : "No Claude tab is running"
			clay.TextDynamic(clip(none_s, max(px(60), room), FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
}

claude_reload_hit :: proc() -> Hit {
	for id, part in IDS do if clay.PointerOver(clay.ID(id)) do return Hit_Claude_Reload{part}
	return nil
}

claude_reload_tip :: proc(h: Hit_Claude_Reload) -> (label, keys: string) {
	switch h.part {
	case .Restart:        return "Restart the idle Claude tabs (each resumes its conversation; background work stops); busy ones once idle", ""
	case .Update_Restart: return "Restart the idle Claude tabs on the new Claude Code (each resumes its conversation); busy ones once idle", ""
	case .Details:        return open_details[.Settings] ? "Hide the list" : "Which files changed, and what each Claude tab does", ""
	case .Update_Details: return open_details[.Update] ? "Hide the list" : "Which Claude tabs run an older Claude Code", ""
	case .Later, .Codex_Later, .Copilot_Later: return "Hide this until the next change (stops waiting restarts)", ""
	case .Update_Later:   return "Hide this until the next Claude Code update (stops waiting restarts)", ""
	case .Anyway, .Update_Anyway:
		return "Restart that tab now: its subagent has reported nothing for hours, but may still be working (it stops)", ""
	case .Codex_Restart:   return "Restart the idle Codex tabs (each resumes its conversation; what it runs stops); busy ones once idle", ""
	case .Codex_Details:   return open_details[.Codex] ? "Hide the list" : "Which files changed, and what each Codex tab does", ""
	case .Copilot_Restart: return "Restart the idle Copilot tabs (each resumes its conversation; what it runs stops); busy ones once idle", ""
	case .Copilot_Details: return open_details[.Copilot] ? "Hide the list" : "Which files changed, and what each Copilot tab does", ""
	}
	return "", ""
}

// A click on a bar's button (main.odin).
claude_reload_click :: proc(h: Hit_Claude_Reload) {
	switch h.part {
	case .Restart:        ui_do(core.Claude_Restart_Changed{})
	case .Update_Restart: ui_do(core.Claude_Restart_Changed{update = true})
	case .Details:        open_details[.Settings] = !open_details[.Settings]
	case .Update_Details: open_details[.Update] = !open_details[.Update]
	case .Later:
		open_details[.Settings] = false
		ui_do(core.Claude_Reload_Later{})
	case .Update_Later:
		open_details[.Update] = false
		ui_do(core.Claude_Reload_Later{update = true})
	case .Codex_Restart:  ui_do(core.Claude_Restart_Changed{harness = .Codex})
	case .Codex_Details:  open_details[.Codex] = !open_details[.Codex]
	case .Codex_Later:
		open_details[.Codex] = false
		ui_do(core.Claude_Reload_Later{harness = .Codex})
	case .Copilot_Restart: ui_do(core.Claude_Restart_Changed{harness = .Copilot})
	case .Copilot_Details: open_details[.Copilot] = !open_details[.Copilot]
	case .Copilot_Later:
		open_details[.Copilot] = false
		ui_do(core.Claude_Reload_Later{harness = .Copilot})
	case .Anyway, .Update_Anyway:
		if t, _ := claude_reload_silent_tab(h.part == .Update_Anyway); t != nil do ui_do(core.Claude_Restart_Anyway{tab_id = t.id})
	}
	app.redraw = true
}
