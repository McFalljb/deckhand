package main

// Handles responses to macOS native notifications (clicking a banner, pressing Open,
// or submitting an inline Reply for an open action item). Drained on the main thread
// from on_wake (platform_darwin.odin) and frame() (main.odin).

import "core:fmt"
import "core:strings"
import "core"

Notification_Action :: enum u8 {
	Default,
	Open,
	Reply,
}

Notification_Response :: struct {
	session_id:     u64,
	tab_id:         u64,
	kind:           string,
	action_item_id: string,
	job_id:         string,
	action:         Notification_Action,
	user_text:      string,
}

// Closes overlays/pages that would obscure the navigated session or Jobs view.
@(private = "file")
notification_clear_overlays :: proc() {
	if state.home_open do atlas_page_close()
	if settings_page_shown() do settings_page_off()
	usage_page_off()
	deck.on = false
	if action_item_open() do action_item_close(save_draft = true)
	if peek_is_open() do peek_close()
	if menu.open do menu_close()
	switch state.focus_widget {
	case "settings_page", "palette", "notifications", "settings", "shortcuts":
		ui_do(core.Set_Focus{""})
	}
}

// Submits an inline notification reply to an open free-text action item via Action_Item_Answer.
// Safely ignores stale/deleted sessions, closed/answered items, remote sessions, and empty replies.
@(private = "file")
notification_handle_reply :: proc(resp: Notification_Response) -> bool {
	if resp.action_item_id == "" do return false
	if strings.trim_space(resp.user_text) == "" do return false

	sess: ^core.Open_Session
	tab: ^core.Tab
	if resp.tab_id != 0 {
		sess, tab, _ = find_tab(resp.tab_id)
	}
	if tab == nil && resp.session_id != 0 {
		if s := core.find_session(resp.session_id); s != nil {
			for &t in s.tabs {
				for it in t.action_items {
					if it.id == resp.action_item_id {
						sess, tab = s, &t
						break
					}
				}
				if tab != nil do break
			}
		}
	}
	if sess == nil || sess.machine != 0 || tab == nil || tab.status != .Running do return false

	item: ^core.Action_Item
	for &it in tab.action_items {
		if it.id == resp.action_item_id {
			item = &it
			break
		}
	}
	if item == nil || item.status != .Open do return false
	if item.mode != .Open && !item.allow_free_text do return false

	text := core.cut_utf8(resp.user_text, core.ACTION_ITEM_ANSWER_TEXT_MAX)
	if strings.trim_space(text) == "" do return false

	tab_id := tab.id
	item_id := strings.clone(item.id, context.temp_allocator)
	item_rev := item.rev > 0 ? item.rev : 1
	working := tab.agent == .Working
	r, _ := ui_send_user_cmd(core.Action_Item_Answer{
		tab_id  = tab_id,
		item_id = item_id,
		text    = text,
		rev     = item_rev,
	}, ACTION_ITEM_ANSWER_WAIT)
	if !r.ok {
		msg := r.error != "" ? r.error : "could not submit answer"
		toast_show(fmt.tprintf("Action item reply failed: %s", msg), true)
		app.redraw = true
		return false
	}
	if action_item_open() && action_item_ui.tab_id == tab_id && action_item_ui.item_id == item_id {
		action_item_close(save_draft = false)
	}
	toast_show(working ? "Reply queued for end of turn" : "Reply sent", false)
	app.redraw = true
	return true
}

// Dispatches one notification response. Returns true when an action was taken.
notification_response_handle :: proc(resp: Notification_Response) -> bool {
	if resp.action == .Reply {
		return notification_handle_reply(resp)
	}
	// Default click or explicit "Open" button
	if resp.session_id != 0 {
		s := core.find_session(resp.session_id)
		if s == nil || s.home do return false // stale/closed session: ignore safely
		notification_clear_overlays()
		attention_go(resp.session_id)
		if resp.tab_id != 0 {
			if ts, t, _ := find_tab(resp.tab_id); ts != nil && ts.id == resp.session_id && t != nil {
				ui_do(core.Focus_Tab{tab_id = resp.tab_id})
			}
		}
		ui_do(core.Notifications_Mark_Read{session = resp.session_id})
		app.redraw = true
		return true
	}
	if resp.kind == "job" || resp.job_id != "" {
		notification_clear_overlays()
		ui_do(core.Set_Left_Tab{tab = .Jobs})
		if resp.job_id != "" do jobs_expand(resp.job_id)
		app.redraw = true
		return true
	}
	if resp.kind == "atlas" {
		if peek_is_open() do peek_close()
		if menu.open do menu_close()
		atlas_page_open(.Chat)
		return true
	}
	return false
}

// Drains all queued OS notification responses on the main thread.
notification_responses_drain :: proc() -> bool {
	client.busy += 1
	defer client.busy -= 1
	handled := false
	for {
		resp, ok := platform_notify_poll()
		if !ok do break
		notification_response_handle(resp)
		handled = true
	}
	return handled
}
