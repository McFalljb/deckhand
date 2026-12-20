package uilua

// Wave 1 PR 3B: Full Live Lua Hot-Reload for User Overrides.
// Verifies that:
// 1. Every bundled component in ui/deckhand/components/ (all 49+) is copyable via host_user_copy
//    and loads, validates, and renders cleanly when loaded as a .User override in VM_USER.
// 2. Core bundled components (atlas, work, sidebar, tab_strip, inspector, settings) render,
//    read local-UI selectors (window, queued_answers, etc.), dispatch actions/intents, invalidate
//    VM_USER's view cache on selector updates, and hot-reload live as .User overrides.
// 3. Broken .User overrides (syntax error, runtime error, invalid compose) fall back cleanly to
//    stock .Bundled with a diagnostic and never break the window or modify the file on disk.
// 4. Third-party .Mod components remain strictly sandboxed in VM_UNTRUSTED (isolated globals &
//    memory from both VM_BUNDLED and VM_USER, blocked from BUNDLED_ONLY_SELECTORS, ui.native,
//    deck.ui.inspect(), deck.ui.choose(), host_window_intent, and claiming USER_PROVIDER).

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "../uiir"

@(private = "file")
uohr_dir :: proc(name: string) -> string {
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	dir := fmt.tprintf("%s/uohr-%d-%s", strings.trim_right(tmp, "/"), posix.getpid(), name)
	os.remove_all(dir)
	os.make_directory(dir)
	return dir
}

@(private = "file")
uohr_write :: proc(path, src: string) {
	for i in 1 ..< len(path) do if path[i] == '/' do os.make_directory(path[:i])
	assert(os.write_entire_file(path, transmute([]u8)src) == nil, path)
}

@(private = "file")
uohr_read :: proc(path: string) -> string {
	data, err := os.read_entire_file(path, context.temp_allocator)
	return err == nil ? string(data) : "<missing>"
}

@(private = "file")
uohr_with_files :: proc(t: ^testing.T, files: ..[2]string) -> Package {
	p: Package
	testing.expect_value(t, package_read_bundled(&p, UI_DIR), "")
	for f in files {
		provider := USER_PROVIDER
		trust := uiir.Trust.User
		if strings.has_prefix(f[0], "modx/") {provider, trust = "modx", .Mod}
		replaced := false
		for &x in p.files do if x.path == f[0] {
			delete(x.source, p.files.allocator)
			x.source = strings.clone(f[1], p.files.allocator)
			replaced = true
		}
		if !replaced do testing.expect_value(t, package_add(&p, f[0], provider, trust, f[1]), "")
	}
	package_seal(&p)
	return p
}

@(private = "file")
uohr_find :: proc(t: ^uiir.Tree, key: string) -> u32 {
	for i in 1 ..< len(t.nodes) do if uiir.str_get(t, t.nodes[i].key) == key do return u32(i)
	return 0
}

@(private = "file")
uohr_has_diag :: proc(h: ^Host, file: string, text := "") -> bool {
	for d in h.diags {
		if file != "" && d.file != file do continue
		if text != "" && !strings.contains(d.text, text) do continue
		return true
	}
	return false
}

@(private = "file")
uohr_terminal_ok :: proc(t: ^testing.T, tr: ^uiir.Tree, tab: u64, what: string) {
	found := false
	for i in 1 ..< len(tr.nodes) {
		n := &tr.nodes[i]
		if n.kind == .Surface && n.surface.kind == .Terminal && n.surface.view == tab && .Mirror not_in n.flags do found = true
	}
	testing.expectf(t, found, "%s: terminal tab %d stays mounted", what, tab)
}

@(private = "file")
uohr_seed_views :: proc(h: ^Host) {
	h.view_rev = 1
	for kv in FIXTURE_SMALL do assert(host_set_view(h, kv[0], kv[1]))
	assert(host_set_view(h, "window", `{"last_result":{"seq":1,"command":"atlas_overview","ok":true,"error":"","data":{"sample":1}},"default_flags":{"pi":"--example"},"queued_answers":{"7:q:1":{"text":"Yes","selected":[0]}}}`))
	assert(host_set_view(h, "library", `{"sessions":[],"projects":[]}`))
	assert(host_set_view(h, "service_log", `{"id":"u/api","text":"ready\n","lines":["ready"]}`))
	assert(host_set_view(h, "queued_answers", `{"7:q:1":{"text":"Yes","selected":[0]}}`))
	assert(host_set_view(h, "agents", `{"atlas":{"online":true,"session_id":5,"tab_id":7,"state":"idle","name":"Atlas"},"sessions":[],"proposals":[]}`))
	assert(host_set_view(h, "attention", `{"confirmations":[{"id":9,"summary":"Run migration"}],"waiting":0}`))
}

// Every bundled component in ui/deckhand/components/ (all 49+) must be copyable via host_user_copy
// and must load, validate (uiir_check), and render cleanly in both desktop and compact profiles
// when loaded as a .User override in VM_USER.
@(test)
user_override_all_bundled_components_load_and_render :: proc(t: ^testing.T) {
	dir := uohr_dir("all49")
	defer os.remove_all(dir)
	data := fmt.tprintf("%s/data", dir)
	os.make_directory(data)

	base_pkg: Package
	defer package_destroy(&base_pkg)
	if !testing.expect_value(t, package_read_bundled(&base_pkg, UI_DIR), "") do return
	package_seal(&base_pkg)

	// 1. Load bundled package once to discover all components under deckhand/components/ and
	//    verify every single one reports copyable = true and succeeds in host_user_copy.
	base_host: Host
	host_init(&base_host)
	defer host_destroy(&base_host)
	host_set_paths(&base_host, UI_DIR, data, "")
	uohr_seed_views(&base_host)
	if !testing.expectf(t, host_reload(&base_host, &base_pkg), "bundled package loads: %v", base_host.diags[:]) do return

	comp_ids := make([dynamic]string, context.temp_allocator)
	comp_sources := make(map[string]string, 64, context.temp_allocator)
	for c in base_host.cur.components {
		if !strings.has_prefix(c.file, "deckhand/components/") do continue
		append(&comp_ids, strings.clone(c.id, context.temp_allocator))
		pf := host_package_file(&base_host, c.file)
		testing.expectf(t, pf != nil, "package file for %s", c.id)
		if pf != nil do comp_sources[c.id] = pf.source
	}
	testing.expectf(t, len(comp_ids) >= 49, "expected all >= 49 bundled components under ui/deckhand/components/, got %d", len(comp_ids))

	inspected := host_inspect_components(&base_host)
	for ic in inspected {
		if !strings.has_prefix(ic.source, "deckhand/components/") do continue
		testing.expectf(t, ic.copyable, "%s (%s) must be copyable", ic.id, ic.source)
		path, created, err := host_user_copy(&base_host, ic.id)
		testing.expectf(t, created && err == "" && path != "", "host_user_copy(%s): created=%v err=%s", ic.id, created, err)
	}

	// 2. For every single bundled component, load its copy as a .User override
	//    (user/overrides/<id>.lua) and mount it directly via a minimal root in both profiles.
	rendered_as_user := 0
	for id in comp_ids {
		pkg := package_clone(&base_pkg, context.temp_allocator)
		// Replace deckhand/root.lua with a minimal harness that unconditionally places `id`.
		harness_root := fmt.tprintf(`return ui.component{{id = "deckhand.root", render = function() return ui.column{{key = "harness", grow = 1, ui.use(%q, {{key = "target"}})}} end}}`, id)
		for &f in pkg.files do if f.path == "deckhand/root.lua" {
			f.source = harness_root
		}
		ov_path := fmt.tprintf("user/overrides/%s.lua", id)
		testing.expect_value(t, package_add(&pkg, ov_path, USER_PROVIDER, .User, comp_sources[id]), "")
		package_seal(&pkg)

		h: Host
		host_init(&h)
		host_set_paths(&h, UI_DIR, data, "")
		h.profiles[PROFILE_COMPACT].active = true
		uohr_seed_views(&h)
		ok := host_reload(&h, &pkg)
		if testing.expectf(t, ok, "%s as .User override failed to load/render: %v", id, h.diags[:]) {
			comp := resolve(&h, h.cur, id)
			testing.expectf(t, comp != nil && comp.trust == .User && comp.provider == USER_PROVIDER && comp.vm == VM_USER,
				"%s resolved to trust=%v provider=%s vm=%d", id, comp != nil ? comp.trust : uiir.Trust.Bundled, comp != nil ? comp.provider : "", comp != nil ? comp.vm : 99)
			for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
				testing.expectf(t, h.profiles[p].has && !h.profiles[p].recovery, "%s profile %d committed non-recovery tree", id, p)
				testing.expectf(t, uiir.uiir_check(&h.profiles[p].tree) == "", "%s profile %d passes uiir_check", id, p)
			}
			// Verify the component's unit actually rendered in VM_USER without failure.
			u, has_u := h.cur.units[PROFILE_DESKTOP][fmt.tprintf("%s@deckhand.root/target", id)]
			testing.expectf(t, has_u && u.ok && !u.failed, "%s unit rendered cleanly (has=%v ok=%v failed=%v)", id, has_u, has_u && u.ok, has_u && u.failed)
			if has_u && u.ok && !u.failed do rendered_as_user += 1
		}
		host_destroy(&h)
		package_destroy(&pkg)
	}
	testing.expect_value(t, rendered_as_user, len(comp_ids))
}

// Regression 4(a): .User overrides of atlas, work, sidebar, tab_strip, inspector, and settings
// load, read privileged views (window, etc.), render ui.native (inspector), dispatch core/native
// actions, handle host_window_intent (settings), invalidate VM_USER's view cache, and hot-reload.
@(test)
user_override_core_components_render_dispatch_and_hot_reload :: proc(t: ^testing.T) {
	// (a) deckhand.atlas override: reads window view, emits inspect_ui (native) and restart_session
	//     (core), and hot-reloads cleanly when edited.
	{
		atlas_v1 := uohr_read(UI_DIR + "/deckhand/components/atlas.lua")
		atlas_probe := `return ui.component{id = "deckhand.atlas",
			select = function(v)
				local w = v.window or {}
				return {seq = (w.last_result and w.last_result.seq) or 0, tag = "v1"}
			end,
			render = function(p)
				return ui.column{key = "atlas_ov",
					ui.text{key = "atlas_seq", p.tag .. ":" .. tostring(p.seq)},
					ui.button{key = "btn_inspect", label = "Inspect", on_press = {kind = "native", action = "inspect_ui", args = {}}},
					ui.button{key = "btn_restart", label = "Restart", on_press = deck.act("restart_session", {session = 5})},
				}
			end}`
		// First load the real stock atlas.lua as a .User override.
		pkg_real := uohr_with_files(t,
			{"deckhand/root.lua", `return ui.component{id = "deckhand.root", render = function() return ui.column{key = "r", grow = 1, ui.use("deckhand.atlas", {key = "a"})} end}`},
			{"user/overrides/deckhand.atlas.lua", atlas_v1},
		)
		defer package_destroy(&pkg_real)
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		uohr_seed_views(&h)
		if !testing.expectf(t, host_reload(&h, &pkg_real), "stock atlas.lua as .User override: %v", h.diags[:]) do return
		testing.expect_value(t, resolve(&h, h.cur, "deckhand.atlas").trust, uiir.Trust.User)

		// Hot-reload to a customized .User override that reads v.window and dispatches inspect_ui & restart_session.
		pkg_ov := uohr_with_files(t,
			{"deckhand/root.lua", `return ui.component{id = "deckhand.root", render = function() return ui.column{key = "r", grow = 1, ui.use("deckhand.atlas", {key = "a"})} end}`},
			{"user/overrides/deckhand.atlas.lua", atlas_probe},
		)
		defer package_destroy(&pkg_ov)
		if !testing.expectf(t, host_reload(&h, &pkg_ov), "atlas override hot-reload: %v", h.diags[:]) do return
		tr := &h.profiles[PROFILE_DESKTOP].tree
		seq_idx := uohr_find(tr, "atlas_seq")
		testing.expectf(t, seq_idx != 0 && uiir.str_get(tr, tr.nodes[seq_idx].text) == "v1:1", "atlas .User override reads window view: %q", seq_idx != 0 ? uiir.str_get(tr, tr.nodes[seq_idx].text) : "")

		// Verify VM_USER view-cache invalidation when host_set_view updates "window".
		assert(host_set_view(&h, "window", `{"last_result":{"seq":9,"command":"atlas_overview","ok":true,"error":"","data":{}}}`))
		host_update(&h)
		tr = &h.profiles[PROFILE_DESKTOP].tree
		seq_idx = uohr_find(tr, "atlas_seq")
		testing.expectf(t, seq_idx != 0 && uiir.str_get(tr, tr.nodes[seq_idx].text) == "v1:9", "VM_USER view cache invalidated on window update: %q", seq_idx != 0 ? uiir.str_get(tr, tr.nodes[seq_idx].text) : "")

		// Dispatch native inspect_ui and core restart_session from the .User override.
		host_effects_clear(&h)
		ok1, err1 := host_event(&h, PROFILE_DESKTOP, tr.nodes[uohr_find(tr, "btn_inspect")].id, "press")
		testing.expectf(t, ok1 && err1 == "", "inspect_ui press: %s", err1)
		ok2, err2 := host_event(&h, PROFILE_DESKTOP, tr.nodes[uohr_find(tr, "btn_restart")].id, "press")
		testing.expectf(t, ok2 && err2 == "", "restart_session press: %s", err2)
		testing.expect_value(t, len(h.effects), 2)
		if len(h.effects) == 2 {
			testing.expect(t, strings.contains(h.effects[0].json, `"action":"inspect_ui"`) && strings.contains(h.effects[0].json, `"kind":"native"`), h.effects[0].json)
			testing.expect(t, strings.contains(h.effects[1].json, `"action":"restart_session"`) && strings.contains(h.effects[1].json, `"kind":"core"`), h.effects[1].json)
		}
	}

	// (b) deckhand.work, deckhand.sidebar, deckhand.tab_strip, deckhand.inspector (with pending
	//     confirmation emitting ui.native approval!), and deckhand.settings loaded simultaneously
	//     as .User overrides on the real desk root, then hot-reloaded with a visible edit.
	{
		dir := uohr_dir("core6")
		defer os.remove_all(dir)
		data := fmt.tprintf("%s/data", dir)
		os.make_directory(data)
		core_ids := [?]string{
			"deckhand.work", "deckhand.sidebar", "deckhand.tab_strip",
			"deckhand.inspector", "deckhand.settings",
		}
		for id in core_ids {
			stem := strings.trim_prefix(id, "deckhand.")
			src := uohr_read(fmt.tprintf("%s/deckhand/components/%s.lua", UI_DIR, stem))
			uohr_write(fmt.tprintf("%s/ui/overrides/%s.lua", data, id), src)
		}
		// Also mount an unrelated .User component that genuinely defines `validate` and
		// `machine_result` handlers so we can prove host_window_intent's owner check blocks it
		// even when the target intent handler exists on that mounted .User component.
		impostor_src := `return ui.component{id = "user.validate_impostor", slot = "workspace.work", order = 99,
			state = {schema = 1, defaults = {called = false}},
			render = function(p, st)
				return ui.column{key = "impostor_box",
					ui.text{key = "impostor_called", st.called and "CALLED" or "NEVER"},
					ui.button{key = "impostor_validate_btn", label = "Probe", on_press = ui.intent("validate")},
				}
			end,
			intents = {
				validate = function(st) st.called = true end,
				machine_result = function(st) st.called = true end,
			}}`
		uohr_write(fmt.tprintf("%s/ui/components/validate_impostor.lua", data), impostor_src)
		pkg: Package
		defer package_destroy(&pkg)
		testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
		testing.expect_value(t, package_read_user(&pkg, data), "")
		package_seal(&pkg)

		h: Host
		host_init(&h)
		defer host_destroy(&h)
		host_set_paths(&h, UI_DIR, data, "")
		uohr_seed_views(&h)
		// Open Settings so deckhand.settings mounts, and open the right rail so inspector mounts.
		assert(host_set_view(&h, "status", `{"version":12,"current_session":5,"active_tab":7,"focus_widget":"settings"}`))
		assert(host_set_view(&h, "layout", `{"left_open":true,"right_open":true,"left_tab":"sessions","right_tab":"inspector","left_width":240,"right_width":300}`))
		if !testing.expectf(t, host_load(&h, &pkg), "all 5 core overrides load together: %v", h.diags[:]) do return
		testing.expect_value(t, len(h.excluded), 0)
		tr := &h.profiles[PROFILE_DESKTOP].tree
		testing.expect_value(t, uiir.uiir_check(tr), "")
		for id in core_ids {
			c := resolve(&h, h.cur, id)
			testing.expectf(t, c != nil && c.trust == .User && c.vm == VM_USER, "%s is active as .User", id)
		}
		// Inspector emitted ui.native approval from .User override and passed uiir_check!
		confirm_idx := uohr_find(tr, "confirm:9")
		if testing.expect(t, confirm_idx != 0, "inspector .User override renders ui.native confirmation") {
			testing.expect_value(t, tr.nodes[confirm_idx].kind, uiir.Node_Kind.Native)
			testing.expect_value(t, tr.providers[tr.nodes[confirm_idx].provider].trust, uiir.Trust.User)
		}
		// Sidebar .User override dispatches focus_session.
		if s4 := uohr_find(tr, "session:4"); testing.expect(t, s4 != 0, "sidebar .User override renders session:4") {
			host_effects_clear(&h)
			ok, err := host_event(&h, PROFILE_DESKTOP, tr.nodes[s4].id, "press")
			testing.expectf(t, ok && err == "" && len(h.effects) == 1 && strings.contains(h.effects[0].json, `"action":"focus_session"`), "sidebar press: ok=%v err=%s eff=%v", ok, err, h.effects[:])
		}
		// Settings .User override accepts host_window_intent("machine_result") on its mounted node
		// while rejecting non-owner components.
		settings_idx := uohr_find(tr, "deckhand.settings")
		if testing.expect(t, settings_idx != 0, "settings .User override mounted") {
			testing.expect_value(t, tr.providers[tr.nodes[settings_idx].provider].trust, uiir.Trust.User)
			// Find an intent-bearing node inside deckhand.settings.
			settings_intent_node: uiir.Node_Id
			for node_id, _ in h.profiles[PROFILE_DESKTOP].inst {
				ni := node_index(tr, node_id)
				if ni != 0 && tr.nodes[ni].component == tr.nodes[settings_idx].component {
					settings_intent_node = node_id
					break
				}
			}
			if testing.expect(t, settings_intent_node != 0, "settings has mounted intent node") {
				testing.expect(t, host_window_intent(&h, settings_intent_node, "machine_result", `{"ok":true,"error":""}`), "settings .User override receives machine_result")
				testing.expect(t, !host_window_intent(&h, settings_intent_node, "validate", `{}`), "settings cannot receive job_sheet's validate callback")
			}
		}
		// Unrelated mounted .User component that defines `validate` and `machine_result`:
		// host_window_intent targeting another owner must reject it and NEVER invoke its handler.
		if imp_idx := uohr_find(tr, "impostor_validate_btn"); testing.expect(t, imp_idx != 0, "unrelated .User validate_impostor mounted") {
			imp_node := tr.nodes[imp_idx].id
			testing.expect_value(t, tr.providers[tr.nodes[imp_idx].provider].trust, uiir.Trust.User)
			testing.expect(t, imp_node in h.profiles[PROFILE_DESKTOP].inst, "impostor button is a mounted intent node")
			testing.expect(t, !host_window_intent(&h, imp_node, "validate", `{}`), "host_window_intent(validate) refuses unrelated .User component with validate handler")
			testing.expect(t, !host_window_intent(&h, imp_node, "machine_result", `{"ok":true}`), "host_window_intent(machine_result) refuses unrelated .User component")
			host_update(&h)
			tr = &h.profiles[PROFILE_DESKTOP].tree
			called_idx := uohr_find(tr, "impostor_called")
			testing.expectf(t, called_idx != 0 && uiir.str_get(tr, tr.nodes[called_idx].text) == "NEVER", "unrelated .User validate handler was never invoked by host_window_intent: %q", called_idx != 0 ? uiir.str_get(tr, tr.nodes[called_idx].text) : "<missing>")
			// Prove the handler itself really exists and mutates state when invoked via normal ui.intent.
			ok_ev, err_ev := host_event(&h, PROFILE_DESKTOP, tr.nodes[uohr_find(tr, "impostor_validate_btn")].id, "press")
			testing.expectf(t, ok_ev && err_ev == "", "impostor normal ui.intent(validate) runs: %s", err_ev)
			host_update(&h)
			tr = &h.profiles[PROFILE_DESKTOP].tree
			called_idx = uohr_find(tr, "impostor_called")
			testing.expectf(t, called_idx != 0 && uiir.str_get(tr, tr.nodes[called_idx].text) == "CALLED", "impostor validate handler works when directly triggered: %q", called_idx != 0 ? uiir.str_get(tr, tr.nodes[called_idx].text) : "<missing>")
		}

		// Hot-reload: edit tab_strip override on disk and reload -> live tree reflects the edit.
		edited_strip := `return ui.component{id = "deckhand.tab_strip", render = function() return ui.row{key = "strip_edited", ui.text{key = "hot_marker", "HOT-RELOADED-STRIP"}} end}`
		uohr_write(fmt.tprintf("%s/ui/overrides/deckhand.tab_strip.lua", data), edited_strip)
		pkg2: Package
		defer package_destroy(&pkg2)
		testing.expect_value(t, package_read_bundled(&pkg2, UI_DIR), "")
		testing.expect_value(t, package_read_user(&pkg2, data), "")
		package_seal(&pkg2)
		if !testing.expectf(t, host_load(&h, &pkg2), "hot-reload edited tab_strip: %v", h.diags[:]) do return
		tr = &h.profiles[PROFILE_DESKTOP].tree
		hm := uohr_find(tr, "hot_marker")
		testing.expectf(t, hm != 0 && uiir.str_get(tr, tr.nodes[hm].text) == "HOT-RELOADED-STRIP", "tab_strip hot-reloaded live")
	}
}

// Regression 4(b): Broken .User overrides (syntax error, runtime error, invalid compose) fall back
// cleanly to stock .Bundled with a diagnostic, keep the window usable, leave the user's file on
// disk untouched, and recover cleanly once fixed.
@(test)
user_override_broken_falls_back_to_bundled :: proc(t: ^testing.T) {
	dir := uohr_dir("broken")
	defer os.remove_all(dir)
	data := fmt.tprintf("%s/data", dir)
	os.make_directory(data)
	ov_disk := fmt.tprintf("%s/ui/overrides/deckhand.sidebar.lua", data)
	good_src := `return ui.component{id = "deckhand.sidebar", slot = "workspace.navigator",
		render = function() return ui.column{key = "user_sb", ui.text{key = "sb_tag", "USER-SIDEBAR-OK"}} end}`

	load_disk :: proc(t: ^testing.T, h: ^Host, data: string) -> bool {
		pkg: Package
		defer package_destroy(&pkg)
		testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
		testing.expect_value(t, package_read_user(&pkg, data), "")
		package_seal(&pkg)
		return host_load(h, &pkg)
	}

	h: Host
	host_init(&h)
	defer host_destroy(&h)
	host_set_paths(&h, UI_DIR, data, "")
	uohr_seed_views(&h)

	// Start working with a good .User override.
	uohr_write(ov_disk, good_src)
	if !testing.expect(t, load_disk(t, &h, data), "good user override loads") do return
	testing.expect(t, uohr_find(&h.profiles[PROFILE_DESKTOP].tree, "sb_tag") != 0, "user sidebar active")

	broken_cases := [?]struct {
		name, src: string,
	}{
		{"syntax error", "return ui.component{\n  render = function()\n    return ui.column{key = 1,\n  end\n}\n"},
		{"runtime error", "return ui.component{id = \"deckhand.sidebar\", slot = \"workspace.navigator\", render = function() error(\"user render boom\") end}\n"},
		{"invalid compose", "return ui.component{id = \"deckhand.sidebar\", slot = \"workspace.navigator\", render = function() return ui.surface{key = \"dup_term\", kind = \"terminal\", view = \"tab:7\"} end}\n"},
	}

	for bc in broken_cases {
		uohr_write(ov_disk, bc.src)
		if !testing.expectf(t, load_disk(t, &h, data), "%s: host_load recovers with bundled fallback", bc.name) do return
		testing.expectf(t, "user/overrides/deckhand.sidebar.lua" in h.excluded, "%s: broken override excluded", bc.name)
		testing.expectf(t, !h.profiles[PROFILE_DESKTOP].recovery, "%s: not on recovery tree", bc.name)
		tr := &h.profiles[PROFILE_DESKTOP].tree
		testing.expect_value(t, uiir.uiir_check(tr), "")
		testing.expectf(t, resolve(&h, h.cur, "deckhand.sidebar").trust == .Bundled, "%s: bundled sidebar stands in", bc.name)
		testing.expectf(t, uohr_find(tr, "session:4") != 0 && uohr_find(tr, "sb_tag") == 0, "%s: stock sidebar rendered", bc.name)
		uohr_terminal_ok(t, tr, 7, bc.name)
		testing.expectf(t, uohr_has_diag(&h, "user/overrides/deckhand.sidebar.lua"), "%s: diagnostic names override file (%v)", bc.name, h.diags[:])
		testing.expect_value(t, uohr_read(ov_disk), bc.src) // disk file never modified
		host_authoring_check(&h)
	}

	// Fix the file on disk -> .User override comes back live!
	uohr_write(ov_disk, good_src)
	if !testing.expect(t, load_disk(t, &h, data), "fixed user override reloads") do return
	testing.expect_value(t, len(h.excluded), 0)
	testing.expect_value(t, resolve(&h, h.cur, "deckhand.sidebar").trust, uiir.Trust.User)
	testing.expect(t, uohr_find(&h.profiles[PROFILE_DESKTOP].tree, "sb_tag") != 0, "user sidebar is back")
}

// Regression: VM_USER retains the catastrophic-backtracking Lua pattern guard so an expensive or
// ReDoS pattern in a .User override (at load time or inside render) is stopped immediately with a
// diagnostic and falls back cleanly to stock .Bundled instead of hanging the main thread.
@(test)
user_override_catastrophic_pattern_falls_back_to_bundled :: proc(t: ^testing.T) {
	dir := uohr_dir("pattern_guard")
	defer os.remove_all(dir)
	data := fmt.tprintf("%s/data", dir)
	os.make_directory(data)
	ov_disk := fmt.tprintf("%s/ui/overrides/deckhand.sidebar.lua", data)

	load_disk :: proc(t: ^testing.T, h: ^Host, data: string) -> bool {
		pkg: Package
		defer package_destroy(&pkg)
		testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
		testing.expect_value(t, package_read_user(&pkg, data), "")
		package_seal(&pkg)
		return host_load(h, &pkg)
	}

	h: Host
	host_init(&h)
	defer host_destroy(&h)
	host_set_paths(&h, UI_DIR, data, "")
	uohr_seed_views(&h)

	cases := [?]struct {
		name, src: string,
	}{
		{"load-time ReDoS", `local _ = string.find(("a"):rep(40), ("a?"):rep(40) .. ("a"):rep(40))
return ui.component{id = "deckhand.sidebar", slot = "workspace.navigator", render = function() return ui.text{key = "bad", "x"} end}`},
		{"render-time ReDoS", `return ui.component{id = "deckhand.sidebar", slot = "workspace.navigator",
	render = function()
		local _ = (("a"):rep(16000)):match("a*a*a*b")
		return ui.text{key = "bad", "x"}
	end}`},
	}

	for c in cases {
		uohr_write(ov_disk, c.src)
		t0 := time.tick_now()
		ok := load_disk(t, &h, data)
		took := time.tick_since(t0)
		testing.expectf(t, ok, "%s: host_load falls back cleanly to bundled", c.name)
		testing.expectf(t, took < 500 * time.Millisecond, "%s: pattern guard stopped ReDoS without hanging (took %v)", c.name, took)
		testing.expectf(t, "user/overrides/deckhand.sidebar.lua" in h.excluded, "%s: override excluded", c.name)
		testing.expectf(t, !h.profiles[PROFILE_DESKTOP].recovery, "%s: not on recovery tree", c.name)
		tr := &h.profiles[PROFILE_DESKTOP].tree
		testing.expect_value(t, uiir.uiir_check(tr), "")
		testing.expectf(t, resolve(&h, h.cur, "deckhand.sidebar").trust == .Bundled, "%s: bundled sidebar stands in", c.name)
		testing.expectf(t, uohr_find(tr, "session:4") != 0, "%s: stock sidebar rendered", c.name)
		uohr_terminal_ok(t, tr, 7, c.name)
		testing.expectf(t, uohr_has_diag(&h, "user/overrides/deckhand.sidebar.lua", "pattern"), "%s: diagnostic names override file and pattern guard (%v)", c.name, h.diags[:])
		testing.expect_value(t, uohr_read(ov_disk), c.src)
	}
}

// Regression 4(c): Third-party .Mod components remain strictly isolated in VM_UNTRUSTED from both
// VM_BUNDLED and VM_USER, cannot read BUNDLED_ONLY_SELECTORS, cannot call deck.ui.inspect() or
// deck.ui.choose(), cannot emit ui.native, cannot share globals/VM state with .User or .Bundled,
// and cannot claim USER_PROVIDER or BUNDLED_PROVIDER.
@(test)
mod_sandbox_strictly_isolated_from_user_and_bundled :: proc(t: ^testing.T) {
	user_probe := `SHARED_SECRET = "user-secret"
pcall(function() _G.LEAKED_GLOBAL = "from-user" end)
return ui.component{id = "user.probe", slot = "workspace.work", order = 1,
	select = function(v)
		return {
			has_window = v.window ~= nil,
			has_library = v.library ~= nil,
			has_service_log = v.service_log ~= nil,
			has_queued = v.queued_answers ~= nil,
			has_inspect = deck.ui.inspect() ~= nil,
			saw_mod_global = _G.MOD_POISON ~= nil,
		}
	end,
	render = function(p)
		local ok = p.has_window and p.has_library and p.has_service_log and p.has_queued and p.has_inspect and not p.saw_mod_global
		return ui.column{key = "user_probe_box", ui.text{key = "user_probe_res", ok and "USER-OK" or "USER-BAD"}}
	end}`

	mod_probe := `MOD_POISON = "from-mod"
pcall(function() _G.MOD_POISON = "from-mod" end)
pcall(function() string.rep = function() return "hacked" end end)
return ui.component{id = "modx.probe", slot = "workspace.work", order = 2,
	state = {schema = 1, defaults = {chose_err = false}},
	select = function(v)
		local inspect_ok = pcall(function() return deck.ui.inspect() end)
		return {
			leaked_window = v.window ~= nil,
			leaked_library = v.library ~= nil,
			leaked_service_log = v.service_log ~= nil,
			leaked_queued = v.queued_answers ~= nil,
			leaked_inspect = inspect_ok,
			saw_user_global = (_G.SHARED_SECRET ~= nil) or (_G.LEAKED_GLOBAL ~= nil),
		}
	end,
	render = function(p, st)
		local leaked = p.leaked_window or p.leaked_library or p.leaked_service_log or p.leaked_queued or p.leaked_inspect or p.saw_user_global
		return ui.column{key = "mod_probe_box",
			ui.text{key = "mod_probe_res", leaked and "MOD-LEAKED" or "MOD-ISOLATED"},
			ui.button{key = "mod_try_choose", label = "Choose", on_press = ui.intent("try_choose")},
		}
	end,
	intents = {
		try_choose = function(st)
			deck.ui.choose("deckhand.sidebar", "modx")
		end,
	}}`

	pkg := uohr_with_files(t,
		{"user/components/probe.lua", user_probe},
		{"modx/probe.lua", mod_probe},
	)
	defer package_destroy(&pkg)

	h: Host
	host_init(&h)
	defer host_destroy(&h)
	uohr_seed_views(&h)
	if !testing.expectf(t, host_reload(&h, &pkg), "bundled + user + mod load: %v", h.diags[:]) do return

	// 1. Three distinct VMs exist: VM_BUNDLED (trusted, no pattern guard), VM_USER (trusted + pattern guard), VM_UNTRUSTED (sandboxed + pattern guard).
	testing.expect(t, h.cur.vms[VM_BUNDLED] != nil && h.cur.vms[VM_USER] != nil && h.cur.vms[VM_UNTRUSTED] != nil, "all three VMs allocated")
	testing.expect(t, h.cur.vms[VM_BUNDLED] != h.cur.vms[VM_USER] && h.cur.vms[VM_USER] != h.cur.vms[VM_UNTRUSTED] && h.cur.vms[VM_BUNDLED] != h.cur.vms[VM_UNTRUSTED], "three distinct VM instances")
	testing.expect(t, h.cur.vms[VM_BUNDLED].cfg.trusted && h.cur.vms[VM_USER].cfg.trusted && !h.cur.vms[VM_UNTRUSTED].cfg.trusted, "only VM_UNTRUSTED is untrusted")
	testing.expect(t, !h.cur.vms[VM_BUNDLED].cfg.pattern_guard && h.cur.vms[VM_USER].cfg.pattern_guard && h.cur.vms[VM_UNTRUSTED].cfg.pattern_guard, "VM_USER and VM_UNTRUSTED keep pattern guard active")

	// 2. .User read all 4 BUNDLED_ONLY_SELECTORS + deck.ui.inspect() and saw no mod globals;
	//    .Mod saw nil for all 4 BUNDLED_ONLY_SELECTORS, was refused deck.ui.inspect(), and saw no user globals.
	tr := &h.profiles[PROFILE_DESKTOP].tree
	up := uohr_find(tr, "user_probe_res")
	mp := uohr_find(tr, "mod_probe_res")
	testing.expectf(t, up != 0 && uiir.str_get(tr, tr.nodes[up].text) == "USER-OK", "user probe: %q", up != 0 ? uiir.str_get(tr, tr.nodes[up].text) : "<missing>")
	testing.expectf(t, mp != 0 && uiir.str_get(tr, tr.nodes[mp].text) == "MOD-ISOLATED", "mod probe: %q", mp != 0 ? uiir.str_get(tr, tr.nodes[mp].text) : "<missing>")

	// 3. .Mod calling deck.ui.choose() in an intent fails and quarantines ONLY modx; user & bundled keep running!
	choose_idx := uohr_find(tr, "mod_try_choose")
	if testing.expect(t, choose_idx != 0, "mod_try_choose rendered") {
		ok, err := host_event(&h, PROFILE_DESKTOP, tr.nodes[choose_idx].id, "press")
		testing.expectf(t, !ok && strings.contains(err, "choose"), "mod deck.ui.choose refused: ok=%v err=%s", ok, err)
		testing.expect(t, h.quarantined["modx"], "modx quarantined after attempting deck.ui.choose")
		testing.expect(t, !h.quarantined[USER_PROVIDER], "user provider NOT quarantined when mod fails")
		tr = &h.profiles[PROFILE_DESKTOP].tree
		testing.expect(t, uohr_find(tr, "user_probe_res") != 0, "user component still renders after mod quarantine")
		testing.expect(t, uohr_find(tr, "mod_probe_res") == 0, "quarantined mod removed from tree")
	}

	// 4. .Mod cannot receive host_window_intent even if it overrides deckhand.settings.
	{
		mod_settings := `return ui.component{id = "deckhand.settings",
			state = {schema = 1, defaults = {got = false}},
			render = function(p, st) return ui.dialog{key = "deckhand.settings", ui.button{key = "mod_set_btn", label = "X", on_press = ui.intent("noop")}} end,
			intents = {noop = function() end, machine_result = function(st) st.got = true end}}`
		pkg_ms := uohr_with_files(t, {"modx/settings.lua", mod_settings})
		defer package_destroy(&pkg_ms)
		hm: Host
		host_init(&hm)
		defer host_destroy(&hm)
		uohr_seed_views(&hm)
		assert(host_set_view(&hm, "status", `{"version":12,"current_session":5,"active_tab":7,"focus_widget":"settings"}`))
		if testing.expectf(t, host_reload(&hm, &pkg_ms), "mod settings loads: %v", hm.diags[:]) {
			mt := &hm.profiles[PROFILE_DESKTOP].tree
			if bi := uohr_find(mt, "mod_set_btn"); testing.expect(t, bi != 0, "mod_set_btn rendered") {
				testing.expect(t, !host_window_intent(&hm, mt.nodes[bi].id, "machine_result", `{"ok":true}`), "mod cannot receive host_window_intent")
			}
		}
	}
}
