package uilua

// Authoring (W13, docs/UI-API.md): what the Component Explorer (ui/deckhand/components/edit_ui.lua)
// and the user's edit-reload loop need from the host.
//
// - host_inspect_components / the deck.ui.inspect() snapshot: every component with its active
//   provider, trust, source (local paths only to a local desktop client), slots, extensions,
//   competing replacements, the user's pin and its last render status; the conflicts, the
//   diagnostics, the files left out as broken, the themes and safe mode. Read-only: the snapshot
//   is a selector (SNAPSHOT_SELECTOR) a bundled select() reads, revisioned by its hash.
// - Conflict resolution: host_set_override_winner pins the provider that stands for a component
//   (deterministic: the pin, never load order), host_restore_default puts the bundled component
//   back. Both recompose at once (in an intent: at the caller's host_update) and export as one
//   flat map (host_winners_json / host_winners_load).
// - host_load: a reload that keeps going when a user or mod file is broken (a syntax or runtime
//   error, an incompatible api, a tree uiir_check refuses). Each trial is transactional
//   (reload_once); the file a failed trial blames is left out (h.excluded) with a diagnostic
//   naming its file, line and error, and the next trial composes without it, so the bundled
//   component stands in for that one component only. Nothing here writes, moves or deletes a
//   source file: the file stays byte for byte as the user left it, for them to fix.
//
// Invariant (host_authoring_check): every excluded path is a user or mod file of the package,
// every pin names a provider, and an excluded file never loaded into the current generation.

import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:hash"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import jg "../jsonguard"
import "../uiir"

// The pseudo-selector a select() that read deck.ui.inspect() depends on.
SNAPSHOT_SELECTOR :: "ui.inspect"

Excluded :: struct {
	file, provider, component, text: string, // owned
	line:                            u32,
}

Inspect_Ext :: struct {
	slot, provider: string,
	order:          i64,
}

Inspect_Replacer :: struct {
	provider, by, file: string,
	wrap:               bool,
}

Inspect_Component :: struct {
	id, provider, source, slot, winner, render, status, last_error: string,
	trust:                                                       uiir.Trust,
	overridden, restored:                                        bool,
	has_bundled:                                                 bool, // a bundled component of this id exists (Restore default can act)
	copyable:                                                    bool, // no known bundled-only dependencies
	outdated:                                                    bool, // the user copy names an older bundled source
	extensions:                                                  []Inspect_Ext,
	replacers:                                                   []Inspect_Replacer,
	diagnostics:                                                 int,
}

@(private)
excluded_free :: proc(h: ^Host, e: Excluded) {
	delete(e.file, h.allocator)
	delete(e.provider, h.allocator)
	delete(e.component, h.allocator)
	delete(e.text, h.allocator)
}

@(private)
excluded_clear :: proc(h: ^Host) {
	for k, v in h.excluded {
		delete(k, h.allocator)
		excluded_free(h, v)
	}
	clear(&h.excluded)
}

@(private)
probes_clear :: proc(h: ^Host) {
	for p in h.probes do excluded_free(h, p)
	clear(&h.probes)
}

// Drops what is left out of files no longer in the package (a mod removed, then host_reload).
@(private)
excluded_prune :: proc(h: ^Host) {
	gone := make([dynamic]string, context.temp_allocator)
	for path in h.excluded do if !probe_untrusted(h, path) do append(&gone, path)
	for path in gone {
		k, v := delete_key(&h.excluded, path)
		delete(k, h.allocator)
		excluded_free(h, v)
	}
}

// Is path a user or mod file of the package now loading?
@(private)
probe_untrusted :: proc(h: ^Host, path: string) -> bool {
	if path == "" || !h.has_pkg do return false
	for f in h.pkg.files do if f.path == path do return f.trust != .Bundled
	return false
}

// Records a failed trial's blame: the file (once), and the error the diagnostics give for it.
@(private)
probe_blame :: proc(h: ^Host, provider, component, file: string, diags: []Diag) {
	if !probe_untrusted(h, file) || file in h.excluded do return
	for p in h.probes do if p.file == file do return
	text, line := "", u32(0)
	for d in diags do if d.level == DIAG_ERROR && d.file not_in h.excluded && (d.file == file || (d.provider == provider && d.component == component && component != "")) {
		text, line = d.text, d.line
		break
	}
	if text == "" do text = fmt.tprintf("%s: failed to load", file)
	comp := component != "" ? component : default_id(file, provider)
	a := h.allocator
	append(&h.probes, Excluded{strings.clone(file, a), strings.clone(provider, a), strings.clone(comp, a), strings.clone(text, a), line})
}

// Trials host_load makes before it reloads with what it found (each leaves out at least one file;
// a trial finds every file that fails to load, then every component whose render fails).
HOST_LOAD_TRIALS_MAX :: 8

// Loads pkg (nil: the last package) leaving out each user or mod file that breaks the load,
// so the rest (and the bundled component in a broken file's place) still composes. True: a
// generation is committed. What is left out is re-decided on every host_load (the user fixed
// it); host_reload keeps leaving it out until then. The trials count no reload or failure.
host_load :: proc(h: ^Host, pkg: ^Package) -> bool {
	excluded_clear(h)
	src := pkg != nil ? pkg : (h.has_pkg ? &h.pkg : nil)
	untrusted := 0
	if src != nil do for f in src.files do if f.trust != .Bundled do untrusted += 1
	first := pkg
	for _ in 0 ..< min(untrusted, HOST_LOAD_TRIALS_MAX) {
		if h.safe_mode do break
		probes_clear(h)
		h.probing = true
		ok := reload_once(h, first)
		h.probing = false
		first = nil
		if ok do return true
		if host_load_blame_fault do probes_clear(h)
		added := 0
		for b in h.probes {
			if b.file == "" || b.file in h.excluded {
				excluded_free(h, b)
				continue
			}
			h.excluded[strings.clone(b.file, h.allocator)] = b
			added += 1
		}
		clear(&h.probes)
		if added == 0 do break
	}
	if !h.safe_mode && untrusted > 0 && first == nil && h.has_pkg {
		// the trials ran out (or found nothing more to blame): one more with what they left out;
		// still failing, every user and mod file is left out too, so the bundled UI comes up
		// (never the recovery screen because of broken untrusted files)
		probes_clear(h)
		h.probing = true
		ok := reload_once(h, nil)
		h.probing = false
		probes_clear(h)
		if ok do return true
		a := h.allocator
		for f in h.pkg.files do if f.trust != .Bundled && f.path not_in h.excluded {
			text := fmt.aprintf("%s: left out: the UI did not load with it after %d tries", f.path, HOST_LOAD_TRIALS_MAX, allocator = a)
			h.excluded[strings.clone(f.path, a)] = Excluded{strings.clone(f.path, a), strings.clone(f.provider, a), strings.clone(default_id(f.path, f.provider), a), text, 0}
		}
	}
	return host_reload(h, first)
}

// Tests: a failed trial blames no file (as a failure nothing can be blamed for).
@(private, thread_local)
host_load_blame_fault: bool

// The provider the user wants standing for component id: "" clears the pin (and a restore:
// back to the automatic rule, where competing replacements make none apply), "deckhand" the
// bundled default (host_restore_default), another provider its replacement or its override.
// False: no such provider for id in the current generation (nothing changes).
host_set_override_winner :: proc(h: ^Host, id, provider: string) -> bool {
	if id == "" do return false
	if provider == BUNDLED_PROVIDER do return host_restore_default(h, id)
	if provider != "" && h.cur != nil && !provider_offers(h.cur, id, provider) do return false
	map_drop(h, &h.chosen, id)
	if h.restored[id] {
		k, _ := delete_key(&h.restored, id)
		delete(k, h.allocator)
	}
	if provider == "" do map_drop(h, &h.winners, id)
	else do map_put(h, &h.winners, id, provider)
	recompose(h)
	return true
}

// The bundled component stands for id again (no override, no replacement), pinned so. False:
// id has no bundled component (nothing changes).
host_restore_default :: proc(h: ^Host, id: string) -> bool {
	if id == "" || (h.cur != nil && !has_bundled(h.cur, id)) do return false
	map_drop(h, &h.chosen, id)
	map_put(h, &h.winners, id, BUNDLED_PROVIDER)
	if !h.restored[id] do h.restored[strings.clone(id, h.allocator)] = true
	recompose(h)
	return true
}

// Does provider replace or override component id in g?
@(private)
provider_offers :: proc(g: ^Generation, id, provider: string) -> bool {
	if list, has := g.replaces[id]; has do for r in list do if r.provider == provider do return true
	for c in g.components do if c.id == id && c.provider == provider do return true
	return false
}

@(private)
recompose :: proc(h: ^Host) {
	if h.cur == nil do return
	mark_all_dirty(h.cur)
	if !h.in_event do host_update(h)
}

@(private)
map_drop :: proc(h: ^Host, m: ^map[string]string, k: string) {
	if _, has := m[k]; !has do return
	key, v := delete_key(m, k)
	delete(key, h.allocator)
	delete(v, h.allocator)
}

@(private)
map_put :: proc(h: ^Host, m: ^map[string]string, k, v: string) {
	if old, has := &m[k]; has {
		delete(old^, h.allocator)
		old^ = strings.clone(v, h.allocator)
	} else {
		m[strings.clone(k, h.allocator)] = strings.clone(v, h.allocator)
	}
}

// The pins as one flat map {"<component>":"<provider>"} (sorted keys): what the core saves.
host_winners_json :: proc(h: ^Host, allocator := context.allocator) -> string {
	keys := make([dynamic]string, context.temp_allocator)
	for k in h.winners do append(&keys, k)
	slice.sort(keys[:])
	b := strings.builder_make(allocator)
	strings.write_byte(&b, '{')
	for k, i in keys {
		if i > 0 do strings.write_byte(&b, ',')
		json_str(&b, k)
		strings.write_byte(&b, ':')
		json_str(&b, h.winners[k])
	}
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// Replaces the pins with a saved map (host_winners_json's); false (nothing changes) unless it
// is an object of strings. A "deckhand" pin for a component with no bundled one is dropped
// (when a generation is there to say so; else resolve ignores it).
host_winners_load :: proc(h: ^Host, text: string) -> bool {
	v, err := jg.parse_string(text, .JSON, true, context.temp_allocator)
	o, ok := v.(json.Object)
	if err != nil || !ok do return false
	for _, x in o do if _, is := x.(json.String); !is do return false
	for k, x in h.winners {
		if x == BUNDLED_PROVIDER && h.restored[k] {
			rk, _ := delete_key(&h.restored, k)
			delete(rk, h.allocator)
		}
		delete(k, h.allocator)
		delete(x, h.allocator)
	}
	clear(&h.winners)
	for k, x in o {
		p := string(x.(json.String))
		if k == "" || p == "" do continue
		if p == BUNDLED_PROVIDER && h.cur != nil && !has_bundled(h.cur, k) do continue
		map_put(h, &h.winners, k, p)
		if p == BUNDLED_PROVIDER && !h.restored[k] do h.restored[strings.clone(k, h.allocator)] = true
	}
	recompose(h)
	return true
}

// Where package files are on this machine (any may be "": unknown). Copied.
host_set_paths :: proc(h: ^Host, ui_dir, data_dir, mods_dir: string) {
	delete(h.ui_dir, h.allocator)
	delete(h.data_dir, h.allocator)
	delete(h.mods_dir, h.allocator)
	h.ui_dir = strings.clone(strings.trim_right(ui_dir, "/"), h.allocator)
	h.data_dir = strings.clone(strings.trim_right(data_dir, "/"), h.allocator)
	h.mods_dir = strings.clone(strings.trim_right(mods_dir, "/"), h.allocator)
}

// A package path's file on this machine ("" when its folder is unknown; temp).
host_source_path :: proc(h: ^Host, path: string) -> string {
	switch {
	case strings.has_prefix(path, USER_PROVIDER + "/"):
		return h.data_dir == "" ? "" : fmt.tprintf("%s/ui/%s", h.data_dir, path[len(USER_PROVIDER) + 1:])
	case strings.has_prefix(path, MODS_PREFIX + "/"):
		rest := path[len(MODS_PREFIX) + 1:]
		slash := strings.index_byte(rest, '/')
		return h.mods_dir == "" || slash <= 0 ? "" : fmt.tprintf("%s/%s/ui/%s", h.mods_dir, rest[:slash], rest[slash + 1:])
	case path != "":
		return h.ui_dir == "" ? "" : fmt.tprintf("%s/%s", h.ui_dir, path)
	}
	return ""
}

// Where the user's copy of component id goes: <data_dir>/ui/overrides/<id>.lua (temp; "": no data_dir).
host_override_path :: proc(h: ^Host, id: string) -> string {
	return h.data_dir == "" ? "" : fmt.tprintf("%s/ui/overrides/%s.lua", h.data_dir, id)
}

// The first edit of a stock component: copies its bundled source to host_override_path, only
// when no file is there yet (O_EXCL: an existing copy is the user's, kept as it is; created
// false). The copy loads at the next host_load.
host_user_copy :: proc(h: ^Host, id: string) -> (path: string, created: bool, err: string) {
	if h.cur == nil || !h.has_pkg do return "", false, "no UI loaded"
	c := find_component(h.cur, id, bundled_only = true)
	if c == nil || c.trust != .Bundled do return "", false, fmt.tprintf("no bundled component %s", id)
	if strings.contains(id, "/") || strings.has_prefix(id, ".") do return "", false, "a component id with a slash"
	file := host_package_file(h, c.file)
	if !source_copyable(h, file) do return "", false, fmt.tprintf("%s requires bundled privileges", id)
	source := fmt.tprintf("-- deckhand:copied-from %s sha256:%s\n%s", id, string(hex.encode(file.sha256[:], context.temp_allocator)), file.source)
	path = host_override_path(h, id)
	if path == "" do return "", false, "no data folder"
	for dir in ([]string{fmt.tprintf("%s/ui", h.data_dir), fmt.tprintf("%s/ui/overrides", h.data_dir)}) {
		posix.mkdir(strings.clone_to_cstring(dir, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IXGRP, .IROTH, .IXOTH})
	}
	fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR, .IRGRP, .IROTH})
	if fd < 0 {
		if posix.errno() == .EEXIST do return path, false, ""
		return path, false, fmt.tprintf("%s: cannot create", path)
	}
	defer posix.close(fd)
	for off := 0; off < len(source); {
		rest := source[off:]
		n := user_copy_fault ? -1 : posix.write(fd, raw_data(rest), uint(len(rest)))
		if n <= 0 {
			if !user_copy_fault && posix.errno() == .EINTR do continue
			// ours (O_EXCL): never leave a half-written copy to be taken for the user's
			posix.unlink(strings.clone_to_cstring(path, context.temp_allocator))
			return path, false, fmt.tprintf("%s: cannot write", path)
		}
		off += int(n)
	}
	return path, true, ""
}

// Tests: host_user_copy's write fails (a full disk).
@(private, thread_local)
user_copy_fault: bool

// Lua long strings and block comments use matching [=*[ and ]=*] delimiters.
// Zero bytes means an ordinary bracket; -1 means an unterminated literal.
@(private)
long_bracket :: proc(s: string) -> (value: string, bytes: int) {
	if len(s) == 0 || s[0] != '[' do return "", 0
	n := 1
	for n < len(s) && s[n] == '=' do n += 1
	if n == len(s) || s[n] != '[' do return "", 0
	for j := n+1; j+n < len(s); j += 1 {
		if s[j] == ']' && s[j+n] == ']' && s[j+1:j+n] == s[1:n] do return s[n+1:j], j+n+1
	}
	return "", -1
}

// Scan the literal forms used by bundled components. This is an authoring hint,
// not an authority check: the VM and dispatch still enforce trust at runtime.
@(private)
source_copyable :: proc(h: ^Host, file: ^Package_File) -> bool {
	if file == nil do return false
	s := file.source
	// Previous tokens, newest first. Skip whitespace and line comments, but
	// keep quoted strings intact (e.g. the slot name "picker.library").
	word :: proc(c: u8) -> bool {return c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '_'}
	prev: [5]string
	after_command := false
	for i := 0; i < len(s); {
		start, c := i, s[i]
		i += 1
		if c <= ' ' do continue
		if c == '-' && i < len(s) && s[i] == '-' {
			i += 1
			_, size := long_bracket(s[i:])
			if size < 0 do return false
			i += size
			if size == 0 do for i < len(s) && s[i] != '\n' && s[i] != '\r' do i += 1
			continue
		}
		// A literal followed by an operator is still a dynamic command.
		if after_command && c != ',' && c != ')' do return false
		after_command = prev[0] == "(" && prev[1] == "act" && prev[2] == "." && prev[3] == "deck"
		value, size := long_bracket(s[start:])
		if size < 0 do return false
		if c == '"' || c == '\'' || size > 0 {
			if size > 0 {
				i = start + size
			} else {
				for i < len(s) && s[i] != c {
					if s[i] == '\\' && i+1 < len(s) do i += 1
					i += 1
				}
				if i == len(s) do return false
				value = s[start+1:i]
				i += 1
			}
			if prev[0] == "=" && prev[1] == "kind" && value == "native" do return false
			if prev[0] == "(" && prev[1] == "native" do return false
			if after_command {
				allowed := h.user_command_ok != nil ? h.user_command_ok(value) : h.user_commands[value]
				if !allowed do return false
			}
		} else if after_command {
			return false
		} else if c == '=' {
			if i < len(s) && s[i] == '=' {
				i += 1
			} else if prev[1] != "local" {
				switch prev[0] {
				case "shortcut", "save_key", "file_keys", "replace_parent", "accept_files", "on_drag": return false
				}
			}
		} else if c == '(' || c == '{' {
			if prev == ([5]string{"after", ".", "timer", ".", "deck"}) do return false
			if prev[1] == "." && prev[2] == "ui" {
				if prev[0] == "native" do return false
				if (prev[0] == "inspect" || prev[0] == "choose") && prev[3] == "." && prev[4] == "deck" do return false
			}
		} else if word(c) {
			for i < len(s) && word(s[i]) do i += 1
			if prev[0] == "." && slice.contains(BUNDLED_ONLY_SELECTORS[:], s[start:i]) do return false
		}
		prev = {s[start:i], prev[0], prev[1], prev[2], prev[3]}
	}
	return true
}

@(private)
host_package_file :: proc(h: ^Host, path: string) -> ^Package_File {
	if h.has_pkg do for &f in h.pkg.files do if f.path == path do return &f
	return nil
}

@(private)
copy_outdated :: proc(id: string, bundled, user: ^Package_File) -> bool {
	if bundled == nil || user == nil do return false
	prefix := fmt.tprintf("-- deckhand:copied-from %s sha256:", id)
	if !strings.has_prefix(user.source, prefix) do return false
	rest := user.source[len(prefix):]
	line, _ := strings.split_by_byte_iterator(&rest, '\n')
	line = strings.trim_suffix(line, "\r")
	if len(line) != 64 || strings.trim(line, "0123456789abcdefABCDEF") != "" do return false
	return !strings.equal_fold(line, string(hex.encode(bundled.sha256[:], context.temp_allocator)))
}

// Every component of the generation compose is placing (else the current one), by id (temp).
host_inspect_components :: proc(h: ^Host) -> []Inspect_Component {
	g := h.composing != nil ? h.composing : h.cur
	if g == nil do return nil
	diags := h.compose_diags != nil ? h.compose_diags[:] : h.diags[:]
	ids := make([dynamic]string, context.temp_allocator)
	for c in g.components {
		known := false
		for x in ids do if x == c.id do known = true
		if !known do append(&ids, c.id)
	}
	slice.sort(ids[:])
	out := make([]Inspect_Component, len(ids), context.temp_allocator)
	for id, i in ids {
		ic := &out[i]
		ic.id = id
		base := find_component(g, id, bundled_only = true)
		has_bundled := base != nil && base.trust == .Bundled
		ic.has_bundled = has_bundled
		for c in g.components do if c.id == id && c.trust != .Bundled && has_bundled do ic.overridden = true
		ic.restored = h.restored[id]
		ic.winner = h.winners[id] or_else ""
		active := resolve(h, g, id)
		if active == nil do active = find_component(g, id) // (never: id is one of g's)
		if by, _, _, ok := replacement_for(h, g, id); ok {
			if r := resolve(h, g, by); r != nil do active = r
		}
		if has_bundled {
			file := host_package_file(h, base.file)
			ic.copyable = source_copyable(h, file)
			if active.trust == .User && ic.overridden {
				ic.outdated = copy_outdated(id, file, host_package_file(h, active.file))
			}
		}
		ic.provider, ic.trust, ic.source, ic.slot = active.provider, active.trust, active.file, active.slot
		exts := make([dynamic]Inspect_Ext, context.temp_allocator)
		if active.slot != "" do append(&exts, Inspect_Ext{active.slot, active.provider, active.order})
		for vm in g.vms do if vm != nil do for e in vm.extends do if e.component == id do append(&exts, Inspect_Ext{e.slot, e.provider, e.order})
		ic.extensions = exts[:]
		reps := make([dynamic]Inspect_Replacer, context.temp_allocator)
		for vm in g.vms do if vm != nil do for r in vm.replaces do if r.target == id && find_component(g, r.by) != nil {
			append(&reps, Inspect_Replacer{r.provider, r.by, r.file, r.wrap})
		}
		ic.replacers = reps[:]
		ic.render = "idle"
		for &m in g.units do for _, u in m do if u.component == active.id {
			if u.failed do ic.render = "failed"
			else if u.ok && ic.render != "failed" do ic.render = "ok"
		}
		for d in diags do if d.component == id {
			ic.diagnostics += 1
			if d.level == DIAG_ERROR do ic.last_error = d.text
		}
		for _, e in h.excluded do if e.component == id {
			ic.diagnostics += 1
			ic.last_error = e.text
		}
		distinct_ := 0
		for r, j in ic.replacers {
			dup := false
			for q in ic.replacers[:j] do if q.provider == r.provider do dup = true
			if !dup do distinct_ += 1
		}
		_, pinned := h.winners[id]
		_, chosen := h.chosen[id]
		switch {
		case ic.last_error != "" || ic.render == "failed": ic.status = "error"
		case distinct_ >= 2 && !pinned && !chosen && !ic.restored: ic.status = "conflict"
		case !has_bundled: ic.status = "added"
		case active.trust != .Bundled: ic.status = "modified"
		case: ic.status = "bundled"
		}
	}
	return out
}

DIAG_LEVEL_NAMES := [?]string{"info", "warn", "error"}

// The deck.ui.inspect() snapshot (temp JSON). redact: a web or compact client, which gets
// file names, never this machine's paths (no source, path or override_path).
inspect_snapshot_json :: proc(h: ^Host, redact: bool) -> string {
	g := h.composing != nil ? h.composing : h.cur
	diags := h.compose_diags != nil ? h.compose_diags[:] : h.diags[:]
	b := strings.builder_make(context.temp_allocator)
	base :: proc(p: string) -> string {return p[strings.last_index_byte(p, '/') + 1:]}
	file_fields :: proc(h: ^Host, b: ^strings.Builder, file: string, redact: bool) {
		strings.write_string(b, `"name":`)
		json_str(b, base(file))
		if !redact && file != "" {
			strings.write_string(b, `,"source":`)
			json_str(b, file)
			if p := host_source_path(h, file); p != "" {
				strings.write_string(b, `,"path":`)
				json_str(b, p)
			}
		}
	}
	strings.write_string(&b, `{"components":[`)
	for c, i in host_inspect_components(h) {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`)
		json_str(&b, c.id)
		strings.write_string(&b, `,"provider":`)
		json_str(&b, c.provider)
		strings.write_string(&b, `,"trust":`)
		json_str(&b, uiir.TRUST_NAMES[c.trust])
		strings.write_string(&b, `,"status":`)
		json_str(&b, c.status)
		strings.write_string(&b, `,"render":`)
		json_str(&b, c.render)
		strings.write_string(&b, `,"slot":`)
		json_str(&b, c.slot)
		strings.write_string(&b, `,"winner":`)
		json_str(&b, c.winner)
		fmt.sbprintf(&b, `,"overridden":%v,"restored":%v,"has_bundled":%v,"copyable":%v,"outdated":%v,"diagnostics":%d,"last_error":`, c.overridden, c.restored, c.has_bundled, c.copyable, c.outdated, c.diagnostics)
		json_str(&b, c.last_error)
		strings.write_byte(&b, ',')
		file_fields(h, &b, c.source, redact)
		if !redact && c.trust == .Bundled {
			if p := host_override_path(h, c.id); p != "" {
				strings.write_string(&b, `,"override_path":`)
				json_str(&b, p)
			}
		}
		strings.write_string(&b, `,"extensions":[`)
		for e, j in c.extensions {
			if j > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"slot":`)
			json_str(&b, e.slot)
			strings.write_string(&b, `,"provider":`)
			json_str(&b, e.provider)
			fmt.sbprintf(&b, `,"order":%d}}`, e.order)
		}
		strings.write_string(&b, `],"replacers":[`)
		for r, j in c.replacers {
			if j > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"provider":`)
			json_str(&b, r.provider)
			strings.write_string(&b, `,"by":`)
			json_str(&b, r.by)
			fmt.sbprintf(&b, `,"wrap":%v}}`, r.wrap)
		}
		strings.write_string(&b, "]}")
	}
	strings.write_string(&b, `],"conflicts":[`)
	if g != nil {
		n := 0
		for c in g.conflicts {
			if len(c.bys) < 2 do continue
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			strings.write_string(&b, `{"component":`)
			json_str(&b, c.target)
			strings.write_string(&b, `,"winner":`)
			json_str(&b, h.winners[c.target] or_else "")
			fmt.sbprintf(&b, `,"has_bundled":%v`, has_bundled(g, c.target))
			strings.write_string(&b, `,"candidates":[`)
			k := 0
			for r in g.replaces[c.target] or_else nil {
				if k > 0 do strings.write_byte(&b, ',')
				k += 1
				strings.write_string(&b, `{"provider":`)
				json_str(&b, r.provider)
				strings.write_string(&b, `,"by":`)
				json_str(&b, r.by)
				strings.write_byte(&b, '}')
			}
			strings.write_string(&b, "]}")
		}
	}
	strings.write_string(&b, `],"diagnostics":[`)
	for d, i in diags {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"provider":`)
		json_str(&b, d.provider)
		strings.write_string(&b, `,"component":`)
		json_str(&b, d.component)
		fmt.sbprintf(&b, `,"line":%d,"level":`, d.line)
		json_str(&b, DIAG_LEVEL_NAMES[min(int(d.level), len(DIAG_LEVEL_NAMES) - 1)])
		strings.write_string(&b, `,"text":`)
		json_str(&b, d.text)
		strings.write_byte(&b, ',')
		file_fields(h, &b, d.file, redact)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `],"broken":[`)
	keys := make([dynamic]string, context.temp_allocator)
	for k in h.excluded do append(&keys, k)
	slice.sort(keys[:])
	for k, i in keys {
		e := h.excluded[k]
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"provider":`)
		json_str(&b, e.provider)
		strings.write_string(&b, `,"component":`)
		json_str(&b, e.component)
		fmt.sbprintf(&b, `,"line":%d,"text":`, e.line)
		json_str(&b, e.text)
		// what stands in meanwhile: the bundled component, when there is one
		strings.write_string(&b, g != nil && has_bundled(g, e.component) ? `,"fallback":"bundled",` : `,"fallback":"none",`)
		file_fields(h, &b, e.file, redact)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `],"themes":[`)
	if g != nil {
		ts := make([dynamic]string, context.temp_allocator)
		for k in g.themes do append(&ts, k)
		slice.sort(ts[:])
		for x, i in ts {
			if i > 0 do strings.write_byte(&b, ',')
			json_str(&b, x)
		}
	}
	strings.write_string(&b, `],"active_theme":`)
	json_str(&b, g != nil ? g.look : "")
	fmt.sbprintf(&b, `,"safe_mode":%v,"local":%v}}`, h.safe_mode, !redact)
	return strings.to_string(b)
}

// Bumps the snapshot's revision when what it says changed (the selects that read it re-run).
// Built only while a unit of g reads it; with no reader the hash is forgotten, so the first
// refresh with one bumps the revision (whatever it read then is re-read).
@(private)
inspect_refresh :: proc(h: ^Host, g: ^Generation) {
	read := false
	for &m in g.units do for _, u in m do if SNAPSHOT_SELECTOR in u.deps {read = true; break}
	if !read {
		h.inspect_hash = 0
		return
	}
	h.inspect_builds += 1
	x := hash.fnv64a(transmute([]u8)inspect_snapshot_json(h, false))
	if x == h.inspect_hash do return
	h.inspect_hash = x
	h.rev_counter += 1
	h.inspect_rev = h.rev_counter
}

// The authoring invariants (tests and simulations run it after every step).
host_authoring_check :: proc(h: ^Host) {
	for path, e in h.excluded {
		assert(path == e.file, "an excluded entry keyed by its own file")
		assert(e.provider != BUNDLED_PROVIDER, "a bundled file is never left out")
		if h.has_pkg {
			found := false
			for f in h.pkg.files do if f.path == path {found = true; assert(f.trust != .Bundled, "only user and mod files are left out")}
			assert(found, "an excluded file is in the package")
		}
		if h.cur != nil do for c in h.cur.components do assert(c.file != path, "an excluded file never loads")
	}
	for k, v in h.winners do assert(k != "" && v != "", "a pin names a component and a provider")
}
