package uilua

// Wave 2 PR 6: Peer UI Controls (per-item Approve/Drop notice bar + per-tab Mute toggle).
// Verifies desktop and compact profiles through the real bundled deckhand.root on macOS and web:
// 1. Active tab with awaiting=true peer notice renders Approve + Drop on macOS and dispatches
//    peer_approve / peer_drop with the exact mail_id (completely separate from claude_held).
// 2. Active tab with awaiting=false queued notice renders Drop without Approve and dispatches
//    peer_drop with the exact mail_id.
// 3. Muted tab disables Approve while keeping Drop active, and displays Muted badge on tab strip
//    (desktop) and selected Mute toggle in session_head (compact).
// 4. Per-tab Mute toggle renders for peer_supported tabs (in deckhand.inspector + tab_menu on
//    desktop, in compact session_head for active sessions, and in compact deckhand.inspector for
//    Atlas), dispatches peer_set_mute {tab_id, muted = true/false}, and is hidden for shell,
//    browser, and editor tabs. deckhand.work never mounts a standalone tab_tools bar just for mute.
// 5. Atlas Home's pinned primary Pi tab (pinned=true, peer_supported=true) renders Mute/Unmute in
//    deckhand.inspector (and peer notices in deckhand.work without a tab_tools bar) on both
//    desktop and compact, including Atlas deep-link focus, while pinned atlas_view tabs hide mute.
// 6. Web platform (platform == "web", local_window == false) renders read-only status
//    ("Manage on Mac") without active .User_Here commands in both desktop and compact profiles.

import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

@(private = "file")
pui_find :: proc(tr: ^uiir.Tree, parent, key: string) -> u32 {
	for n, i in tr.nodes do if uiir.str_get(tr, n.key) == key {
		if parent == "" do return u32(i)
		for p := n.parent; p != 0; p = tr.nodes[p].parent do if uiir.str_get(tr, tr.nodes[p].key) == parent do return u32(i)
	}
	return 0
}

@(private = "file")
pui_fire :: proc(t: ^testing.T, h: ^Host, profile: u8, parent, key: string, event := "press") -> string {
	tr := &h.profiles[profile].tree
	idx := pui_find(tr, parent, key)
	if !testing.expectf(t, idx != 0, "profile %d missing %s/%s", profile, parent, key) do return ""
	host_effects_clear(h)
	ok, err := host_event(h, profile, tr.nodes[idx].id, event, "", tr.generation)
	testing.expectf(t, ok, "profile %d %s/%s (%s): %s", profile, parent, key, event, err)
	host_update(h)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		testing.expect_value(t, uiir.uiir_check(&h.profiles[p].tree), "")
		testing.expectf(t, !h.profiles[p].recovery && len(h.profiles[p].tree.diags) == 0, "profile %d diags: %v", p, h.diags[:])
	}
	return len(h.effects) == 0 ? "" : h.effects[len(h.effects) - 1].json
}

@(private = "file")
pui_init :: proc(t: ^testing.T, h: ^Host, pkg: ^Package, platform, tabs_json: string, active_tab := 7, home_open := false) -> bool {
	host_init(h)
	delete(h.platform)
	h.platform = strings.clone(platform)
	h.local_window = platform == "macos"
	h.view_rev = 1
	for kv in FIXTURE_SMALL do assert(host_set_view(h, kv[0], kv[1]))
	assert(host_set_view(h, "status", fmt.tprintf(`{{"current_session":5,"active_tab":%d,"left_tab":"sessions","home_open":%v}}`, active_tab, home_open)))
	assert(host_set_view(h, "panes", fmt.tprintf(`{{"sessions":[{{"session":5,"active":%d,"panes":[{{"id":1,"active":%d}}]}}]}}`, active_tab, active_tab)))
	assert(host_set_view(h, "tabs", tabs_json))
	if !testing.expectf(t, host_reload(h, pkg), "%s reload failed: %v", platform, h.diags[:]) do return false
	host_activate(h, PROFILE_COMPACT)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		testing.expect_value(t, uiir.uiir_check(&h.profiles[p].tree), "")
		testing.expectf(t, !h.profiles[p].recovery, "%s profile %d recovery", platform, p)
	}
	return true
}

@(test)
peer_ui_notice_bar_approve_and_drop :: proc(t: ^testing.T) {
	base: Package
	defer package_destroy(&base)
	if !testing.expect_value(t, package_read_bundled(&base, UI_DIR), "") do return

	// Active Claude tab has BOTH claude_held AND two peer_notices (one awaiting ask, one queued message).
	tabs := `{"items":[{"session":5,"id":7,"kind":"claude","harness":"claude","title":"Claude","status":"running",` +
		`"peer_supported":true,"peer_muted":false,` +
		`"held_texts":{"count":1,"who":"Atlas"},` +
		`"peer_notices":[` +
		`{"mail_id":"pm_11","ask_id":"pa_11","from_tab":42,"from_harness":"pi","from_title":"Planner","awaiting":true,"bytes":256},` +
		`{"mail_id":"pm_12","ask_id":"","from_tab":43,"from_harness":"codex","from_title":"Codex","awaiting":false,"bytes":1536}` +
		`]}]}`

	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		if !pui_init(t, &h, &base, "macos", tabs) {
			host_destroy(&h)
			continue
		}
		defer host_destroy(&h)
		tr := &h.profiles[p].tree

		if p == PROFILE_DESKTOP {
			// Peer notice bar is completely separate from claude_held ("held") and both coexist cleanly.
			testing.expect(t, pui_find(tr, "alerts", "held") != 0, "desktop keeps claude_held bar")
			testing.expect(t, pui_find(tr, "deckhand.work", "peer_notices") != 0, "desktop mounts peer_notices bar")
			testing.expect(t, pui_find(tr, "alerts", "peer_notices") == 0, "desktop peer_notices is separate from alerts/held")
			testing.expect(t, pui_find(tr, "deckhand.work", "tab_tools") == 0, "desktop work bar omits tab_tools for normal running agent tab")
		} else {
			// Real compact session mounts session_head + peer_notices directly under shell via deckhand.root.
			testing.expect(t, pui_find(tr, "shell", "session_head") != 0, "compact mounts real session_head")
			testing.expect(t, pui_find(tr, "shell", "peer_notices") != 0, "compact mounts peer_notices bar")
		}

		// Notice 1 (awaiting ask): shows sender, harness, tab, ask, bytes, Awaiting approval + Approve + Drop.
		s1 := pui_find(tr, "peer_notice:pm_11", "peer_summary")
		if testing.expectf(t, s1 != 0, "profile %d pm_11 summary", p) {
			txt := uiir.str_get(tr, tr.nodes[s1].text)
			for want in ([]string{"Peer ask", "Planner", "pi", "tab 42", "256 B", "Awaiting approval"}) {
				testing.expectf(t, strings.contains(txt, want), "profile %d pm_11 summary %q contains %q", p, txt, want)
			}
		}
		eff_app := pui_fire(t, &h, p, "peer_notice:pm_11", "peer_approve")
		testing.expectf(t, strings.contains(eff_app, `"action":"peer_approve"`) && strings.contains(eff_app, `"mail_id":"pm_11"`),
			"profile %d approve dispatches exact mail_id: %s", p, eff_app)
		eff_drop1 := pui_fire(t, &h, p, "peer_notice:pm_11", "peer_drop")
		testing.expectf(t, strings.contains(eff_drop1, `"action":"peer_drop"`) && strings.contains(eff_drop1, `"mail_id":"pm_11"`),
			"profile %d drop awaiting dispatches exact mail_id: %s", p, eff_drop1)

		// Notice 2 (queued message): shows Drop WITHOUT Approve, and dispatches peer_drop with pm_12.
		tr = &h.profiles[p].tree
		s2 := pui_find(tr, "peer_notice:pm_12", "peer_summary")
		if testing.expectf(t, s2 != 0, "profile %d pm_12 summary", p) {
			txt := uiir.str_get(tr, tr.nodes[s2].text)
			for want in ([]string{"Peer message", "Codex", "tab 43", "1.5 KB", "Queued"}) {
				testing.expectf(t, strings.contains(txt, want), "profile %d pm_12 summary %q contains %q", p, txt, want)
			}
		}
		testing.expectf(t, pui_find(tr, "peer_notice:pm_12", "peer_approve") == 0, "profile %d queued notice has no Approve button", p)
		eff_drop2 := pui_fire(t, &h, p, "peer_notice:pm_12", "peer_drop")
		testing.expectf(t, strings.contains(eff_drop2, `"action":"peer_drop"`) && strings.contains(eff_drop2, `"mail_id":"pm_12"`),
			"profile %d drop queued dispatches exact mail_id: %s", p, eff_drop2)

		if p == PROFILE_DESKTOP {
			// Existing claude_held Drop stays wired to claude_held without collision.
			eff_held := pui_fire(t, &h, p, "held", "drop")
			testing.expectf(t, strings.contains(eff_held, `"action":"claude_held"`) && strings.contains(eff_held, `"op":"drop"`),
				"desktop claude_held drop unaffected: %s", eff_held)
		}
	}
}

@(test)
peer_ui_mute_toggle_and_non_agent_hidden :: proc(t: ^testing.T) {
	base: Package
	defer package_destroy(&base)
	if !testing.expect_value(t, package_read_bundled(&base, UI_DIR), "") do return

	// 1. Supported live agent tab: unmuted -> muted -> unmuted via deckhand.inspector/session_head toggle (and desktop tab_menu).
	tabs_unmuted := `{"items":[{"session":5,"id":7,"kind":"pi","harness":"pi","title":"pi","status":"running","peer_supported":true,"peer_muted":false,"peer_notices":[]}]}`
	tabs_muted := `{"items":[{"session":5,"id":7,"kind":"pi","harness":"pi","title":"pi","status":"running","peer_supported":true,"peer_muted":true,` +
		`"peer_notices":[{"mail_id":"pm_20","ask_id":"","from_tab":9,"from_harness":"claude","from_title":"Reviewer","awaiting":true,"bytes":48}]}]}`

	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		if !pui_init(t, &h, &base, "macos", tabs_unmuted) {
			host_destroy(&h)
			continue
		}
		defer host_destroy(&h)
		tr := &h.profiles[p].tree
		mute_parent := p == PROFILE_DESKTOP ? "deckhand.inspector" : "session_head"

		// Unmuted: toggle is off and dispatches muted=true. Desktop work bar mounts no tab_tools bar.
		if p == PROFILE_DESKTOP {
			testing.expect(t, pui_find(tr, "deckhand.work", "tab_tools") == 0, "desktop work bar omits tab_tools for normal running agent tab")
			testing.expect(t, pui_find(tr, "deckhand.work", "peer_mute") == 0, "desktop work bar omits peer_mute")
			testing.expect(t, pui_find(tr, "tab:7", "peer_muted") == 0, "desktop no Muted badge when unmuted")
		}
		tog := pui_find(tr, mute_parent, "peer_mute")
		testing.expectf(t, tog != 0 && .Selected not_in tr.nodes[tog].flags, "profile %d %s/peer_mute toggle off", p, mute_parent)
		if p == PROFILE_DESKTOP && tog != 0 {
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[tog].sem.label), "Mute peer messages")
		}
		eff_on := pui_fire(t, &h, p, mute_parent, "peer_mute", "toggle")
		testing.expectf(t, strings.contains(eff_on, `"action":"peer_set_mute"`) && strings.contains(eff_on, `"tab_id":7`) && strings.contains(eff_on, `"muted":true`),
			"profile %d %s mute: %s", p, mute_parent, eff_on)

		if p == PROFILE_DESKTOP {
			// Context menu on tab 7 offers "Mute peer messages" and dispatches muted=true.
			pui_fire(t, &h, p, "deckhand.tab_strip", "tab:7", "context")
			tr = &h.profiles[p].tree
			mi := pui_find(tr, "tab_menu", "peer_mute")
			testing.expect(t, mi != 0 && uiir.str_get(tr, tr.nodes[mi].sem.label) == "Mute peer messages", "desktop tab_menu Mute label")
			eff_menu_on := pui_fire(t, &h, p, "tab_menu", "peer_mute")
			testing.expectf(t, strings.contains(eff_menu_on, `"action":"peer_set_mute"`) && strings.contains(eff_menu_on, `"tab_id":7`) && strings.contains(eff_menu_on, `"muted":true`),
				"desktop tab_menu mute: %s", eff_menu_on)
		}

		// Switch to muted state: toggle is on and dispatches muted=false, awaiting Approve is disabled while Drop stays active.
		assert(host_set_view(&h, "tabs", tabs_muted))
		host_update(&h)
		tr = &h.profiles[p].tree
		if p == PROFILE_DESKTOP {
			testing.expect(t, pui_find(tr, "deckhand.work", "tab_tools") == 0, "desktop work bar still omits tab_tools when muted")
			badge := pui_find(tr, "tab:7", "peer_muted")
			testing.expect(t, badge != 0 && uiir.str_get(tr, tr.nodes[badge].text) == "Muted", "desktop Muted badge shown")
		}
		tog = pui_find(tr, mute_parent, "peer_mute")
		testing.expectf(t, tog != 0 && .Selected in tr.nodes[tog].flags, "profile %d %s/peer_mute toggle on", p, mute_parent)
		app_btn := pui_find(tr, "peer_notice:pm_20", "peer_approve")
		drop_btn := pui_find(tr, "peer_notice:pm_20", "peer_drop")
		testing.expectf(t, app_btn != 0 && .Disabled in tr.nodes[app_btn].flags, "profile %d Approve disabled while muted", p)
		testing.expectf(t, drop_btn != 0 && .Disabled not_in tr.nodes[drop_btn].flags, "profile %d Drop enabled while muted", p)

		eff_off := pui_fire(t, &h, p, mute_parent, "peer_mute", "toggle")
		testing.expectf(t, strings.contains(eff_off, `"action":"peer_set_mute"`) && strings.contains(eff_off, `"tab_id":7`) && strings.contains(eff_off, `"muted":false`),
			"profile %d %s unmute: %s", p, mute_parent, eff_off)

		if p == PROFILE_DESKTOP {
			pui_fire(t, &h, p, "deckhand.tab_strip", "tab:7", "context")
			tr = &h.profiles[p].tree
			mi := pui_find(tr, "tab_menu", "peer_mute")
			testing.expect(t, mi != 0 && uiir.str_get(tr, tr.nodes[mi].sem.label) == "Unmute peer messages", "desktop tab_menu Unmute label")
			eff_menu_off := pui_fire(t, &h, p, "tab_menu", "peer_mute")
			testing.expectf(t, strings.contains(eff_menu_off, `"action":"peer_set_mute"`) && strings.contains(eff_menu_off, `"tab_id":7`) && strings.contains(eff_menu_off, `"muted":false`),
				"desktop tab_menu unmute: %s", eff_menu_off)
		}
	}

	// 2. Shell, browser, and editor tabs (peer_supported=false) hide peer mute controls completely.
	for tc in ([][2]string{{"shell", "zsh"}, {"browser", "Browser"}, {"editor", "main.odin"}}) {
		tabs_non_agent := fmt.tprintf(`{{"items":[{{"session":5,"id":7,"kind":"%s","title":"%s","status":"running","peer_supported":false,"peer_muted":false,"peer_notices":[]}}]}}`, tc[0], tc[1])
		for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
			h: Host
			if !pui_init(t, &h, &base, "macos", tabs_non_agent) {
				host_destroy(&h)
				continue
			}
			defer host_destroy(&h)
			tr := &h.profiles[p].tree
			mute_parent := p == PROFILE_DESKTOP ? "deckhand.inspector" : "session_head"
			testing.expectf(t, pui_find(tr, mute_parent, "peer_mute") == 0, "%s profile %d hides %s/peer_mute", tc[0], p, mute_parent)
			testing.expectf(t, pui_find(tr, "deckhand.work", "tab_tools") == 0, "%s profile %d hides work/tab_tools", tc[0], p)
			testing.expectf(t, pui_find(tr, "", "peer_notices") == 0, "%s profile %d hides peer_notices", tc[0], p)
			if p == PROFILE_DESKTOP && tc[0] != "editor" {
				pui_fire(t, &h, p, "deckhand.tab_strip", "tab:7", "context")
				tr = &h.profiles[p].tree
				testing.expectf(t, pui_find(tr, "tab_menu", "peer_mute") == 0, "%s desktop hides tab_menu peer_mute", tc[0])
			}
		}
	}
}

@(test)
peer_ui_atlas_home_pinned_tab_mute_and_notices :: proc(t: ^testing.T) {
	base: Package
	defer package_destroy(&base)
	if !testing.expect_value(t, package_read_bundled(&base, UI_DIR), "") do return

	// Atlas Home primary Pi tab is pinned=true (home_ensure_pinned_tabs) and peer_supported=true.
	tabs_unmuted := `{"items":[{"session":5,"id":7,"kind":"pi","harness":"pi","title":"Atlas","status":"running",` +
		`"pinned":true,"peer_supported":true,"peer_muted":false,` +
		`"peer_notices":[{"mail_id":"pm_home_1","ask_id":"","from_tab":14,"from_harness":"claude","from_title":"Worker","awaiting":true,"bytes":96}]}]}`
	tabs_muted := `{"items":[{"session":5,"id":7,"kind":"pi","harness":"pi","title":"Atlas","status":"running",` +
		`"pinned":true,"peer_supported":true,"peer_muted":true,` +
		`"peer_notices":[{"mail_id":"pm_home_1","ask_id":"","from_tab":14,"from_harness":"claude","from_title":"Worker","awaiting":true,"bytes":96}]}]}`

	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		if !pui_init(t, &h, &base, "macos", tabs_unmuted, active_tab = 7, home_open = true) {
			host_destroy(&h)
			continue
		}
		defer host_destroy(&h)
		if p == PROFILE_COMPACT {
			// Compact Atlas mounts deckhand.inspector collapsed; expand twice (collapsed -> peek -> expanded).
			pui_fire(t, &h, p, "inspector_bar", "expand")
			pui_fire(t, &h, p, "inspector_bar", "expand")
		}
		tr := &h.profiles[p].tree

		// Atlas work bar never mounts a standalone tab_tools bar just for peer_mute; Inspector owns it.
		testing.expectf(t, pui_find(tr, "deckhand.work", "tab_tools") == 0, "Atlas Home profile %d work bar omits tab_tools", p)
		testing.expectf(t, pui_find(tr, "deckhand.work", "peer_mute") == 0, "Atlas Home profile %d work bar omits peer_mute", p)
		tog := pui_find(tr, "deckhand.inspector", "peer_mute")
		testing.expectf(t, tog != 0 && .Selected not_in tr.nodes[tog].flags, "Atlas Home profile %d Inspector renders unmuted peer_mute", p)
		eff_on := pui_fire(t, &h, p, "deckhand.inspector", "peer_mute", "toggle")
		testing.expectf(t, strings.contains(eff_on, `"action":"peer_set_mute"`) && strings.contains(eff_on, `"tab_id":7`) && strings.contains(eff_on, `"muted":true`),
			"Atlas Home profile %d mute dispatches peer_set_mute: %s", p, eff_on)

		// Approve works while unmuted (peer_notices bar still mounted in deckhand.work).
		eff_app := pui_fire(t, &h, p, "peer_notice:pm_home_1", "peer_approve")
		testing.expectf(t, strings.contains(eff_app, `"action":"peer_approve"`) && strings.contains(eff_app, `"mail_id":"pm_home_1"`),
			"Atlas Home profile %d approve dispatches peer_approve: %s", p, eff_app)

		// When muted: toggle is selected in Inspector, dispatches muted=false, and Approve is disabled.
		assert(host_set_view(&h, "tabs", tabs_muted))
		host_update(&h)
		tr = &h.profiles[p].tree
		testing.expectf(t, pui_find(tr, "deckhand.work", "tab_tools") == 0, "Atlas Home profile %d work bar still omits tab_tools when muted", p)
		tog = pui_find(tr, "deckhand.inspector", "peer_mute")
		testing.expectf(t, tog != 0 && .Selected in tr.nodes[tog].flags, "Atlas Home profile %d Inspector renders muted peer_mute", p)
		app_btn := pui_find(tr, "peer_notice:pm_home_1", "peer_approve")
		testing.expectf(t, app_btn != 0 && .Disabled in tr.nodes[app_btn].flags, "Atlas Home profile %d disables Approve when muted", p)
		eff_off := pui_fire(t, &h, p, "deckhand.inspector", "peer_mute", "toggle")
		testing.expectf(t, strings.contains(eff_off, `"action":"peer_set_mute"`) && strings.contains(eff_off, `"tab_id":7`) && strings.contains(eff_off, `"muted":false`),
			"Atlas Home profile %d unmute dispatches peer_set_mute: %s", p, eff_off)

		// Menu deep-link into Atlas over an unrelated project session still resolves Home's primary Pi tab.
		assert(host_set_view(&h, "sessions", `{"home":5,"open":[{"id":4,"title":"Proj"},{"id":5,"title":"Atlas","home":true}]}`))
		assert(host_set_view(&h, "status", `{"current_session":4,"active_tab":99,"left_tab":"sessions","home_open":false,"focus_widget":"atlas"}`))
		host_update(&h)
		tr = &h.profiles[p].tree
		testing.expectf(t, pui_find(tr, "deckhand.work", "tab_tools") == 0, "Atlas deep-link profile %d omits tab_tools", p)
		tog = pui_find(tr, "deckhand.inspector", "peer_mute")
		testing.expectf(t, tog != 0 && .Selected in tr.nodes[tog].flags, "Atlas deep-link profile %d resolves Home primary Pi tab", p)
		assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":7,"left_tab":"sessions","home_open":true}`))
		host_update(&h)

		// Pinned non-agent Atlas view tab (e.g. Inbox: pinned=true, peer_supported=false) hides peer_mute.
		assert(host_set_view(&h, "tabs", `{"items":[{"session":5,"id":7,"kind":"atlas_view","title":"Inbox","status":"running","pinned":true,"peer_supported":false,"peer_muted":false,"peer_notices":[]}]}`))
		host_update(&h)
		tr = &h.profiles[p].tree
		testing.expectf(t, pui_find(tr, "deckhand.inspector", "peer_mute") == 0, "Atlas Home view tab profile %d hides Inspector peer_mute", p)
		testing.expectf(t, pui_find(tr, "deckhand.work", "tab_tools") == 0, "Atlas Home view tab profile %d omits tab_tools", p)
	}

	// Web Atlas Home pinned Pi tab is read-only.
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		if !pui_init(t, &h, &base, "web", tabs_muted, active_tab = 7, home_open = true) {
			host_destroy(&h)
			continue
		}
		defer host_destroy(&h)
		if p == PROFILE_COMPACT {
			pui_fire(t, &h, p, "inspector_bar", "expand")
			pui_fire(t, &h, p, "inspector_bar", "expand")
		}
		tr := &h.profiles[p].tree
		testing.expectf(t, pui_find(tr, "deckhand.work", "tab_tools") == 0, "web Atlas Home profile %d work bar omits tab_tools", p)
		testing.expectf(t, pui_find(tr, "deckhand.inspector", "peer_mute") == 0, "web Atlas Home profile %d omits active peer_mute", p)
		status_badge := pui_find(tr, "deckhand.inspector", "peer_muted_status")
		testing.expectf(t, status_badge != 0 && uiir.str_get(tr, tr.nodes[status_badge].text) == "Peer messages muted · Manage on Mac",
			"web Atlas Home profile %d shows read-only muted badge in Inspector", p)
		testing.expectf(t, pui_find(tr, "peer_notice:pm_home_1", "peer_manage_mac") != 0, "web Atlas Home profile %d shows Manage on Mac notice", p)
		for a in tr.actions {
			act_id := uiir.str_get(tr, a.id)
			testing.expectf(t, act_id != "peer_approve" && act_id != "peer_drop" && act_id != "peer_set_mute",
				"web Atlas Home profile %d must never emit %q", p, act_id)
		}
	}
}

@(test)
peer_ui_web_is_read_only :: proc(t: ^testing.T) {
	base: Package
	defer package_destroy(&base)
	if !testing.expect_value(t, package_read_bundled(&base, UI_DIR), "") do return

	tabs := `{"items":[{"session":5,"id":7,"kind":"claude","harness":"claude","title":"Claude","status":"running",` +
		`"peer_supported":true,"peer_muted":true,` +
		`"peer_notices":[` +
		`{"mail_id":"pm_31","ask_id":"pa_31","from_tab":12,"from_harness":"pi","from_title":"Planner","awaiting":true,"bytes":120},` +
		`{"mail_id":"pm_32","ask_id":"","from_tab":13,"from_harness":"copilot","from_title":"Copilot","awaiting":false,"bytes":64}` +
		`]}]}`

	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		if !pui_init(t, &h, &base, "web", tabs) {
			host_destroy(&h)
			continue
		}
		defer host_destroy(&h)
		tr := &h.profiles[p].tree
		mute_parent := p == PROFILE_DESKTOP ? "deckhand.inspector" : "session_head"

		if p == PROFILE_DESKTOP {
			testing.expect(t, pui_find(tr, "deckhand.work", "tab_tools") == 0, "web desktop work bar omits tab_tools")
		} else {
			testing.expect(t, pui_find(tr, "shell", "session_head") != 0, "web compact mounts real session_head")
		}

		// Notice bar renders read-only "Manage on Mac" badges and ZERO Approve/Drop buttons.
		for id in ([]string{"peer_notice:pm_31", "peer_notice:pm_32"}) {
			testing.expectf(t, pui_find(tr, id, "peer_summary") != 0, "web profile %d renders %s summary", p, id)
			badge := pui_find(tr, id, "peer_manage_mac")
			testing.expectf(t, badge != 0 && uiir.str_get(tr, tr.nodes[badge].text) == "Manage on Mac", "web profile %d %s Manage on Mac", p, id)
			testing.expectf(t, pui_find(tr, id, "peer_approve") == 0, "web profile %d %s omits Approve", p, id)
			testing.expectf(t, pui_find(tr, id, "peer_drop") == 0, "web profile %d %s omits Drop", p, id)
		}

		// Mute state shows read-only Muted badges without active toggle.
		if p == PROFILE_DESKTOP {
			testing.expect(t, pui_find(tr, "tab:7", "peer_muted") != 0, "web desktop shows tab Muted badge")
		}
		testing.expectf(t, pui_find(tr, mute_parent, "peer_mute") == 0, "web profile %d omits active %s/peer_mute toggle", p, mute_parent)
		status_badge := pui_find(tr, mute_parent, "peer_muted_status")
		want_badge := p == PROFILE_DESKTOP ? "Peer messages muted · Manage on Mac" : "Muted · Manage on Mac"
		testing.expectf(t, status_badge != 0 && uiir.str_get(tr, tr.nodes[status_badge].text) == want_badge,
			"web profile %d shows read-only muted status badge in %s", p, mute_parent)

		if p == PROFILE_DESKTOP {
			// Context menu shows disabled item with "Manage on Mac" and no action.
			pui_fire(t, &h, p, "deckhand.tab_strip", "tab:7", "context")
			tr = &h.profiles[p].tree
			mi := pui_find(tr, "tab_menu", "peer_mute")
			testing.expect(t, mi != 0 && .Disabled in tr.nodes[mi].flags, "web desktop tab_menu peer_mute is disabled")
		}

		// No action anywhere in the web UI tree may reference peer_approve, peer_drop, or peer_set_mute.
		for a in tr.actions {
			act_id := uiir.str_get(tr, a.id)
			testing.expectf(t, act_id != "peer_approve" && act_id != "peer_drop" && act_id != "peer_set_mute",
				"web profile %d must never emit .User_Here action %q", p, act_id)
		}
	}
}
