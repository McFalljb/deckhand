package uilua

import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

// On both routes the exact same row targets the named project, never the
// selected session. A stale local snapshot must not leak launch arguments.
@(test)
harness_project_choices :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	for platform in ([]string{"macos", "web"}) do for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		delete(h.platform)
		h.platform = strings.clone(platform)
		h.view_rev = 1
		assert(host_set_view(&h, "tools", `{"project":{"id":7,"label":"Harbor"}}`))
		assert(host_set_view(&h, "status", `{"host_name":"Studio","focus_widget":"settings","focus_target":"claude_accounts","session_project":7}`))
		assert(host_set_view(&h, "window", `{"default_flags":{"claude":"--hidden"},"flag_defaults":{"claude":{"model":"private-model","thinking":"high"}}}`))
		assert(host_set_view(&h, "settings", `{"items":[{"id":"claude_accounts","section":"agents","label":"Accounts"},{"id":"claude_default_flags","section":"agents","command":"set_harness_flags","label":"Default flags…"}],
			"undo":{"area":"harnesses","change_id":19,"project_id":7},"claude_accounts":[{"id":"work","name":"Work","can_remove":true},{"id":"home","name":"Home"}],
			"harnesses":[{"id":"claude","name":"Claude Code","installed":true,"update_available":true,"projects":[
			{"project_id":8,"name":"Dock","account":"Home","account_source":"last_used"},
			{"project_id":7,"name":"Harbor","account":"Work","account_source":"project","model":"private-model","model_source":"global","thinking":"low","thinking_source":"project","flags":"--hidden","flags_source":"project","flag_count":1}]}]}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		web := platform == "web"
		if !testing.expect(t, waveb_find(tr, "project:7") != 0 && waveb_find(tr, "project:8") != 0, "project list") do return
		undo := waveb_find(tr, "undo-harness")
		testing.expect(t, undo > 0 && tr.nodes[undo].parent == tr.nodes[waveb_find(tr, "change:7")].parent, "Undo belongs on Harbor's row")
		if p == PROFILE_DESKTOP do testing.expect(t, has(texts_in(tr, "section:harnesses", "updates"), "1 update"))
		for settings in ([]bool{true, false}) {
			if !settings {
				h.view_rev += 1
				assert(host_set_view(&h, "status", `{"host_name":"Studio","left_tab":"project_settings","session_project":7}`))
				host_update(&h)
				testing.expect(t, waveb_find(tr, "project:8") == 0, "only this project")
			}
			for n in tr.nodes {
				text := uiir.str_get(tr, n.text)
				for old in ([]string{"Default flags", "Harnesses & Accounts", "Scan again", "Inherit"}) do testing.expect(t, !strings.contains(text, old), text)
				if web do testing.expect(t, !strings.contains(text, "private-model") && !strings.contains(text, "--hidden"), text)
			}
			for key in ([]string{"change:7", "reset:7"}) {
				i := waveb_find(tr, key)
				testing.expectf(t, i > 0 && (.Disabled in tr.nodes[i].flags) == web, "%s: Mac only", key)
			}
			if web {
				testing.expect(t, has(texts_in(tr, "here", "message"), "Change project settings at your Mac · Studio"))
				continue
			}
			waveb_fire(t, &h, p, "undo-harness", "press", "", `"action":"ledger_undo"`, `"change_id":19`)
			waveb_fire(t, &h, p, "change:7")
			waveb_fire(t, &h, p, "account:home", "press", "", `"action":"set_project_harness"`, `"project_id":7`, `"harness":"claude"`, `"field":"account"`, `"value":"home"`)
			waveb_fire(t, &h, p, "project-levels/thinking:low", "press", "", `"field":"thinking"`, `"value":"low"`, `"project_id":7`)
			for field in ([]string{"model", "flags"}) {
				waveb_fire(t, &h, p, fmt.tprintf("project-input:%s", field), "change", `{"value":"example"}`)
				if !settings {
					i := waveb_find(tr, fmt.tprintf("project-input:%s", field))
					testing.expect(t, tr.nodes[i].events[.Toggle] == 0 && .No_Dismiss not_in tr.nodes[i].flags, "outside a dialog, keep the inline draft")
				}
				waveb_fire(t, &h, p, fmt.tprintf("save:%s", field), "press", "", `"action":"set_project_harness"`, `"project_id":7`, `"harness":"claude"`, fmt.tprintf(`"field":%q`, field), `"value":"example"`)
			}
			waveb_fire(t, &h, p, "reset:7", "press", "", `"action":"set_project_harness"`, `"project_id":7`, `"harness":"claude"`, `"field":"all"`)
		}
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}

// Choosing a sign-in method never submits fields from a previously selected
// one. Enterprise cannot be submitted with either Cloud field missing.
@(test)
harness_add_profile :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	host_init(&h)
	h.view_rev = 1
	assert(host_set_view(&h, "status", `{"focus_widget":"settings","focus_target":"agy_accounts"}`))
	assert(host_set_view(&h, "settings", `{"items":[{"id":"agy_accounts","label":"Accounts","section":"agents"}]}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	p :: PROFILE_DESKTOP
	tr := &h.profiles[p].tree
	for method in ([]string{"oauth-business", "gemini-api-key", "oauth-personal", "agent-platform"}) {
		waveb_fire(t, &h, p, "add-account")
		waveb_fire(t, &h, p, "add-actions/profile")
		waveb_fire(t, &h, p, "input:agy_profile", "change", `{"value":"lab"}`)
		waveb_fire(t, &h, p, "method:oauth-business")
		waveb_fire(t, &h, p, "gcp_location", "change", `{"value":"region"}`)
		testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "new:agy/create")].flags, "no project")
		waveb_fire(t, &h, p, "gcp_project", "change", `{"value":"harbor"}`)
		waveb_fire(t, &h, p, fmt.tprintf("method:%s", method))
		if method == "agent-platform" {
			waveb_fire(t, &h, p, "method:oauth-personal")
			waveb_fire(t, &h, p, "method:agent-platform")
			for key in ([]string{"gcp_project", "gcp_location"}) {
				i := waveb_find(tr, key)
				testing.expect(t, i != 0 && uiir.str_get(tr, tr.nodes[i].text) == "", "no stale Cloud settings")
			}
			testing.expect(t, .Disabled not_in tr.nodes[waveb_find(tr, "new:agy/create")].flags, "optional for Agent Platform")
			waveb_fire(t, &h, p, "gcp_project", "change", `{"value":"harbor"}`)
			waveb_fire(t, &h, p, "gcp_location", "change", `{"value":"region"}`)
		}
		waveb_fire(t, &h, p, "new:agy/create", "press", "", `"action":"add_antigravity_account"`, `"name":"lab"`, fmt.tprintf(`"method":%q`, method))
		for e in h.effects {
			testing.expect(t, !strings.contains(e.json, `"harness"`))
			for part in ([]string{`"gcp_project":"harbor"`, `"gcp_location":"region"`}) do testing.expect_value(t, strings.contains(e.json, part), method == "oauth-business" || method == "agent-platform")
		}
	}
	testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
}

@(test)
harness_launch_refused :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	for platform in ([]string{"macos", "web"}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		delete(h.platform)
		h.platform = strings.clone(platform)
		h.view_rev = 1
		assert(host_set_view(&h, "status", `{"host_name":"Studio"}`))
		assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"ok":false,"command":"new_claude_tab","data":{"code":"project_harness_unreadable","project_id":7,"harness":"codex","retry":{"type":"new_claude_tab","session":5,"harness":"codex","use_default_for_now":true}}}}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		p :: PROFILE_DESKTOP
		tr := &h.profiles[p].tree
		if platform == "web" {
			testing.expect_value(t, waveb_find(tr, "retry-default"), 0)
			continue
		}
		waveb_fire(t, &h, p, "retry-default", "press", "", `"action":"new_claude_tab"`, `"use_default_for_now":true`, `"session":5`, `"harness":"codex"`)
		testing.expect_value(t, waveb_find(tr, "retry-default"), 0)
		h.view_rev += 1
		assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"ok":false,"command":"new_claude_tab","data":{"code":"project_account_unavailable","project_id":7,"harness":"codex"}}}`))
		host_update(&h)
		waveb_fire(t, &h, p, "use-default", "press", "", `"action":"set_project_harness"`, `"project_id":7`, `"harness":"codex"`, `"field":"account"`)
		h.view_rev += 1
		assert(host_set_view(&h, "status", `{"focus_widget":"notifications"}`))
		assert(host_set_view(&h, "notifications", `{"items":[{"id":123,"kind":"error","code":"project_harness_unreadable","project_id":7,"harness":"claude"}]}`))
		host_update(&h)
		waveb_fire(t, &h, p, "retry-default", "press", "", `"action":"new_claude_session"`, `"use_default_for_now":true`, `"project_id":7`, `"harness":"claude"`)
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}

// A model or thinking edit sends both current values. A refused edit stays
// visible so the user can correct it; success follows the fresh projection.
@(test)
harness_global_model :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	for web in ([]bool{false, true}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		delete(h.platform)
		h.platform = strings.clone(web ? "web" : "macos")
		h.view_rev = 1
		assert(host_set_view(&h, "status", `{"focus_widget":"settings"}`))
		assert(host_set_view(&h, "settings", `{"choices":{"models":[{"id":"vendor/one"}]},"items":[{"id":"pi_ext_notes","section":"agents","kind":"switch","label":"Session-note reminder","command":"set_pi_extension","ext":"notes"}],"harnesses":[{"id":"pi"},{"id":"claude"},{"id":"codex"},{"id":"agy"},{"id":"copilot"}]}`))
		assert(host_set_view(&h, "window", `{"flag_defaults":{"pi":{"model":"vendor/two","thinking":"high"},"claude":{"model":"sonnet","thinking":"high"}}}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		p :: PROFILE_DESKTOP
		tr := &h.profiles[p].tree
		waveb_fire(t, &h, p, "section:harnesses")
		for id in ([]string{"pi", "claude", "codex", "agy", "copilot"}) {
			waveb_fire(t, &h, p, fmt.tprintf("sub:%s", id))
			for key in ([]string{"default_model/value", "levels/thinking:low", "refresh"}) {
				i := waveb_find(tr, key)
				testing.expectf(t, i != 0 && (.Disabled in tr.nodes[i].flags) == web, "%s %s", id, key)
			}
			if id == "pi" && web do testing.expect(t, has(texts_in(tr, "files-here", "message"), "Open configuration files at your Mac · Deckhand host"))
			if id == "pi" || id == "claude" || id == "codex" {
				waveb_fire(t, &h, p, fmt.tprintf("setting:%s_status/more", id))
				waveb_fire(t, &h, p, id == "pi" ? "more-menu/reload" : "more-menu/restart", "press", "", id == "pi" ? `"action":"pi_reload_all"` : `"action":"claude_restart_changed"`)
				testing.expect_value(t, waveb_find(tr, "more-menu"), 0)
			}
			if id == "pi" && web {
				waveb_fire(t, &h, p, "setting:pi_status/more")
				waveb_fire(t, &h, p, "more-menu/checklist")
				waveb_fire(t, &h, p, "buttons/skip")
				testing.expect_value(t, waveb_find(tr, "more-menu"), 0)
			}
			if id == "pi" do testing.expect_value(t, .Disabled in tr.nodes[waveb_find(tr, "control:pi_ext_notes")].flags, web)
			if !web {
				waveb_fire(t, &h, p, "thinking:low", "press", "", `"action":"set_harness_model"`, fmt.tprintf(`"harness":%q`, id), `"thinking":"low"`)
				if id == "pi" {
					testing.expect(t, strings.contains(h.effects[0].json, `"model":"vendor/two"`))
					waveb_fire(t, &h, p, "default_model/value")
					waveb_fire(t, &h, p, "model:1", "press", "", `"model":"vendor/one"`, `"thinking":"high"`)
					waveb_fire(t, &h, p, "control:pi_ext_notes", "toggle", "", `"action":"set_pi_extension"`, `"name":"notes"`, `"on":true`)
				} else if id == "claude" {
					waveb_fire(t, &h, p, "default_model/value", "change", `{"value":"bad value"}`)
					waveb_fire(t, &h, p, "save:model", "press", "", `"model":"bad value"`, `"thinking":"high"`)
					h.view_rev += 1
					assert(host_set_view(&h, "window", `{"flag_defaults":{"claude":{"model":"sonnet","thinking":"high"}},"last_result":{"seq":1,"command":"set_harness_model","ok":false,"error":"Check model"}}`))
					host_update(&h)
					testing.expect(t, has(texts_in(tr, "default_model", "value"), "bad value"), "keep the rejected model")
				}
			}
			testing.expect_value(t, waveb_find(tr, "header/back"), 0) // entries switch in place
		}
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}

// The account id, not a potentially renamed label, must reach exactly one
// usable target. Never close Settings on a launch the core cannot honour.
@(test)
harness_account_targets :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	for target in ([]string{"none", "project", "session", "files", "remote", "missing"}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		h.view_rev = 1
		session := target != "project" && target != "none"
		assert(host_set_view(&h, "status", fmt.tprintf(`{{"focus_widget":"settings","current_session":%d,"machine":%d}}`, session ? 5 : 0, target == "remote" ? 3 : 0)))
		if target != "none" do assert(host_set_view(&h, "tools", `{"project":{"id":7,"label":"Dock"}}`))
		if target == "files" do assert(host_set_view(&h, "tabs", `{"files_only":true}`))
		assert(host_set_view(&h, "settings", fmt.tprintf(`{{"harnesses":[{{"id":"claude","installed":%v}}],"claude_accounts":[{{"id":"work","name":"Studio"}}]}}`, target != "missing")))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		p :: PROFILE_DESKTOP
		tr := &h.profiles[p].tree
		waveb_fire(t, &h, p, "section:harnesses")
		waveb_fire(t, &h, p, "sub:claude")
		for key in ([]string{"signin:claude:work", "launch:claude:work"}) {
			waveb_fire(t, &h, p, "more:claude:work") // Sign in… and Start a tab are in the account's ⋯ menu
			i := waveb_find(tr, key)
			if target == "session" || target == "project" {
				waveb_fire(t, &h, p, key, "press", "", `"action":"new_claude_tab"`, `"account":"work"`, `"harness":"claude"`, session ? `"session":5` : `"project_id":7`)
				for e in h.effects do testing.expect(t, !strings.contains(e.json, session ? `"project_id"` : `"session"`))
			} else do testing.expectf(t, i > 0 && .Disabled in tr.nodes[i].flags && tr.nodes[i].events[.Press] == 0, "%s: %s", target, key)
		}
	}
}

@(test)
harness_reset_and_undo_scope :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	for web in ([]bool{false, true}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		if web {delete(h.platform); h.platform = strings.clone("web")}
		h.view_rev = 1
		assert(host_set_view(&h, "status", `{"host_name":"Studio","focus_widget":"settings"}`))
		assert(host_set_view(&h, "tools", `{"project":{"id":7,"label":"Harbor"}}`))
		assert(host_set_view(&h, "settings", `{"project_harnesses_invalid":true}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		p :: PROFILE_DESKTOP
		tr := &h.profiles[p].tree
		waveb_fire(t, &h, p, "section:harnesses")
		for route in ([]string{"overview", "page", "project"}) {
			if route == "page" do waveb_fire(t, &h, p, "sub:codex")
			if route == "project" {
				h.view_rev += 1
				assert(host_set_view(&h, "status", `{"host_name":"Studio","session_project":7,"left_tab":"project_settings"}`))
				host_update(&h)
			}
			testing.expect(t, has(texts_in(tr, "invalid", "message"), "Project harness settings can't be read"), route)
			if web {
				testing.expect_value(t, waveb_find(tr, "reset-harnesses"), 0)
				testing.expect(t, has(texts_in(tr, "reset-here", "message"), "Reset project harness settings at your Mac · Studio"))
			} else do waveb_fire(t, &h, p, "reset-harnesses", "press", "", `"action":"reset_project_harnesses"`)
		}
		h.view_rev += 1
		assert(host_set_view(&h, "settings", `{"undo":{"area":"harnesses","project_id":8,"change_id":12}}`))
		host_update(&h)
		testing.expect_value(t, waveb_find(tr, "undo-harness"), 0)
		if web do continue
		h.view_rev += 1
		assert(host_set_view(&h, "status", `{"focus_widget":"settings"}`))
		host_update(&h)
		waveb_fire(t, &h, p, "section:harnesses")
		testing.expect_value(t, waveb_find(tr, "undo-harness"), 0)
		h.view_rev += 1
		assert(host_set_view(&h, "settings", `{"undo":{"area":"harnesses","project_id":0,"change_id":13}}`))
		host_update(&h)
		waveb_fire(t, &h, p, "undo-harness", "press", "", `"action":"ledger_undo"`, `"change_id":13`)
	}
}

// A refusal owns its original request even after the New session picker
// unmounts. Bell items have no request; a browser can't replay either one.
@(test)
harness_retry_and_recovery :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	for web in ([]bool{false, true}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		if web {delete(h.platform); h.platform = strings.clone("web")}
		h.view_rev = 1
		assert(host_set_view(&h, "workspaces", `{"selected":7,"items":[{"id":7,"name":"Dock"}]}`))
		assert(host_set_view(&h, "settings", `{"harnesses":[{"id":"codex","installed":true}]}`))
		assert(host_set_view(&h, "status", `{"focus_widget":"picker","focus_target":"new_session","current_session":3,"session_project":8}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		p :: PROFILE_DESKTOP
		tr := &h.profiles[p].tree
		waveb_fire(t, &h, p, "flags_toggle")
		waveb_fire(t, &h, p, "flags", "change", `{"value":"--no-alt-screen"}`)
		waveb_fire(t, &h, p, "start", "press", "", `"action":"new_claude_session"`, `"args":["--no-alt-screen"]`, `"project_id":7`)
		h.view_rev += 1
		assert(host_set_view(&h, "status", `{"current_session":3,"session_project":8}`))
		host_update(&h)
		testing.expect_value(t, waveb_find(tr, "deckhand.picker"), 0)
		for pair, i in ([][2]string{{"new_claude_session", `"args":["--no-alt-screen"]`}, {"new_claude_session", `"cwd":"/work/review"`}, {"worktree_session", `"path":"/work/review"`}}) {
			h.view_rev += 1
			fields := pair[0] == "worktree_session" ? pair[1] : fmt.tprintf(`"harness":"codex",%s`, pair[1])
			assert(host_set_view(&h, web ? "web_result" : "window", fmt.tprintf(`{{"last_result":{{"seq":%d,"ok":false,"command":%q,"data":{{"code":"project_harness_unreadable","project_id":7,"harness":"codex","retry":{{"type":%q,"project_id":7,"harness":"codex","command":{{"type":%q,"project_id":7,%s,"use_default_for_now":true}}}}}}}}}}`, i+1, pair[0], pair[0], pair[0], fields)))
			host_update(&h)
			if web {
				testing.expect_value(t, waveb_find(tr, "retry-default"), 0)
				for a in tr.actions do testing.expect(t, !strings.contains(uiir.str_get(tr, a.args_json), "/work/review"))
			} else {
				waveb_fire(t, &h, p, "retry-default", "press", "", fmt.tprintf(`"action":%q`, pair[0]), pair[1], `"project_id":7`, `"use_default_for_now":true`)
				for e in h.effects do testing.expect(t, !strings.contains(e.json, `"type"`))
			}
		}
		for bell in ([]bool{false, true}) {
			h.view_rev += 1
			if bell {
				assert(host_set_view(&h, web ? "web_result" : "window", `{}`))
				assert(host_set_view(&h, "status", `{"focus_widget":"notifications","current_session":3,"session_project":8}`))
				assert(host_set_view(&h, "notifications", `{"items":[{"id":12,"code":"project_harness_unreadable","project_id":7,"harness":"codex"}]}`))
			} else do assert(host_set_view(&h, web ? "web_result" : "window", `{"last_result":{"seq":4,"ok":false,"command":"new_claude_tab","data":{"code":"project_account_unavailable","project_id":7,"harness":"codex"}}}`))
			host_update(&h)
			if web {
				testing.expect_value(t, waveb_find(tr, "retry-default"), 0)
				waveb_fire(t, &h, p, "actions/settings", "press", "", `"action":"set_focus"`, `"widget":"settings:codex_accounts"`)
				for e in h.effects do testing.expect(t, !strings.contains(e.json, "show_no_session"))
			} else {
				waveb_fire(t, &h, p, "actions/settings", "press", "", `"action":"select_project"`, `"project_id":7`)
				n := len(h.effects)
				testing.expect(t, n >= 3 && strings.contains(h.effects[n-3].json, "show_no_session") && strings.contains(h.effects[n-2].json, "select_project") && strings.contains(h.effects[n-1].json, "project_settings"), "leave the other session first")
			}
		}
	}
}

@(test)
harness_inline_edits :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	host_init(&h)
	h.view_rev = 1
	assert(host_set_view(&h, "status", `{"focus_widget":"settings"}`))
	assert(host_set_view(&h, "settings", `{"harnesses":[{"id":"codex","projects":[{"project_id":7,"name":"Harbor"}]},{"id":"agy","projects":[{"project_id":7,"name":"Harbor"}]},{"id":"copilot","projects":[{"project_id":7,"name":"Harbor"}]}]}`))
	assert(host_set_view(&h, "window", `{"setup":{"agents":[{"kind":"harness","id":"agy","state":"missing","offer":"Install agy…"}]}}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	p :: PROFILE_DESKTOP
	tr := &h.profiles[p].tree
	waveb_fire(t, &h, p, "section:harnesses")
	for id in ([]string{"agy", "copilot", "codex"}) {
		waveb_fire(t, &h, p, fmt.tprintf("sub:%s", id))
		testing.expect(t, has(texts_in(tr, "thinking", "label"), id == "codex" ? "Reasoning effort" : "Effort"), id)
		if id == "agy" do testing.expect(t, waveb_find(tr, "control:agy_status/install") != 0, "Install available")
	}
	for key in ([]string{"default_model/value", "project-input:flags"}) {
		if key == "project-input:flags" do waveb_fire(t, &h, p, "change:7")
		field := waveb_find(tr, key)
		if !testing.expect(t, field != 0) do return
		testing.expect(t, .No_Dismiss not_in tr.nodes[waveb_find(tr, "deckhand.settings")].flags)
		waveb_fire(t, &h, p, key, "change", `{"value":"draft"}`)
		testing.expect(t, .No_Dismiss in tr.nodes[waveb_find(tr, "deckhand.settings")].flags, "outside click and × blocked")
		waveb_fire(t, &h, p, "deckhand.settings", "toggle")
		if !testing.expect(t, waveb_find(tr, key) != 0 && len(h.effects) == 0, "first Esc cancels without leaving the page") do return
		testing.expect(t, .No_Dismiss not_in tr.nodes[waveb_find(tr, "deckhand.settings")].flags && waveb_find(tr, "save:flags") == 0 && waveb_find(tr, "save:model") == 0)
		if key == "default_model/value" {
			// The second Esc closes Settings: a harness is not a subpage of Harnesses.
			waveb_fire(t, &h, p, "deckhand.settings", "toggle", "", `"action":"set_focus"`, `"widget":""`)
			waveb_fire(t, &h, p, "sub:codex")
			waveb_fire(t, &h, p, key, "change", `{"value":"draft"}`)
			waveb_fire(t, &h, p, "cancel:model")
			testing.expect(t, .No_Dismiss not_in tr.nodes[waveb_find(tr, "deckhand.settings")].flags, "Cancel restores dismissal")
		}
	}
	waveb_fire(t, &h, p, "project-input:flags", "change", `{"value":"--dangerously-bypass-approvals-and-sandbox"}`)
	waveb_fire(t, &h, p, "save:flags", "press", "", `"action":"set_project_harness"`, `"value":"--dangerously-bypass-approvals-and-sandbox"`)
	testing.expect(t, len(h.effects) == 1 && .No_Dismiss not_in tr.nodes[waveb_find(tr, "deckhand.settings")].flags)
	host_effects_clear(&h)
	h.view_rev += 1
	assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"command":"set_project_harness","ok":false,"error":"needs_confirmation"}}`))
	assert(host_set_view(&h, "attention", `{"confirmations":[{"id":12,"summary":"Skip permission prompts?"}]}`))
	host_update(&h)
	approval := waveb_find(tr, "approve:12")
	testing.expect(t, approval > 0 && tr.nodes[approval].native == .Approval && !has(texts_in(tr, "error", "detail"), "needs_confirmation") && waveb_find(tr, "approval") > 0 && len(h.effects) == 0 && waveb_find(tr, "reset:7") == 0, "protected approval; no optimistic write or automatic confirmation")
	h.view_rev += 1
	assert(host_set_view(&h, "attention", `{}`))
	assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"command":"set_project_harness","ok":false,"error":"Not saved"}}`))
	host_update(&h)
	testing.expect(t, has(texts_in(tr, "error", "detail"), "Not saved"))
	waveb_fire(t, &h, p, "change:7")
	testing.expect(t, !has(texts_in(tr, "error", "detail"), "Not saved"), "Done clears the refusal")
	waveb_fire(t, &h, p, "deckhand.settings", "toggle", "", `"action":"set_focus"`, `"widget":""`) // a clean Esc closes Settings
}

// Harnesses keeps showing the entry on screen: a harness opened by a deep link (a palette
// request or the Claude hooks warning) stays selected after another section and the rail's
// Harnesses tab, instead of jumping to the harness New session lists first.
@(test)
harness_deep_link_stays_selected :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	for c in ([][3]string{{"settings:codex_accounts", "Codex", "codex_accounts"}, {"claude_status_settings", "Claude Code", "claude_status"}}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		h.view_rev = 1
		assert(host_set_view(&h, "status", `{"focus_widget":"settings"}`))
		assert(host_set_view(&h, "settings", fmt.tprintf(`{{"last_harness":"pi","items":[{{"id":%q,"section":"agents","label":"Accounts"}}],"harnesses":[{{"id":"pi"}},{{"id":"claude"}},{{"id":"codex"}}]}}`, c[2])))
		assert(host_set_view(&h, "window", fmt.tprintf(`{{"request":{{"id":%q}}}}`, c[0])))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		p :: PROFILE_DESKTOP
		tr := &h.profiles[p].tree
		crumb := fmt.tprintf("Settings / Harnesses / %s", c[1])
		testing.expectf(t, has(texts_in(tr, "header", "breadcrumb"), crumb), "%s opens %s", c[0], c[1])
		waveb_fire(t, &h, p, "section:harnesses")
		testing.expectf(t, has(texts_in(tr, "header", "breadcrumb"), crumb), "%s: Harnesses keeps %s", c[0], c[1])
		waveb_fire(t, &h, p, "section:atlas")
		waveb_fire(t, &h, p, "section:harnesses")
		testing.expectf(t, has(texts_in(tr, "header", "breadcrumb"), crumb), "%s: back on Harnesses, still %s", c[0], c[1])
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
	// Settings reopening on a saved harness: Esc forgets the choice but the page stays on it.
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	h.view_rev = 1
	assert(host_set_view(&h, "status", `{"focus_widget":"settings"}`))
	assert(host_set_view(&h, "settings", `{"last_harness":"pi","harnesses":[{"id":"pi"},{"id":"claude"},{"id":"codex"}]}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	p :: PROFILE_DESKTOP
	tr := &h.profiles[p].tree
	waveb_fire(t, &h, p, "section:harnesses")
	waveb_fire(t, &h, p, "sub:codex")
	waveb_fire(t, &h, p, "deckhand.settings", "toggle", "", `"action":"set_focus"`, `"widget":""`)
	testing.expect(t, has(texts_in(tr, "header", "breadcrumb"), "Settings / Harnesses / Codex"), "reopens on the saved harness")
	waveb_fire(t, &h, p, "section:harnesses")
	testing.expect(t, has(texts_in(tr, "header", "breadcrumb"), "Settings / Harnesses / Codex"), "the saved harness stays selected")
}
