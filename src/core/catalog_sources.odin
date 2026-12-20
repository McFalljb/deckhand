package core

// The catalog's native sources (catalog_defs, tool_catalog.odin): definitions Deckhand finds in
// the harnesses' and its own places rather than in tool-catalog.json. Harness-specific by nature
// (pi's integration, Claude Code's user MCP list), so kept out of the generic resolver, which
// names no harness (w08_harness_test.odin's adapter proof).

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"

// The definitions Deckhand finds rather than the catalog holds (temp), one source per kind the
// shared skills do not cover: the bundled Crew subagent roles, Deckhand's optional pi extensions
// (their on/off is Settings' switch: the definition's default), installed Lua mods, the default
// Claude Code account's user MCP servers (Claude manages them: informational) and the shared
// AGENTS.md, plus native pi and Claude prompt files.
// The ids are a contract with the Tool Library (ui/deckhand/components/tools.lua): no catalog
// default toggle for "mcp:claude:<name>" (Claude Code manages it), and "extension:<name>" is
// switched with set_pi_extension{name} (its real on/off), never a catalog global.
catalog_native_defs :: proc(only_workspace := "", global_only := false) -> []Tool_Def {
	a := context.temp_allocator
	out := make([dynamic]Tool_Def, a)
	def :: proc(id, name, kind, owner, origin: string, default_on: bool, harnesses: ..string) -> Tool_Def {
		d := Tool_Def{id = id, name = name, kind = kind, owner = owner, origin = origin, review = "approved", default_on = default_on}
		d.harnesses = make([dynamic]string, context.temp_allocator)
		d.projects = make([dynamic]string, context.temp_allocator)
		d.models = make([dynamic]string, context.temp_allocator)
		append(&d.harnesses, ..harnesses)
		return d
	}
	profiles := subagent_load_custom_managed_profiles()
	if !global_only do append(&profiles, ..subagent_load_project_managed_profiles(only_workspace = only_workspace)[:])
	for m in SUBAGENT_ROLES do append(&profiles, subagent_load_role_profile(m))
	for p in profiles {
		id := fmt.tprintf("subagent:%s", p.role)
		if p.scope_kind == "project" do id = fmt.tprintf("profile:project:%s", p.role)
		d := def(id, p.title, "subagents", p.is_builtin ? "deckhand" : "user", p.path, true, ..p.harnesses)
		d.project = p.project_path
		append(&d.projects, ..p.projects)
		append(&out, d)
	}
	Prompt_Root :: struct {harness, ws, dir, owner: string}
	roots := make([dynamic]Prompt_Root, a)
	// Managed Deckhand library and project prompts (owner = "user", found_by_harness = false).
	append(&roots, Prompt_Root{"", "", prompt_library_dir(a), "user"})
	if !global_only do for p in state.projects {
		if p.machine != 0 || p.missing || p.temp || p.cwd == "" || show_slow_path(p.cwd) do continue
		ws, _ := filepath.clean(p.cwd, a)
		if only_workspace != "" && ws != only_workspace do continue
		append(&roots, Prompt_Root{"", ws, prompt_project_dir(ws, a), "user"})
	}
	// Native harness prompt folders remain read-only discovery (found_by_harness = true).
	for harness in ([2]string{"pi", "claude"}) {
		append(&roots, Prompt_Root{harness, "", prompt_native_dir(harness, ""), harness})
		if !global_only do for p in state.projects {
			if p.machine != 0 || p.missing || p.temp || p.cwd == "" || show_slow_path(p.cwd) do continue
			ws, _ := filepath.clean(p.cwd, a)
			if only_workspace != "" && ws != only_workspace do continue
			append(&roots, Prompt_Root{harness, ws, prompt_native_dir(harness, ws), harness})
		}
	}
	if pi := pi_integration_dir(); pi != "" do append(&roots, Prompt_Root{"pi", "", fmt.tprintf("%s/prompts", pi), "deckhand"})
	global_managed_prompts := make(map[string]bool, a)
	bundled_pi_names := make(map[string]bool, a)
	for root in roots {
		if root.dir == "" do continue
		entries, _ := fsnap_list(root.dir, a)
		for entry in entries {
			if entry.type != .Regular || !strings.has_suffix(entry.name, ".md") || strings.has_prefix(entry.name, ".") do continue
			name := strings.trim_suffix(entry.name, ".md")
			if name == "" || strings.contains_any(name, "/\\:") do continue
			is_managed := root.owner == "user"
			id := is_managed ? fmt.tprintf("prompt:%s", name) : fmt.tprintf("prompt:%s:%s", root.harness, name)
			if !catalog_id_ok(id) || settings_credential_name(entry.fullpath) || memory_is_symlink_path(entry.fullpath) do continue
			if root.owner == "deckhand" {
				bundled_pi_names[name] = true
				if global_managed_prompts[name] do continue
			}
			d := is_managed ? def(id, name, "prompts", "user", entry.fullpath, true, "pi", "claude") : def(id, name, "prompts", root.owner, entry.fullpath, true, root.harness)
			d.project = root.ws
			if is_managed && root.ws == "" do global_managed_prompts[name] = true
			append(&out, d)
		}
	}
	if len(bundled_pi_names) > 0 {
		for &d in out do if d.kind == "prompts" && (d.owner == "user" || d.owner == "pi") && bundled_pi_names[d.name] do d.shadows_bundled = true
	}
	for e in pi_integration_optional() {
		append(&out, def(fmt.tprintf("extension:%s", e.name), e.name, "extensions", "deckhand", "pi integration", e.on, "pi"))
	}
	for id, r in mod_host.mods {
		if r == nil || r.archived || !catalog_id_ok(id) do continue
		name, owner := id, "user"
		if r.has_approved {
			if r.approved.manifest.name != "" do name = r.approved.manifest.name
			if r.approved.manifest.created_by != "" do owner = r.approved.manifest.created_by
		}
		append(&out, def(fmt.tprintf("mod:%s", id), strings.clone(name, a), "mods", strings.clone(owner, a), "mods", r.has_approved && r.hold == .None))
	}
	if dir := claude_config_dir(); dir != "" {
		_, mcp, _ := claude_lists_of(dir)
		for m in mcp {
			if !catalog_id_ok(m.name) do continue
			append(&out, def(fmt.tprintf("mcp:claude:%s", m.name), m.name, "mcp", "claude", claude_account_file(dir), true, "claude"))
		}
	}
	append(&out, def("instruction:shared", "Shared AGENTS.md", "instructions", "user", "instructions", true))
	// mods are listed in a stable order (the map's is not)
	slice.sort_by(out[:], proc(x, y: Tool_Def) -> bool {
		if x.id != y.id do return x.id < y.id
		if x.project != y.project do return x.project < y.project
		return x.owner > y.owner // native pi prompts precede bundled copies
	})
	return out[:]
}

// Whether a definition requires an optional extension to register it (from the capability matrix).
catalog_required_extension :: proc(d: ^Tool_Def, harness: string) -> string {
	kind, ok := cap_kind_parse(d.kind)
	if !ok do return ""
	row, found := harness_caps_row(harness, kind)
	if !found || row.required_extension == "" do return ""
	if row.required_extension_owner != "" && d.owner != row.required_extension_owner do return ""
	return row.required_extension
}

// A single read for the whole start: staging, argv, pi resources and the
// observed digest all use the same choices. Existing exporter gates still run.
Catalog_Launch :: struct {
	workspace, harness, digest: string,
	off: map[string]bool,
	failed: bool,
}

catalog_launch :: proc(harness, cwd: string, session: ^Open_Session = nil, project_id: u64 = 0) -> (l: Catalog_Launch) {
	pid := session != nil ? session.project_id : project_id
	l.workspace, _ = catalog_workspace_key(pid)
	if l.workspace == "" && cwd != "" do l.workspace, _ = filepath.clean(cwd, context.temp_allocator)
	l.harness = harness
	l.off = make(map[string]bool, context.temp_allocator)
	f, _, _, err := catalog_load()
	if err != "" {
		l.failed = true
		return
	}
	defs := catalog_defs(&f, l.workspace)
	adapter, _ := harness_adapter_find(harness)
	active := make([dynamic]string, context.temp_allocator)
	for d in catalog_rows(defs, l.workspace) {
		r := catalog_resolve(&f, defs, {l.workspace, harness, ""}, d.id)
		if r.on do append(&active, d.id)
		// Only the library default reaches a shared profile. Native files
		// are never moved or masked to implement a Deckhand preference.
		if adapter.global_only {
			if global := catalog_resolve(&f, defs, {}, d.id); !global.on do l.off[d.id] = true
		} else if r.native && d.shadows_bundled {
			// Skip the bundled copy only; the local file belongs to the harness.
			l.off[d.id] = true
		} else if !r.on && r.source >= .Lock {
			l.off[d.id] = true
		}
		// A managed library or workspace prompt with the same name replaces the
		// harness's bundled copy (even when turned off for this project).
		if d.kind == "prompts" && d.owner == "user" && d.shadows_bundled && r.source != .Missing && r.source != .Unsupported {
			l.off[fmt.tprintf("prompt:%s:%s", harness, d.name)] = true
		}
	}
	l.digest = catalog_digest_ids(active[:])
	return
}

// The skill exporters and recall have already enforced status, file scope
// and trust. Assignment may take a skill away, never add one back.
catalog_skill_on :: proc(f: ^Catalog_File, meta: Skill_Meta, workspace, harness: string) -> bool {
	d := Tool_Def{id = fmt.tprintf("skill:%s", meta.name), kind = "skills", default_on = true, locked = meta.locked}
	if a, ok := harness_adapter_find(harness); ok && a.global_only {
		on, _ := catalog_global_on(f, &d)
		return on
	}
	return catalog_resolve(f, []Tool_Def{d}, {workspace, harness, ""}, d.id).on
}

catalog_omits :: proc(l: ^Catalog_Launch, id: string) -> bool {
	return l != nil && (l.failed || l.off[id])
}

PROMPT_MAX_BYTES :: CUSTOMIZATION_INSTRUCTION_MAX_BYTES

Managed_Prompt_File :: struct {
	name:    string, // stem without .md
	id:      string, // "prompt:<name>"
	path:    string, // verified non-symlink file path
	project: string, // "" = library; else owning workspace path
}

Prompt_Create :: struct {
	harness:    string `cmd:"red=bytes"`,
	scope:      string `cmd:"red=bytes"`,
	project_id: u64    `cmd:"omit"`,
	name:       string `cmd:"red=bytes"`,
	from:       string `cmd:"omit,red=bytes"`,
}

// Deckhand's managed global prompt folder: <notes_root>/instructions/prompts
// (never <notes_root>/prompts/, which holds Atlas's protected review.md).
prompt_library_dir :: proc(allocator := context.temp_allocator) -> string {
	notes_root := memory_notes_root_dir(context.temp_allocator)
	if notes_root == "" || customization_path_has_dotdot(notes_root) || memory_is_symlink_path(notes_root) do return ""
	real_notes := strings.trim_right(fs_real_resolve(notes_root), "/")
	if real_notes == "" || memory_is_symlink_path(real_notes) do return ""
	idir := fmt.tprintf("%s/instructions", real_notes)
	pdir := fmt.tprintf("%s/prompts", idir)
	if memory_is_symlink_path(idir) || memory_is_symlink_path(pdir) ||
	   path_has_symlink_ancestor(pdir, stop_at_home = false) || customization_is_agy_profile_path(pdir) {
		return ""
	}
	return strings.clone(pdir, allocator)
}

// Deckhand's managed project prompt folder: <project>/.deckhand/prompts
// (mirrors project Crew profiles at <project>/.deckhand/agents/).
prompt_project_dir :: proc(ws: string, allocator := context.temp_allocator) -> string {
	if ws == "" || customization_path_has_dotdot(ws) || memory_is_symlink_path(ws) do return ""
	real_ws := strings.trim_right(fs_real_resolve(ws), "/")
	if real_ws == "" || memory_is_symlink_path(real_ws) do return ""
	dh := fmt.tprintf("%s/.deckhand", real_ws)
	pdir := fmt.tprintf("%s/prompts", dh)
	if memory_is_symlink_path(dh) || memory_is_symlink_path(pdir) ||
	   path_has_symlink_ancestor(pdir, stop_at_home = false) || customization_is_agy_profile_path(pdir) {
		return ""
	}
	return strings.clone(pdir, allocator)
}

// Read-only discovery roots for harness-native prompt folders (never written to by prompt_create).
prompt_native_dir :: proc(harness, ws: string) -> string {
	base, folder := "", ""
	if harness == "pi" {
		base, folder = pi_agent_dir(), "prompts"
		if customization_home_override != "" do base = fmt.tprintf("%s/.pi/agent", customization_home_dir())
		if ws != "" do base = fmt.tprintf("%s/.pi", ws)
	} else if harness == "claude" {
		base, folder = claude_config_dir(), "commands"
		if customization_home_override != "" do base = fmt.tprintf("%s/.claude", customization_home_dir())
		if ws != "" do base = fmt.tprintf("%s/.claude", ws)
	}
	if base == "" || customization_path_has_dotdot(base) do return ""
	dir := fmt.tprintf("%s/%s", base, folder)
	if path_has_symlink_ancestor(dir) || customization_is_agy_profile_path(dir) do return ""
	return dir
}

@(private = "file")
prompt_registered_project_dir :: proc(ws: string, allocator := context.temp_allocator) -> (dir, proj_ws: string) {
	if ws == "" do return "", ""
	clean_ws, _ := filepath.clean(ws, context.temp_allocator)
	clean_ws = strings.trim_right(clean_ws, "/")
	real_ws := strings.trim_right(fs_real(clean_ws), "/")
	for p in state.projects {
		if p.machine != 0 || p.missing || p.temp || p.cwd == "" || show_slow_path(p.cwd) do continue
		p_clean, _ := filepath.clean(p.cwd, context.temp_allocator)
		p_clean = strings.trim_right(p_clean, "/")
		if p_clean == "" do continue
		p_real := strings.trim_right(fs_real(p_clean), "/")
		if clean_ws == p_clean || (p_real != "" && (clean_ws == p_real || (real_ws != "" && real_ws == p_real))) {
			return prompt_project_dir(p_clean, allocator), strings.clone(p_clean, allocator)
		}
	}
	return "", ""
}

@(private = "file")
prompts_scan_managed_dir :: proc(dir, project: string, dest: ^map[string]Managed_Prompt_File, allocator := context.temp_allocator) {
	if dir == "" do return
	parent := filepath.dir(dir)
	if memory_is_symlink_path(parent) || memory_is_symlink_path(dir) do return
	p_ok, p_dev, p_ino := subagent_verify_dir_nofollow(parent)
	if !p_ok do return
	d_ok, d_dev, d_ino := subagent_verify_dir_nofollow(dir)
	if !d_ok do return
	entries, derr := os.read_all_directory_by_path(fio(dir), context.temp_allocator)
	if derr != nil do return
	names := make([dynamic]string, 0, len(entries), context.temp_allocator)
	for e in entries {
		if e.name == "" || strings.has_prefix(e.name, ".") || !strings.has_suffix(e.name, ".md") do continue
		stem := strings.trim_suffix(e.name, ".md")
		if stem == "" || strings.contains_any(stem, "/\\:") do continue
		id := fmt.tprintf("prompt:%s", stem)
		if !catalog_id_ok(id) do continue
		append(&names, e.name)
	}
	slice.sort(names[:])
	for name in names {
		stem := strings.trim_suffix(name, ".md")
		full := fmt.tprintf("%s/%s", dir, name)
		if settings_credential_name(full) || settings_credential(full) do continue
		if memory_is_symlink_path(full) || path_has_symlink_ancestor(full, stop_at_home = false) do continue
		if path_kind(full) != .File do continue
		p_ok2, p_dev2, p_ino2 := subagent_verify_dir_nofollow(parent)
		d_ok2, d_dev2, d_ino2 := subagent_verify_dir_nofollow(dir)
		if !p_ok2 || !d_ok2 || p_dev2 != p_dev || p_ino2 != p_ino || d_dev2 != d_dev || d_ino2 != d_ino do break
		dest[stem] = Managed_Prompt_File{
			name    = strings.clone(stem, allocator),
			id      = fmt.aprintf("prompt:%s", stem, allocator = allocator),
			path    = strings.clone(full, allocator),
			project = strings.clone(project, allocator),
		}
	}
}

// Returns active managed library/project prompts to deliver at launch for `harness` ("pi" | "claude").
// Project prompts in registered permanent projects override same-named library prompts;
// catalog_omits(tools, id) filters out prompts turned off globally or for the owning project.
prompts_launch_files_for :: proc(harness, cwd: string, tools: ^Catalog_Launch = nil, allocator := context.temp_allocator) -> []Managed_Prompt_File {
	if harness != "pi" && harness != "claude" do return nil
	if tools != nil && tools.failed do return nil
	ws := ""
	if tools != nil && tools.workspace != "" {
		ws = tools.workspace
	} else if cwd != "" {
		ws, _ = filepath.clean(cwd, context.temp_allocator)
	}
	by_name := make(map[string]Managed_Prompt_File, 8, context.temp_allocator)
	prompts_scan_managed_dir(prompt_library_dir(context.temp_allocator), "", &by_name, allocator)
	if pdir, pws := prompt_registered_project_dir(ws, context.temp_allocator); pdir != "" {
		prompts_scan_managed_dir(pdir, pws, &by_name, allocator)
	}
	if len(by_name) == 0 do return nil
	names := make([dynamic]string, 0, len(by_name), context.temp_allocator)
	for name in by_name do append(&names, name)
	slice.sort(names[:])
	out := make([dynamic]Managed_Prompt_File, 0, len(names), allocator)
	for name in names {
		entry := by_name[name]
		if catalog_omits(tools, entry.id) do continue
		append(&out, entry)
	}
	return out[:]
}

// Reads active managed library/project prompts for Claude Code plugin staging (`commands/<name>.md`)
// using O_NOFOLLOW bounded reads, omitting any symlinked, unreadable, or toggled-off prompt.
@(private = "package")
prompts_export_claude_commands :: proc(project_cwd: string = "", allocator := context.temp_allocator, tools: ^Catalog_Launch = nil) -> [dynamic]Subagent_Staged_File {
	prompts := prompts_launch_files_for("claude", project_cwd, tools, context.temp_allocator)
	out := make([dynamic]Subagent_Staged_File, 0, len(prompts), allocator)
	for pf in prompts {
		if memory_is_symlink_path(pf.path) || settings_credential_name(pf.path) || settings_credential(pf.path) do continue
		raw, _, exists, rerr := subagent_read_file_bounded_nofollow(pf.path, PROMPT_MAX_BYTES, context.temp_allocator)
		if rerr != "" || !exists do continue
		append(&out, Subagent_Staged_File{
			rel  = fmt.aprintf("commands/%s.md", pf.name, allocator = allocator),
			data = strings.clone(raw, allocator),
			exec = false,
		})
	}
	return out
}

prompt_create_apply :: proc(c: Prompt_Create, caller: Caller) -> (Result, bool) {
	if !customization_caller_may_mutate(caller) do return fail("local user only"), false
	if !subagent_slug_valid(c.name) do return fail("invalid prompt name"), false
	if c.harness != "pi" && c.harness != "claude" do return fail("expected pi or claude and a safe prompt folder"), false
	if c.scope != (c.project_id == 0 ? "global" : "project") do return fail("project scope requires a project id, global scope none"), false
	ws, err := catalog_workspace_key(c.project_id)
	if err != "" do return fail(err), false
	if ws != "" && (find_project(c.project_id).temp || !os.is_dir(ws)) do return fail("not a permanent project folder"), false
	dir := ws == "" ? prompt_library_dir() : prompt_project_dir(ws)
	if dir == "" do return fail("expected pi or claude and a safe prompt folder"), false
	path := fmt.tprintf("%s/%s.md", dir, c.name)
	if memory_is_symlink_path(path) || settings_credential_name(path) || doc_bundled(path) do return fail("prompt already exists or name is reserved"), false
	body := ""
	if c.from != "" {
		// The only bundled prompt source is the pi integration. Resolve
		// its catalog id here, never accept a caller-supplied source path.
		pi := pi_integration_dir()
		if c.scope != "global" || c.harness != "pi" || c.from != fmt.tprintf("prompt:pi:%s", c.name) || pi == "" do return fail("expected a bundled pi prompt with the same name"), false
		source := fmt.tprintf("%s/prompts/%s.md", pi, c.name)
		if memory_is_symlink_path(source) || !within(fs_real(source), fs_real(pi)) do return fail("not a bundled prompt"), false
		data, _, refused := doc_disk_read(source, context.temp_allocator)
		if refused != "" do return fail(refused), false
		body = string(data)
		if os.is_file(path) {
			b := strings.builder_make(context.temp_allocator)
			strings.write_string(&b, `{"path":`)
			json_quote(&b, path)
			strings.write_byte(&b, '}')
			return {error = "You already have a copy", data = strings.to_string(b)}, false
		}
	}
	if os.exists(path) do return fail("prompt already exists or name is reserved"), false
	cid, why := ledger_commit_files([]Ledger_File_Edit{{
		root = dir, after = body,
		item = {id = fmt.tprintf("prompt:%s:%s", customization_sha256_hex(ws)[:16], c.name), kind = .Prompt, path = path,
		        who = customization_ledger_who(caller), why = "create prompt", diff_summary = c.name},
	}})
	if why != "" do return fail(why), false
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"change_id":%d,"path":`, cid)
	json_quote(&b, path)
	changed := false
	if c.from != "" {
		// Commit first. A missing window cannot undo a successful creation.
		doc: Doc_Id
		if tab_host_up() {
			r, ch := tab_host_apply(Open_File{path = path, background = true}, caller, 0)
			changed = ch
			if d := doc_by_key({path = fs_real(path)}); r.ok && d != nil do doc = d.id
		}
		fmt.sbprintf(&b, `,"doc_id":%d`, doc)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, changed
}
