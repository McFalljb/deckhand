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
import "core:sys/posix"

// The definitions Deckhand finds rather than the catalog holds (temp), one source per kind the
// shared skills do not cover: the bundled Crew subagent roles, Deckhand's optional pi extensions
// (their on/off is Settings' switch: the definition's default), installed Lua mods, the default
// Claude Code account's user MCP servers (Claude manages them: informational) and the shared
// AGENTS.md, plus native pi and Claude prompt files.
// The ids are a contract with the Tool Library (ui/deckhand/components/tools.lua): no catalog
// default toggle for "mcp:claude:<name>" (Claude Code manages it), and "extension:<name>" is
// switched with set_pi_extension{name} (its real on/off), never a catalog global.
catalog_native_defs :: proc(only_workspace := "", global_only := false, use_discovery_cache := false, only_prompt_harness := "") -> []Tool_Def {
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
	managed_roots := make([dynamic]Prompt_Root, a)
	// Managed Deckhand library and project prompts (owner = "user", found_by_harness = false).
	append(&managed_roots, Prompt_Root{"", "", prompt_library_dir(a), "user"})
	if !global_only do for p in state.projects {
		if p.machine != 0 || p.missing || p.temp || p.cwd == "" || show_slow_path(p.cwd) do continue
		ws, _ := filepath.clean(p.cwd, a)
		if only_workspace != "" && ws != only_workspace do continue
		append(&managed_roots, Prompt_Root{"", ws, prompt_project_dir(ws, a), "user"})
	}
	global_managed_prompts := make(map[string]bool, a)
	bundled_pi_names := make(map[string]bool, a)
	for root in managed_roots {
		if root.dir == "" do continue
		entries, _ := fsnap_list(root.dir, a)
		for entry in entries {
			if entry.type != .Regular || !strings.has_suffix(entry.name, ".md") || strings.has_prefix(entry.name, ".") do continue
			name := strings.trim_suffix(entry.name, ".md")
			if name == "" || strings.contains_any(name, "/\\:") do continue
			id := fmt.tprintf("prompt:%s", name)
			if !catalog_id_ok(id) || settings_credential_name(entry.fullpath) do continue
			_, is_link, stamp := path_lstat(entry.fullpath)
			if is_link || stamp.size > PROMPT_MAX_BYTES do continue
			d := def(id, name, "prompts", "user", entry.fullpath, true, "pi", "claude")
			d.project = root.ws
			if root.ws == "" do global_managed_prompts[name] = true
			append(&out, d)
		}
	}
	for bp in pi_integration_bundled_prompts(a) {
		id := fmt.tprintf("prompt:pi:%s", bp.name)
		if !catalog_id_ok(id) do continue
		bundled_pi_names[bp.name] = true
		if global_managed_prompts[bp.name] do continue
		d := def(id, bp.name, "prompts", "deckhand", bp.fullpath, true, "pi")
		d.managed_shadow_id = fmt.tprintf("prompt:%s", bp.name)
		append(&out, d)
	}
	if use_discovery_cache {
		cached_prompts, _ := discovery_cached_prompts(only_workspace, global_only, a)
		for cp_item in cached_prompts {
			if only_prompt_harness != "" && cp_item.harness != only_prompt_harness do continue
			d := def(cp_item.id, cp_item.name, "prompts", cp_item.owner, cp_item.origin, true, cp_item.harness)
			d.project = cp_item.project
			append(&out, d)
		}
	} else {
		roots := make([dynamic]Prompt_Root, a)
		for h in Harness {
			if harness_spec(h).native.prompts == "" do continue
			harness := harness_id(h)
			if only_prompt_harness != "" && harness != only_prompt_harness do continue
			append(&roots, Prompt_Root{harness, "", prompt_native_dir(harness, ""), harness})
			if !global_only do for p in state.projects {
				if p.machine != 0 || p.missing || p.temp || p.cwd == "" || show_slow_path(p.cwd) do continue
				ws, _ := filepath.clean(p.cwd, a)
				if only_workspace != "" && ws != only_workspace do continue
				append(&roots, Prompt_Root{harness, ws, prompt_native_dir(harness, ws), harness})
			}
		}
		for root in roots {
			if root.dir == "" do continue
			entries, _ := os.read_all_directory_by_path(fio(root.dir), a)
			for entry in entries {
				if entry.type != .Regular || !strings.has_suffix(entry.name, ".md") || strings.has_prefix(entry.name, ".") do continue
				name := strings.trim_suffix(entry.name, ".md")
				if name == "" || strings.contains_any(name, "/\\:") do continue
				id := fmt.tprintf("prompt:%s:%s", root.harness, name)
				if !catalog_id_ok(id) || settings_credential_name(entry.fullpath) do continue
				_, is_link, _ := path_lstat(entry.fullpath)
				if is_link do continue
				d := def(id, name, "prompts", root.owner, entry.fullpath, true, root.harness)
				d.project = root.ws
				append(&out, d)
			}
		}
	}
	if len(bundled_pi_names) > 0 {
		for &d in out do if d.kind == "prompts" && bundled_pi_names[d.name] {
			if d.owner == "pi" || (d.owner == "user" && global_managed_prompts[d.name]) do d.shadows_bundled = true
		}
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
	off:                  map[string]bool,
	managed_only:         bool,
	managed_only_default: bool,
	failed:               bool,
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
	defs := catalog_defs(&f, l.workspace, only_prompt_harness = harness)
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
		} else if !r.on && (r.source >= .Lock || (r.source == .Restricted && d.managed_shadow_id != "")) {
			l.off[d.id] = true
		}
		// Global managed prompts replace the bundled copy at discovery (omitted from defs);
		// tell pi to suppress the bundled file on disk so only the managed copy can run.
		if d.kind == "prompts" && d.owner == "user" && d.shadows_bundled && harness == "pi" {
			l.off[fmt.tprintf("prompt:pi:%s", d.name)] = true
		}
	}
	l.managed_only_default = f.managed_only
	l.managed_only = catalog_managed_only_effective(&f, l.workspace, harness)
	l.digest = catalog_digest_ids(active[:], l.managed_only, catalog_managed_only_tracks_default(harness) && l.managed_only_default)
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
PROMPT_WORKSPACE_SCOPE :: "\x00workspace:"

Managed_Prompt_File :: struct {
	name:    string, // stem without .md
	id:      string, // "prompt:<name>"
	path:    string, // verified non-symlink file path
	project: string, // "" = library; else owning workspace path
	body:    string, // populated only when read_body = true (FD-anchored openat read)
}

// Resolves the owning project workspace root for a session (matching catalog_launch):
// a session owned by a registered project resolves to that project's cleaned cwd, even when
// the tab runs in a worktree or alternate checkout.
@(private = "package")
session_prompt_workspace :: proc(s: ^Open_Session, fallback_cwd := "", allocator := context.temp_allocator) -> string {
	if s != nil && s.project_id != 0 {
		if ws, err := catalog_workspace_key(s.project_id); err == "" && ws != "" {
			return strings.clone(ws, allocator)
		}
	}
	cwd := fallback_cwd
	if cwd == "" && s != nil do cwd = s.cwd
	if cwd == "" do return ""
	clean, _ := filepath.clean(cwd, context.temp_allocator)
	return strings.clone(clean, allocator)
}

Prompt_Create :: struct {
	harness:    string `cmd:"red=bytes"`,
	scope:      string `cmd:"red=bytes"`,
	project_id: u64    `cmd:"omit"`,
	name:       string `cmd:"red=bytes"`,
	from:       string `cmd:"omit,red=bytes"`,
	confirm:    string `cmd:"omit,red=token"`,
}

// Lexically cleans an absolute path and normalizes ONLY macOS's root OS symlinks
// (/tmp -> /private/tmp, /var -> /private/var). Never follows or canonicalizes any
// user-controlled path component.
@(private = "package")
prompt_normalize_platform_prefix :: proc(path: string, allocator := context.temp_allocator) -> string {
	if path == "" || !strings.has_prefix(path, "/") || strings.index_byte(path, 0) >= 0 || customization_path_has_dotdot(path) {
		return ""
	}
	clean, _ := filepath.clean(path, context.temp_allocator)
	clean = strings.trim_right(clean, "/")
	if clean == "" || !strings.has_prefix(clean, "/") do return ""
	when ODIN_OS == .Darwin {
		if clean == "/tmp" do return strings.clone("/private/tmp", allocator)
		if strings.has_prefix(clean, "/tmp/") do return fmt.aprintf("/private%s", clean, allocator = allocator)
		if clean == "/var" do return strings.clone("/private/var", allocator)
		if strings.has_prefix(clean, "/var/") do return fmt.aprintf("/private%s", clean, allocator = allocator)
	}
	return strings.clone(clean, allocator)
}

// Deckhand's managed global prompt folder: <notes_root>/instructions/prompts
// (never <notes_root>/prompts/, which holds Atlas's protected review.md).
prompt_library_dir :: proc(allocator := context.temp_allocator) -> string {
	notes_root := prompt_normalize_platform_prefix(memory_notes_root_dir(context.temp_allocator))
	if notes_root == "" do return ""
	pdir := fmt.tprintf("%s/instructions/prompts", notes_root)
	if path_has_symlink_ancestor(pdir, stop_at_home = false) || customization_is_agy_profile_path(pdir) {
		return ""
	}
	return strings.clone(pdir, allocator)
}

// Deckhand's managed project prompt folder: <project>/.deckhand/prompts
// (mirrors project Crew profiles at <project>/.deckhand/agents/).
prompt_project_dir :: proc(ws: string, allocator := context.temp_allocator) -> string {
	clean_ws := prompt_normalize_platform_prefix(ws)
	if clean_ws == "" do return ""
	pdir := fmt.tprintf("%s/.deckhand/prompts", clean_ws)
	if path_has_symlink_ancestor(pdir, stop_at_home = false) || customization_is_agy_profile_path(pdir) {
		return ""
	}
	return strings.clone(pdir, allocator)
}

// Pure candidate native prompt folder path (no disk lstat/fs_real; caller validates symlinks/agy).
@(private = "package")
prompt_dir_raw :: proc(harness, ws, home: string) -> string {
	h, ok := harness_from_id(harness)
	if !ok do return ""
	spec := harness_spec(h)
	folder := spec.native.prompts
	if folder == "" do return ""
	base := spec.accounts.default_home()
	if customization_home_override != "" do base = fmt.tprintf("%s/%s", home, spec.native.home)
	if ws != "" do base = fmt.tprintf("%s/%s", ws, spec.native.project_prompts)
	if base == "" || customization_path_has_dotdot(base) do return ""
	return fmt.tprintf("%s/%s", base, folder)
}

// Read-only discovery roots for harness-native prompt folders (never written to by prompt_create).
prompt_native_dir :: proc(harness, ws: string) -> string {
	dir := prompt_dir_raw(harness, ws, customization_home_dir(context.temp_allocator))
	if dir == "" || path_has_symlink_ancestor(dir) || customization_is_agy_profile_path(dir) do return ""
	return dir
}

@(private = "file")
prompt_registered_project_dir :: proc(ws: string, allocator := context.temp_allocator) -> (dir, proj_ws: string) {
	norm_ws := prompt_normalize_platform_prefix(ws)
	if norm_ws == "" do return "", ""
	for p in state.projects {
		if p.machine != 0 || p.missing || p.temp || p.cwd == "" || show_slow_path(p.cwd) do continue
		p_norm := prompt_normalize_platform_prefix(p.cwd)
		if p_norm == "" do continue
		if norm_ws == p_norm {
			return prompt_project_dir(p.cwd, allocator), strings.clone(p_norm, allocator)
		}
	}
	return "", ""
}

// Walks `logical_dir` component-by-component from "/" with O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC
// (normalizing only macOS's /tmp -> /private/tmp and /var -> /private/var root prefix),
// verifying the pinned FD's canonical path matches the independently expected path.
// Fails closed if any ancestor or leaf component is a symlink. Caller must close fd when ok.
@(private = "package")
open_verified_dir_fd :: proc(logical_dir: string) -> (fd: posix.FD, real_dir: string, ok: bool) {
	expected := prompt_normalize_platform_prefix(logical_dir)
	if expected == "" do return -1, "", false
	cur := posix.open(fio_c("/"), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if cur < 0 do return -1, "", false
	rest := strings.trim_left(expected, "/")
	if rest != "" {
		for seg in strings.split(rest, "/", context.temp_allocator) {
			if seg == "" || seg == "." || seg == ".." {
				posix.close(cur)
				return -1, "", false
			}
			next := posix.openat(cur, fio_c(strings.clone_to_cstring(seg, context.temp_allocator)), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
			posix.close(cur)
			if next < 0 do return -1, "", false
			st: posix.stat_t
			if posix.fstat(next, &st) != .OK || !posix.S_ISDIR(st.st_mode) {
				posix.close(next)
				return -1, "", false
			}
			cur = next
		}
	}
	rdir := strings.trim_right(fd_real_path(cur), "/")
	if rdir == "" || rdir != expected || customization_is_agy_profile_path(rdir) {
		posix.close(cur)
		return -1, "", false
	}
	return cur, rdir, true
}

@(private = "package")
prompts_collect_managed_dir_fd :: proc(dfd: posix.FD, real_dir, project: string, read_body: bool, dest: ^map[string]Managed_Prompt_File) {
	if dfd < 0 || real_dir == "" do return
	list_fd := posix.dup(dfd)
	if list_fd < 0 do return
	dp := posix.fdopendir(list_fd)
	if dp == nil {
		posix.close(list_fd)
		return
	}
	defer posix.closedir(dp)

	names := make([dynamic]string, 0, 16, context.temp_allocator)
	for {
		ent := posix.readdir(dp)
		if ent == nil do break
		nm := strings.clone_from_cstring(cstring(&ent.d_name[0]), context.temp_allocator)
		if nm == "" || strings.has_prefix(nm, ".") || !strings.has_suffix(nm, ".md") do continue
		stem := strings.trim_suffix(nm, ".md")
		if stem == "" || strings.contains_any(stem, "/\\:") do continue
		id := fmt.tprintf("prompt:%s", stem)
		if !catalog_id_ok(id) do continue
		append(&names, nm)
	}
	slice.sort(names[:])

	for name in names {
		stem := strings.trim_suffix(name, ".md")
		full := fmt.tprintf("%s/%s", real_dir, name)
		if settings_credential_name(full) || settings_credential(full) do continue
		body := ""
		if read_body {
			// Anchor read directly to the verified directory FD (openat + O_NOFOLLOW + allow_cut = false)
			// so a parent-symlink swap cannot redirect the open and oversized files are never truncated.
			res := fsio_read_at(dfd, name, {
				max_bytes    = PROMPT_MAX_BYTES,
				allow_cut    = false,
				nofollow     = true,
				resolve_real = true,
				live_cred    = true,
				refuse_agy   = true,
			}, context.temp_allocator)
			if res.err != .None || res.cut || res.real == "" do continue
			if filepath.dir(res.real) != real_dir || settings_credential_name(res.real) do continue
			body = string(res.bytes)
		} else {
			ffd := posix.openat(dfd, fio_c(strings.clone_to_cstring(name, context.temp_allocator)), {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
			if ffd < 0 do continue
			fst: posix.stat_t
			valid := posix.fstat(ffd, &fst) == .OK && posix.S_ISREG(fst.st_mode) && fst.st_size >= 0 && i64(fst.st_size) <= PROMPT_MAX_BYTES
			if valid {
				rfile := fd_real_path(ffd)
				if rfile == "" || filepath.dir(rfile) != real_dir ||
				   credential_fd(ffd, u64(fst.st_dev), u64(fst.st_ino)) ||
				   settings_credential_name(rfile) || customization_is_agy_profile_path(rfile) {
					valid = false
				}
			}
			posix.close(ffd)
			if !valid do continue
		}
		dest[stem] = Managed_Prompt_File{
			name    = stem,
			id      = fmt.tprintf("prompt:%s", stem),
			path    = full,
			project = project,
			body    = body,
		}
	}
}

@(private = "file")
prompts_collect_managed_dir :: proc(dir, project: string, read_body: bool, dest: ^map[string]Managed_Prompt_File) {
	dfd, real_dir, ok := open_verified_dir_fd(dir)
	if !ok do return
	defer posix.close(dfd)
	prompts_collect_managed_dir_fd(dfd, real_dir, project, read_body, dest)
}

@(private = "file")
prompts_collect_active :: proc(harness, cwd: string, tools: ^Catalog_Launch, read_body: bool, allocator := context.temp_allocator) -> []Managed_Prompt_File {
	if harness != "pi" && harness != "claude" do return nil
	if tools != nil && tools.failed do return nil
	ws := ""
	if tools != nil && tools.workspace != "" {
		ws = tools.workspace
	} else if cwd != "" {
		ws, _ = filepath.clean(cwd, context.temp_allocator)
	}
	by_name := make(map[string]Managed_Prompt_File, 8, context.temp_allocator)
	prompts_collect_managed_dir(prompt_library_dir(context.temp_allocator), "", read_body, &by_name)
	if pdir, pws := prompt_registered_project_dir(ws, context.temp_allocator); pdir != "" {
		prompts_collect_managed_dir(pdir, pws, read_body, &by_name)
	}
	if len(by_name) == 0 do return nil
	names := make([dynamic]string, 0, len(by_name), context.temp_allocator)
	for name in by_name do append(&names, name)
	slice.sort(names[:])
	out := make([dynamic]Managed_Prompt_File, 0, len(names), allocator)
	for name in names {
		entry := by_name[name]
		if catalog_omits(tools, entry.id) do continue
		append(&out, Managed_Prompt_File{
			name    = strings.clone(entry.name, allocator),
			id      = strings.clone(entry.id, allocator),
			path    = strings.clone(entry.path, allocator),
			project = strings.clone(entry.project, allocator),
			body    = read_body ? strings.clone(entry.body, allocator) : "",
		})
	}
	return out[:]
}

// Returns active managed library/project prompts to deliver at launch for `harness` ("pi" | "claude").
// Project prompts in registered permanent projects override same-named library prompts;
// catalog_omits(tools, id) filters out prompts turned off globally or for the owning project.
// Oversized (>PROMPT_MAX_BYTES), symlinked, or non-regular prompt files are refused consistently.
prompts_launch_files_for :: proc(harness, cwd: string, tools: ^Catalog_Launch = nil, allocator := context.temp_allocator) -> []Managed_Prompt_File {
	return prompts_collect_active(harness, cwd, tools, read_body = false, allocator = allocator)
}

// Reads active managed library/project prompts for Claude Code plugin staging (`commands/<name>.md`)
// via FD-anchored openat + O_NOFOLLOW reads (allow_cut = false), omitting any symlinked, parent-swapped,
// oversized, unreadable, or toggled-off prompt.
@(private = "package")
prompts_export_claude_commands :: proc(project_cwd: string = "", allocator := context.temp_allocator, tools: ^Catalog_Launch = nil) -> [dynamic]Fsio_Stage_File {
	prompts := prompts_collect_active("claude", project_cwd, tools, read_body = true, allocator = context.temp_allocator)
	out := make([dynamic]Fsio_Stage_File, 0, len(prompts), allocator)
	for pf in prompts {
		append(&out, Fsio_Stage_File{
			rel  = fmt.aprintf("commands/%s.md", pf.name, allocator = allocator),
			data = strings.clone(pf.body, allocator),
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
