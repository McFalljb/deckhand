package uilua

import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

// The library checklist and both project surfaces must read the same decision,
// but each interaction must target the project named by that particular row.
@(test)
agent_setup_scopes :: proc(t: ^testing.T) {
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
		assert(host_set_view(&h, "tools", `{"project":{"id":7,"label":"Harbor","workspace":"/harbor"},"catalog":{"items":[
			{"id":"skill:test","name":"test","kind":"skills","assign":{"all":true,"on":1,"of":2,"projects":[{"ws":7,"label":"Harbor","set":"off","on":false,"why":""},{"ws":8,"label":"Workshop","set":"inherit","on":true,"why":""}]},"global":{"on":true,"source":"global"},"here":{"on":true,"source":"global","workspace":"inherit"}},
			{"id":"skill:locked","name":"locked","kind":"skills","locked":true,"global":{"on":true,"source":"lock"},"here":{"on":true,"source":"lock"}}]},
			"instructions":{"plans":[{"harness":"pi","mode":"inherit","apply":"reload","layers":[{"kind":"project","delivery":"native","name":"AGENTS.md","present":true},{"kind":"shared","delivery":"managed","name":"AGENTS.md","present":true},{"kind":"harness_addition","delivery":"excluded","name":"pi.md","present":false}]}]}}`))
		assert(host_set_view(&h, "settings", `{"can_manage_tools":true,"skills":[{"name":"test","id":"test","source":"deckhand","version":2,"path":"/private/test.md","trusted":true}]}`))
		assert(host_set_view(&h, "workspaces", `{"items":[{"id":7,"label":"Harbor","machine":0,"cwd":"/harbor"},{"id":8,"label":"Workshop","machine":0,"cwd":"/workshop"}]}`))
		assert(host_set_view(&h, "status", `{"session_project":7,"focus_widget":"settings_tools","host_name":"Studio"}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		web := platform == "web"
		if p == PROFILE_COMPACT {
			waveb_fire(t, &h, p, "tool:skill:test")
			waveb_fire(t, &h, p, "where")
		}
		if !testing.expect(t, waveb_find(tr, "ws:7") != 0, "library checklist") do continue
		for key in ([]string{"ws:7", "ws:8", "all-projects", "chosen-projects"}) {
			i := waveb_find(tr, key)
			testing.expectf(t, i != 0 && (.Disabled in tr.nodes[i].flags) == web, "%s: %s", platform, key)
		}
		for key, i in ([]string{"ws:7", "ws:8"}) {
			testing.expect(t, .Selected not_in tr.nodes[waveb_find(tr, key)].flags, "checked is not row selection")
			testing.expect(t, has(texts_in(tr, key, "label"), i == 0 ? "Harbor" : "Workshop"))
			testing.expect(t, has(texts_in(tr, key, "state"), i == 0 ? "Off for this project" : "On"))
			check := tr.nodes[waveb_find(tr, fmt.tprintf("%s/check", key))]
			testing.expect_value(t, uiir.str_get(tr, check.text), i == 0 ? "" : "✓")
		}
		if web {
			testing.expect(t, has(texts_in(tr, "", "here"), "At your Mac · Studio"))
			for key in ([]string{"head/new", "head/bulk", "actions/edit", "actions/more", "lock", "target-harness:pi"}) {
				i := waveb_find(tr, key)
				testing.expectf(t, i != 0 && .Disabled in tr.nodes[i].flags, "web: %s", key)
			}
			for n in tr.nodes do for i in n.events {
				if i == 0 do continue
				a := tr.actions[i]
				id := uiir.str_get(tr, a.id)
				switch id {
				case "catalog_set_activations", "catalog_set_policy", "set_pi_extension", "skill_set_scope", "subagent_profile_set", "mod_approve", "mod_disable", "ledger_undo", "instructions_set", "prompt_create":
					testing.expectf(t, .Disabled in n.flags, "no enabled web mutation: %s", id)
				}
			}
			for n in tr.nodes do testing.expect(t, !strings.contains(uiir.str_get(tr, n.text), "/private/"))
		} else {
			waveb_fire(t, &h, p, "ws:7")
			waveb_fire(t, &h, p, "ws:8")
			testing.expect_value(t, len(h.effects), 0)
			waveb_fire(t, &h, p, "save-projects", "press", "", `"action":"catalog_set_activations"`, `"7/skill:test=inherit"`, `"8/skill:test=off"`)
			testing.expect_value(t, len(h.effects), 1)
		}
		for tab in ([]string{"project_settings", "tools"}) {
			h.view_rev += 1
			assert(host_set_view(&h, "status", fmt.tprintf(`{{"session_project":7,"left_tab":%q,"host_name":"Studio"}}`, tab)))
			host_update(&h)
			i := waveb_find(tr, "switch:skill:test")
			testing.expectf(t, i != 0 && .Selected not_in tr.nodes[i].flags && (.Disabled in tr.nodes[i].flags) == web, "%s: %s", platform, tab)
			testing.expect(t, waveb_find(tr, "switch:skill:locked") == 0, "a protected item cannot be assigned")
			if web {
				waveb_fire(t, &h, p, "options:skill:test")
				for key in ([]string{"actions/inherit", "actions/edit", "add-library", "head/new"}) {
					j := waveb_find(tr, key)
					testing.expectf(t, j != 0 && .Disabled in tr.nodes[j].flags, "web project: %s", key)
				}
				waveb_fire(t, &h, p, "actions/trace")
				testing.expect(t, waveb_find(tr, "trace/here") != 0)
			} else {
				waveb_fire(t, &h, p, "switch:skill:test", "toggle", "", `"action":"catalog_set_activations"`, `"7/skill:test=inherit"`)
				waveb_fire(t, &h, p, "add-library")
				waveb_fire(t, &h, p, "add:skill:test")
				waveb_fire(t, &h, p, "turn-on", "press", "", `"changes":["7/skill:test=inherit"]`)
				waveb_fire(t, &h, p, "head/new")
				waveb_fire(t, &h, p, "new:skills")
				for key in ([]string{"name", "description", "body"}) do waveb_fire(t, &h, p, fmt.tprintf("field:%s/%s", key, key), "change", `{"value":"test"}`)
				waveb_fire(t, &h, p, "create", "press", "", `"action":"skill_write"`, `"op":"add"`, `"scope_projects":"/harbor"`)
				waveb_fire(t, &h, p, "new-form", "toggle")
			}
		}
		testing.expectf(t, len(h.diags) == 0 && uiir.uiir_check(tr) == "", "%v", h.diags[:])
	}
}

// A new project prompt must be edited by path, not by a matching basename.
@(test)
agent_setup_files :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	host_init(&h)
	h.view_rev = 1
	assert(host_set_view(&h, "status", `{"focus_widget":"settings_tools","session_project":7}`))
	assert(host_set_view(&h, "settings", `{"can_manage_tools":true,"mcp_servers":[{"harness":"claude","account":"Work","name":"git","origin":"/claude/settings.json"},{"harness":"claude","account":"Home","name":"git","origin":"/home/settings.json"},{"harness":"codex","account":"Studio","name":"git","origin":""}],"skills":[{"name":"lint","source":"deckhand","version":3,"path":"/skills/lint/SKILL.md"}]}`))
	assert(host_set_view(&h, "tools", `{"project":{"id":7,"label":"Harbor","workspace":"/harbor"},"caps":[{"harness":"agy","kind":"skills","note":"Shared profile from core"}],"catalog":{"items":[
		{"id":"prompt:pi:ship","kind":"prompts","name":"ship","origin":"/pi/ship.md","doc":10,"global":{"on":true}},
		{"id":"prompt:claude:ship","kind":"prompts","name":"ship","origin":"/commands/ship.md","doc":12,"dirty":true,"found_by_harness":true,"global":{"on":true}},
		{"id":"skill:lint","kind":"skills","name":"lint","global":{"on":true}},
		{"id":"mcp:claude:git","kind":"mcp","name":"git","origin":"/claude/settings.json","global":{"on":true}},
		{"id":"mod:layout","kind":"mods","name":"Layout","global":{"on":true}}]}}`))
	assert(host_set_view(&h, "atlas", `{"mods":{"items":[{"id":"layout","status":"disabled","hash":"verified","approved_hash":"verified"}]}}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	p :: PROFILE_DESKTOP
	tr := &h.profiles[p].tree
	waveb_fire(t, &h, p, "tool:skill:lint")
	testing.expect(t, has(texts_in(tr, "assignment", "capability"), "Shared profile from core"))
	waveb_fire(t, &h, p, "target-harness:pi", "press", "", `"action":"skill_set_scope"`, `"harnesses":"pi"`, `"expected_version":3`)
	waveb_fire(t, &h, p, "lock", "toggle", "", `"action":"skill_write"`, `"locked":true`)
	waveb_fire(t, &h, p, "tool:mod:layout")
	testing.expect_value(t, waveb_find(tr, "all-projects"), 0)
	waveb_fire(t, &h, p, "mod-toggle", "press", "", `"action":"mod_approve"`, `"hash":"verified"`)
	waveb_fire(t, &h, p, "edit-files", "press", "", `"widget":"edit_ui"`)
	waveb_fire(t, &h, p, "tool:account:mcp:1")
	testing.expect_value(t, waveb_find(tr, "all-projects"), 0)
	waveb_fire(t, &h, p, "actions/edit", "press", "", `"action":"open_file"`, `"path":"/claude/settings.json"`)
	waveb_fire(t, &h, p, "tool:account:mcp:2")
	waveb_fire(t, &h, p, "actions/edit", "press", "", `"action":"open_file"`, `"path":"/home/settings.json"`)
	waveb_fire(t, &h, p, "tool:account:mcp:3")
	testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "actions/edit")].flags && has(texts_in(tr, "detail", "unknown-file"), "Settings file not known for this account"))
	waveb_fire(t, &h, p, "head/new")
	waveb_fire(t, &h, p, "new:prompts")
	waveb_fire(t, &h, p, "target:project")
	waveb_fire(t, &h, p, "target:7")
	waveb_fire(t, &h, p, "harness/claude")
	waveb_fire(t, &h, p, "field:name/name", "change", `{"value":"test"}`)
	waveb_fire(t, &h, p, "create", "press", "", `"action":"prompt_create"`, `"scope":"project"`, `"project_id":7`, `"harness":"claude"`, `"name":"test"`)
	waveb_fire(t, &h, p, "new-form", "toggle")
	waveb_fire(t, &h, p, "tool:prompt:claude:ship")
	testing.expect_value(t, waveb_find(tr, "all-projects"), 0)
	testing.expect(t, has(texts_in(tr, "detail", "found"), "Found by Claude Code itself · can’t be turned off per project here"))
	waveb_fire(t, &h, p, "actions/edit", "press", "", `"action":"open_file"`, `"path":"/commands/ship.md"`, `"background":true`)
	testing.expect_value(t, tr.nodes[waveb_find(tr, "prompt-editor")].surface.view, 12)
	waveb_fire(t, &h, p, "prompt-save", "press", "", `"action":"instructions_finish"`, `"path":"/commands/ship.md"`, `"doc_id":12`)
	testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
}

// Comparison is bounded in both dimensions. A full page must never exceed the
// renderer budget, and filtering or paging must not change cell ownership.
@(test)
agent_setup_compare_budget :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	host_init(&h)
	h.view_rev = 1
	tools, projects := strings.builder_make(context.temp_allocator), strings.builder_make(context.temp_allocator)
	strings.write_string(&tools, `{"catalog":{"items":[`)
	strings.write_string(&projects, `{"items":[`)
	for i in 1 ..= 55 {
		if i > 1 {
			strings.write_byte(&tools, ',')
			strings.write_byte(&projects, ',')
		}
		fmt.sbprintf(&tools, `{{"id":"skill:%d","name":"Test %d","kind":"skills","global":{{"on":true}}}}`, i, i)
		fmt.sbprintf(&projects, `{{"id":%d,"label":"Project %d","machine":0}}`, i, i)
	}
	strings.write_string(&tools, `]}}`)
	strings.write_string(&projects, `]}`)
	assert(host_set_view(&h, "tools", strings.to_string(tools)))
	assert(host_set_view(&h, "workspaces", strings.to_string(projects)))
	assert(host_set_view(&h, "settings", `{"can_manage_tools":true}`))
	assert(host_set_view(&h, "status", `{"left_tab":"inventory"}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	p :: PROFILE_DESKTOP
	tr := &h.profiles[p].tree
	waveb_fire(t, &h, p, "differences", "toggle")
	if !testing.expectf(t, len(h.diags) == 0 && waveb_find(tr, "row:skill:40") != 0 && waveb_find(tr, "row:skill:41") == 0, "%v", h.diags[:]) do return
	waveb_fire(t, &h, p, "tools-last")
	waveb_fire(t, &h, p, "projects-last")
	waveb_fire(t, &h, p, "row:skill:55/ws:55")
	waveb_fire(t, &h, p, "ws:55")
	waveb_fire(t, &h, p, "save-projects", "press", "", `"changes":["55/skill:55=off"]`)
	testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
}

// An inspect-only harness can still receive tools. A shared profile notice
// belongs with that harness, never with a definition limited to another one.
@(test)
agent_setup_receivers :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	host_init(&h)
	h.view_rev = 1
	assert(host_set_view(&h, "status", `{"left_tab":"tools","session_project":7}`))
	assert(host_set_view(&h, "settings", `{"can_manage_tools":true,"subagent_native":[{"name":"Review","harness":"agy","path":"/profiles/review.md"}],"skills":[{"name":"limited","harnesses":["pi"]}]}`))
	assert(host_set_view(&h, "tools", `{"project":{"id":7,"label":"Harbor","harness":"agy"},"adapters":[{"id":"agy","name":"Antigravity"},{"id":"codex","name":"Codex"}],
		"caps":[{"harness":"agy","kind":"skills","ops":["inspect","restart"],"note":"agy uses one shared profile · the same in every project"},{"harness":"agy","kind":"subagents","ops":["inspect"]},{"harness":"codex","kind":"skills","ops":["inspect"]},{"harness":"codex","kind":"prompts","ops":["inspect"]}],
		"catalog":{"items":[{"id":"skill:test","name":"test","kind":"skills","global":{"on":true}},
		{"id":"skill:limited","name":"limited","kind":"skills","global":{"on":true}},
		{"id":"profile:project:qa","name":"qa","kind":"subagents","local":true,"global":{"on":true}},
		{"id":"prompt:codex:lint","name":"lint","kind":"prompts","global":{"on":true}}]}}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	p :: PROFILE_DESKTOP
	tr := &h.profiles[p].tree
	note :: "Antigravity uses one shared profile · the same in every project"
	testing.expect(t, has(texts_in(tr, "tools", "capability"), note))
	for key in ([]string{"harnesses/label", "row/runtime", "group/count"}) {
		i := waveb_find(tr, key)
		testing.expectf(t, i != 0, "%s", key)
	}
	waveb_fire(t, &h, p, "harness:agy")
	testing.expect(t, waveb_find(tr, "tool:skill:test") != 0 && waveb_find(tr, "tool:profile:project:qa") != 0)
	testing.expect(t, waveb_find(tr, "tool:skill:limited") == 0 && waveb_find(tr, "tool:prompt:codex:lint") == 0)
	testing.expect(t, has(texts_in(tr, "query", "show"), "Show · Antigravity"))
	waveb_fire(t, &h, p, "harness:codex")
	testing.expect(t, waveb_find(tr, "tool:skill:test") != 0 && waveb_find(tr, "tool:prompt:codex:lint") != 0)
	h.view_rev += 1
	assert(host_set_view(&h, "status", `{"focus_widget":"settings_tools"}`))
	host_update(&h)
	testing.expect(t, has(texts_in(tr, "assignment", "capability"), note))
	waveb_fire(t, &h, p, "tool:skill:limited")
	testing.expect_value(t, waveb_find(tr, "capability"), 0)
	waveb_fire(t, &h, p, "tool:profile:project:qa")
	testing.expect(t, .Disabled in tr.nodes[waveb_find(tr, "actions/more")].flags)
	waveb_fire(t, &h, p, "query/show")
	testing.expect(t, waveb_find(tr, "filter:Off by default") != 0 && waveb_find(tr, "filter:Disabled") == 0 && waveb_find(tr, "filter:Library") != 0)
	waveb_fire(t, &h, p, "filter:Found in harness files")
	testing.expect(t, has(texts_in(tr, "detail", "harness"), "Antigravity"))
	h.view_rev += 1
	assert(host_set_view(&h, "status", `{"focus_widget":"settings"}`))
	host_update(&h)
	waveb_fire(t, &h, p, "section:harnesses")
	waveb_fire(t, &h, p, "sub:agy")
	waveb_fire(t, &h, p, "library")
	testing.expect(t, has(texts_in(tr, "query", "show"), "Filter · Antigravity"))
	waveb_fire(t, &h, p, "tool_search", "change", `{"value":"no such tool"}`)
	waveb_fire(t, &h, p, "clear")
	testing.expect(t, has(texts_in(tr, "query", "show"), "Filter") && waveb_find(tr, "tool:prompt:codex:lint") != 0, "clear the preset, too")
	testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
}

// The same action may restore the library default or override a setup. A
// missing projection must not leave stale editable assignments in the tree.
@(test)
agent_setup_assignment_sources :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	host_init(&h)
	h.view_rev = 1
	assert(host_set_view(&h, "status", `{"left_tab":"inventory"}`))
	assert(host_set_view(&h, "settings", `{"can_manage_tools":true}`))
	assert(host_set_view(&h, "workspaces", `{"items":[{"id":1,"label":"One"},{"id":2,"label":"Two"},{"id":3,"label":"Three"}]}`))
	assert(host_set_view(&h, "tools", `{"catalog":{"items":[{"id":"skill:test","name":"test","kind":"skills","global":{"on":false},"assign":{"all":false,"on":3,"of":3,"projects":[
		{"ws":1,"label":"One","on":true},{"ws":2,"label":"Two","on":true},{"ws":3,"label":"Three","on":true}]}}]},
		"compare":{"workspaces":[{"project":1,"label":"One"},{"project":2,"label":"Two"},{"project":3,"label":"Three"},{"project":0,"label":"Other"},{"project":0,"label":"Dock"}],
		"rows":[{"id":"skill:test","cells":[{"source":"workspace"},{"source":"template"},{"source":"workspace"},{"source":"missing"},{"source":"missing"}]}]},
		"templates":{"links":[{"project":3,"overrides":[{"id":"skill:test","mode":"on"}]}]}}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	p :: PROFILE_DESKTOP
	tr := &h.profiles[p].tree
	for key in ([]string{"labels/ws:other:4", "labels/ws:other:5"}) {
		i := waveb_find(tr, key)
		testing.expectf(t, i != 0 && .Disabled in tr.nodes[i].flags, "%s cannot pin a missing project", key)
	}
	waveb_fire(t, &h, p, "row:skill:test/ws:other:4")
	testing.expect_value(t, waveb_find(tr, "unpin"), 0)
	for key in ([]string{"ws:1", "ws:2", "ws:3"}) do waveb_fire(t, &h, p, key)
	waveb_fire(t, &h, p, "save-projects", "press", "", `"changes":["1/skill:test=inherit","2/skill:test=off","3/skill:test=off"]`)
	waveb_fire(t, &h, p, "ws:1")
	h.view_rev += 1
	assert(host_set_view(&h, "tools", `{"catalog":{"items":[{"id":"skill:test","name":"test","kind":"skills","global":{"on":false},"assign":{"all":false,"on":3,"of":3}}]}}`))
	host_update(&h)
	testing.expect(t, waveb_find(tr, "ws:1") == 0 && waveb_find(tr, "save-projects") == 0, "no stale checklist or implicit write")
	waveb_fire(t, &h, p, "query/compare")
	testing.expect(t, waveb_find(tr, "labels/ws:1") == 0 && waveb_find(tr, "row:skill:test") == 0, "no made-up cells")
	testing.expectf(t, len(h.diags) == 0 && uiir.uiir_check(tr) == "", "%v", h.diags[:])
}

// View never offers Save. Copy uses a catalog id, binds only the new file,
// and leaves the existing user file alone on a competing create.
@(test)
agent_setup_bundled_prompt :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	for via_view in ([]bool{true, false}) do for existing in ([]bool{true, false}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		h.view_rev = 1
		assert(host_set_view(&h, "status", `{"focus_widget":"settings_tools"}`))
		assert(host_set_view(&h, "settings", `{"can_manage_tools":true}`))
		assert(host_set_view(&h, "tools", `{"catalog":{"items":[
			{"id":"prompt:pi:review","name":"review","kind":"prompts","owner":"deckhand","origin":"/pi/prompts/review.md","doc":10,"dirty":true,"global":{"on":true}},
			{"id":"prompt:pi:delegate","name":"delegate","kind":"prompts","origin":"/Deckhand-1.app/Contents/Resources/pi/prompts/delegate.md","global":{"on":true}},
			{"id":"prompt:pi:research","name":"research","kind":"prompts","bundled":true,"origin":"/pi/prompts/research.md","global":{"on":true}}]}}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		p :: PROFILE_DESKTOP
		tr := &h.profiles[p].tree
		for key in ([]string{"tool:prompt:pi:delegate", "tool:prompt:pi:research", "tool:prompt:pi:review"}) {
			waveb_fire(t, &h, p, key)
			testing.expect(t, waveb_find(tr, "actions/edit") == 0 && waveb_find(tr, "actions/view") != 0 && waveb_find(tr, "actions/copy-prompt") != 0)
		}
		testing.expect(t, has(texts_in(tr, "detail", "bundled"), "Bundled with Deckhand · read-only"))
		testing.expect(t, has(texts_in(tr, "detail", "replaces"), "Your copy replaces the bundled one"))
		waveb_fire(t, &h, p, "actions/view", "press", "", `"action":"open_file"`, `"path":"/pi/prompts/review.md"`, `"background":true`)
		testing.expect_value(t, tr.nodes[waveb_find(tr, "prompt-editor")].surface.view, 10)
		testing.expect_value(t, waveb_find(tr, "prompt-save"), 0)
		if !via_view do waveb_fire(t, &h, p, "tool-cancel")
		waveb_fire(t, &h, p, via_view ? "header/copy-prompt" : "actions/copy-prompt", "press", "", `"action":"prompt_create"`, `"from":"prompt:pi:review"`, `"name":"review"`, `"scope":"global"`, `"harness":"pi"`)
		h.view_rev += 1
		if existing {
			assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"command":"prompt_create","ok":false,"error":"You already have a copy","data":{"path":"/user/review.md"}}}`))
			host_update(&h)
			testing.expect_value(t, waveb_find(tr, "prompt-editor"), 0)
			waveb_fire(t, &h, p, "open-copy", "press", "", `"action":"open_file"`, `"path":"/user/review.md"`)
		} else {
			assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"command":"prompt_create","ok":true,"data":{"path":"/user/review.md","doc_id":17}}}`))
			host_update(&h)
			testing.expect_value(t, tr.nodes[waveb_find(tr, "prompt-editor")].surface.view, 17)
		}
		h.view_rev += 1
		assert(host_set_view(&h, "tools", `{"catalog":{"items":[{"id":"prompt:pi:review","name":"review","kind":"prompts","owner":"pi","origin":"/user/review.md","doc":17,"dirty":true,"global":{"on":true}}]}}`))
		host_update(&h)
		waveb_fire(t, &h, p, "prompt-save", "press", "", `"action":"instructions_finish"`, `"path":"/user/review.md"`, `"doc_id":17`)
		h.view_rev += 1
		assert(host_set_view(&h, "window", `{"last_result":{"seq":2,"command":"instructions_finish","ok":true,"data":{"doc_id":17}}}`))
		host_update(&h)
		testing.expect_value(t, tr.nodes[waveb_find(tr, "prompt-editor")].surface.view, 17)
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}

@(test)
agent_setup_managed_only_policy :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	tools_json :: `{"project":{"id":7,"label":"Harbor","harness":"claude","workspace":"/harbor"},
		"adapters":[
			{"id":"pi","name":"pi","isolation_support":"full","isolation_note":"Pi isolation note"},
			{"id":"claude","name":"Claude Code","isolation_support":"full","isolation_note":"Claude isolation note"}
		],
		"catalog":{"managed_only_default":false,"managed_only_here":"inherit","managed_only_effective":false,"items":[
			{"id":"skill:test","name":"test","kind":"skills","global":{"on":true},"here":{"on":true,"source":"global","workspace":"inherit"}}
		]}}`
	for platform in ([]string{"macos", "web"}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		delete(h.platform)
		h.platform = strings.clone(platform)
		h.view_rev = 1
		assert(host_set_view(&h, "tools", tools_json))
		assert(host_set_view(&h, "settings", `{"can_manage_tools":true}`))
		assert(host_set_view(&h, "workspaces", `{"items":[{"id":7,"label":"Harbor","machine":0,"cwd":"/harbor"}]}`))
		assert(host_set_view(&h, "status", `{"session_project":7,"focus_widget":"settings_tools","host_name":"Studio"}`))
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		p :: PROFILE_DESKTOP
		tr := &h.profiles[p].tree
		web := platform == "web"
		i := waveb_find(tr, "managed-only-default")
		testing.expectf(t, i != 0 && (.Disabled in tr.nodes[i].flags) == web, "%s: library toggle", platform)
		if !web {
			waveb_fire(t, &h, p, "managed-only-default", "toggle", "", `"action":"catalog_set_policy"`, `"project_id":0`, `"managed_only":"on"`)
		}
		// Expand per-harness isolation notes.
		waveb_fire(t, &h, p, "isolation-notes")
		testing.expect(t, has(texts_in(tr, "isolation-policy", "iso-note:pi"), "pi (full): Pi isolation note"))
		testing.expect(t, has(texts_in(tr, "isolation-policy", "iso-note:claude"), "Claude Code (full): Claude isolation note"))

		// Switch to Project Tools view -> Inherit / On / Off chips and focused harness note.
		h.view_rev += 1
		assert(host_set_view(&h, "status", `{"session_project":7,"left_tab":"tools","host_name":"Studio"}`))
		host_update(&h)
		for key in ([]string{"managed-only:inherit", "managed-only:on", "managed-only:off"}) {
			j := waveb_find(tr, key)
			testing.expectf(t, j != 0 && (.Disabled in tr.nodes[j].flags) == web, "%s: project %s", platform, key)
		}
		if !web {
			waveb_fire(t, &h, p, "managed-only:on", "press", "", `"action":"catalog_set_policy"`, `"project_id":7`, `"managed_only":"on"`)
			waveb_fire(t, &h, p, "managed-only:off", "press", "", `"action":"catalog_set_policy"`, `"project_id":7`, `"managed_only":"off"`)
			waveb_fire(t, &h, p, "managed-only:inherit", "press", "", `"action":"catalog_set_policy"`, `"project_id":7`, `"managed_only":"inherit"`)
		}
		testing.expectf(t, len(h.diags) == 0 && uiir.uiir_check(tr) == "", "%v", h.diags[:])
	}
}
