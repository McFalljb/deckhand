package main

// The bar over a dead pi or Claude tab, its hits and tips (the window's; moved from
// dead_tab.odin, which keeps the restarts).

import "core:fmt"
import "core:strings"
import "core"
import clay "../build/clay-odin"

// ---- the bar over a dead pi tab (ui.odin's centre) ----

Dead_Part :: enum u8 {
	Restart,
	Restart_Model,
}

Hit_Dead_Tab :: struct {
	part: Dead_Part,
}

@(private = "file")
DEAD_IDS := [Dead_Part]string {
	.Restart       = "dead_restart",
	.Restart_Model = "dead_restart_model",
}

@(private = "file")
DEAD_LABELS := [Dead_Part]string {
	.Restart       = "Restart",
	.Restart_Model = "Restart with model…",
}
@(private = "file")
DEAD_MODEL_SHORT :: "Model…" // the narrow bar's

// The tab pane p shows when it is a dead pi or Claude tab (Atlas Chat uses its Start Atlas empty state).
@(private = "file")
dead_shown :: proc(p: ^core.Pane) -> ^core.Tab {
	s := core.cur()
	if s == nil do return nil
	tab := core.pane_shown(p)
	if tab == nil || (s.home && tab.id == core.session_main_tab(s)) do return nil
	if !core.tab_is_dead(tab) do return nil
	return tab
}

dead_tab_bar_layout :: proc(p: ^core.Pane) {
	th := theme()
	pane_id: u64 = p != nil ? p.id : 0
	// a restart waiting for the old process: said, no buttons
	if s := core.cur(); s != nil {
		if tab := core.pane_shown(p); tab != nil && !(s.home && tab.id == core.session_main_tab(s)) && tab.status == .Exited && core.restart_waiting(tab.id) {
			_, is_claude := tab.kind.(core.Claude_Tab)
			who := core.harness_short(core.tab_harness(tab^))
			ui_banner({
				id        = cid("dead_bar"),
				has_dot   = true,
				dot_col   = th.text_muted,
				msg       = is_claude ? fmt.tprintf("Restarting: waiting for the old %s to exit…", who) : "Restarting: waiting for the old pi to exit…",
				width     = pane_width(),
				use_bar_w = true,
				pane_id   = pane_id,
				min_h     = EDITOR_BAR_H,
				max_lines = 2,
			})
			return
		}
	}
	// its process runs on in a holder that stopped answering: said, no Restart (a second copy)
	if s := core.cur(); s != nil {
		if tab := core.pane_shown(p); tab != nil && !(s.home && tab.id == core.session_main_tab(s)) && tab.status == .Exited && core.tab_held_away(tab) != 0 {
			ui_banner({
				id        = cid("dead_bar"),
				has_dot   = true,
				dot_col   = th.text_muted,
				msg       = core.HELD_AWAY_TEXT,
				width     = pane_width(),
				use_bar_w = true,
				pane_id   = pane_id,
				min_h     = EDITOR_BAR_H,
				max_lines = 3,
			})
			return
		}
	}
	tab := dead_shown(p)
	if tab == nil do return
	failed := core.exit_failed(tab.exit)
	model := core.dead_tab_offers_model(tab) // "Restart with model…"
	msg := core.dead_tab_tip(tab)
	if failed do msg = strings.concatenate({msg, " — its last output is below"}, context.temp_allocator)
	actions := make([dynamic]UI_Banner_Action, 0, 2, context.temp_allocator)
	if model {
		append(&actions, UI_Banner_Action{
			id          = cid(DEAD_IDS[.Restart_Model]),
			label       = DEAD_LABELS[.Restart_Model],
			short_label = DEAD_MODEL_SHORT,
			hit         = Hit_Dead_Tab{.Restart_Model},
		})
	}
	append(&actions, UI_Banner_Action{
		id      = cid(DEAD_IDS[.Restart]),
		label   = DEAD_LABELS[.Restart],
		hit     = Hit_Dead_Tab{.Restart},
		primary = true,
	})
	ui_banner({
		id        = cid("dead_bar"),
		has_dot   = true,
		dot_col   = failed ? th.error : th.text_muted,
		msg       = msg,
		width     = pane_width(),
		use_bar_w = true,
		pane_id   = pane_id,
		min_h     = EDITOR_BAR_H,
		max_lines = 2,
		actions   = actions[:],
	})
}

dead_tab_hit :: proc() -> Hit {
	if dead_shown(hit_pane()) == nil do return nil // the bar of the pane under the pointer (ui_panes.odin)
	for id, part in DEAD_IDS do if clay.PointerOver(cid(id)) do return Hit_Dead_Tab{part}
	return nil
}

dead_tab_tip_for :: proc(h: Hit_Dead_Tab) -> (label, keys: string) {
	if tab := dead_shown(hit_pane()); tab != nil {
		if ct, is := tab.kind.(core.Claude_Tab); is {
			switch ct.harness {
			case .Codex:   return "Start Codex again in this tab, resuming its conversation (codex resume)", ""
			case .Agy:     return "Start Antigravity again in this tab (a new conversation: Deckhand does not know its conversation yet)", ""
			case .Copilot: return "Start Copilot again in this tab, resuming its session (copilot --session-id)", ""
			case .Claude, .Pi:
			}
			if h.part == .Restart_Model do return "Start Claude Code again, resuming its conversation, then pick another model (/model)", ""
			return "Start Claude Code again in this tab, resuming its conversation", ""
		}
	}
	switch h.part {
	case .Restart:       return "Start pi again in this tab, on the same session", ""
	case .Restart_Model: return "Start pi again on the same session, then pick another model in pi's selector", ""
	}
	return "", ""
}

dead_tab_click :: proc(p: ^core.Pane, h: Hit_Dead_Tab) {
	tab := dead_shown(p)
	if tab == nil do return
	if _, is := tab.kind.(core.Claude_Tab); is do ui_do(core.Claude_Restart{tab_id = tab.id, pick_model = h.part == .Restart_Model})
	else do ui_do(core.Pi_Restart{tab_id = tab.id, pick_model = h.part == .Restart_Model})
	if state.focus_widget != "" do ui_do(core.Set_Focus{""}) // the keyboard goes to the new pi
	app.redraw = true
}

// A dead pi or Claude tab's tooltip (its tab, its Open row): how it ended. "" = none.
dead_tab_hover_tip :: proc(tab: ^core.Tab) -> string {
	if !core.tab_is_dead(tab) do return ""
	return fmt.tprintf("%s — open it again to restart", core.dead_tab_tip(tab))
}

// ---- another machine's session while that machine is not online (ui.odin's centre) ----

// The machine whose session is on screen, while it is not online: its tabs show what it last sent.
machine_bar_machine :: proc() -> (m: core.Machine_View, ok: bool) {
	vs := core.cur_view()
	if vs == nil || vs.machine == 0 do return {}, false
	for x in state.machines do if x.no == vs.machine do return x, x.status != .Online
	return {}, false
}

// What the bar says: "nuc is offline: showing what it last sent", else its status in the sidebar's
// words ("nuc: Connecting… — showing what it last sent"). Its name was cleaned where it was kept.
machine_bar_text :: proc(m: core.Machine_View) -> string {
	label, _, _ := core.machine_status_text(m)
	if label == "Offline" do return fmt.tprintf("%s is offline: showing what it last sent", m.name)
	return fmt.tprintf("%s: %s — showing what it last sent", m.name, label)
}

// A thin bar over its pane, with the machine header's button (Connect, Log in…, Retry…): the same
// command (machine_run_action).
machine_bar :: proc() {
	m, ok := machine_bar_machine()
	if !ok do return
	act := core.machine_action_label(m)
	actions := make([dynamic]UI_Banner_Action, 0, 1, context.temp_allocator)
	if act != "" {
		append(&actions, UI_Banner_Action{
			id    = clay.ID("machine_bar_act"),
			label = act,
			hit   = Hit_Machine(m.no),
		})
	}
	ui_banner({
		id        = clay.ID("machine_bar"),
		has_dot   = true,
		dot_col   = machine_dot(m),
		msg       = machine_bar_text(m),
		width     = centre_width(),
		min_h     = EDITOR_BAR_H,
		max_lines = 2,
		actions   = actions[:],
	})
}

// Its button: Hit_Machine, as the sidebar header's (sidebar_click runs it, its tooltip says what it does).
machine_bar_hit :: proc() -> Hit {
	m, ok := machine_bar_machine()
	if !ok || !clay.PointerOver(clay.ID("machine_bar_act")) do return nil
	return Hit_Machine(m.no)
}
