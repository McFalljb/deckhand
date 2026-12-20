package uilua

// The four Settings pages polished last (Install rules, Setup templates, Agent Access and a skill's
// More rows; POLISH-V2.md): every control still dispatches its command, a destructive one only
// after its confirmation, and each page renders a valid tree when empty, failing, pending and with
// many items, in both profiles. No assertion here depends on how a page looks.

import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

// One component placed under `key` (its placement), over these views.
@(private = "file")
pages_start :: proc(t: ^testing.T, h: ^Host, pkg: ^Package, component, key: string, views: [][2]string) -> bool {
	testing.expect_value(t, package_read_bundled(pkg, UI_DIR), "")
	root := fmt.tprintf(`return ui.component{{id = "deckhand.root", render = function() return ui.column{{key = "shell", grow = 1, ui.use(%q, {{key = %q}})}} end}}`, component, key)
	for &f in pkg.files do if f.path == "deckhand/root.lua" {
		delete(f.source, pkg.files.allocator)
		f.source = strings.clone(root, pkg.files.allocator)
	}
	package_seal(pkg)
	host_init(h)
	h.view_rev = 1
	for v in views do assert(host_set_view(h, v[0], v[1]), v[0])
	ok := host_reload(h, pkg)
	testing.expectf(t, ok && len(h.diags) == 0, "loads without diagnostics: %v", h.diags[:])
	return ok
}

// The same page in a paired browser (the host builds deck.view.client from its platform).
@(private = "file")
pages_web :: proc(t: ^testing.T, h: ^Host, pkg: ^Package) {
	delete(h.platform)
	h.platform = strings.clone("web")
	testing.expectf(t, host_reload(h, pkg), "reload on web: %v", h.diags[:])
}

@(private = "file")
pages_view :: proc(h: ^Host, selector, text: string) {
	h.view_rev += 1
	assert(host_set_view(h, selector, text), selector)
	host_update(h)
}

// The node with this key under a node keyed `ancestor` ("" for anywhere; 0: none).
@(private = "file")
pages_find :: proc(tr: ^uiir.Tree, ancestor, key: string) -> u32 {
	for i in 1 ..< len(tr.nodes) {
		if uiir.str_get(tr, tr.nodes[i].key) != key do continue
		if ancestor == "" do return u32(i)
		for p := tr.nodes[i].parent; p != 0; p = tr.nodes[p].parent {
			if uiir.str_get(tr, tr.nodes[p].key) == ancestor do return u32(i)
		}
	}
	return 0
}

// Press (or toggle) a node; returns the effects it produced, joined.
@(private = "file")
pages_press :: proc(t: ^testing.T, h: ^Host, ancestor, key: string, event := "press") -> string {
	tr := &h.profiles[PROFILE_DESKTOP].tree
	i := pages_find(tr, ancestor, key)
	if !testing.expectf(t, i != 0, "no %s/%s", ancestor, key) do return ""
	testing.expectf(t, .Disabled not_in tr.nodes[i].flags, "%s/%s is enabled", ancestor, key)
	host_effects_clear(h)
	ok, err := host_event(h, PROFILE_DESKTOP, tr.nodes[i].id, event, "")
	testing.expectf(t, ok, "%s/%s: %s", ancestor, key, err)
	host_update(h)
	testing.expect_value(t, uiir.uiir_check(tr), "")
	b := strings.builder_make(context.temp_allocator)
	for e in h.effects do strings.write_string(&b, e.json)
	return strings.to_string(b)
}

@(private = "file")
pages_has :: proc(s: string, parts: ..string) -> bool {
	for p in parts do if !strings.contains(s, p) do return false
	return true
}

// The narrowest a node can be laid out: its fixed or minimum width, at least its padding plus its
// children summed along a row that cannot wrap (the widest child otherwise). Floating layers
// (dialogs, menus, tooltips) are their own width. A geometry bound, not a look.
@(private = "file")
pages_min_w :: proc(tr: ^uiir.Tree, i: u32) -> f32 {
	n := &tr.nodes[i]
	if .Hidden in n.flags || n.kind == .Dialog || n.kind == .Menu || n.kind == .Tooltip do return 0
	w := n.layout.w
	if w.kind == .Fixed do return w.v
	row := n.layout.dir == .Row && .Wrap not_in n.flags
	inner, count: f32 = 0, 0
	for c := n.first_child; c != 0; c = tr.nodes[c].next_sibling {
		m := pages_min_w(tr, c)
		if m == 0 && tr.nodes[c].kind == .Text do continue
		inner = row ? inner + m : max(inner, m)
		count += 1
	}
	if row && count > 1 do inner += f32(n.layout.gap) * (count - 1)
	return max(w.min, inner + f32(n.layout.pad[1]) + f32(n.layout.pad[3]))
}

// On a phone the page fits the narrowest phone (320 pt): nothing forces it wider.
@(private = "file")
pages_fits_phone :: proc(t: ^testing.T, h: ^Host, what: string) {
	host_activate(h, PROFILE_COMPACT)
	tr := &h.profiles[PROFILE_COMPACT].tree
	if len(tr.nodes) > 1 do testing.expectf(t, pages_min_w(tr, 1) <= 320, "%s: the phone page is at least %v wide", what, pages_min_w(tr, 1))
	host_activate(h, PROFILE_DESKTOP)
}

// Both profiles render a valid tree, with no diagnostics.
@(private = "file")
pages_valid :: proc(t: ^testing.T, h: ^Host, what: string) {
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		host_activate(h, p)
		testing.expectf(t, uiir.uiir_check(&h.profiles[p].tree) == "" && len(h.diags) == 0, "%s, profile %d: %s %v", what, p, uiir.uiir_check(&h.profiles[p].tree), h.diags[:])
	}
	host_activate(h, PROFILE_DESKTOP)
	pages_fits_phone(t, h, what)
}

@(test)
settings_pages_install_rules :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	rules := `{"harness_overlays":[{"id":"pin","harness":"pi","row_id":"pi","scope":"user","status":"pending","content":{"min_version":"1.0.0","install_cmd":"brew install pi"}},` +
		`{"id":"cmd","harness":"codex","row_id":"codex","scope":"mod","status":"active","content":{"update_cmd":"npm i -g codex"}}]}`
	if !pages_start(t, &h, &pkg, "deckhand.settings_overlays", "overlays", {{"settings", rules}}) do return
	tr := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, pages_has(pages_press(t, &h, "overlay:pin", "approve"), `"action":"harness_overlay_approve"`, `"overlay_id":"pin"`), "approve")
	e := pages_press(t, &h, "overlay:pin", "reject")
	testing.expect(t, pages_has(e, `"action":"harness_overlay_approve"`, `"overlay_id":"pin"`, `"reject":true`), "reject")
	testing.expect(t, pages_has(pages_press(t, &h, "overlay:cmd", "remove"), `"action":"harness_overlay_remove"`, `"overlay_id":"cmd"`), "remove an active rule")
	testing.expect_value(t, pages_find(tr, "overlay:cmd", "approve"), 0)

	// Editing a copy: the submitted values stay on screen, its decision waits, the copy saves apart.
	testing.expect_value(t, pages_press(t, &h, "overlay:pin", "copy:pin"), "")
	testing.expect(t, pages_find(tr, "overlay:pin", "min_version") != 0, "the submitted version stays reviewable")
	testing.expect(t, pages_find(tr, "overlay:pin", "approve") == 0 && pages_find(tr, "overlay:pin", "reject") == 0, "no decision beside the copy")
	testing.expect(t, pages_find(tr, "proposal:pin", "approve") == 0, "the copy never approves")
	e = pages_press(t, &h, "proposal:pin", "save:pin")
	testing.expect(t, pages_has(e, `"action":"harness_overlay_set"`, `"min_version":"1.0.0"`, `"install_cmd":"brew install pi"`) && !strings.contains(e, "harness_overlay_approve"), e)
	pages_view(&h, "window", `{"last_result":{"seq":9,"command":"harness_overlay_set","ok":false,"error":"refused"}}`)
	testing.expect(t, pages_find(tr, "proposal:pin", "error") != 0, "a refused save stays in the copy with why")
	testing.expect_value(t, pages_press(t, &h, "proposal:pin", "cancel"), "")
	testing.expect(t, pages_find(tr, "overlay:pin", "approve") != 0 && pages_find(tr, "", "proposal:pin") == 0, "cancel returns to the review")

	// A new overlay: Save waits for a version or a command.
	testing.expect_value(t, pages_press(t, &h, "", "new"), "")
	save := pages_find(tr, "proposal:new", "save:new")
	testing.expect(t, save != 0 && .Disabled in tr.nodes[save].flags, "Save waits for a version or a command")
	pages_valid(t, &h, "editing")
	testing.expect_value(t, pages_press(t, &h, "proposal:new", "cancel"), "")

	// empty, many, and a browser (Mac-only decisions)
	pages_view(&h, "settings", `{"harness_overlays":[]}`)
	testing.expect(t, pages_find(tr, "", "empty") != 0 && pages_find(tr, "", "new") != 0, "empty says so and still offers New overlay")
	pages_valid(t, &h, "empty")
	many := strings.builder_make(context.temp_allocator)
	strings.write_string(&many, `{"harness_overlays":[`)
	for i in 0 ..< 24 do fmt.sbprintf(&many, `%s{{"id":"o%d","harness":"pi","row_id":"r%d","status":%q,"content":{{"min_version":"1.%d.0"}}}}`, i > 0 ? "," : "", i, i, i % 3 == 0 ? "pending" : "active", i)
	strings.write_string(&many, "]}")
	pages_view(&h, "settings", strings.to_string(many))
	for i in 0 ..< 24 do testing.expectf(t, pages_find(tr, fmt.tprintf("overlay:o%d", i), i % 3 == 0 ? "approve" : "remove") != 0, "o%d keeps its decision", i)
	pages_valid(t, &h, "many")
	pages_view(&h, "settings", rules)
	pages_web(t, &h, &pkg)
	testing.expect(t, pages_find(tr, "", "here") != 0 && pages_find(tr, "", "new") == 0, "a browser is told where to decide")
	approve := pages_find(tr, "overlay:pin", "approve")
	testing.expect(t, approve != 0 && .Disabled in tr.nodes[approve].flags, "and cannot approve")
	pages_valid(t, &h, "web")
}

@(test)
settings_pages_agent_access :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	grants := `{"access":{"error":"","propose_only":[],"grants":[` +
		`{"id":1,"harness":"claude","profile":"work","actions":["skill","theme"],"targets":[{"kind":"project","id":"1","label":"Harbor"}],"duration":"until_revoked","last_used_ts":0,"state":"suspended_breaker"},` +
		`{"id":2,"harness":"pi","profile":"default","actions":["theme"],"targets":[],"duration":"once","last_used_ts":0,"state":"expired"}],"groups":[]}}`
	if !pages_start(t, &h, &pkg, "deckhand.agent_access", "access", {{"agents", grants}, {"tools", `{"project":{"id":1,"label":"Harbor"}}`}}) do return
	tr := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, pages_find(tr, "grant:1", "breaker") != 0, "a suspended grant says why and what still works")
	testing.expect(t, pages_has(pages_press(t, &h, "grant:1", "resume"), `"action":"grant_resume"`, `"id":1`), "resume a suspended grant")
	testing.expect_value(t, pages_press(t, &h, "grant:1", "narrow"), "")
	testing.expect(t, pages_has(pages_press(t, &h, "grant:1", "drop:theme"), `"action":"grant_narrow"`, `"actions":["skill"]`), "narrow")
	for key in ([]string{"pause", "resume", "narrow"}) do testing.expectf(t, pages_find(tr, "grant:2", key) == 0, "an expired grant has no %s", key)
	testing.expect(t, pages_has(pages_press(t, &h, "grant:2", "revoke"), `"action":"grant_revoke"`, `"id":2`), "an expired grant can still be revoked")
	// A new grant needs at least one action; Cancel closes it with nothing sent.
	testing.expect_value(t, pages_press(t, &h, "", "new"), "")
	grant := pages_find(tr, "create", "grant")
	testing.expect(t, grant != 0 && .Disabled in tr.nodes[grant].flags, "nothing chosen, nothing granted")
	testing.expect_value(t, pages_press(t, &h, "create", "h:codex"), "")
	testing.expect_value(t, pages_press(t, &h, "create", "action:skill", "toggle"), "")
	testing.expect(t, pages_has(pages_press(t, &h, "create", "grant"), `"action":"grant_create"`, `"harness":"codex"`, `"actions":["skill"]`, `"targets":["project:1"]`), "create for the chosen harness")
	testing.expect_value(t, pages_press(t, &h, "create", "cancel"), "")
	testing.expect_value(t, pages_find(tr, "", "create"), 0)

	pages_view(&h, "agents", `{"access":{"error":"","grants":[],"groups":[]}}`)
	testing.expect(t, pages_find(tr, "", "empty") != 0 && pages_find(tr, "", "new") != 0, "empty, and New grant…")
	pages_valid(t, &h, "empty")
	pages_view(&h, "agents", `{"access":{"error":"the delegation store is unreadable","grants":[],"groups":[]}}`)
	testing.expect(t, pages_find(tr, "", "error") != 0 && pages_find(tr, "", "empty") == 0, "an error is not an empty list")
	pages_valid(t, &h, "error")
	many := strings.builder_make(context.temp_allocator)
	strings.write_string(&many, `{"access":{"grants":[`)
	states := [?]string{"active", "paused", "suspended_breaker", "expired"}
	for i in 1 ..= 20 do fmt.sbprintf(&many, `%s{{"id":%d,"harness":"codex","profile":"p%d","actions":["skill","prompt"],"targets":[{{"kind":"project","id":"1","label":"Harbor"}}],"duration":"session","state":%q}}`, i > 1 ? "," : "", i, i, states[i % 4])
	strings.write_string(&many, `],"groups":[{"id":5,"grant":3,"target":{"kind":"project","label":"Harbor"},"commits":2,"state":"open"}]}}`)
	pages_view(&h, "agents", strings.to_string(many))
	for i in 1 ..= 20 do testing.expectf(t, pages_find(tr, fmt.tprintf("grant:%d", i), "revoke") != 0, "grant %d: Revoke", i)
	testing.expect(t, pages_has(pages_press(t, &h, "group:5", "undo"), `"action":"grant_undo_group"`, `"group":5`), "undo a group")
	pages_valid(t, &h, "many")
}

@(test)
settings_pages_setup_templates :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	tools := `{"project":{"id":1,"label":"Harbor","harness":"pi"},"catalog":{"items":[]},"templates":{"error":"","items":[` +
		`{"id":"base","rev":3,"name":"Base","harness":"pi","selections":[{"id":"skill:review","mode":"on"}]},` +
		`{"id":"pinned","rev":2,"name":"Pinned","harness":"pi","selections":[]}],` +
		`"links":[{"project":1,"label":"Harbor","template":"pinned","mode":"pinned","pinned_rev":1,"applied_rev":1,"overrides":[],"preview":{"rev":1,"items":[]}},` +
		`{"project":2,"label":"Boat","template":"base","mode":"live","pinned_rev":0,"applied_rev":2,"overrides":[]}]}}`
	if !pages_start(t, &h, &pkg, "deckhand.templates", "templates", {{"tools", tools}, {"settings", `{"can_manage_tools":true}`}}) do return
	tr := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect(t, pages_has(pages_press(t, &h, "template:base", "live"), `"action":"setup_template_apply"`, `"template_id":"base"`, `"project_id":1`, `"mode":"live"`), "apply Live")
	testing.expect(t, pages_has(pages_press(t, &h, "template:base", "sync"), `"action":"setup_template_sync"`, `"template_id":"base"`), "sync another project's Live link")
	testing.expect(t, pages_has(pages_press(t, &h, "template:pinned", "unlink"), `"action":"setup_template_unlink"`, `"project_id":1`), "unlink a Pinned project")
	testing.expect(t, pages_find(tr, "template:pinned", "live") == 0 && pages_find(tr, "template:pinned", "sync") == 0, "a pinned link offers neither Apply nor Sync")
	testing.expect_value(t, pages_press(t, &h, "template:pinned", "edit"), "")
	testing.expect(t, pages_has(pages_press(t, &h, "editor", "save"), `"action":"setup_template_save"`, `"id":"pinned"`), "save an edit")
	testing.expect_value(t, pages_press(t, &h, "editor", "cancel"), "")

	pages_view(&h, "tools", `{"project":null,"catalog":{"items":[]},"templates":{"error":"","items":[{"id":"base","rev":1,"name":"Base","harness":"pi","selections":[]}],"links":[]}}`)
	testing.expect(t, pages_find(tr, "", "no_project") != 0 && pages_find(tr, "template:base", "live") == 0 && pages_find(tr, "template:base", "pinned") == 0, "no project: nothing to apply to")
	save_new := pages_find(tr, "", "new")
	testing.expect(t, save_new != 0 && .Disabled in tr.nodes[save_new].flags, "nor a project setup to save")
	pages_valid(t, &h, "no project")
	pages_view(&h, "tools", `{"project":{"id":1,"label":"Harbor"},"catalog":{"items":[]},"templates":{"error":"the store is locked","items":[],"links":[]}}`)
	testing.expect(t, pages_find(tr, "", "error") != 0 && pages_find(tr, "", "empty") != 0, "an error, and no setups")
	pages_valid(t, &h, "empty with an error")
}

// A skill's More rows (Tool library): each concern on its own row, removal and archiving confirmed.
// The placed component's root takes its placement key.
@(test)
settings_pages_skill_rows :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	skill :: proc(enabled: bool, status: string, source := "deckhand") -> string {
		return fmt.tprintf(`{{"can_manage_tools":true,"skills":[{{"id":"review","name":"review","source":%q,"path":"/native/review","version":3,"enabled":%v,"trusted":false,"status":%q}}]}}`, source, enabled, status)
	}
	if !pages_start(t, &h, &pkg, "deckhand.settings_skills", "skill:1:review", {{"settings", skill(true, "active")}}) do return
	tr := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, pages_press(t, &h, "skill:1:review", "enable"), "") // Archive… asks first
	testing.expect(t, pages_has(pages_press(t, &h, "skill:1:review", "enable"), `"action":"skill_write"`, `"op":"archive"`, `"expected_version":3`), "archive after confirming")
	testing.expect(t, pages_has(pages_press(t, &h, "skill:1:review", "trust"), `"action":"skill_trust_assets"`, `"name":"review"`), "trust changed files")
	testing.expect(t, pages_has(pages_press(t, &h, "skill:1:review", "verify:review"), `"action":"skill_verify"`, `"name":"review"`), "verify")
	testing.expect_value(t, pages_press(t, &h, "actions", "remove"), "")
	testing.expect_value(t, pages_press(t, &h, "actions", "cancel"), "")
	testing.expect_value(t, pages_press(t, &h, "actions", "remove"), "")
	testing.expect(t, pages_has(pages_press(t, &h, "actions", "confirm_remove"), `"action":"skill_remove"`, `"kind":"deckhand"`, `"name":"review"`), "remove after confirming")
	pages_view(&h, "settings", skill(false, "draft"))
	testing.expect(t, pages_has(pages_press(t, &h, "skill:1:review", "enable"), `"action":"skill_graduate"`, `"name":"review"`), "activate a draft")
	pages_view(&h, "settings", skill(false, "archived"))
	testing.expect(t, pages_has(pages_press(t, &h, "skill:1:review", "enable"), `"action":"skill_write"`, `"op":"unarchive"`), "restore")
	testing.expect_value(t, pages_press(t, &h, "actions", "remove"), "")
	testing.expect(t, pages_has(pages_press(t, &h, "actions", "remove"), `"action":"skill_purge"`, `"name":"review"`), "delete an archived skill after confirming")
	// found in harness files: copy into Deckhand, or remove the harness's own copy
	pages_view(&h, "settings", skill(false, "", "native"))
	testing.expect(t, pages_find(tr, "skill:1:review", "enable") == 0 && pages_find(tr, "skill:1:review", "verify:review") == 0, "a native skill is the harness's")
	testing.expect(t, pages_has(pages_press(t, &h, "skill:1:review", "adopt"), `"action":"skill_adopt"`, `"source_path":"/native/review"`), "copy into Deckhand")
	testing.expect_value(t, pages_press(t, &h, "actions", "remove"), "")
	testing.expect(t, pages_has(pages_press(t, &h, "actions", "confirm_remove"), `"action":"skill_remove"`, `"kind":"native"`, `"source_path":"/native/review"`), "remove the native copy")
	pages_valid(t, &h, "native skill")
	// a browser: nothing to manage, the copy stays visible and disabled
	pages_web(t, &h, &pkg)
	adopt := pages_find(tr, "skill:1:review", "adopt")
	testing.expect(t, adopt != 0 && .Disabled in tr.nodes[adopt].flags && pages_find(tr, "skill:1:review", "remove") == 0, "web: read-only")
	pages_valid(t, &h, "web")
}

// The library's bulk skill actions and the removed-skill backups: the first press only asks, the
// confirmation sends the command with what was previewed.
@(test)
settings_pages_skill_confirmations :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	views := [][2]string{{"settings", `{"can_manage_tools":true,"skills":[]}`},
		{"atlas", `{"log":{"adoptions":[{"id":"gone","kind":"skill_removed","name":"review"}]}}`}}
	if !pages_start(t, &h, &pkg, "deckhand.settings_skills", "skills", views) do return
	tr := &h.profiles[PROFILE_DESKTOP].tree
	testing.expect_value(t, pages_press(t, &h, "bulk", "sync-assets"), "")
	testing.expect(t, pages_has(pages_press(t, &h, "trust", "confirm-sync"), `"action":"skills_trust_all"`), "trust after confirming")
	testing.expect_value(t, pages_find(tr, "", "confirm-sync"), 0)
	e := pages_press(t, &h, "bulk", "skills-adopt")
	testing.expect(t, pages_has(e, `"action":"skills_adopt_all"`) && !strings.contains(e, "expected_digest"), "the first press only previews")
	pages_view(&h, "window", `{"last_result":{"seq":4,"command":"skills_adopt_all","ok":true,"data":{"dry_run":true,"digest":"d1","items":[{"slug":"review","can_archive":false}],"skipped":[]}}}`)
	testing.expect(t, .Disabled in tr.nodes[pages_find(tr, "preview-all", "archive-originals")].flags)
	testing.expect(t, pages_has(pages_press(t, &h, "preview-all", "confirm-adopt"), `"action":"skills_adopt_all"`, `"expected_digest":"d1"`, `"archive_source":false`, `"cleanup_symlinks":false`), "copy-only preview")
	testing.expect_value(t, pages_press(t, &h, "removed:gone", "delete-backup"), "")
	testing.expect(t, pages_has(pages_press(t, &h, "removed:gone", "confirm-delete"), `"action":"adoption_purge"`, `"id":"gone"`), "delete the backup after confirming")
	testing.expect(t, pages_has(pages_press(t, &h, "removed:gone", "restore"), `"action":"adoption_restore"`, `"id":"gone"`), "restore")
	pages_valid(t, &h, "bulk and backups")
}
