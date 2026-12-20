package uilua

// Exercise real UI events through the bundled VM. Private window data must never be
// rendered by a web client, even if a stale native snapshot is supplied.
import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

@(private = "package")
waveb_find :: proc(tree: ^uiir.Tree, key: string) -> u32 {
	slash := strings.index(key, "/")
	for n, i in tree.nodes {
		if uiir.str_get(tree, n.key) != key[slash + 1:] do continue
		if slash < 0 || uiir.str_get(tree, tree.nodes[n.parent].key) == key[:slash] do return u32(i)
	}
	return 0
}

@(private = "package")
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
			testing.expect_value(t, waveb_find(tr, "steps/chats"), 0)
			waveb_fire(t, &h, p, "options")
			waveb_fire(t, &h, p, "steps/chats")
			waveb_fire(t, &h, p, "choose_chats", "press", "", `"action":"setup_pick_chats"`)
			waveb_fire(t, &h, p, "chats_path", "change", `{"value":"~/Chats"}`)
			waveb_fire(t, &h, p, "steps/accounts")
			waveb_fire(t, &h, p, "more:claude:Work")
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
			testing.expect_value(t, waveb_find(tr, "run:pi"), 0) // the package manager owns this one
			waveb_fire(t, &h, p, "expand:claude")
			waveb_fire(t, &h, p, "run:claude", "press", "", `"action":"setup_run"`, `"args":{"item":"claude"}`)
			for e in h.effects do testing.expect(t, !strings.contains(e.json, "example installer"), "Lua may ask by id only")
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
			testing.expect_value(t, waveb_find(tr, "overlay:setup"), 0)
			testing.expect_value(t, waveb_find(tr, "buttons/skip"), 0)
			for key in ([]string{"expand:pi", "copy:pi", "refresh"}) do testing.expect_value(t, waveb_find(tr, key), 0)
		}
		h.view_rev += 1
		assert(host_set_view(&h, "attention", `{}`))
		assert(host_set_view(&h, "status", `{"focus_widget":"settings"}`))
		host_update(&h)
		waveb_fire(t, &h, p, "section:harnesses")
		if platform == "macos" {
			waveb_fire(t, &h, p, "sub:pi")
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "item:pi-subagents/detail")].text), "Needs pi first")
			waveb_fire(t, &h, p, "copy:pi", "press", "", `"action":"setup_copy"`, `"item":"pi"`)
			waveb_fire(t, &h, p, "refresh", "press", "", `"action":"setup_refresh"`)
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "header/back") // beside the rail, entries switch in place
			waveb_fire(t, &h, p, "sub:agy")
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "item:agy/detail")].text), "Failed: invalid signature")
			waveb_fire(t, &h, p, "control:agy_status/install", "press", "", `"action":"install_agy"`)
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "header/back")
			waveb_fire(t, &h, p, "harness-summary/checklist", "press", "", `"action":"setup_sheet"`, `"open":true`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"setup":{"agents":[{"id":"agy","harness":"agy","kind":"harness","state":"missing","detail":"Installing agy: checking"}]}}`))
			host_update(&h)
			testing.expect(t, waveb_find(tr, "agy/install") == 0 && waveb_find(tr, "control:agy_status/install") == 0, "never infer an offer from missing alone")
		} else {
			testing.expect_value(t, waveb_find(tr, "control:agy_status/install"), 0)
			{
				waveb_fire(t, &h, p, "harness-summary/checklist")
				testing.expect(t, len(h.effects) == 0 && waveb_find(tr, "agents/status:pi") != 0, "read-only browser checklist never opens Mac Setup")
				waveb_fire(t, &h, p, "steps/accounts")
				testing.expect(t, waveb_find(tr, "name/rename") == 0 && waveb_find(tr, "actions/remove") == 0)
				waveb_fire(t, &h, p, "buttons/skip")
				testing.expect(t, len(h.effects) == 0 && waveb_find(tr, "steps/accounts") == 0, "close only the browser preview")
			}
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
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"setup":{"run":{"item":"claude","status":"running","term_id":42}}}`))
			host_update(&h)
			testing.expectf(t, waveb_find(tr, "deckhand.setup/install-terminal") != 0 && waveb_find(tr, "finish") == 0, "terminal owns the sheet: %v", h.diags[:])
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
		assert(host_set_view(&h, "status", fmt.tprintf(`{{"focus_widget":"settings","active_tab":7,"host_name":"Studio","allowed":{{"machine_connect":true,"add_claude_account":%v,"set_claude_account_default":%v,"add_antigravity_account":%v,"set_antigravity_account_default":%v}}}}`, platform == "macos", platform == "macos", platform == "macos", platform == "macos")))
		assert(host_set_view(&h, "tabs", `{"items":[{"id":7,"session":5,"kind":"editor","title":"AGENTS.md"}]}`))
		assert(host_set_view(&h, "docs", `{"items":[{"tab":7,"kind":"editor","name":"AGENTS.md","path":"/project/AGENTS.md","doc":99}]}`))
		assert(host_set_view(&h, "tools", `{"project":{"id":1,"label":"Harbor","workspace":"/repo/harbor"},"instructions":{"shared":{"path":"/shared/AGENTS.md","doc":77,"dirty":true}},"catalog":{"items":[
			{"id":"skill:check","name":"check","kind":"skills","assign":{"all":true,"on":1,"of":1,"projects":[{"ws":1,"label":"Harbor","set":"inherit","on":true,"why":""}]},"global":{"on":true,"source":"global"},"here":{"on":true,"source":"global","workspace":"inherit"}},
			{"id":"subagent:custom","name":"Custom","kind":"subagents","global":{"on":true,"source":"global"}},
			{"id":"profile:project:custom","name":"Project copy","kind":"subagents","local":true,"global":{"on":false,"source":"missing"}},
			{"id":"instruction:shared","name":"Shared AGENTS.md","kind":"instructions"}]}}`))
		assert(host_set_view(&h, "window", `{"default_flags":{"pi":"--offline"},"last_result":{"seq":1,"command":"web_pair","ok":true,"data":{"code":"135-246","address":"localhost","expires_in":25}}}`))
		assert(host_set_view(&h, "settings", `{"items":[
			{"id":"look","section":"appearance","kind":"choice","label":"Look","command":"set_theme","choices":[{"action":"look_study06","name":"Study 06"}]},
			{"id":"pi_default_flags","section":"agents","label":"Default flags","command":"set_harness_flags"},
			{"id":"permission_level","section":"sessions","card":"Safety","label":"Permission level","command":"set_permission_level","this_mac_only":true},
			{"id":"confirm_policy","label":"Confirm"},{"id":"confirm_close","label":"Close"},
			{"id":"notify_grid","section":"notifications","label":"Notify"},{"id":"job_limits","section":"jobs","label":"Limits"},
			{"id":"machines","section":"machines","label":"Machines"},{"id":"machine_add","section":"machines","label":"Add"},{"id":"web_pair","label":"Pair"},
			{"id":"agent_name","section":"atlas","label":"Atlas name","command":"set_agent_name"},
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
			"agy_accounts":[{"id":"default","name":"Default","can_remove":false},{"id":"locked","name":"Shared","is_default":true,"can_remove":false},{"id":"team","name":"Work","can_remove":true,"method":"Google account","models":3}],
			"codex_accounts":[{"id":"shell","name":"shell","is_default":true,"can_remove":false},{"id":"work","name":"work","can_remove":true}],
			"choices":{"models":[{"id":"local/model"}],"memory_fts_retention":[30,90,365,0],"safety":["strict","balanced","free"],"confirm_policy":["ask","trusted","auto"],"close_confirm":["auto","always","never"],"os":["always","never"],"sound":["none","pop"]},
			"confirm_policy":[{"caller":"script","class":"fs_write","mode":"ask"}],"close_confirm":[{"tab_kind":"shell","rule":"auto"}],
			"machines":{"items":[{"no":2,"name":"Studio","status":"taken"}]},"notifications":[{"kind":"jobs","bell":true,"os":"always","sound":"none"}],"job_limits":{"timeout":10},"web":{"listening":true},
			"claude_accounts":[{"id":"home","name":"Home","is_default":true},{"id":"work","name":"work"}],"skills":[{"id":"check","name":"check","source":"deckhand","path":"/skills/check%2F/SKILL.md","enabled":true,"version":2}],
			"can_manage_tools":true,"subagent_project":"/repo/harbor",
			"subagent_templates":[{"id":"blank","title":"Blank"},{"id":"worker","title":"Worker"},{"id":"security-auditor","title":"Security Auditor"},{"id":"test-writer","title":"Test Writer"},{"id":"blender-artist","title":"Blender Artist"},{"id":"docs-writer","title":"Docs Writer"},{"id":"migration-worker","title":"Migration Worker"}],
			"subagent_native":[{"name":"native-writer","path":"/repo/harbor/.codex/agents/writer.toml","harness":"codex","scope":"project","project_cwd":"/repo/harbor","pi_native_wins":false,"can_archive":true},{"name":"native-writer","path":"/native/writer.md","harness":"copilot","scope":"global","can_archive":false}],
			"subagent_profiles":[{"role":"custom","id":"custom","scope":"global","name":"Custom","path":"/agents/custom.md","description":"Reviews changes","harnesses":["pi","codex"],"projects":["/repo/harbor"]},
				{"role":"custom","id":"custom","scope":"project","name":"Project copy","project_cwd":"/repo/harbor","path":"/repo/harbor/.deckhand/agents/custom.md","pi_native_wins":true}],"policies":[{"id":"retry","name":"exact_retry_blocker","enabled":true}],
			"harness_overlays":[{"id":"pin","harness":"pi","row_id":"pi","status":"pending","content":{"min_version":"1.0.0"}}]}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "reload: %v", h.diags[:]) do return
		for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"default_flags":{"pi":"--offline"},"last_result":{"seq":1,"command":"web_pair","ok":true,"data":{"code":"135-246","address":"localhost","expires_in":25}},
				"folders":[{"id":"main","path":"/notes","reveal":true},{"id":"jobs","path":"/other/jobs","custom":true,"reveal":true},{"id":"memory","path":"/notes/memory"}]}`))
			host_update(&h)
			host_activate(&h, p)
			tr := &h.profiles[p].tree
			testing.expect(t, waveb_find(tr, "esc") == 0 && tr.nodes[waveb_find(tr, "deckhand.settings")].events[.Toggle] != 0, "Settings uses the renderer close button")
			section :: proc(t: ^testing.T, h: ^Host, p: u8, id: string) {
				key := fmt.tprintf("section:%s", id)
				for step in 0 ..< 2 { // compact: subpage → section → list
					if waveb_find(&h.profiles[p].tree, key) != 0 do break
					waveb_fire(t, h, p, "back")
				}
				waveb_fire(t, h, p, key)
			}
			kind :: proc(t: ^testing.T, h: ^Host, p: u8, id: string) {
				if p == PROFILE_COMPACT do waveb_fire(t, h, p, "kind-menu")
				waveb_fire(t, h, p, fmt.tprintf("kind:%s", id))
			}
			section(t, &h, p, "machines")
			waveb_fire(t, &h, p, "head/connect", "press", "", `"action":"machine_connect"`, `"no":2`)
			waveb_fire(t, &h, p, "sub:web")
			code := waveb_find(tr, "pair-code")
			if platform == "macos" {
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[code].text), "135-246")
				waveb_fire(t, &h, p, "control:web_pair", "press", "", `"action":"web_pair"`)
			} else do testing.expect_value(t, code, 0)
			if p == PROFILE_DESKTOP {
				h.view_rev += 1
				assert(host_set_view(&h, "atlas", `{"safety":{"mods_paused":false},"mods":{"items":[{"id":"demo","name":"Demo","status":"pending_approval","needs_you":true,"waiting_approval":true,"version":"1","hash":"abc"}]}}`))
				host_update(&h)
				section(t, &h, p, "safety")
				waveb_fire(t, &h, p, "sub:mods")
				// Settings keeps the switches; each mod's buttons are on the Mods page (mods_page_test.odin)
				for key in ([]string{"approve", "reload", "disable", "revert"}) do testing.expectf(t, waveb_find(tr, key) == 0, "%s: no per-mod %s in Settings", platform, key)
				for key in ([]string{"reload_all", "pause_mods"}) {
					i := waveb_find(tr, key)
					testing.expectf(t, i != 0 && (.Disabled in tr.nodes[i].flags) == (platform == "web" && key == "reload_all"), "%s: %s permission", platform, key)
				}
				row, words := waveb_find(tr, "mods_page"), ""
				for n in tr.nodes do if row != 0 && uiir.str_get(tr, n.key) == "label" && tr.nodes[n.parent].parent == row do words = uiir.str_get(tr, n.text)
				testing.expectf(t, words == "1 mod · 1 needs you", "Settings counts the mods that need you: %q", words)
				if platform == "macos" do waveb_fire(t, &h, p, "reload_all", "press", "", `"action":"mod_reload"`)
				waveb_fire(t, &h, p, "open_mods_page", "press", "", `"action":"set_left_tab"`, `"tab":"mods"`)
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
			}
			section(t, &h, p, "harnesses")
			page :: proc(t: ^testing.T, h: ^Host, p: u8, id: string) {
				// a phone backs out to the list; beside the rail the list is always there
				if p == PROFILE_COMPACT && waveb_find(&h.profiles[p].tree, "overview") == 0 do waveb_fire(t, h, p, "header/back")
				waveb_fire(t, h, p, fmt.tprintf("sub:%s", id))
			}
			page(t, &h, p, "agy")
			// An account called Default isn't necessarily the selected account. Only the
			// invoked row opens, and cancelling a refused edit doesn't close Settings.
			testing.expect_value(t, waveb_find(tr, "input:account:agy:team"), 0)
			testing.expect_value(t, waveb_find(tr, "badge:agy:default"), 0)
			testing.expect(t, waveb_find(tr, "badge:agy:locked") != 0)
			waveb_fire(t, &h, p, "more:agy:team")
			waveb_fire(t, &h, p, "rename:agy:team")
			testing.expect_value(t, waveb_find(tr, "input:account:agy:locked"), 0)
			testing.expect(t, .No_Dismiss not_in tr.nodes[waveb_find(tr, "deckhand.settings")].flags, "prefill is not an edit")
			waveb_fire(t, &h, p, "input:account:agy:team", "change", `{"value":"Research"}`)
			testing.expect(t, .No_Dismiss in tr.nodes[waveb_find(tr, "deckhand.settings")].flags, "protect the edited name on either host")
			waveb_fire(t, &h, p, "save:agy:team", "press", "", `"action":"rename_antigravity_account"`, `"label":"Research"`)
			replies := platform == "web" ? "web_result" : "window"
			h.view_rev += 1
			assert(host_set_view(&h, replies, fmt.tprintf(`{{"default_flags":{{"pi":"--offline"}},"last_result":{{"seq":%d,"command":"rename_antigravity_account","ok":false,"error":"another account has that name"}}}}`, h.view_rev)))
			host_update(&h)
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "input:account:agy:team")].text), "Research")
			testing.expect(t, has(texts_in(tr, "field:input:account:agy:team", "error"), "another account has that name"))
			waveb_fire(t, &h, p, "deckhand.settings", "toggle")
			testing.expect(t, len(h.effects) == 0 && waveb_find(tr, "input:account:agy:team") == 0 && waveb_find(tr, "more:agy:team") != 0)
			for tc in ([][2]string{{"claude", "work"}, {"codex", "work"}, {"agy", "team"}}) {
				page(t, &h, p, tc[0])
				id := fmt.tprintf("%s:%s", tc[0], tc[1])
				pick, reveal := fmt.tprintf("pick:%s", tc[0]), fmt.tprintf("reveal:%s", id)
				if platform == "web" {
					waveb_fire(t, &h, p, fmt.tprintf("more:%s", id))
					for key in ([]string{"add-account", reveal, fmt.tprintf("default:%s", tc[0] == "claude" ? tc[1] : id)}) do testing.expectf(t, .Disabled in tr.nodes[waveb_find(tr, key)].flags, "%s is Mac-only", key)
				} else {
					waveb_fire(t, &h, p, "add-account")
					waveb_fire(t, &h, p, pick, "press", "", `"kind":"native"`, fmt.tprintf(`"action":"%s_account_add"`, tc[0]))
					waveb_fire(t, &h, p, fmt.tprintf("more:%s", id))
					waveb_fire(t, &h, p, reveal, "press", "", `"kind":"native"`, `"action":"account_reveal"`, fmt.tprintf(`"harness":%q`, tc[0]), fmt.tprintf(`"account":%q`, tc[1]))
					for e in h.effects do testing.expect(t, !strings.contains(e.json, `"path":`))
				}
			}
			if platform == "web" {
				testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "add-account")].flags, "the entire add menu is Mac-only")
				testing.expect(t, has(texts_in(tr, "here", "message"), "Add folders, reveal accounts or set defaults at your Mac · Studio"))
				testing.expect_value(t, waveb_find(tr, "input:agy_dir"), 0)
				waveb_fire(t, &h, p, "scan:agy", "press", "", `"action":"rescan"`)
				waveb_fire(t, &h, p, "more:agy:team")
				waveb_fire(t, &h, p, "rename:agy:team")
				waveb_fire(t, &h, p, "save:agy:team", "press", "", `"action":"rename_antigravity_account"`, `"account":"team"`)
				page(t, &h, p, "codex")
				waveb_fire(t, &h, p, "more:codex:work")
				waveb_fire(t, &h, p, "remove:codex:work")
				waveb_fire(t, &h, p, "confirm:codex:work", "press", "", `"action":"remove_claude_account"`, `"harness":"codex"`)
				page(t, &h, p, "pi")
				testing.expect_value(t, waveb_find(tr, "input:pi_default_flags"), 0)
				section(t, &h, p, "tools")
				kind(t, &h, p, "subagents")
				waveb_fire(t, &h, p, "tool:subagent:custom")
				testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "actions/edit")].flags)
				for key in ([]string{"new-profile", "native-files", "edit:custom", "archive:custom", "file", "shadow"}) do testing.expect_value(t, waveb_find(tr, key), 0)
				continue
			}
			page(t, &h, p, "pi")
			waveb_fire(t, &h, p, "edit:pi_default_flags")
			waveb_fire(t, &h, p, "input:pi_default_flags", "change", `{"value":"--verbose"}`)
			waveb_fire(t, &h, p, "save:pi_default_flags", "press", "", `"action":"set_harness_flags"`, `"harness":"pi"`, `"flags":"--verbose"`)
			// Restore the saved value before the other profile uses this same Settings instance.
			waveb_fire(t, &h, p, "input:pi_default_flags", "change", `{"value":"--offline"}`)
			page(t, &h, p, "claude")
			waveb_fire(t, &h, p, "scan:claude", "press", "", `"action":"rescan"`)
			page(t, &h, p, "agy")
			waveb_fire(t, &h, p, "scan:agy", "press", "", `"action":"rescan"`)
			waveb_fire(t, &h, p, "more:agy:default")
			testing.expect_value(t, waveb_find(tr, "remove:agy:default"), 0)
			waveb_fire(t, &h, p, "more:agy:locked")
			for key in ([]string{"scan:codex", "remove:agy:locked"}) do testing.expect_value(t, waveb_find(tr, key), 0)
			testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "default:agy:locked")].flags)
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "title/detail")].text), "Google account · 3 models")
			waveb_fire(t, &h, p, "add-account")
			waveb_fire(t, &h, p, "manual:agy")
			waveb_fire(t, &h, p, "input:agy_dir", "change", `{"value":"/profiles/lab"}`)
			waveb_fire(t, &h, p, "add:agy/add", "press", "", `"action":"add_antigravity_account"`, `"dir":"/profiles/lab"`)
			waveb_fire(t, &h, p, "more:agy:team")
			waveb_fire(t, &h, p, "default:agy:team", "press", "", `"action":"set_antigravity_account_default"`, `"account":"team"`)
			waveb_fire(t, &h, p, "more:agy:team")
			waveb_fire(t, &h, p, "rename:agy:team")
			waveb_fire(t, &h, p, "input:account:agy:team", "change", `{"value":"Research"}`)
			waveb_fire(t, &h, p, "save:agy:team", "press", "", `"action":"rename_antigravity_account"`, `"account":"team"`, `"label":"Research"`)
			waveb_fire(t, &h, p, "more:agy:team")
			waveb_fire(t, &h, p, "remove:agy:team")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "confirm:agy:team", "press", "", `"action":"remove_antigravity_account"`, `"account":"team"`)
			page(t, &h, p, "claude")
			waveb_fire(t, &h, p, "more:claude:work")
			waveb_fire(t, &h, p, "default:work", "press", "", `"action":"set_claude_account_default"`, `"account":"work"`)
			page(t, &h, p, "codex")
			waveb_fire(t, &h, p, "more:codex:shell")
			testing.expect_value(t, waveb_find(tr, "remove:codex:shell"), 0)
			waveb_fire(t, &h, p, "more:codex:work")
			waveb_fire(t, &h, p, "default:codex:work", "press", "", `"action":"set_claude_account_default"`, `"harness":"codex"`, `"account":"work"`)
			waveb_fire(t, &h, p, "more:codex:work")
			waveb_fire(t, &h, p, "rename:codex:work")
			waveb_fire(t, &h, p, "input:account:codex:work", "change", `{"value":"Team"}`)
			waveb_fire(t, &h, p, "save:codex:work", "press", "", `"action":"rename_claude_account"`, `"harness":"codex"`, `"account":"work"`, `"label":"Team"`)
			waveb_fire(t, &h, p, "more:codex:work")
			waveb_fire(t, &h, p, "remove:codex:work")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "confirm:codex:work", "press", "", `"action":"remove_claude_account"`, `"harness":"codex"`, `"account":"work"`)
			waveb_fire(t, &h, p, "sub:overlays")
			testing.expect_value(t, waveb_find(tr, "save:pin"), 0)
			waveb_fire(t, &h, p, "approve", "press", "", `"action":"harness_overlay_approve"`, `"overlay_id":"pin"`)
			waveb_fire(t, &h, p, "copy:pin")
			testing.expect_value(t, waveb_find(tr, "approve"), 0)
			waveb_fire(t, &h, p, "save:pin", "press", "", `"action":"harness_overlay_set"`, `"row_id":"pi"`, `"min_version":"1.0.0"`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", fmt.tprintf(`{{"last_result":{{"seq":%d,"command":"harness_overlay_set","ok":true,"data":{{"overlay_id":"new"}}}}}}`, h.view_rev)))
			host_update(&h)
			testing.expect_value(t, waveb_find(tr, "save:pin"), 0)
			testing.expect(t, waveb_find(tr, "approve") != 0, "saving the copy returns to the original review")
			section(t, &h, p, "appearance")
			waveb_fire(t, &h, p, "control:look/trigger")
			waveb_fire(t, &h, p, "look:study06", "press", "", `"action":"set_theme"`, `"name":"study06"`)
			section(t, &h, p, "safety")
			waveb_fire(t, &h, p, "permission_level:strict", "press", "", `"action":"set_permission_level"`, `"level":"strict"`)
			waveb_fire(t, &h, p, "sub:confirmations")
			waveb_fire(t, &h, p, "script:fs_write:trusted", "press", "", `"action":"set_confirm_policy"`, `"class":"fs_write"`, `"caller":"script"`, `"mode":"trusted"`)
			waveb_fire(t, &h, p, "shell:always", "press", "", `"action":"set_close_confirm"`, `"tab_kind":"shell"`, `"rule":"always"`)
			waveb_fire(t, &h, p, "back")
			section(t, &h, p, "atlas")
			waveb_fire(t, &h, p, "sub:learning")
			waveb_fire(t, &h, p, "input:agent_name", "change", `{"value":"Pilot"}`)
			waveb_fire(t, &h, p, "save:agent_name", "press", "", `"action":"set_agent_name"`, `"name":"Pilot"`)
			waveb_fire(t, &h, p, "choices:memory_fts_retention_days/trigger")
			waveb_fire(t, &h, p, "memory_fts_retention_days:90", "press", "", `"action":"set_memory_fts_retention"`, `"days":90`)
			section(t, &h, p, "jobs")
			waveb_fire(t, &h, p, "control:job_limits")
			waveb_fire(t, &h, p, "input:timeout", "change", `{"value":"-1"}`)
			testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "save-limits")].flags && waveb_find(tr, "timeout/error") != 0)
			waveb_fire(t, &h, p, "input:timeout", "change", `{"value":"45"}`)
			waveb_fire(t, &h, p, "input:day", "change", `{"value":"1.25"}`)
			waveb_fire(t, &h, p, "save-limits", "press", "", `"action":"set_job_limits"`, `"timeout":45`, `"day":1.25`)
			section(t, &h, p, "notifications")
			waveb_fire(t, &h, p, "bell:jobs", "toggle", "", `"action":"set_notifications"`, `"jobs":false`)
			waveb_fire(t, &h, p, "os:jobs/trigger")
			waveb_fire(t, &h, p, "os:jobs:never", "press", "", `"macos":{"jobs":"never"}`)
			waveb_fire(t, &h, p, "sound:jobs/trigger")
			waveb_fire(t, &h, p, "sound:jobs:pop", "press", "", `"sound":{"jobs":"pop"}`)
			section(t, &h, p, "machines")
			waveb_fire(t, &h, p, "add-machine")
			waveb_fire(t, &h, p, "input:target", "change", `{"value":"dev@build"}`)
			waveb_fire(t, &h, p, "control:machine_add", "press", "", `"action":"machine_add"`, `"target":"dev@build"`)
			section(t, &h, p, "tools")
			kind(t, &h, p, "skills")
			waveb_fire(t, &h, p, "tool:skill:check")
			waveb_fire(t, &h, p, "actions/edit", "press", "", `"action":"skill_list"`, `"edit_path":"/skills/check%2F/SKILL.md"`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"command":"skill_list","ok":false,"error":"read failed"}}`))
			host_update(&h)
			waveb_fire(t, &h, p, "retry", "press", "", `"action":"skill_list"`, `"edit_path":"/skills/check%2F/SKILL.md"`)
			waveb_fire(t, &h, p, "tool-cancel")
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "back-list")
			waveb_fire(t, &h, p, "head/bulk")
			waveb_fire(t, &h, p, "sync-assets")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "confirm-sync", "press", "", `"action":"skills_trust_all"`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"last_result":{"command":"skill_adopt","ok":true,"data":{"dry_run":true,"conflict":true}}}`))
			host_update(&h)
			testing.expect(t, .No_Dismiss in tr.nodes[waveb_find(tr, "deckhand.settings")].flags, "protect the adoption preview")
			waveb_fire(t, &h, p, "head/bulk")
			waveb_fire(t, &h, p, "tool:skill:check")
			waveb_fire(t, &h, p, "actions/more")
			waveb_fire(t, &h, p, "verify:check", "press", "", `"action":"skill_verify"`, `"name":"check"`, `"project_root":"/repo/harbor"`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"last_result":{"command":"skill_verify","ok":true,"data":{"name":"check","checks":[["./test"]],"checks_digest":"verified"}}}`))
			host_update(&h)
			testing.expect(t, .No_Dismiss not_in tr.nodes[waveb_find(tr, "deckhand.settings")].flags, "ordinary Settings can be dismissed again")
			waveb_fire(t, &h, p, "run-checks", "press", "", `"action":"skill_verify"`, `"confirm_digest":"verified"`, `"run_checks":true`)
			waveb_fire(t, &h, p, "actions/remove")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "actions/cancel")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "actions/remove")
			waveb_fire(t, &h, p, "confirm_remove", "press", "", `"action":"skill_remove"`, `"name":"check"`, `"expected_version":2`)
			section(t, &h, p, "inspector")
			// A width dragged with the splitter is no preset: the menu still shows it as it is.
			h.view_rev += 1
			assert(host_set_view(&h, "status", `{"focus_widget":"settings","active_tab":7,"host_name":"Studio","right_open":true,"right_width":333}`))
			host_update(&h)
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "trigger/value")].text), "333 pt")
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "layout/reset")].sem.label), "Reset Inspector layout")
			waveb_fire(t, &h, p, "layout/reset", "press", "", `"action":"set_layout"`, `"right_open":true`, `"right_width":284`)
			testing.expect_value(t, len(h.effects), 1)
			section(t, &h, p, "instructions")
			// An already-dirty buffer belongs to its original editor. Settings must
			// not discard it or leave on a failed save.
			waveb_fire(t, &h, p, "shared/edit")
			testing.expect_value(t, tr.nodes[waveb_find(tr, "shared-editor")].surface.view, 77)
			waveb_fire(t, &h, p, "bar/save", "press", "", `"action":"instructions_finish"`, `"doc_id":77`)
			testing.expect(t, .No_Dismiss in tr.nodes[waveb_find(tr, "deckhand.instructions")].flags, "protect instruction drafts")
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
			section(t, &h, p, "tools")
			kind(t, &h, p, "subagents")
			waveb_fire(t, &h, p, "tool:subagent:custom")
			check_sharing :: proc(t: ^testing.T, tr: ^uiir.Tree) {
				for detail in ([][2]string{{"sharing-harnesses", "codex"}, {"sharing-projects", "/repo/harbor"}}) {
					s := uiir.str_get(tr, tr.nodes[waveb_find(tr, detail[0])].text)
					testing.expectf(t, strings.contains(strings.to_lower(s, context.temp_allocator), detail[1]), "%s: %s", detail[0], s)
				}
			}
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "where")
			check_sharing(t, tr)
			for key in ([]string{"file", "sharing-projects"}) {
				testing.expectf(t, .Elide_Middle in tr.nodes[waveb_find(tr, key)].flags, "%s must elide inside Crew detail", key)
			}
			if p == PROFILE_COMPACT {
				waveb_fire(t, &h, p, "where-sheet", "toggle")
				waveb_fire(t, &h, p, "back-list")
			}
			waveb_fire(t, &h, p, "head/new")
			waveb_fire(t, &h, p, "new:subagents")
			waveb_fire(t, &h, p, "slug", "change", `{"value":"scribe"}`)
			for id in ([]string{"blank", "worker", "security-auditor", "test-writer", "blender-artist", "docs-writer", "migration-worker"}) {
				waveb_fire(t, &h, p, fmt.tprintf("template:%s", id))
				waveb_fire(t, &h, p, "create", "press", "", `"action":"subagent_profile_create"`, `"slug":"scribe"`, fmt.tprintf(`"template":"%s"`, id), `"scope":"global"`)
			}
			waveb_fire(t, &h, p, "target:project")
			waveb_fire(t, &h, p, "target:1")
			waveb_fire(t, &h, p, "create", "press", "", `"action":"subagent_profile_create"`, `"scope":"project"`, `"project_cwd":"/repo/harbor"`)
			waveb_fire(t, &h, p, "new-form", "toggle")
			waveb_fire(t, &h, p, "show")
			waveb_fire(t, &h, p, "filter:Found in harness files")
			waveb_fire(t, &h, p, "tool:native:crew:1")
			waveb_fire(t, &h, p, "adopt:1")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "adopt-slug", "change", `{"value":"writer-copy"}`)
			for archive in ([]bool{true, false}) {
				if !archive do waveb_fire(t, &h, p, "copy/archive", "toggle")
				waveb_fire(t, &h, p, "adopt", "press", "", `"action":"subagent_adopt"`, `"source_path":"/repo/harbor/.codex/agents/writer.toml"`, fmt.tprintf(`"archive_native":%v`, archive), `"scope":"project"`, `"project_cwd":"/repo/harbor"`, `"slug":"writer-copy"`)
			}
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "back-list")
			waveb_fire(t, &h, p, "tool:native:crew:2")
			waveb_fire(t, &h, p, "adopt:2")
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "adopt-slug")].text), "")
			testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "copy/archive")].flags)
			waveb_fire(t, &h, p, "adopt", "press", "", `"action":"subagent_adopt"`, `"source_path":"/native/writer.md"`, `"archive_native":false`, `"scope":"global"`)
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "back-list")
			waveb_fire(t, &h, p, "show")
			waveb_fire(t, &h, p, "filter:All")
			waveb_fire(t, &h, p, "tool:profile:project:custom")
			testing.expect(t, waveb_find(tr, "shadow") != 0)
			waveb_fire(t, &h, p, "actions/more")
			waveb_fire(t, &h, p, "clone")
			waveb_fire(t, &h, p, "clone-slug", "change", `{"value":"copy"}`)
			waveb_fire(t, &h, p, "target:global")
			waveb_fire(t, &h, p, "name/copy", "press", "", `"action":"subagent_profile_clone"`, `"source_role":"custom"`, `"source_scope":"project"`, `"source_project_cwd":"/repo/harbor"`, `"target_slug":"copy"`, `"scope":"global"`)
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "back-list")
			waveb_fire(t, &h, p, "tool:subagent:custom")
			waveb_fire(t, &h, p, "actions/edit", "press", "", `"action":"subagent_profiles_get"`, `"edit_path":"/agents/custom.md"`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"command":"subagent_profiles_get","ok":false,"error":"read failed"}}`))
			host_update(&h)
			waveb_fire(t, &h, p, "retry", "press", "", `"action":"subagent_profiles_get"`, `"edit_path":"/agents/custom.md"`)
			waveb_fire(t, &h, p, "tool-cancel")
			waveb_fire(t, &h, p, "actions/more")
			waveb_fire(t, &h, p, "archive:custom")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "confirm-archive", "press", "", `"action":"subagent_profile_archive"`, `"role":"custom"`, `"scope":"global"`, `"archived":true`)
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "back-list")
			kind(t, &h, p, "all")
			waveb_fire(t, &h, p, "tool:skill:check")
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "where")
			for key in ([]string{"list", "detail", "ws:1", "all-projects", "chosen-projects"}) do testing.expectf(t, waveb_find(tr, key) != 0, "tool library: %s", key)
			waveb_fire(t, &h, p, "ws:1")
			waveb_fire(t, &h, p, "save-projects", "press", "", `"action":"catalog_set_activations"`, `"changes":["1/skill:check=off"]`)
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "where-sheet", "toggle")
			waveb_fire(t, &h, p, "actions/edit", "press", "", `"action":"skill_list"`, `"edit_path":"/skills/check%2F/SKILL.md"`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"command":"skill_list","ok":false,"error":"read failed"}}`))
			host_update(&h)
			waveb_fire(t, &h, p, "retry", "press", "", `"action":"skill_list"`, `"edit_path":"/skills/check%2F/SKILL.md"`)
			h.view_rev += 1
			assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"command":"skill_list","ok":true,"data":{"edit":{"path":"/skills/check%2F/SKILL.md","name":"check","version":2,"hash":"snapshot","description":"Test skill","text":"First line"}}}}`))
			host_update(&h)
			if waveb_find(tr, "tool-source") != 0 {
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "tool-source")].text), "First line")
				waveb_fire(t, &h, p, "tool-description", "change", `{"value":"Improved"}`)
				waveb_fire(t, &h, p, "tool-source", "change", `{"value":"First line\nSecond line"}`)
				waveb_fire(t, &h, p, "tool-save", "press", "", `"action":"skill_write"`, `"name":"check"`, `"expected_path":"/skills/check%2F/SKILL.md"`, `"expected_version":2`, `"expected_hash":"snapshot"`, `"description":"Improved"`, `"body":"First line\nSecond line"`)
				h.view_rev += 1
				assert(host_set_view(&h, "window", `{"last_result":{"seq":3,"command":"skill_write","ok":false,"error":"changed on disk"}}`))
				host_update(&h)
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "tool-source")].text), "First line\nSecond line")
				waveb_fire(t, &h, p, "tool-cancel")
				waveb_fire(t, &h, p, "tool-discard")
				testing.expect_value(t, len(h.effects), 0)
				testing.expect_value(t, waveb_find(tr, "tool-source"), 0)
			} else do testing.expect(t, false, "Edit here must open a real in-Settings editor")
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "back-list")
			waveb_fire(t, &h, p, "tool:subagent:custom")
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "where")
			check_sharing(t, tr)
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "where-sheet", "toggle")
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
			if p == PROFILE_COMPACT do waveb_fire(t, &h, p, "back-list")
			testing.expect_value(t, waveb_find(tr, "tool:instruction:shared"), 0)
			waveb_fire(t, &h, p, "compare")
			testing.expect(t, waveb_find(tr, "ws:1") != 0, "a new project without saved overrides still has a tool inventory")
			waveb_fire(t, &h, p, "tool_search", "change", `{"value":"no match"}`)
			testing.expect_value(t, waveb_find(tr, "ws:1"), 0)
			waveb_fire(t, &h, p, "tool_search", "change", `{}`)
			testing.expect(t, waveb_find(tr, "ws:1") != 0, "no value clears the workspace filter")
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
		assert(host_set_view(&h, "workspaces", fmt.tprintf(`{{"open_folder":%v,"host":"Studio","items":[{{"id":1,"label":"Other"}},{{"id":2,"label":"Harbor"}}],"selected":1,"recent_folders":[{{"id":4,"label":"Sketch","path":"/host/Sketch"}},{{"id":5,"label":"Archive","path":"/host/Archive","missing":true}}]}}`, platform == "macos")))
		assert(host_set_view(&h, "status", `{"current_session":5,"active_tab":10,"session_project":2,"left_tab":"sessions"}`))
		assert(host_set_view(&h, "tabs", `{"project_sessions":3,"project_jobs":2,"project_tools":1}`))
		assert(host_set_view(&h, "settings", `{"last_harness":"claude","harnesses":[{"id":"claude","installed":true,"name":"Claude Code","projects":[{"project_id":2,"account":"Work","account_source":"project"}]}]}`))
		assert(host_set_view(&h, "tools", `{"project":{"id":2,"label":"Harbor"},"catalog":{"items":[{"id":"skill:a","name":"A","kind":"skills","here":{"on":true,"source":"workspace"}},
			{"id":"subagent:worker","name":"Worker","kind":"subagents"},{"id":"mcp:claude:git","kind":"mcp","name":"git"},{"id":"extension:e","kind":"extensions","name":"E"}]},
			"instructions":{"plans":[{"harness":"claude","mode":"append","layers":[]}],"project_files":[{"name":"AGENTS.md"},{"name":"CLAUDE.md"}]}}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		if p == PROFILE_DESKTOP {
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "address/project_name")].sem.label), "Harbor")
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[waveb_find(tr, "modes/mode:sessions")].sem.label), "Session  3")
			assert(host_set_view(&h, "status", `{"session_project":0}`))
			assert(host_set_view(&h, "tabs", `{"project_sessions":0,"project_jobs":0,"project_tools":0}`))
			host_update(&h)
			for tc in ([][2]string{{"sessions", "Session"}, {"jobs", "Jobs"}, {"tools", "Tools"}}) {
				row := waveb_find(tr, fmt.tprintf("modes/mode:%s", tc[0]))
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[row].sem.label), tc[1])
			}
			waveb_fire(t, &h, p, "mode:settings", "press", "", `"action":"set_left_tab"`, `"tab":"project_settings"`, `"keep_layout":true`)
		} else {
			testing.expect_value(t, uiir.uiir_check(tr), "")
			testing.expect(t, waveb_find(tr, "session_head") != 0 && waveb_find(tr, "modes/mode:settings") == 0, "compact active session renders session_head")
		}
		assert(host_set_view(&h, "status", `{"current_session":5,"session_project":2,"left_tab":"project_settings"}`))
		host_update(&h)
		for key in ([]string{"default_harness", "values/account", "values/flags", "project", "CLAUDE.md", "skills", "subagents", "mcp", "extensions", "environment"}) {
			testing.expectf(t, waveb_find(tr, key) != 0, "project setting: %s", key)
		}
		account :: proc(tr: ^uiir.Tree) -> string {
			return uiir.str_get(tr, tr.nodes[waveb_find(tr, "account/value")].text)
		}
		testing.expect_value(t, account(tr), "Work")
		assert(host_set_view(&h, "settings", `{"last_harness":"claude","harnesses":[{"id":"claude","installed":true,"name":"Claude Code","chosen":"Shell","projects":[{"project_id":2,"account":"Last used","account_source":"last_used"}]}]}`))
		host_update(&h)
		testing.expect_value(t, account(tr), "Last used")
		if platform == "web" {
			assert(host_set_view(&h, "settings", `{"last_harness":"claude","harnesses":[{"id":"claude","installed":true,"name":"Claude Code","projects":[{"project_id":2,"account":"","account_source":"project"}]}]}`))
			host_update(&h)
			testing.expect_value(t, account(tr), "Account hidden · set at your Mac")
		}
		waveb_fire(t, &h, p, "edit:agents_md", "press", "", `"widget":"settings_instructions"`)
		if platform == "web" {
			for key in ([]string{"edit:default_flags", "edit:default_account", "edit:environment"}) do testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, key)].flags, key)
		} else {
			waveb_fire(t, &h, p, "edit:default_flags", "press", "", `"widget":"settings:claude_default_flags"`)
		}
		waveb_fire(t, &h, p, "mode:tools", "press", "", `"tab":"tools"`)
		waveb_fire(t, &h, p, "mode:ide", "press", "", `"tab":"files"`)
		assert(host_set_view(&h, "status", `{"current_session":0,"session_project":1,"left_tab":"files"}`))
		host_update(&h)
		testing.expect_value(t, waveb_find(tr, "workspace_open"), 0) // A folder picker belongs in the Bridge and palette, not inside an IDE.
		// Recent folder, promotion and Missing actions now live in the sidebar
		// (sidebar_recent_folders). An open IDE has no second list or picker.
		testing.expect_value(t, waveb_find(tr, "checkout/recent_folders"), 0)
		testing.expect_value(t, waveb_find(tr, "recent_list"), 0)
		if platform == "web" {
			testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "folder_open")].flags)
			testing.expect(t, has(texts_in(tr, "folder_open", "secondary"), "Open at your Mac · Studio"))
			testing.expect_value(t, waveb_find(tr, "folder_more"), 0)
			assert(host_set_view(&h, "workspaces", `{"host":"Studio"}`))
			assert(host_set_view(&h, "status", `{"current_session":0,"workspace_at_mac":true,"left_tab":"files"}`))
			host_update(&h)
			testing.expect(t, strings.contains(uiir.str_get(tr, tr.nodes[waveb_find(tr, "workspace_at_mac")].text), "at your Mac · Studio"))
		} else {
			waveb_fire(t, &h, p, "folder_open", "press", "", `"action":"open_workspace"`, `"path":"/host/Sketch"`)
			waveb_fire(t, &h, p, "folder_more")
			waveb_fire(t, &h, p, "folder_menu/add_project", "press", "", `"action":"add_project"`, `"cwd":"/host/Sketch"`)
			assert(host_set_view(&h, "status", `{"current_session":0,"workspace":"Sketch","workspace_path":"/host/Sketch","left_tab":"files"}`))
			host_update(&h)
			waveb_fire(t, &h, p, "promote", "press", "", `"action":"add_project"`, `"cwd":"/host/Sketch"`)
		}
		// Check the existing picker entry point on both profiles instead.
		assert(host_set_view(&h, "status", `{"focus_widget":"picker","focus_target":"open_folder"}`))
		host_update(&h)
		if platform == "web" {
			testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "browse")].flags)
		} else do waveb_fire(t, &h, p, "browse", "press", "", `"action":"open_folder_browse"`)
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

@(test)
settings_overview :: proc(t: ^testing.T) {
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
		assert(host_set_view(&h, "status", `{"focus_widget":"settings","active_tab":7,"current_session":5,"host_name":"Studio","allowed":{"mod_check":true,"restart_without_mods":true}}`))
		assert(host_set_view(&h, "settings", `{"items":[{"id":"pi_default_flags","section":"agents","label":"Default flags…","command":"set_harness_flags"},{"id":"prompt_recall_enabled","label":"Only-when-relevant notes","kind":"switch","section":"atlas","command":"set_prompt_recall","value":true}],"safety":{"atlas_learns":false},"harnesses":[{"id":"pi","name":"pi","installed":true,"version":"2.1","instruction_mode":"append","flag_count":2,"global_tools":{"skills":3},"project_tools":{"skills":1}}]}`))
		assert(host_set_view(&h, "window", `{"default_flags":{"pi":"--model PRIVATE --thinking high"},"flag_defaults":{"pi":{"model":"PRIVATE","thinking":"high"}}}`))
		assert(host_set_view(&h, "tools", `{"project":{"id":1,"label":"Harbor"},"instructions":{"plans":[{"harness":"pi","mode":"append"}]}}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		p :: PROFILE_DESKTOP
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		waveb_fire(t, &h, p, "section:atlas")
		i := waveb_find(tr, "control:prompt_recall_enabled")
		testing.expect(t, i != 0 && .Disabled in tr.nodes[i].flags && waveb_find(tr, "recall-hint") != 0, "saved recall is dormant without Agent memory")
		waveb_fire(t, &h, p, "section:safety")
		waveb_fire(t, &h, p, "sub:mods")
		for key in ([]string{"mod-check", "restart-mods"}) {
			n := waveb_find(tr, key)
			testing.expectf(t, n != 0 && .Disabled not_in tr.nodes[n].flags, "%s: %s", platform, key)
		}
		waveb_fire(t, &h, p, "mod-check", "press", "", `"action":"mod_check"`)
		waveb_fire(t, &h, p, "restart-mods")
		testing.expect_value(t, len(h.effects), 0)
		waveb_fire(t, &h, p, "confirm-restart", "press", "", `"action":"restart_without_mods"`)
		h.view_rev += 1
		assert(host_set_view(&h, "status", `{"focus_widget":"settings","host_name":"Studio","allowed":{"mod_check":true,"restart_without_mods":false}}`))
		host_update(&h)
		testing.expect(t, .Disabled not_in tr.nodes[waveb_find(tr, "mod-check")].flags && .Disabled in tr.nodes[waveb_find(tr, "restart-mods")].flags)
		waveb_fire(t, &h, p, "section:harnesses")
		testing.expect_value(t, waveb_find(tr, "matrix"), 0)
		waveb_fire(t, &h, p, "sub:pi")
		edit := waveb_find(tr, "edit:pi_default_flags")
		testing.expect(t, edit != 0 && (.Disabled in tr.nodes[edit].flags) == (platform == "web"))
		testing.expect(t, has(texts_in(tr, "skills", "value"), "3 global · 1 in Harbor"))
		testing.expect(t, has(texts_in(tr, "default_model", "value"), "PRIVATE") == (platform == "macos"))
		mode := waveb_find(tr, "mode:pi/append")
		testing.expect(t, mode != 0 && .Selected in tr.nodes[mode].flags && (.Disabled in tr.nodes[mode].flags) == (platform == "web"))
		if platform == "macos" do waveb_fire(t, &h, p, "mode:pi/replace", "press", "", `"action":"instructions_set"`, `"target":"pi"`, `"mode":"replace"`)
		else do testing.expect(t, has(texts_in(tr, "here", "message"), "Change defaults at your Mac · Studio"))
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}

@(test)
settings_safety_permission_level :: proc(t: ^testing.T) {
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
		assert(host_set_view(&h, "status", `{"focus_widget":"settings","host_name":"Studio"}`))
		assert(host_set_view(&h, "settings", `{"items":[
			{"id":"permission_level","section":"sessions","card":"Safety","label":"Permission level","hint":"Strict, Balanced, or Free across Atlas, memory, skills, mods, and confirmations","kind":"button","command":"set_permission_level","this_mac_only":true,"value":"balanced"},
			{"id":"confirm_policy","section":"sessions","card":"Safety prompts","label":"Caller confirmation rules","kind":"button","command":"set_confirm_policy","this_mac_only":true}
		],
		"choices":{"safety":["strict","balanced","free"],"confirm_policy":["ask","trusted","auto"]},
		"safety":{"permission_level":"balanced","dial_mods":"balanced","dial_atlas_memory":"balanced","dial_atlas_skills":"balanced"},
		"confirm_policy":[
			{"caller":"control","class":"library_write","mode":"auto"},
			{"caller":"control","class":"settings_write","mode":"ask"},
			{"caller":"control","class":"delete","mode":"ask"},
			{"caller":"script","class":"fs_write","mode":"ask"}
		]}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
			host_activate(&h, p)
			tr := &h.profiles[p].tree
			if waveb_find(tr, "section:safety") == 0 do waveb_fire(t, &h, p, "back")
			waveb_fire(t, &h, p, "section:safety")
			testing.expect_value(t, uiir.uiir_check(tr), "")
			// Unified permission_level selector present; legacy 3-dial cards absent.
			testing.expect(t, waveb_find(tr, "setting:permission_level") != 0, "permission_level setting shown")
			for legacy in ([]string{"setting:dial_mods", "setting:dial_atlas_memory", "setting:dial_atlas_skills"}) {
				testing.expectf(t, waveb_find(tr, legacy) == 0, "legacy %s must not be rendered", legacy)
			}
			// Concise summary and Trust-Root note shown; clean state has no mixed-dial or custom-override warnings.
			summary_txt := strings.join(texts_in(tr, "setting:permission_level", "summary"), " ", context.temp_allocator)
			testing.expect(t, strings.has_prefix(summary_txt, "Default behavior:") && strings.contains(summary_txt, "auto-runs reversible library edits"), "Balanced default summary shown")
			testing.expect(t, has(texts_in(tr, "trust-root", "note"), "Even in Free mode, Deckhand never lets agents change permissions, add SSH machines/browsers/accounts, weaken sandbox flags, approve Lua mods, or self-update."), "Trust-Root note shown")
			testing.expect_value(t, waveb_find(tr, "mixed-dials"), 0)
			testing.expect_value(t, waveb_find(tr, "confirm-overrides-notice"), 0)
			// Segments reflect Balanced selection and web read-only state.
			for level in ([]string{"strict", "balanced", "free"}) {
				btn := waveb_find(tr, fmt.tprintf("permission_level:%s", level))
				testing.expectf(t, btn != 0 && (.Selected in tr.nodes[btn].flags) == (level == "balanced") && (.Disabled in tr.nodes[btn].flags) == (platform == "web"), "%s %d level %s", platform, p, level)
			}
			if platform == "web" {
				testing.expect(t, has(texts_in(tr, "setting:permission_level", "current"), "Current: Balanced"), "web names current permission level")
				testing.expect_value(t, waveb_find(tr, "toggle-confirm-overrides"), 0)
			} else {
				// Dispatches set_permission_level.
				waveb_fire(t, &h, p, "permission_level:free", "press", "", `"action":"set_permission_level"`, `"level":"free"`)
				// Fine-grained confirmation overrides start collapsed below Permission level.
				testing.expect(t, strings.contains(strings.join(texts_in(tr, "confirm-disclosure", "sync"), " ", context.temp_allocator), "Synced to Balanced"), "synced confirmation summary shown")
				testing.expect_value(t, waveb_find(tr, "control:library_write"), 0)
				// Expanding reveals library_write and synced confirmations, and dispatches set_confirm_policy.
				waveb_fire(t, &h, p, "toggle-confirm-overrides")
				testing.expect(t, has(texts_in(tr, "control:library_write", "label"), "Library writes"), "library_write labeled cleanly")
				auto_btn := waveb_find(tr, "control:library_write:auto")
				testing.expect(t, auto_btn != 0 && .Selected in tr.nodes[auto_btn].flags, "Balanced syncs control library_write to auto")
				waveb_fire(t, &h, p, "control:library_write:ask", "press", "", `"action":"set_confirm_policy"`, `"caller":"control"`, `"class":"library_write"`, `"mode":"ask"`)
				// Collapsing hides overrides again.
				waveb_fire(t, &h, p, "toggle-confirm-overrides")
				testing.expect_value(t, waveb_find(tr, "control:library_write"), 0)
			}

			// Free description honestly warns about permanent deletions and peer concurrency caps.
			h.view_rev += 1
			assert(host_set_view(&h, "settings", `{"items":[
				{"id":"permission_level","section":"sessions","card":"Safety","label":"Permission level","kind":"button","command":"set_permission_level","this_mac_only":true,"value":"free"}
			],"choices":{"safety":["strict","balanced","free"]},"safety":{"permission_level":"free","dial_mods":"free","dial_atlas_memory":"free","dial_atlas_skills":"free","dials_mixed":false,"confirm_overrides_custom":false}}`))
			host_update(&h)
			testing.expect_value(t, uiir.uiir_check(tr), "")
			free_summary := strings.join(texts_in(tr, "setting:permission_level", "summary"), " ", context.temp_allocator)
			for needle in ([]string{"Default behavior:", "skill_purge", "adoption_purge", "subagent_profile_purge", "service_delete", "cannot be undone", "16 per owner / 32 global"}) {
				testing.expectf(t, strings.contains(free_summary, needle), "%s Free summary contains %q", platform, needle)
			}
			testing.expect(t, !strings.contains(strings.to_lower(free_summary, context.temp_allocator), "uncapped peers"), "Free summary does not claim uncapped peers")

			// Mixed legacy dials + custom confirmation overrides (Strict + Control Delete=Auto):
			// disclose per-area overrides and custom overrides on BOTH macOS and web, and offer Mac-only normalize button.
			h.view_rev += 1
			if platform == "web" {
				assert(host_set_view(&h, "settings", `{"items":[
					{"id":"permission_level","section":"sessions","card":"Safety","label":"Permission level","kind":"button","command":"set_permission_level","this_mac_only":true,"value":"strict"}
				],"choices":{"safety":["strict","balanced","free"]},"safety":{"permission_level":"strict","dial_mods":"strict","dial_atlas_memory":"free","dial_atlas_skills":"free","dials_mixed":true,"confirm_overrides_custom":true,"confirm_overrides_count":1}}`))
			} else {
				assert(host_set_view(&h, "settings", `{"items":[
					{"id":"permission_level","section":"sessions","card":"Safety","label":"Permission level","kind":"button","command":"set_permission_level","this_mac_only":true,"value":"strict"}
				],"choices":{"safety":["strict","balanced","free"],"confirm_policy":["ask","trusted","auto"]},"safety":{"permission_level":"strict","dial_mods":"strict","dial_atlas_memory":"free","dial_atlas_skills":"free","dials_mixed":true,"confirm_overrides_custom":true,"confirm_overrides_count":1},
				"confirm_policy":[{"caller":"control","class":"delete","mode":"auto"}]}`))
			}
			host_update(&h)
			testing.expect_value(t, uiir.uiir_check(tr), "")
			testing.expect(t, has(texts_in(tr, "mixed-dials", "note"), "Legacy per-area overrides active (Mods: Strict, Memory: Free, Skills: Free)."), "mixed dials notice disclosed on both platforms")
			testing.expect(t, has(texts_in(tr, "confirm-overrides-notice", "note"), "Custom confirmation overrides are active — effective rules differ from the preset defaults."), "custom confirmation override notice shown on both platforms")
			if platform == "web" {
				testing.expect_value(t, waveb_find(tr, "normalize-dials"), 0)
			} else {
				norm := waveb_find(tr, "normalize-dials")
				testing.expect(t, norm != 0 && uiir.str_get(tr, tr.nodes[norm].sem.label) == "Apply Strict uniformly", "Mac-only normalize button shown")
				waveb_fire(t, &h, p, "normalize-dials", "press", "", `"action":"set_permission_level"`, `"level":"strict"`)
				testing.expect(t, strings.contains(strings.join(texts_in(tr, "confirm-disclosure", "sync"), " ", context.temp_allocator), "Custom confirmation overrides active"), "disclosure sync reflects custom override")
			}

			// Restore clean Balanced fixture before next profile iteration.
			h.view_rev += 1
			assert(host_set_view(&h, "settings", `{"items":[
				{"id":"permission_level","section":"sessions","card":"Safety","label":"Permission level","hint":"Strict, Balanced, or Free across Atlas, memory, skills, mods, and confirmations","kind":"button","command":"set_permission_level","this_mac_only":true,"value":"balanced"},
				{"id":"confirm_policy","section":"sessions","card":"Safety prompts","label":"Caller confirmation rules","kind":"button","command":"set_confirm_policy","this_mac_only":true}
			],
			"choices":{"safety":["strict","balanced","free"],"confirm_policy":["ask","trusted","auto"]},
			"safety":{"permission_level":"balanced","dial_mods":"balanced","dial_atlas_memory":"balanced","dial_atlas_skills":"balanced","dials_mixed":false,"confirm_overrides_custom":false,"confirm_overrides_count":0},
			"confirm_policy":[
				{"caller":"control","class":"library_write","mode":"auto"},
				{"caller":"control","class":"settings_write","mode":"ask"},
				{"caller":"control","class":"delete","mode":"ask"},
				{"caller":"script","class":"fs_write","mode":"ask"}
			]}`))
			host_update(&h)
			testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
		}
	}
}
