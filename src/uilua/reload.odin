package uilua

// Transactional reload, rollback and pre-Lua recovery (W03).
//
// host_reload builds a candidate generation in fresh VMs (every module loads in .Load, where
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
KIT_FILE :: "deckhand/kit.lua"

// A module's default id: "<provider>/…/<name>.lua" is "<provider>.<name>"; an override
// "user/overrides/<provider>.<name>.lua" is "<provider>.<name>" (the component it stands for).
default_id :: proc(path, provider: string) -> string {
	base := path[strings.last_index_byte(path, '/') + 1:]
	stem := strings.trim_suffix(base, ".lua")
	if strings.contains(path, "/overrides/") do return stem
	return fmt.tprintf("%s.%s", provider, stem)
}

// Why file f may not load under its provider ("": it may): a provider is one trust. A file that
// is not bundled cannot claim the bundled provider (or any provider with bundled files: it
// would carry their provenance and never be quarantined), and a provider mixing user and mod
// files loads none of them.
@(private)
provider_refusal :: proc(pkg: ^Package, f: ^Package_File) -> string {
	if f.trust == .Bundled do return ""
	if f.provider == BUNDLED_PROVIDER do return fmt.tprintf("a %v file claims the bundled provider %s", f.trust, f.provider)
	for &o in pkg.files {
		if o.provider != f.provider || o.trust == f.trust do continue
		if o.trust == .Bundled do return fmt.tprintf("a %v file claims the bundled provider %s", f.trust, f.provider)
		return fmt.tprintf("provider %s mixes %v and %v files", f.provider, f.trust, o.trust)
	}
	return ""
}

// Loads pkg into a new generation (nil on failure: the reason is in diags). Bundled files load
// into the bundled VM, user and mod files into the untrusted one (api.lua and the shared kit into both).
@(private)
generation_build :: proc(h: ^Host, pkg: ^Package, diags: ^[dynamic]Diag) -> ^Generation {
	context.allocator = h.allocator
	g := new(Generation)
	g.components = make([dynamic]Component)
	g.themes = make(map[string]Theme_Ref)
	g.replaces = make(map[string][dynamic]Replacement)
	g.state_ready = make(map[string]bool)
	g.providers = make([dynamic]Gen_Provider)
	g.conflicts = make([dynamic]Conflict)
	for &m in g.units do m = make(map[string]^Unit)
	h.numbers += 1
	g.number = h.numbers
	fail :: proc(h: ^Host, g: ^Generation, diags: ^[dynamic]Diag, provider, component, file, text: string) -> ^Generation {
		host_diag(diags, provider, component, file, 0, DIAG_ERROR, text)
		generation_destroy(h, g)
		return nil
	}

	// A host_load trial: a user or mod file that fails to load is blamed and skipped, so one
	// trial finds every such file (the trial still fails: the next one leaves them out).
	probe_skip :: proc(h: ^Host, f: ^Package_File, diags: ^[dynamic]Diag, component, text: string) -> bool {
		if !h.probing || f.trust == .Bundled do return false
		host_diag(diags, f.provider, component, f.path, 0, DIAG_ERROR, text)
		probe_blame(h, f.provider, component, f.path, diags[:])
		return true
	}
	skipped := false

	files := make([dynamic]^Package_File, context.temp_allocator)
	for path in ([]string{API_FILE, KIT_FILE}) {
		for &f in pkg.files do if f.path == path && f.trust == .Bundled && f.provider == BUNDLED_PROVIDER do append(&files, &f)
		if len(files) == 0 || files[len(files)-1].path != path do return fail(h, g, diags, BUNDLED_PROVIDER, "", path, fmt.tprintf("the package has no %s", path))
	}
	untrusted := false
	left_out := make([dynamic]^Package_File, context.temp_allocator)
	for &f in pkg.files {
		if f.path == API_FILE || f.path == KIT_FILE do continue
		if f.trust != .Bundled && (h.safe_mode || h.quarantined[f.provider]) do continue
		if f.path in h.excluded && f.trust != .Bundled {
			append(&left_out, &f) // said below, once the components are known
			continue
		}
		if why := provider_refusal(pkg, &f); why != "" {
			host_diag(diags, f.provider, "", f.path, 0, DIAG_ERROR, fmt.tprintf("%s: refused: %s", f.path, why))
			continue
		}
		if f.trust != .Bundled do untrusted = true
		append(&files, &f)
	}
	for vi in 0 ..< (untrusted ? 2 : 1) {
		vm, err := lua.ui_vm_create({ud = h, view_fn = host_view_fn, effect_fn = host_effect_fn, query_fn = host_query_fn, trusted = vi == int(VM_BUNDLED)}, h.allocator)
		if err != "" {
			g2 := fail(h, g, diags, BUNDLED_PROVIDER, "", "", err)
			delete(err)
			return g2
		}
		g.vms[vi] = vm
	}
	for f in files {
		if f.path == API_FILE || f.path == KIT_FILE {
			for vm in g.vms {
				if vm == nil do continue
				if e := lua.ui_vm_load(vm, f.path, f.source, f.provider, f.path, context.temp_allocator); e != "" do return fail(h, g, diags, f.provider, "", f.path, e)
				if f.path == KIT_FILE {
					names, _ := lua.ui_vm_module_strings(vm, API_FILE, "kit", context.temp_allocator)
					if !lua.ui_vm_install_kit(vm, KIT_FILE, names) do return fail(h, g, diags, f.provider, "", f.path, "kit.lua must return the functions in api.kit")
					continue
				}
				rev, ok := lua.ui_vm_module_int(vm, API_FILE, "API_REVISION")
				if !ok || rev != uiir.API_REVISION {
					return fail(h, g, diags, f.provider, "", f.path, fmt.tprintf("%s: API_REVISION is %d, this host speaks %d", f.path, rev, uiir.API_REVISION))
				}
			}
			continue
		}
		vi := f.trust == .Bundled ? VM_BUNDLED : VM_UNTRUSTED
		vm := g.vms[vi]
		if e := lua.ui_vm_load(vm, f.path, f.source, f.provider, f.path, context.temp_allocator); e != "" {
			if !vm.oom && probe_skip(h, f, diags, "", e) {skipped = true; continue}
			return fail(h, g, diags, f.provider, "", f.path, e)
		}
		// ui.component{api = N} (or a theme's api): written for another UI API revision
		if api, has := lua.ui_vm_module_int(vm, f.path, "api"); has && api != uiir.API_REVISION {
			id := default_id(f.path, f.provider)
			text := fmt.tprintf("%s:1: incompatible api_version: written for UI API %d, this host speaks %d (update the file to API %d)", f.path, api, uiir.API_REVISION, uiir.API_REVISION)
			if probe_skip(h, f, diags, id, text) {skipped = true; continue}
			return fail(h, g, diags, f.provider, id, f.path, text)
		}
		switch lua.ui_vm_module_kind(vm, f.path) {
		case .Component:
			info, _ := lua.ui_vm_component_info(vm, f.path, context.temp_allocator)
			id := info.id != "" ? info.id : default_id(f.path, f.provider)
			twice := ""
			for c in g.components do if c.id == id && c.trust == f.trust do twice = fmt.tprintf("%s: component %s is defined twice (also in %s)", f.path, id, c.file)
			if twice == "" && !info.has_render do twice = fmt.tprintf("%s: component %s has no render function", f.path, id)
			if twice != "" {
				if probe_skip(h, f, diags, id, twice) {skipped = true; continue}
				return fail(h, g, diags, f.provider, id, f.path, twice)
			}
			if len(g.components) >= MAX_COMPONENTS do return fail(h, g, diags, f.provider, id, f.path, fmt.tprintf("%s: too many components (over %d)", f.path, MAX_COMPONENTS))
			append(&g.components, Component{strings.clone(id), strings.clone(f.path), strings.clone(f.provider), strings.clone(f.path), strings.clone(info.slot), f.trust, info.order, info.has_state, vi})
		case .Theme:
			id, ok := lua.ui_vm_module_str(vm, f.path, "id", context.temp_allocator)
			if !ok do id = default_id(f.path, f.provider)
			if id in g.themes {
				text := fmt.tprintf("%s: theme %s is defined twice", f.path, id)
				if probe_skip(h, f, diags, "", text) {skipped = true; continue}
				return fail(h, g, diags, f.provider, "", f.path, text)
			}
			g.themes[strings.clone(id)] = {strings.clone(f.path), vi}
		case .None, .Value:
			text := fmt.tprintf("%s: returns neither ui.component{{...}} nor a theme", f.path)
			if probe_skip(h, f, diags, "", text) {skipped = true; continue}
			return fail(h, g, diags, f.provider, "", f.path, text)
		}
	}
	if skipped {
		generation_destroy(h, g)
		return nil
	}
	trust_of :: proc(pkg: ^Package, provider: string) -> uiir.Trust {
		for f in pkg.files do if f.provider == provider do return f.trust
		return .User
	}
	for vm, vi in g.vms {
		if vm == nil do continue
		for l in vm.layouts {
			if len(g.components) >= MAX_COMPONENTS do return fail(h, g, diags, l.provider, "", l.file, fmt.tprintf("%s: too many components (over %d)", l.file, MAX_COMPONENTS))
			id := fmt.tprintf("layout.%s", l.name)
			trust := vi == int(VM_BUNDLED) ? uiir.Trust.Bundled : trust_of(pkg, l.provider)
			if trust == .Bundled && vi != int(VM_BUNDLED) do trust = .User
			append(&g.components, Component{strings.clone(id), fmt.aprintf("layout:%s", l.name), strings.clone(l.provider), strings.clone(l.file), "", trust, 0, false, u8(vi)})
		}
		for t in vm.themes do if t.name not_in g.themes do g.themes[strings.clone(t.name)] = {fmt.aprintf("theme:%s", t.name), u8(vi)}
	}
	if find_component(g, h.root) == nil {
		if h.root == DEFAULT_ROOT || find_component(g, DEFAULT_ROOT) == nil do return fail(h, g, diags, BUNDLED_PROVIDER, h.root, "", fmt.tprintf("no root component %s", h.root))
		host_diag(diags, "", h.root, "", 0, DIAG_WARN, fmt.tprintf("no root component %s: %s instead", h.root, DEFAULT_ROOT))
		delete(h.root)
		h.root = strings.clone(DEFAULT_ROOT)
	}
	// what host_load left out: said every generation, with what stands in, and that the file is untouched
	for f in left_out {
		ex := h.excluded[f.path]
		instead := has_bundled(g, ex.component) ? "the bundled component stands in" : "not shown meanwhile, no bundled component stands in"
		host_diag(diags, f.provider, ex.component, f.path, ex.line, DIAG_ERROR, fmt.tprintf("%s (not loaded: %s; %s is unchanged on disk)", ex.text, instead, f.path))
	}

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

	// replacements, by target (bundled ones first); conflicting ones are surfaced, never
	// decided by load order
	for vm in g.vms do if vm != nil do for r in vm.replaces {
		if find_component(g, r.by) == nil {
			host_diag(diags, r.provider, r.target, r.file, r.line, DIAG_WARN, fmt.tprintf("deck.ui.replace(%s, %s): no component %s", r.target, r.by, r.by))
			continue
		}
		if r.target not_in g.replaces do g.replaces[r.target] = make([dynamic]Replacement)
		append(&g.replaces[r.target], Replacement{r.by, r.wrap, r.provider})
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
		if _, ok := h.winners[c.target]; ok do continue
		host_diag(diags, "", c.target, "", 0, DIAG_WARN, fmt.tprintf("replacements for %s conflict (%s): choose one; until then none applies", c.target, strings.join(c.bys[:], ", ", context.temp_allocator)))
	}

	if !resolve_theme(h, g, diags) do return fail(h, g, diags, BUNDLED_PROVIDER, "", "", fmt.tprintf("no usable theme (wanted %s, then %s)", h.look, DEFAULT_LOOK))
	for vm in g.vms do if vm != nil do lua.ui_vm_set_tokens(vm, g.tokens)
	return g // ui.state: each instance's, when it first renders (state_ensure)
}

// The look's tokens in the host's appearance, checked; else the default's (with a diagnostic).
@(private)
resolve_theme :: proc(h: ^Host, g: ^Generation, diags: ^[dynamic]Diag) -> bool {
	for id, i in ([]string{h.look, DEFAULT_LOOK}) {
		if i == 1 && id == h.look do break
		ref, ok := g.themes[id]
		if !ok {
			host_diag(diags, "", "", "", 0, DIAG_WARN, fmt.tprintf("no theme %s", id))
			continue
		}
		module := ref.module
		toks, err := lua.ui_vm_theme_tokens(g.vms[ref.vm], module, h.light ? "light" : "dark", h.allocator)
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
// the new generation is committed. The failure that turns safe mode on reloads once more, at
// once, without user and mod code.
host_reload :: proc(h: ^Host, pkg: ^Package) -> bool {
	was_safe := h.safe_mode
	h.reloading += 1
	ok := reload_once(h, pkg)
	h.reloading -= 1
	if !ok && h.safe_mode && !was_safe do return host_reload(h, nil)
	return ok
}

@(private)
reload_once :: proc(h: ^Host, pkg: ^Package) -> bool {
	context.allocator = h.allocator
	if !h.probing do h.reloads += 1 // a host_load trial counts when it commits
	if pkg != nil {
		if h.has_pkg do package_destroy(&h.pkg)
		h.pkg, h.has_pkg = package_clone(pkg, h.allocator), true
		excluded_prune(h)
	}
	if !h.has_pkg do return false
	cand_diags := make([dynamic]Diag)
	defer delete(cand_diags)
	g := generation_build(h, &h.pkg, &cand_diags)
	trees: [2]uiir.Tree
	insts: [2]map[uiir.Node_Id]string
	made: [2]bool
	ok := g != nil
	if ok do for p in 0 ..< len(h.profiles) {
		if !h.profiles[p].active do continue
		t, err, failed, inst := compose(h, g, u8(p), h.profiles[p].gen + 1, &cand_diags)
		if err != "" || len(failed) > 0 {
			if h.probing do for f in failed do if f.trust != .Bundled do probe_blame(h, f.provider, f.id, f.file, cand_diags[:])
			if err != "" do host_diag(&cand_diags, "", h.root, "", 0, DIAG_ERROR, fmt.tprintf("the new tree does not validate: %s", err))
			else {uiir.tree_destroy(&t); inst_free(h, &inst)}
			ok = false
			break
		}
		trees[p], insts[p], made[p] = t, inst, true
	}
	if !ok {
		if !h.probing do h.reload_failures += 1
		for p in 0 ..< len(trees) do if made[p] {uiir.tree_destroy(&trees[p]); inst_free(h, &insts[p])}
		if g != nil do generation_destroy(h, g)
		if h.probing {
			// host_load's trial: keep the blame (a load failure names its file), touch nothing else
			if len(h.probes) == 0 do for d in cand_diags do if d.level == DIAG_ERROR && probe_untrusted(h, d.file) && d.file not_in h.excluded {
				probe_blame(h, d.provider, d.component, d.file, cand_diags[:])
				break
			}
			for d in cand_diags do diag_free(d)
			return false
		}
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
		return false
	}
	if h.probing do h.reloads += 1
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
	for p in 0 ..< len(trees) do if made[p] do profile_commit(h, u8(p), &trees[p], insts[p])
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
		profile_commit(h, u8(p), &t, nil, recovery = true)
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
