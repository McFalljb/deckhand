package uilua

// Exercise real UI events through the bundled VM. Private window data must never be
// rendered by a web client, even if a stale native snapshot is supplied.
import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

@(private = "file")
waveb_find :: proc(tree: ^uiir.Tree, key: string) -> u32 {
	slash := strings.index(key, "/")
	for n, i in tree.nodes {
		if uiir.str_get(tree, n.key) != key[slash + 1:] do continue
		if slash < 0 || uiir.str_get(tree, tree.nodes[n.parent].key) == key[:slash] do return u32(i)
	}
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

// Both native layouts must reveal the actual checks without granting Lua a
// harness runner. A stale local snapshot must give the web neither commands nor actions.
@(test)
setup_harness_checklist :: proc(t: ^testing.T) {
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
		assert(host_set_view(&h, "status", `{"focus_widget":"setup"}`))
		assert(host_set_view(&h, "window", `{"setup":{"suggested":"~/Notes","agents":[
			{"id":"pi","name":"pi","kind":"harness","harness":"pi","state":"too_old","version":"1.3.0","layout":"nix","detail":"1.3.0, older than 1.5.0","action":"update","command":"nix profile upgrade pi","runnable":false},
			{"id":"pi-integration","name":"Integration","kind":"built_in","harness":"pi","state":"not_loaded","detail":"Not loaded"},
			{"id":"pi-subagents","name":"pi-subagents","kind":"third_party","harness":"pi","state":"needs_harness","detail":"Needs pi first"},
			{"id":"claude","name":"Claude Code","kind":"harness","harness":"claude","state":"missing","detail":"Not installed","action":"install","command":"example installer","runnable":true},
			{"id":"agy","name":"Antigravity tabs","kind":"harness","harness":"agy","state":"missing","detail":"Failed: invalid signature","offer":"Install agy…"}]}}`))
		assert(host_set_view(&h, "settings", `{"agy_accounts":[{"id":"Shared","name":"Shared","can_remove":true}],"codex_accounts":[{"id":"Studio","name":"Studio"}],"claude_accounts":[{"id":"Work","name":"Work"},{"id":"Home","name":"Home","is_default":true}],"items":[{"id":"pi_status","section":"agents","label":"pi","kind":"status"},{"id":"agy_status","section":"agents","label":"Antigravity","kind":"status"}],"harnesses":[{"id":"pi","installed":true},{"id":"agy","installed":false}]}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		if platform == "macos" {
			if !testing.expect(t, waveb_find(tr, "expand:pi") != 0, "Setup has a harness checklist") do return
			testing.expect_value(t, waveb_find(tr, "copy:pi"), 0)
			waveb_fire(t, &h, p, "choose_main", "press", "", `"action":"setup_pick_main"`)
			waveb_fire(t, &h, p, "steps/chats")
			waveb_fire(t, &h, p, "choose_chats", "press", "", `"action":"setup_pick_chats"`)
			waveb_fire(t, &h, p, "chats_path", "change", `{"value":"~/Chats"}`)
			waveb_fire(t, &h, p, "steps/accounts")
			waveb_fire(t, &h, p, "actions/default", "press", "", `"action":"set_claude_account_default"`, `"account":"Work"`)
			waveb_fire(t, &h, p, "add:agy", "press", "", `"action":"agy_account_add"`)
			waveb_fire(t, &h, p, "steps/layout")
			testing.expect(t, strings.contains(uiir.str_get(tr, tr.nodes[waveb_find(tr, "tree/chats")].text), "~/Chats"))
			waveb_fire(t, &h, p, "finish", "press", "", `"action":"setup_done"`, `"chats":"~/Chats"`, `"path":"~/Notes"`)
			waveb_fire(t, &h, p, "steps/main")
			waveb_fire(t, &h, p, "refresh", "press", "", `"action":"setup_refresh"`, `"kind":"native"`)
			waveb_fire(t, &h, p, "expand:pi")
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "command:pi")].text), "nix profile upgrade pi")
			testing.expect(t, waveb_find(tr, "item:pi-integration") != 0 && waveb_find(tr, "item:pi-subagents") != 0)
			testing.expect_value(t, waveb_find(tr, "copy:pi-subagents"), 0)
			waveb_fire(t, &h, p, "copy:pi", "press", "", `"kind":"native"`, `"action":"setup_copy"`, `"item":"pi"`, `"preview":"nix profile upgrade pi"`)
			waveb_fire(t, &h, p, "expand:claude")
			waveb_fire(t, &h, p, "copy:claude", "press", "", `"action":"setup_copy"`, `"item":"claude"`)
			testing.expect_value(t, len(h.effects), 1)
			waveb_fire(t, &h, p, "expand:claude")
			testing.expect_value(t, waveb_find(tr, "copy:claude"), 0)
			waveb_fire(t, &h, p, "expand:agy")
			waveb_fire(t, &h, p, "item:agy/install", "press", "", `"action":"install_agy"`)
			h.view_rev += 1
			assert(host_set_view(&h, "attention", `{"confirmations":[{"id":7,"summary":"Install agy?"}]}`))
			host_update(&h)
			approval := waveb_find(tr, "approvals/approve:7")
			testing.expect(t, tr.nodes[approval].native == .Approval && waveb_find(tr, "approval/approvals") != 0, "native approval above the setup modal")
		} else {
			if p == PROFILE_DESKTOP {
				testing.expect(t, waveb_find(tr, "steps/accounts") != 0 && waveb_find(tr, "steps/chats") != 0, "web desktop shows setup steps")
				testing.expect(t, waveb_find(tr, "agents/status:pi") != 0 && .Disabled in tr.nodes[waveb_find(tr, "buttons/finish")].flags, "browser shows agent availability but cannot finish locally")
				if waveb_find(tr, "steps/accounts") != 0 {
					waveb_fire(t, &h, p, "steps/accounts")
					testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "actions/default")].flags)
					waveb_fire(t, &h, p, "name/label", "change", `{"value":"Team"}`)
					waveb_fire(t, &h, p, "name/rename", "press", "", `"action":"rename_claude_account"`, `"label":"Team"`)
					waveb_fire(t, &h, p, "actions/remove")
					waveb_fire(t, &h, p, "actions/remove", "press", "", `"action":"remove_antigravity_account"`, `"account":"Shared"`)
				}
			}
			for key in ([]string{"expand:pi", "copy:pi", "refresh"}) do testing.expect_value(t, waveb_find(tr, key), 0)
		}
		h.view_rev += 1
		assert(host_set_view(&h, "attention", `{}`))
		assert(host_set_view(&h, "status", `{"focus_widget":"settings"}`))
		host_update(&h)
		waveb_fire(t, &h, p, "section:harnesses")
		if platform == "macos" {
			waveb_fire(t, &h, p, "checks:pi")
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "check:pi-subagents/detail")].text), "Needs pi first")
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "detail:agy")].text), "Failed: invalid signature")
			waveb_fire(t, &h, p, "control:agy_status/install", "press", "", `"action":"install_agy"`)
			waveb_fire(t, &h, p, "harness-summary/checklist", "press", "", `"action":"setup_sheet"`, `"open":true`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"setup":{"agents":[{"id":"agy","harness":"agy","kind":"harness","state":"missing","detail":"Installing agy: checking"}]}}`))
			host_update(&h)
			testing.expect(t, waveb_find(tr, "control:agy_status/install") == 0, "never infer an offer from missing alone")
		} else {
			testing.expect_value(t, waveb_find(tr, "control:agy_status/install"), 0)
			if p == PROFILE_COMPACT do testing.expect_value(t, waveb_find(tr, "harness-summary/checklist"), 0)
			else do waveb_fire(t, &h, p, "harness-summary/checklist", "press", "", `"action":"setup_sheet"`, `"open":true`)
		}
		if platform == "macos" {
			assert(host_set_view(&h, "status", `{"focus_widget":"setup"}`))
			assert(host_set_view(&h, "window", `{"setup":{"serial":1,"home_dir":"~/Old"},"last_result":{"seq":2,"command":"setup_pick","data":{"field":"main","path":"~/Draft"}}}`))
			host_update(&h)
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "/folder")].text), "~/Draft")
			assert(host_set_view(&h, "status", `{}`))
			host_update(&h)
			assert(host_set_view(&h, "status", `{"focus_widget":"setup"}`))
			assert(host_set_view(&h, "window", `{"setup":{"serial":3,"home_dir":"~/Old"},"last_result":{"seq":2,"command":"setup_pick","data":{"field":"main","path":"~/Draft"}}}`))
			host_update(&h)
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "/folder")].text), "~/Old")
		}
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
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
		assert(host_set_view(&h, "status", `{"focus_widget":"settings","active_tab":7}`))
		assert(host_set_view(&h, "tabs", `{"items":[{"id":7,"session":5,"kind":"editor","title":"AGENTS.md"}]}`))
		assert(host_set_view(&h, "docs", `{"items":[{"tab":7,"kind":"editor","name":"AGENTS.md","path":"/project/AGENTS.md","doc":99}]}`))
		assert(host_set_view(&h, "tools", `{"project":{"id":1,"label":"Harbor"},"instructions":{"shared":{"path":"/shared/AGENTS.md","doc":77,"dirty":true}},"catalog":{"items":[
			{"id":"skill:check","name":"check","kind":"skills","global":{"on":true,"source":"global"},"here":{"on":true,"source":"global","workspace":"inherit"}},
			{"id":"instruction:shared","name":"Shared AGENTS.md","kind":"instructions"}]}}`))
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
			{"id":"rescan","section":"sessions","label":"Rescan","action":"rescan","command":"rescan"},
			{"id":"refresh_shell_env","section":"sessions","label":"Refresh","action":"refresh_shell_env","command":"refresh_shell_env"},
			{"id":"reload_all_pi","section":"sessions","label":"Reload","action":"reload_all_pi","command":"pi_reload_all"},
			{"id":"restart_all_claude","section":"sessions","label":"Restart","action":"restart_all_claude","command":"claude_restart_changed"},
			{"id":"jobs","section":"jobs","label":"Jobs","action":"show_jobs","command":"set_left_tab"},
			{"id":"main_folder","section":"sessions","label":"Main folder","action":"home_dir","value":"/notes"},
			{"id":"subfolders","section":"sessions","label":"Subfolders"},
			{"id":"agy_accounts","section":"agents","label":"Antigravity accounts"},
			{"id":"codex_accounts","section":"agents","label":"Codex accounts"},{"id":"claude_accounts","section":"agents","label":"Accounts"}],
			"agy_accounts":[{"id":"default","name":"Personal","can_remove":false},{"id":"locked","name":"Shared","is_default":true,"can_remove":false},{"id":"team","name":"Work","can_remove":true,"method":"Google account","models":3}],
			"codex_accounts":[{"id":"shell","name":"shell","is_default":true,"can_remove":false},{"id":"work","name":"work","can_remove":true}],
			"choices":{"models":[{"id":"local/model"}],"memory_fts_retention":[30,90,365,0],"safety":["strict","balanced","free"],"confirm_policy":["ask","trusted","auto"],"close_confirm":["auto","always","never"],"os":["always","never"],"sound":["none","pop"]},
			"confirm_policy":[{"caller":"script","class":"fs_write","mode":"ask"}],"close_confirm":[{"tab_kind":"shell","rule":"auto"}],
			"notifications":[{"kind":"jobs","bell":true,"os":"always","sound":"none"}],"job_limits":{"timeout":10},"web":{"listening":true},
			"claude_accounts":[{"id":"home","name":"Home","is_default":true},{"id":"work","name":"work"}],"skills":[{"id":"check","name":"check","source":"deckhand","path":"/skills/check/SKILL.md","enabled":true,"version":2}],
			"subagent_project":"/repo/harbor",
			"subagent_templates":[{"id":"blank","title":"Blank"},{"id":"worker","title":"Worker"},{"id":"security-auditor","title":"Security Auditor"},{"id":"test-writer","title":"Test Writer"},{"id":"blender-artist","title":"Blender Artist"},{"id":"docs-writer","title":"Docs Writer"},{"id":"migration-worker","title":"Migration Worker"}],
			"subagent_native":[{"name":"native-writer","path":"/repo/harbor/.codex/agents/writer.toml","harness":"codex","scope":"project","project_cwd":"/repo/harbor","pi_native_wins":false},{"name":"native-writer","path":"/native/writer.md","harness":"copilot","scope":"global"}],
			"subagent_profiles":[{"role":"custom","id":"custom","scope":"global","name":"Custom","path":"/agents/custom.md","description":"Reviews changes","harnesses":["pi","codex"],"projects":["/repo/harbor"]},
				{"role":"custom","id":"custom","scope":"project","name":"Project copy","project_cwd":"/repo/harbor","path":"/repo/harbor/.deckhand/agents/custom.md","pi_native_wins":true}],"policies":[{"id":"retry","name":"exact_retry_blocker","enabled":true}],
			"harness_overlays":[{"id":"pin","harness":"pi","row_id":"pi","content":{"min_version":"1.0.0"}}]}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "reload: %v", h.diags[:]) do return
		for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"default_flags":{"pi":"--offline"},"last_result":{"seq":1,"command":"web_pair","ok":true,"data":{"code":"135-246","address":"localhost","expires_in":25}},
				"folders":[{"id":"main","path":"/notes","reveal":true},{"id":"jobs","path":"/other/jobs","custom":true,"reveal":true},{"id":"memory","path":"/notes/memory"}]}`))
			host_update(&h)
			host_activate(&h, p)
			tr := &h.profiles[p].tree
			for key in ([]string{"breadcrumb", "scope-tag", "esc", "done"}) do testing.expectf(t, waveb_find(tr, key) != 0, "chrome: %s", key)
			if p == PROFILE_DESKTOP {
				for key in ([]string{"appearance", "harnesses", "atlas", "machines"}) {
					testing.expect(t, waveb_find(tr, fmt.tprintf("group:%s", key)) != 0, key)
					n := tr.nodes[waveb_find(tr, fmt.tprintf("section:%s", key))]
					testing.expect(t, uiir.str_get(tr, n.icon) != "", key)
				}
				// The 860 pt scene leaves about 660 pt below search and above the footer.
				rail := waveb_find(tr, "nav/rail")
				height, sections := 0, 0
				for i := tr.nodes[rail].first_child; i != 0; i = tr.nodes[i].next_sibling {
					n := tr.nodes[i]
					if n.kind == .Tab do sections += 1
					height += int(tr.nodes[rail].layout.gap)
					height += n.kind == .Tab ? int(n.layout.h.v) : 16 + int(n.layout.pad[0] + n.layout.pad[2])
				}
				testing.expect_value(t, sections, 11)
				testing.expectf(t, rail != 0 && height <= 660, "all rail sections through Safety must fit: %d pt", height)
			}
			section :: proc(t: ^testing.T, h: ^Host, p: u8, id: string) {
				key := fmt.tprintf("section:%s", id)
				for step in 0 ..< 2 { // compact: subpage → section → list
					if waveb_find(&h.profiles[p].tree, key) != 0 do break
					waveb_fire(t, h, p, "back")
				}
				waveb_fire(t, h, p, key)
			}
			section(t, &h, p, "machines")
			waveb_fire(t, &h, p, "sub:web")
			code := waveb_find(tr, "pair-code")
			if platform == "macos" {
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[code].text), "135-246")
				waveb_fire(t, &h, p, "control:web_pair", "press", "", `"action":"web_pair"`)
			} else do testing.expect_value(t, code, 0)
			if p == PROFILE_DESKTOP {
				h.view_rev += 1
				assert(host_set_view(&h, "atlas", `{"safety":{"mods_paused":false},"mods":{"items":[{"id":"demo","name":"Demo","status":"pending_approval","version":"1","hash":"abc"}]}}`))
				host_update(&h)
				section(t, &h, p, "safety")
				waveb_fire(t, &h, p, "sub:mods")
				for key in ([]string{"approve", "reload", "reload_all", "disable", "revert", "pause_mods"}) {
					i := waveb_find(tr, key)
					local_only := key == "approve" || key == "reload" || key == "reload_all"
					testing.expectf(t, i != 0 && (.Disabled in tr.nodes[i].flags) == (platform == "web" && local_only), "%s: %s permission", platform, key)
				}
				if platform == "macos" {
					waveb_fire(t, &h, p, "approve", "press", "", `"action":"mod_approve"`, `"id":"demo"`, `"hash":"abc"`)
					waveb_fire(t, &h, p, "reload", "press", "", `"action":"mod_reload"`, `"id":"demo"`)
					waveb_fire(t, &h, p, "reload_all", "press", "", `"action":"mod_reload"`)
				}
				waveb_fire(t, &h, p, "disable", "press", "", `"action":"mod_disable"`, `"id":"demo"`)
				waveb_fire(t, &h, p, "revert", "press", "", `"action":"mod_revert"`, `"id":"demo"`)
				waveb_fire(t, &h, p, "pause_mods", "press", "", `"action":"set_mods_paused"`, `"paused":true`)
				h.view_rev += 1
				assert(host_set_view(&h, "atlas", `{"safety":{"mods_paused":true},"mods":{"items":[]}}`))
				host_update(&h)
				resume := waveb_find(tr, "pause_mods")
				testing.expect(t, resume != 0 && (.Disabled in tr.nodes[resume].flags) == (platform == "web"), "resume only at this Mac")
				if platform == "macos" do waveb_fire(t, &h, p, "pause_mods", "press", "", `"action":"set_mods_paused"`, `"paused":false`)
			}
			section(t, &h, p, "browser")
			if platform == "macos" {
				waveb_fire(t, &h, p, "reveal:main", "press", "", `"action":"reveal_in_finder"`, `"path":"/notes"`)
				waveb_fire(t, &h, p, "open_subfolders")
				testing.expect_value(t, waveb_find(tr, "reset:memory"), 0)
				testing.expect_value(t, waveb_find(tr, "reveal:memory"), 0)
				waveb_fire(t, &h, p, "reveal:jobs", "press", "", `"action":"reveal_in_finder"`, `"path":"/other/jobs"`)
				waveb_fire(t, &h, p, "reset:jobs", "press", "", `"action":"set_folder"`, `"kind":"jobs"`, `"path":""`)
				waveb_fire(t, &h, p, "folder:jobs", "press", "", `"action":"folder_change"`, `"folder":"jobs"`)
				testing.expect_value(t, waveb_find(tr, "folder:jobs"), 0)
			} else {
				testing.expect_value(t, waveb_find(tr, "reveal:main"), 0)
				for tc in ([][2]string{{"rescan","rescan"},{"refresh_shell_env","refresh_shell_env"},{"reload_all_pi","pi_reload_all"},{"restart_all_claude","claude_restart_changed"}}) {
					key := fmt.tprintf("control:%s", tc[0])
					testing.expect(t, .Disabled not_in tr.nodes[waveb_find(tr, key)].flags)
					waveb_fire(t, &h, p, key, "press", "", `"kind":"core"`, fmt.tprintf(`"action":"%s"`, tc[1]))
				}
				section(t, &h, p, "jobs")
				waveb_fire(t, &h, p, "control:jobs", "press", "", `"action":"set_left_tab"`, `"tab":"jobs"`)
				section(t, &h, p, "atlas")
				waveb_fire(t, &h, p, "sub:learning")
				testing.expect_value(t, waveb_find(tr, "input:review_model"), 0)
				testing.expect_value(t, waveb_find(tr, "input:investigator_model"), 0)
			}
			section(t, &h, p, "harnesses")
			if platform == "web" {
				for key in ([]string{"default:codex:work", "account:agy:team", "input:agy_dir", "scan:agy", "scan:claude"}) do testing.expect_value(t, waveb_find(tr, key), 0)
				testing.expect_value(t, waveb_find(tr, "input:pi_default_flags"), 0)
				waveb_fire(t, &h, p, "sub:crew")
				for key in ([]string{"new-profile", "native-files", "edit:custom", "archive:custom", "file", "shadow"}) do testing.expect_value(t, waveb_find(tr, key), 0)
				continue
			}
			waveb_fire(t, &h, p, "input:pi_default_flags", "change", `{"value":"--verbose"}`)
			waveb_fire(t, &h, p, "save:pi_default_flags", "press", "", `"action":"set_harness_flags"`, `"harness":"pi"`, `"flags":"--verbose"`)
			waveb_fire(t, &h, p, "scan:claude", "press", "", `"action":"rescan"`)
			waveb_fire(t, &h, p, "scan:agy", "press", "", `"action":"rescan"`)
			for key in ([]string{"scan:codex", "remove:agy:default", "remove:agy:locked"}) do testing.expect_value(t, waveb_find(tr, key), 0)
			testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "default:agy:locked")].flags)
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "title/detail")].text), "Google account · 3 models")
			waveb_fire(t, &h, p, "input:agy_dir", "change", `{"value":"/profiles/lab"}`)
			waveb_fire(t, &h, p, "add:agy/add", "press", "", `"action":"add_antigravity_account"`, `"dir":"/profiles/lab"`)
			waveb_fire(t, &h, p, "default:agy:team", "press", "", `"action":"set_antigravity_account_default"`, `"account":"team"`)
			waveb_fire(t, &h, p, "input:account:agy:team", "change", `{"value":"Research"}`)
			waveb_fire(t, &h, p, "rename:agy:team", "press", "", `"action":"rename_antigravity_account"`, `"account":"team"`, `"label":"Research"`)
			waveb_fire(t, &h, p, "remove:agy:team")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "confirm:agy:team", "press", "", `"action":"remove_antigravity_account"`, `"account":"team"`)
			waveb_fire(t, &h, p, "default:work", "press", "", `"action":"set_claude_account_default"`, `"account":"work"`)
			testing.expect_value(t, waveb_find(tr, "remove:codex:shell"), 0)
			waveb_fire(t, &h, p, "default:codex:work", "press", "", `"action":"set_claude_account_default"`, `"harness":"codex"`, `"account":"work"`)
			waveb_fire(t, &h, p, "input:account:codex:work", "change", `{"value":"Team"}`)
			waveb_fire(t, &h, p, "rename:codex:work", "press", "", `"action":"rename_claude_account"`, `"harness":"codex"`, `"account":"work"`, `"label":"Team"`)
			waveb_fire(t, &h, p, "remove:codex:work")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "confirm:codex:work", "press", "", `"action":"remove_claude_account"`, `"harness":"codex"`, `"account":"work"`)
			waveb_fire(t, &h, p, "sub:overlays")
			waveb_fire(t, &h, p, "save:pin", "press", "", `"action":"harness_overlay_set"`, `"row_id":"pi"`, `"min_version":"1.0.0"`)
			section(t, &h, p, "appearance")
			waveb_fire(t, &h, p, "look:study06", "press", "", `"action":"set_theme"`, `"name":"study06"`)
			section(t, &h, p, "safety")
			waveb_fire(t, &h, p, "dial_mods:strict", "press", "", `"action":"set_safety_dial"`, `"area":"mods"`, `"level":"strict"`)
			waveb_fire(t, &h, p, "sub:confirmations")
			waveb_fire(t, &h, p, "script:fs_write:trusted", "press", "", `"action":"set_confirm_policy"`, `"class":"fs_write"`, `"caller":"script"`, `"mode":"trusted"`)
			waveb_fire(t, &h, p, "shell:always", "press", "", `"action":"set_close_confirm"`, `"tab_kind":"shell"`, `"rule":"always"`)
			waveb_fire(t, &h, p, "back")
			waveb_fire(t, &h, p, "sub:policies")
			waveb_fire(t, &h, p, "edit:retry", "press", "", `"action":"policy_list"`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"last_result":{"command":"policy_list","ok":true,"data":{"policies":[{"id":"retry","kind":"exact_retry_blocker","enabled":true,"threshold":3,"shadow_mode":true,"scope_harnesses":"pi"}]}}}`))
			host_update(&h)
			shadow := uiir.str_get(tr, tr.nodes[waveb_find(tr, "shadow")].text)
			testing.expect(t, !strings.contains(shadow, "restarts"), "saving preserves an existing shadow period")
			waveb_fire(t, &h, p, "toggle:retry", "toggle", "", `"action":"policy_set"`, `"kind":"exact_retry_blocker"`, `"enabled":false`, `"scope_harnesses":"pi"`)
			section(t, &h, p, "atlas")
			waveb_fire(t, &h, p, "sub:learning")
			waveb_fire(t, &h, p, "input:agent_name", "change", `{"value":"Pilot"}`)
			waveb_fire(t, &h, p, "save:agent_name", "press", "", `"action":"set_agent_name"`, `"name":"Pilot"`)
			for item in ([][2]string{{"review_model", "set_atlas_model"}, {"investigator_model", "set_investigator_model"}}) {
				field, save := fmt.tprintf("input:%s", item[0]), fmt.tprintf("save:%s", item[0])
				cmd := fmt.tprintf(`"action":"%s"`, item[1])
				waveb_fire(t, &h, p, field, "change", `{"value":"custom/other:high"}`)
				waveb_fire(t, &h, p, save, "press", "", cmd, `"model":"custom/other:high"`)
				waveb_fire(t, &h, p, field, "change", `{}`)
				waveb_fire(t, &h, p, save, "press", "", cmd, `"model":""`)
			}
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
			section(t, &h, p, "harnesses")
			waveb_fire(t, &h, p, "sub:skills")
			waveb_fire(t, &h, p, "verify:check", "press", "", `"action":"skill_verify"`, `"name":"check"`)
			waveb_fire(t, &h, p, "actions/remove")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "cancel")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "actions/remove")
			waveb_fire(t, &h, p, "confirm_remove", "press", "", `"action":"skill_remove"`, `"name":"check"`, `"expected_version":2`)
			section(t, &h, p, "inspector")
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "layout/reset")].sem.label), "Reset Inspector layout")
			waveb_fire(t, &h, p, "layout/reset", "press", "", `"action":"set_layout"`, `"right_open":true`, `"right_width":284`)
			testing.expect_value(t, len(h.effects), 1)
			section(t, &h, p, "instructions")
			// An already-dirty buffer belongs to its original editor. Settings must
			// not discard it or leave on a failed save.
			waveb_fire(t, &h, p, "shared/edit")
			waveb_fire(t, &h, p, "bar/done")
			testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "actions/discard")].flags)
			for ok, i in ([]bool{false, true}) {
				waveb_fire(t, &h, p, "actions/save", "press", "", `"action":"instructions_finish"`, `"doc_id":77`, `"path":"/shared/AGENTS.md"`, `"close":true`)
				h.view_rev += 1
				assert(host_set_view(&h, "window", fmt.tprintf(`{{"last_result":{{"seq":%d,"command":"instructions_finish","ok":%v,"data":{{"doc_id":77}}}}}}`, i + 2, ok)))
				host_update(&h)
				testing.expect_value(t, waveb_find(tr, "editor/confirm"), 0)
				testing.expect_value(t, waveb_find(tr, "shared-editor") == 0 && waveb_find(tr, "shared/edit") != 0, ok)
				if !ok do waveb_fire(t, &h, p, "bar/done")
			}
			section(t, &h, p, "harnesses")
			waveb_fire(t, &h, p, "sub:crew")
			check_sharing :: proc(t: ^testing.T, tr: ^uiir.Tree) {
				for detail in ([][2]string{{"sharing-harnesses", "codex"}, {"sharing-projects", "/repo/harbor"}}) {
					s := uiir.str_get(tr, tr.nodes[waveb_find(tr, detail[0])].text)
					testing.expectf(t, strings.contains(strings.to_lower(s, context.temp_allocator), detail[1]), "%s: %s", detail[0], s)
				}
			}
			check_sharing(t, tr)
			waveb_fire(t, &h, p, "new-profile")
			waveb_fire(t, &h, p, "slug", "change", `{"value":"scribe"}`)
			for id in ([]string{"blank", "worker", "security-auditor", "test-writer", "blender-artist", "docs-writer", "migration-worker"}) {
				waveb_fire(t, &h, p, fmt.tprintf("template:%s", id))
				waveb_fire(t, &h, p, "create", "press", "", `"action":"subagent_profile_create"`, `"slug":"scribe"`, fmt.tprintf(`"template":"%s"`, id), `"scope":"global"`)
			}
			waveb_fire(t, &h, p, "target:project")
			waveb_fire(t, &h, p, "create", "press", "", `"action":"subagent_profile_create"`, `"scope":"project"`, `"project_cwd":"/repo/harbor"`)
			waveb_fire(t, &h, p, "native-files")
			waveb_fire(t, &h, p, "adopt:1")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "adopt-slug", "change", `{"value":"writer-copy"}`)
			waveb_fire(t, &h, p, "adopt", "press", "", `"action":"subagent_adopt"`, `"source_path":"/repo/harbor/.codex/agents/writer.toml"`, `"archive_native":false`, `"scope":"project"`, `"project_cwd":"/repo/harbor"`, `"slug":"writer-copy"`)
			waveb_fire(t, &h, p, "adopt:2")
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "adopt-slug")].text), "")
			waveb_fire(t, &h, p, "adopt", "press", "", `"action":"subagent_adopt"`, `"source_path":"/native/writer.md"`, `"archive_native":false`, `"scope":"global"`)
			waveb_fire(t, &h, p, "managed")
			waveb_fire(t, &h, p, "select:2")
			testing.expect(t, waveb_find(tr, "shadow") != 0)
			waveb_fire(t, &h, p, "clone")
			waveb_fire(t, &h, p, "clone-slug", "change", `{"value":"copy"}`)
			waveb_fire(t, &h, p, "target:global")
			waveb_fire(t, &h, p, "name/copy", "press", "", `"action":"subagent_profile_clone"`, `"source_role":"custom"`, `"source_scope":"project"`, `"source_project_cwd":"/repo/harbor"`, `"target_slug":"copy"`, `"scope":"global"`)
			waveb_fire(t, &h, p, "select:1")
			waveb_fire(t, &h, p, "edit:custom", "press", "", `"action":"subagent_profiles_get"`, `"edit_path":"/agents/custom.md"`)
			waveb_fire(t, &h, p, "archive:custom")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "confirm-archive", "press", "", `"action":"subagent_profile_archive"`, `"role":"custom"`, `"scope":"global"`, `"archived":true`)
			section(t, &h, p, "tools")
			for key in ([]string{"list", "detail", "inherit", "on", "off"}) do testing.expectf(t, waveb_find(tr, key) != 0, "tool library: %s", key)
			waveb_fire(t, &h, p, "off", "press", "", `"action":"catalog_set_activation"`, `"mode":"off"`, `"project_id":1`)
			waveb_fire(t, &h, p, "actions/edit", "press", "", `"action":"skill_list"`, `"edit_path":"/skills/check/SKILL.md"`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"command":"skill_list","ok":true,"data":{"edit":{"path":"/skills/check/SKILL.md","name":"check","version":2,"hash":"snapshot","description":"Test skill","text":"First line"}}}}`))
			host_update(&h)
			if waveb_find(tr, "tool-source") != 0 {
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "tool-source")].text), "First line")
				waveb_fire(t, &h, p, "tool-description", "change", `{"value":"Improved"}`)
				waveb_fire(t, &h, p, "tool-source", "change", `{"value":"First line\nSecond line"}`)
				waveb_fire(t, &h, p, "tool-save", "press", "", `"action":"skill_write"`, `"name":"check"`, `"expected_path":"/skills/check/SKILL.md"`, `"expected_version":2`, `"expected_hash":"snapshot"`, `"description":"Improved"`, `"body":"First line\nSecond line"`)
				h.view_rev += 1
				assert(host_set_view(&h, "window", `{"last_result":{"seq":3,"command":"skill_write","ok":false,"error":"changed on disk"}}`))
				host_update(&h)
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "tool-source")].text), "First line\nSecond line")
				waveb_fire(t, &h, p, "tool-cancel")
				waveb_fire(t, &h, p, "tool-discard")
				testing.expect_value(t, len(h.effects), 0)
				testing.expect_value(t, waveb_find(tr, "tool-source"), 0)
			} else do testing.expect(t, false, "Edit here must open a real in-Settings editor")
			waveb_fire(t, &h, p, "tool:subagent:custom")
			check_sharing(t, tr)
			waveb_fire(t, &h, p, "actions/edit", "press", "", `"action":"subagent_profiles_get"`, `"edit_path":"/agents/custom.md"`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"last_result":{"seq":4,"command":"subagent_profiles_get","ok":true,"data":{"edit":{"path":"/agents/custom.md","role":"custom","scope":"global","hash":"agent-hash","text":"Original","frontmatter":"---\nharnesses: [pi, codex]\n---\n","harnesses":["pi","codex"],"projects":["/repo/harbor"]}}}}`))
			host_update(&h)
			waveb_fire(t, &h, p, "tool-source", "change", `{"value":"Changed"}`)
			waveb_fire(t, &h, p, "sharing")
			waveb_fire(t, &h, p, "share:codex")
			// A live edit must leave the open page and unsaved prompt in memory,
			// never in ui-state.json, including across a generation swap.
			testing.expect(t, host_reload(&h, nil))
			testing.expect(t, !strings.contains(host_state_json(&h, context.temp_allocator), "Changed"))
			waveb_fire(t, &h, p, "prompt")
			waveb_fire(t, &h, p, "tool-save", "press", "", `"action":"subagent_profile_set"`, `"role":"custom"`, `"scope":"global"`, `"text":"---\nharnesses: [pi, codex]\n---\nChanged"`, `"harnesses":["pi"]`, `"expected_path":"/agents/custom.md"`, `"expected_hash":"agent-hash"`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"last_result":{"seq":5,"command":"subagent_profile_set","ok":true,"data":{"role":"custom","path":"/agents/custom.md","hash":"next"}}}`))
			host_update(&h)
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "tool-source")].text), "Changed")
			waveb_fire(t, &h, p, "tool-source", "change", `{"value":"Changed twice"}`)
			waveb_fire(t, &h, p, "tool-save", "press", "", `"action":"subagent_profile_set"`, `"expected_hash":"next"`, `"harnesses":["pi"]`, `Changed twice`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"last_result":{"seq":6,"command":"subagent_profile_set","ok":true,"data":{"role":"custom","path":"/agents/custom.md","hash":"latest"}}}`))
			host_update(&h)
			waveb_fire(t, &h, p, "tool-cancel")
			testing.expect_value(t, waveb_find(tr, "tool-source"), 0)
			waveb_fire(t, &h, p, "tool:instruction:shared")
			waveb_fire(t, &h, p, "actions/edit")
			testing.expect_value(t, tr.nodes[waveb_find(tr, "detail/editor")].surface.view, 77)
			waveb_fire(t, &h, p, "bar/save", "press", "", `"action":"doc_save"`, `"doc_id":77`)
			waveb_fire(t, &h, p, "inventory")
			testing.expect(t, waveb_find(tr, "project:1") != 0, "a new project without saved overrides still has a tool inventory")
			waveb_fire(t, &h, p, "tool_search", "change", `{"value":"no match"}`)
			testing.expect_value(t, waveb_find(tr, "project:1"), 0)
			waveb_fire(t, &h, p, "tool_search", "change", `{}`)
			testing.expect(t, waveb_find(tr, "project:1") != 0, "no value clears the workspace filter")
			waveb_fire(t, &h, p, "library")
		}
		testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
	}
}

// The project tabs navigate independently from global Settings. A browser may
// see recent labels, but never gets a local open or promote action.
@(test)
project_tabs_and_folders :: proc(t: ^testing.T) {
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
		assert(host_set_view(&h, "workspaces", `{"items":[{"id":1,"label":"Other"},{"id":2,"label":"Harbor"}],"selected":1,"recent_folders":[{"id":4,"label":"Sketch","path":"/host/Sketch"}]}`))
		assert(host_set_view(&h, "status", `{"current_session":5,"session_project":2,"left_tab":"sessions"}`))
		assert(host_set_view(&h, "tabs", `{"project_sessions":3,"project_jobs":2,"project_tools":1}`))
		assert(host_set_view(&h, "settings", `{"last_harness":"claude","harnesses":[{"id":"claude","installed":true,"name":"Claude Code","project_account":"Work"}]}`))
		assert(host_set_view(&h, "tools", `{"project":{"id":2,"label":"Harbor"},"catalog":{"items":[{"kind":"skills","here":{"on":true,"source":"workspace"}}]}}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		if p == PROFILE_DESKTOP {
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "address/project_name")].sem.label), "Harbor")
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "modes/mode:sessions")].sem.label), "Session  3")
		}
		waveb_fire(t, &h, p, "mode:settings", "press", "", `"action":"set_left_tab"`, `"tab":"project_settings"`, `"keep_layout":true`)
		assert(host_set_view(&h, "status", `{"current_session":5,"session_project":2,"left_tab":"project_settings"}`))
		host_update(&h)
		for key in ([]string{"default_harness", "default_account", "default_flags", "agents_md", "claude_md", "skills", "crew", "mcp", "extensions", "environment"}) {
			testing.expectf(t, waveb_find(tr, key) != 0, "project setting: %s", key)
		}
		waveb_fire(t, &h, p, "edit:agents_md", "press", "", `"widget":"settings_instructions"`)
		if platform == "web" {
			for key in ([]string{"edit:default_flags", "edit:default_account", "edit:environment"}) do testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, key)].flags, key)
		} else {
			waveb_fire(t, &h, p, "edit:default_flags", "press", "", `"widget":"settings:claude_default_flags"`)
		}
		waveb_fire(t, &h, p, "edit:skills", "press", "", `"tab":"tools"`)
		waveb_fire(t, &h, p, "mode:ide", "press", "", `"tab":"files"`)
		assert(host_set_view(&h, "status", `{"current_session":0,"session_project":1,"left_tab":"files"}`))
		host_update(&h)
		waveb_fire(t, &h, p, "recent_folders")
		if platform == "web" {
			for key in ([]string{"workspace_open", "recent:4", "promote:4"}) do testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, key)].flags, key)
		} else {
			waveb_fire(t, &h, p, "workspace_open", "press", "", `"action":"open_folder"`)
			waveb_fire(t, &h, p, "recent:4", "press", "", `"action":"open_workspace"`, `"path":"/host/Sketch"`)
			waveb_fire(t, &h, p, "promote:4", "press", "", `"action":"add_project"`, `"cwd":"/host/Sketch"`)
		}
		assert(host_set_view(&h, "status", `{"focus_widget":"palette","focus_target":"open_file"}`))
		host_update(&h)
		waveb_fire(t, &h, p, "query", "change", `{"value":"/host/Sketch/README.md"}`)
		if platform == "web" {
			testing.expect_value(t, waveb_find(tr, "results/workspace"), 0)
		} else {
			waveb_fire(t, &h, p, "query", "submit", "", `"action":"open_workspace"`, `"path":"/host/Sketch/README.md"`)
			assert(host_set_view(&h, "status", `{"focus_widget":"settings_instructions","current_session":5,"session_project":2}`))
			assert(host_set_view(&h, "tools", `{"project":{"id":2,"label":"Harbor"},"instructions":{"project_files":[{"name":"CLAUDE.md","path":"/host/Harbor/CLAUDE.md","doc":44}]}}`))
			host_update(&h)
			waveb_fire(t, &h, p, "CLAUDE.md/edit", "press", "", `"action":"open_file"`, `"path":"/host/Harbor/CLAUDE.md"`, `"background":true`)
		}
		testing.expectf(t, !h.profiles[p].recovery && len(tr.diags) == 0, "%v", h.diags[:])
	}
}
