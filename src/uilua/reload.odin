package uilua

// Transactional reload, rollback and pre-Lua recovery (W03).
//
// host_reload builds a candidate generation in a fresh VM (every module loads in .Load, where
// side effects are disabled; render and select stay pure), composes every active profile from it
// and checks each tree (uiir_check). Only when all of that succeeds does it swap: the candidate
// becomes the current generation and its trees are committed, between two host calls (the
// caller's frame boundary), and the old VM is closed. Any failure (a module that does not load,
// a render that raises, a tree that does not validate, a theme that fails theme_check with no
// default to fall back on) throws the candidate away and keeps the last working generation and
// its trees as they were (their nodes unchanged: only the new diagnostic, which names the
// provider, the file and the line, is added).
//
// After a commit, a component of a provider that is not bundled failing to render (a late
// failure, host_update) quarantines that provider: the package is loaded again without it and
// the stock UI is back. CRASH_LOOP_LIMIT failures in a row set safe mode: user and mod code is
// bypassed (only the bundled package loads) until host_clear_safe_mode.
//
// With no working generation at all (the first load failed) the profiles show the recovery
// tree (recovery_tree): made here in Odin without Lua, a Recovery native and the focused
// terminal's surface, so the terminal stays reachable whatever the package does.

import "core:crypto/sha2"
import "core:encoding/json"
import "core:fmt"
import "core:strings"
import jg "../jsonguard"
import lua "../lua_sandbox"
import "../uiir"

API_FILE :: "api.lua"

// A module's default id: "<provider>/…/<name>.lua" is "<provider>.<name>"; an override
// "user/overrides/<provider>.<name>.lua" is "<provider>.<name>" (the component it stands for).
default_id :: proc(path, provider: string) -> string {
	base := path[strings.last_index_byte(path, '/') + 1:]
	stem := strings.trim_suffix(base, ".lua")
	if strings.contains(path, "/overrides/") do return stem
	return fmt.tprintf("%s.%s", provider, stem)
}

// Loads pkg into a new generation (nil on failure: the reason is in diags).
@(private)
generation_build :: proc(h: ^Host, pkg: ^Package, diags: ^[dynamic]Diag) -> ^Generation {
	context.allocator = h.allocator
	g := new(Generation)
	g.components = make([dynamic]Component)
	g.themes = make(map[string]string)
	g.providers = make([dynamic]Gen_Provider)
	g.conflicts = make([dynamic]Conflict)
	for &m in g.units do m = make(map[string]^Unit)
	h.numbers += 1
	g.number = h.numbers
	vm, err := lua.ui_vm_create({ud = h, view_fn = host_view_fn, effect_fn = host_effect_fn, query_fn = host_query_fn}, h.allocator)
	if err != "" {
		host_diag(diags, BUNDLED_PROVIDER, "", "", 0, DIAG_ERROR, err)
		delete(err)
		g.vm = nil
		generation_destroy(h, g)
		return nil
	}
	g.vm = vm
	fail :: proc(h: ^Host, g: ^Generation, diags: ^[dynamic]Diag, provider, component, file, text: string) -> ^Generation {
		host_diag(diags, provider, component, file, 0, DIAG_ERROR, text)
		generation_destroy(h, g)
		return nil
	}

	files := make([dynamic]^Package_File, context.temp_allocator)
	for &f in pkg.files do if f.path == API_FILE do append(&files, &f)
	for &f in pkg.files {
		if f.path == API_FILE do continue
		if f.trust != .Bundled && (h.safe_mode || h.quarantined[f.provider]) do continue
		append(&files, &f)
	}
	if len(files) == 0 || files[0].path != API_FILE do return fail(h, g, diags, BUNDLED_PROVIDER, "", API_FILE, "the package has no api.lua")
	for f in files {
		if e := lua.ui_vm_load(vm, f.path, f.source, f.provider, f.path, context.temp_allocator); e != "" {
			return fail(h, g, diags, f.provider, "", f.path, e)
		}
		if f.path == API_FILE {
			rev, ok := lua.ui_vm_module_int(vm, API_FILE, "API_REVISION")
			if !ok || rev != uiir.API_REVISION {
				return fail(h, g, diags, f.provider, "", f.path, fmt.tprintf("%s: API_REVISION is %d, this host speaks %d", f.path, rev, uiir.API_REVISION))
			}
			continue
		}
		switch lua.ui_vm_module_kind(vm, f.path) {
		case .Component:
			info, _ := lua.ui_vm_component_info(vm, f.path, context.temp_allocator)
			id := info.id != "" ? info.id : default_id(f.path, f.provider)
			for c in g.components do if c.id == id && c.trust == f.trust {
				return fail(h, g, diags, f.provider, id, f.path, fmt.tprintf("%s: component %s is defined twice (also in %s)", f.path, id, c.file))
			}
			if !info.has_render {
				return fail(h, g, diags, f.provider, id, f.path, fmt.tprintf("%s: component %s has no render function", f.path, id))
			}
			append(&g.components, Component{strings.clone(id), strings.clone(f.path), strings.clone(f.provider), strings.clone(f.path), strings.clone(info.slot), f.trust, info.order, info.has_state})
		case .Theme:
			id, ok := lua.ui_vm_module_str(vm, f.path, "id", context.temp_allocator)
			if !ok do id = default_id(f.path, f.provider)
			if id in g.themes do return fail(h, g, diags, f.provider, "", f.path, fmt.tprintf("%s: theme %s is defined twice", f.path, id))
			g.themes[strings.clone(id)] = strings.clone(f.path)
		case .None, .Value:
			return fail(h, g, diags, f.provider, "", f.path, fmt.tprintf("%s: returns neither ui.component{{...}} nor a theme", f.path))
		}
	}
	trust_of :: proc(pkg: ^Package, provider: string) -> uiir.Trust {
		for f in pkg.files do if f.provider == provider do return f.trust
		return .User
	}
	for l in vm.layouts {
		id := fmt.tprintf("layout.%s", l.name)
		append(&g.components, Component{strings.clone(id), fmt.aprintf("layout:%s", l.name), strings.clone(l.provider), strings.clone(l.file), "", trust_of(pkg, l.provider), 0, false})
	}
	for t in vm.themes do if t.name not_in g.themes do g.themes[strings.clone(t.name)] = fmt.aprintf("theme:%s", t.name)
	if find_component(g, h.root) == nil do return fail(h, g, diags, BUNDLED_PROVIDER, h.root, "", fmt.tprintf("no root component %s", h.root))

	// providers: the bundled one first, then in path order; each hashed over its files
	order := make([dynamic]string, context.temp_allocator)
	append(&order, BUNDLED_PROVIDER)
	for f in files {
		known := false
		for o in order do if o == f.provider do known = true
		if !known do append(&order, f.provider)
	}
	for id in order {
		ctx: sha2.Context_256
		sha2.init_256(&ctx)
		trust := uiir.Trust.Bundled
		for f in files do if f.provider == id {
			trust = f.trust
			sha2.update(&ctx, transmute([]u8)f.path)
			h := f.sha256
			sha2.update(&ctx, h[:])
		}
		p := Gen_Provider{id = strings.clone(id), trust = trust}
		sha2.final(&ctx, p.hash[:])
		append(&g.providers, p)
	}

	// conflicting replacements: surfaced, never decided by load order
	for r in vm.replaces {
		if find_component(g, r.by) == nil {
			host_diag(diags, r.provider, r.target, r.file, r.line, DIAG_WARN, fmt.tprintf("deck.ui.replace(%s, %s): no component %s", r.target, r.by, r.by))
			continue
		}
		known := false
		for &c in g.conflicts do if c.target == r.target {
			known = true
			dup := false
			for b in c.bys do if b == r.by do dup = true
			if !dup do append(&c.bys, strings.clone(r.by))
		}
		if !known {
			c := Conflict{target = strings.clone(r.target), bys = make([dynamic]string)}
			append(&c.bys, strings.clone(r.by))
			append(&g.conflicts, c)
		}
	}
	for c in g.conflicts {
		if len(c.bys) < 2 do continue
		if _, ok := h.chosen[c.target]; ok do continue
		host_diag(diags, "", c.target, "", 0, DIAG_WARN, fmt.tprintf("replacements for %s conflict (%s): choose one; until then none applies", c.target, strings.join(c.bys[:], ", ", context.temp_allocator)))
	}

	if !resolve_theme(h, g, diags) do return fail(h, g, diags, BUNDLED_PROVIDER, "", "", fmt.tprintf("no usable theme (wanted %s, then %s)", h.look, DEFAULT_LOOK))
	lua.ui_vm_set_tokens(vm, g.tokens)

	for &c in g.components {
		if !c.has_state do continue
		key := state_key(&c)
		stored, had := h.state_store[key]
		if d := lua.ui_vm_state_init(vm, c.module, key, stored.json, stored.schema, context.temp_allocator); d != "" {
			host_diag(diags, c.provider, c.id, c.file, 0, DIAG_WARN, d)
			if had {
				k, v := delete_key(&h.state_store, key)
				delete(k)
				delete(v.json)
			}
		}
	}
	return g
}

// The look's tokens in the host's appearance, checked; else the default's (with a diagnostic).
@(private)
resolve_theme :: proc(h: ^Host, g: ^Generation, diags: ^[dynamic]Diag) -> bool {
	for id, i in ([]string{h.look, DEFAULT_LOOK}) {
		if i == 1 && id == h.look do break
		module, ok := g.themes[id]
		if !ok {
			host_diag(diags, "", "", "", 0, DIAG_WARN, fmt.tprintf("no theme %s", id))
			continue
		}
		toks, err := lua.ui_vm_theme_tokens(g.vm, module, h.light ? "light" : "dark", h.allocator)
		if err != "" {
			host_diag(diags, "", "", module, 0, DIAG_ERROR, fmt.tprintf("theme %s: %s", id, err))
			delete(err, h.allocator)
			continue
		}
		if e := theme_check(toks, h.light); e != "" {
			host_diag(diags, "", "", module, 0, DIAG_ERROR, fmt.tprintf("theme %s (%s) fails its check: %s; the default is used", id, h.light ? "light" : "dark", e))
			lua.ui_vm_tokens_free(toks, h.allocator)
			continue
		}
		g.tokens, g.look, g.theme_hash = toks, strings.clone(id, h.allocator), theme_hash(toks)
		return true
	}
	return false
}

// Loads pkg (nil: the last package again, e.g. after a quarantine) as described above. True:
// the new generation is committed.
host_reload :: proc(h: ^Host, pkg: ^Package) -> bool {
	context.allocator = h.allocator
	h.reloads += 1
	if pkg != nil {
		if h.has_pkg do package_destroy(&h.pkg)
		h.pkg, h.has_pkg = package_clone(pkg, h.allocator), true
	}
	if !h.has_pkg do return false
	was_safe := h.safe_mode
	cand_diags := make([dynamic]Diag)
	defer delete(cand_diags)
	g := generation_build(h, &h.pkg, &cand_diags)
	trees: [2]uiir.Tree
	made: [2]bool
	ok := g != nil
	if ok do for p in 0 ..< len(h.profiles) {
		if !h.profiles[p].active do continue
		t, err, failed := compose(h, g, u8(p), h.profiles[p].gen + 1, &cand_diags)
		if err != "" || len(failed) > 0 {
			if err != "" do host_diag(&cand_diags, "", h.root, "", 0, DIAG_ERROR, fmt.tprintf("the new tree does not validate: %s", err))
			else do uiir.tree_destroy(&t)
			ok = false
			break
		}
		trees[p], made[p] = t, true
	}
	if !ok {
		h.reload_failures += 1
		for p in 0 ..< len(trees) do if made[p] do uiir.tree_destroy(&trees[p])
		if g != nil do generation_destroy(h, g)
		for d in cand_diags {
			if len(h.diags) >= MAX_DIAGS {diag_free(h.diags[0]); ordered_remove(&h.diags, 0)}
			append(&h.diags, d)
		}
		note_failure(h)
		if h.cur != nil {
			host_update(h) // the last good trees, with the diagnostic
		} else {
			host_recovery_commit(h)
		}
		if h.safe_mode && !was_safe do return host_reload(h, nil) // once: without user and mod code
		return false
	}
	old := h.cur
	h.cur = g
	// what is said about a quarantined provider stays (why its code is out); the rest is the
	// old generation's
	kept := make([dynamic]Diag)
	for d in h.diags {
		if h.quarantined[d.provider] do append(&kept, d)
		else do diag_free(d)
	}
	clear(&h.diags)
	for d in kept do append(&h.diags, d)
	delete(kept)
	for d in cand_diags {
		if len(h.diags) >= MAX_DIAGS {diag_free(h.diags[0]); ordered_remove(&h.diags, 0)}
		append(&h.diags, d)
	}
	for p in 0 ..< len(trees) do if made[p] do profile_commit(h, u8(p), &trees[p])
	if old != nil do generation_destroy(h, old)
	h.fail_count = 0
	return true
}

// Lets user and mod code load again (the user fixed it); the next reload tries it.
host_clear_safe_mode :: proc(h: ^Host) {
	h.safe_mode = false
	h.fail_count = 0
	for k in h.quarantined do delete(k, h.allocator)
	clear(&h.quarantined)
}

// The focused terminal tab (deck.view.status.active_tab), 0 = none.
host_terminal_tab :: proc(h: ^Host) -> u64 {
	v, ok := h.views["status"]
	if !ok do return 0
	jv, err := jg.parse_string(v.json, .JSON, true, context.temp_allocator)
	if err != nil do return 0
	o, isobj := jv.(json.Object)
	if !isobj do return 0
	if id, isint := o["active_tab"].(json.Integer); isint && id > 0 do return u64(id)
	return 0
}

// The pre-Lua recovery tree: a Recovery native saying why, and the terminal's surface (when
// there is one), built without Lua; always valid.
recovery_tree :: proc(profile: u8, view_rev: u64, terminal_tab: u64, reason: string, diags: []Diag, allocator := context.allocator) -> uiir.Tree {
	b: uiir.Tree_Builder
	uiir.builder_init(&b, 1, view_rev, profile, allocator)
	uiir.builder_provider(&b, BUNDLED_PROVIDER, .Bundled)
	grow := uiir.Size{kind = .Grow, v = 1}
	uiir.builder_open(&b, {kind = .Column, layout = {w = grow, h = grow, dir = .Column}}, {key = "recovery"})
	uiir.builder_leaf(&b, {kind = .Native, native = .Recovery, sem = {live = 1}}, {key = "recovery.notice", text = reason})
	if terminal_tab != 0 {
		uiir.builder_leaf(&b, {kind = .Surface, surface = {kind = .Terminal, view = terminal_tab, view_kind = 1}, layout = {w = grow, h = grow}}, {key = "recovery.terminal"})
	}
	uiir.builder_close(&b)
	for d in diags do uiir.builder_diag(&b, 0, d.component, d.file, d.line, d.level, d.text)
	t, err := uiir.builder_finish(&b)
	assert(err == "", err)
	return t
}

// Commits the recovery tree on every active profile (no working generation).
host_recovery_commit :: proc(h: ^Host) {
	reason := "The UI package did not load: the terminal still works. See the diagnostics."
	if len(h.diags) > 0 do reason = h.diags[len(h.diags) - 1].text
	for p in 0 ..< len(h.profiles) {
		if !h.profiles[p].active do continue
		t := recovery_tree(u8(p), h.view_rev, host_terminal_tab(h), reason, h.diags[:], h.allocator)
		profile_commit(h, u8(p), &t, recovery = true)
	}
}

// The recovery descriptor (JSON, temp): what a client shows with no UI tree at all (the core's
// own page serves it without Lua): {"type":"ui.recovery","reason","terminal","diags":[…]}.
recovery_descriptor_json :: proc(h: ^Host) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"v":1,"type":"ui.recovery","reason":`)
	json_str(&b, len(h.diags) > 0 ? h.diags[len(h.diags) - 1].text : "")
	fmt.sbprintf(&b, `,"terminal":%d,"safe_mode":%v,"diags":[`, host_terminal_tab(h), h.safe_mode)
	for d, i in h.diags {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"provider":`)
		json_str(&b, d.provider)
		strings.write_string(&b, `,"component":`)
		json_str(&b, d.component)
		strings.write_string(&b, `,"file":`)
		json_str(&b, d.file)
		fmt.sbprintf(&b, `,"line":%d,"text":`, d.line)
		json_str(&b, d.text)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}")
	return strings.to_string(b)
}
