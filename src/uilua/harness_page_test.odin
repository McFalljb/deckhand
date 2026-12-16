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
			"undo":{"area":"harnesses","change_id":19},"claude_accounts":[{"id":"work","name":"Work","can_remove":true},{"id":"home","name":"Home"}],
			"harnesses":[{"id":"claude","name":"Claude Code","installed":true,"update_available":true,"projects":[
			{"project_id":8,"name":"Dock","account":"Home","account_source":"last_used"},
			{"project_id":7,"name":"Harbor","account":"Work","account_source":"project","model":"private-model","model_source":"global","thinking":"low","thinking_source":"project","flags":"--hidden","flags_source":"project","flag_count":1}]}]}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		web := platform == "web"
		if !testing.expect(t, waveb_find(tr, "project:7") != 0 && waveb_find(tr, "project:8") != 0, "project list") do return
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
		waveb_fire(t, &h, p, "new:agy/create", "press", "", `"action":"add_antigravity_account"`, `"name":"lab"`, fmt.tprintf(`"method":%q`, method))
		for e in h.effects {
			testing.expect(t, !strings.contains(e.json, `"harness"`))
			for part in ([]string{`"gcp_project":"harbor"`, `"gcp_location":"region"`}) do testing.expect_value(t, strings.contains(e.json, part), method == "oauth-business")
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
			waveb_fire(t, &h, p, "header/back")
		}
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}
