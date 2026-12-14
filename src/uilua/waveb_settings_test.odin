package uilua

// Exercise real UI events through the bundled VM. Private window data must never be
// rendered by a web client, even if a stale native snapshot is supplied.
import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

@(private = "file")
waveb_find :: proc(tree: ^uiir.Tree, key: string) -> u32 {
	for n, i in tree.nodes do if uiir.str_get(tree, n.key) == key do return u32(i)
	return 0
}

@(private = "file")
waveb_fire :: proc(t: ^testing.T, h: ^Host, p: u8, key: string, event := "press", args := "", want: ..string) {
	tr := &h.profiles[p].tree
	i := waveb_find(tr, key)
	if !testing.expectf(t, i != 0, "missing %s", key) do return
	host_effects_clear(h)
	ok, why := host_event(h, p, tr.nodes[i].id, event, args, tr.generation)
	testing.expectf(t, ok, "%s: %s", key, why)
	host_update(h)
	testing.expect_value(t, uiir.uiir_check(tr), "")
	if len(want) == 0 do return
	for e in h.effects {
		matches := true
		for part in want do if !strings.contains(e.json, part) do matches = false
		if matches do return
	}
	testing.expectf(t, false, "%s: expected %v, got %v", key, want, h.effects[:])
}

@(test)
waveb_settings_controls :: proc(t: ^testing.T) {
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
		for v in FIXTURE_SMALL do assert(host_set_view(&h, v[0], v[1]))
		assert(host_set_view(&h, "status", `{"focus_widget":"settings"}`))
		assert(host_set_view(&h, "tools", `{"project":{"id":1,"label":"Harbor"},"catalog":{"items":[{"id":"skill:check","name":"Check","kind":"skills","global":{"on":true,"source":"global"},"here":{"on":true,"source":"global","workspace":"inherit"}}]}}`))
		assert(host_set_view(&h, "window", `{"default_flags":{"pi":"--offline"},"last_result":{"seq":1,"command":"web_pair","ok":true,"data":{"code":"135-246","address":"localhost","expires_in":25}}}`))
		assert(host_set_view(&h, "settings", `{"items":[
			{"id":"look","section":"appearance","kind":"choice","label":"Look","command":"set_theme","choices":[{"action":"look_study06","name":"Study 06"}]},
			{"id":"pi_default_flags","section":"agents","label":"Default flags","command":"set_harness_flags"},
			{"id":"dial_mods","label":"Mods","command":"set_safety_dial"},
			{"id":"confirm_policy","label":"Confirm"},{"id":"confirm_close","label":"Close"},
			{"id":"notify_grid","section":"notifications","label":"Notify"},{"id":"job_limits","section":"jobs","label":"Limits"},
			{"id":"machine_add","section":"machines","label":"Add"},{"id":"web_pair","label":"Pair"},
			{"id":"agent_name","section":"atlas","label":"Atlas name","command":"set_agent_name"},
			{"id":"review_model","section":"atlas","label":"Learning model"},{"id":"investigator_model","section":"atlas","label":"Investigator model"},
			{"id":"memory_fts_retention_days","section":"atlas","label":"Retention","command":"set_memory_fts_retention"},
			{"id":"claude_accounts","section":"agents","label":"Accounts"}],
			"choices":{"models":[{"id":"local/model"}],"memory_fts_retention":[30,90,365,0],"safety":["strict","balanced","free"],"confirm_policy":["ask","trusted","auto"],"close_confirm":["auto","always","never"],"os":["always","never"],"sound":["none","pop"]},
			"confirm_policy":[{"caller":"script","class":"fs_write","mode":"ask"}],"close_confirm":[{"tab_kind":"shell","rule":"auto"}],
			"notifications":[{"kind":"jobs","bell":true,"os":"always","sound":"none"}],"job_limits":{"timeout":10},"web":{"listening":true},
			"claude_accounts":[{"id":"work","name":"work"}],"skills":[{"id":"check","name":"check","source":"deckhand","enabled":true,"version":2}],
			"subagent_profiles":[{"role":"custom","id":"custom","scope":"global","name":"Custom"}],"policies":[{"id":"retry","name":"exact_retry_blocker","enabled":true}],
			"harness_overlays":[{"id":"pin","harness":"pi","row_id":"pi","content":{"min_version":"1.0.0"}}]}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "reload: %v", h.diags[:]) do return
		for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"default_flags":{"pi":"--offline"},"last_result":{"seq":1,"command":"web_pair","ok":true,"data":{"code":"135-246","address":"localhost","expires_in":25}}}`))
			host_update(&h)
			host_activate(&h, p)
			tr := &h.profiles[p].tree
			for key in ([]string{"breadcrumb", "scope-tag", "esc", "done"}) do testing.expectf(t, waveb_find(tr, key) != 0, "chrome: %s", key)
			if p == PROFILE_DESKTOP {
				for key in ([]string{"general", "harnesses", "atlas", "machines"}) {
					testing.expect(t, waveb_find(tr, fmt.tprintf("group:%s", key)) != 0, key)
					n := tr.nodes[waveb_find(tr, fmt.tprintf("section:%s", key))]
					testing.expect(t, uiir.str_get(tr, n.icon) != "", key)
				}
			}
			section :: proc(t: ^testing.T, h: ^Host, p: u8, id: string) {
				key := fmt.tprintf("section:%s", id)
				if waveb_find(&h.profiles[p].tree, key) == 0 do waveb_fire(t, h, p, "back")
				waveb_fire(t, h, p, key)
			}
			section(t, &h, p, "web")
			code := waveb_find(tr, "pair-code")
			if platform == "macos" {
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[code].text), "135-246")
				waveb_fire(t, &h, p, "control:web_pair", "press", "", `"action":"web_pair"`)
			} else do testing.expect_value(t, code, 0)
			section(t, &h, p, "harnesses")
			if platform == "web" {
				testing.expect_value(t, waveb_find(tr, "input:pi_default_flags"), 0)
				continue
			}
			waveb_fire(t, &h, p, "input:pi_default_flags", "change", `{"value":"--verbose"}`)
			waveb_fire(t, &h, p, "save:pi_default_flags", "press", "", `"action":"set_harness_flags"`, `"harness":"pi"`, `"flags":"--verbose"`)
			waveb_fire(t, &h, p, "default:work", "press", "", `"action":"set_claude_account_default"`, `"account":"work"`)
			waveb_fire(t, &h, p, "save:pin", "press", "", `"action":"harness_overlay_set"`, `"row_id":"pi"`, `"min_version":"1.0.0"`)
			section(t, &h, p, "appearance")
			waveb_fire(t, &h, p, "look:study06", "press", "", `"action":"set_theme"`, `"name":"study06"`)
			section(t, &h, p, "safety")
			waveb_fire(t, &h, p, "dial_mods:strict", "press", "", `"action":"set_safety_dial"`, `"area":"mods"`, `"level":"strict"`)
			waveb_fire(t, &h, p, "script:fs_write:trusted", "press", "", `"action":"set_confirm_policy"`, `"class":"fs_write"`, `"caller":"script"`, `"mode":"trusted"`)
			waveb_fire(t, &h, p, "shell:always", "press", "", `"action":"set_close_confirm"`, `"tab_kind":"shell"`, `"rule":"always"`)
			waveb_fire(t, &h, p, "edit:retry", "press", "", `"action":"policy_list"`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"last_result":{"command":"policy_list","ok":true,"data":{"policies":[{"id":"retry","kind":"exact_retry_blocker","enabled":true,"threshold":3,"scope_harnesses":"pi"}]}}}`))
			host_update(&h)
			waveb_fire(t, &h, p, "toggle:retry", "toggle", "", `"action":"policy_set"`, `"kind":"exact_retry_blocker"`, `"enabled":false`, `"scope_harnesses":"pi"`)
			section(t, &h, p, "atlas")
			waveb_fire(t, &h, p, "input:agent_name", "change", `{"value":"Pilot"}`)
			waveb_fire(t, &h, p, "save:agent_name", "press", "", `"action":"set_agent_name"`, `"name":"Pilot"`)
			waveb_fire(t, &h, p, "control:review_model")
			waveb_fire(t, &h, p, "model:1", "press", "", `"action":"set_atlas_model"`, `"model":"local/model"`)
			waveb_fire(t, &h, p, "control:investigator_model")
			waveb_fire(t, &h, p, "model:1", "press", "", `"action":"set_investigator_model"`, `"model":"local/model"`)
			waveb_fire(t, &h, p, "memory_fts_retention_days:90", "press", "", `"action":"set_memory_fts_retention"`, `"days":90`)
			section(t, &h, p, "jobs")
			waveb_fire(t, &h, p, "input:timeout", "change", `{"value":"45"}`)
			waveb_fire(t, &h, p, "save:timeout", "press", "", `"action":"set_job_limits"`, `"timeout":45`)
			section(t, &h, p, "notifications")
			waveb_fire(t, &h, p, "bell:jobs", "toggle", "", `"action":"set_notifications"`, `"jobs":false`)
			waveb_fire(t, &h, p, "os:jobs", "press", "", `"macos":{"jobs":"never"}`)
			waveb_fire(t, &h, p, "sound:jobs", "press", "", `"sound":{"jobs":"pop"}`)
			section(t, &h, p, "machines")
			waveb_fire(t, &h, p, "input:target", "change", `{"value":"dev@build"}`)
			waveb_fire(t, &h, p, "control:machine_add", "press", "", `"action":"machine_add"`, `"target":"dev@build"`)
			section(t, &h, p, "skills")
			waveb_fire(t, &h, p, "verify:check", "press", "", `"action":"skill_verify"`, `"name":"check"`)
			section(t, &h, p, "crew")
			waveb_fire(t, &h, p, "archive:custom", "press", "", `"action":"subagent_profile_archive"`, `"role":"custom"`, `"archived":true`)
			section(t, &h, p, "tools")
			for key in ([]string{"list", "detail", "inherit", "on", "off"}) do testing.expectf(t, waveb_find(tr, key) != 0, "tool library: %s", key)
			waveb_fire(t, &h, p, "off", "press", "", `"action":"catalog_set_activation"`, `"mode":"off"`, `"project_id":1`)
			waveb_fire(t, &h, p, "inventory")
			testing.expect(t, waveb_find(tr, "project:1") != 0, "a new project without saved overrides still has a tool inventory")
			waveb_fire(t, &h, p, "library")
		}
		testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
	}
}
