package core

// On-demand native third-party discovery worker (Step 3 PR 3.2):
// Moves all 5 native discovery families off the UI/gather path onto a single dedicated
// background worker thread publishing immutable arena-backed snapshots per (global, workspace):
//   1. Native instructions (customization_discover_native_instructions + workspace a.native_files)
//   2. Native skills (customization_discover_native_skills_raw)
//   3. Native Crew profiles (subagent_discover_custom_files)
//   4. Native prompt folders (read-only discovery via harness_spec().native.prompts)
//   5. Codex plugins (codex_plugins_scan_dir) & Codex config.toml MCP server names
//
// Behavioral & locking contracts:
// - Zero discovery I/O on .Sessions, .Files, .Jobs, or Atlas: discovery runs ONLY when a view
//   showing native discovery is open (ui_supervisor_wants_discovery()), on focus-project switch
//   while such a view is open, on Rescan, and after adoption/remove/archive/prompt-create
//   mutations that alter native files.
// - No 2-second polling timer: publishing a new immutable snapshot calls
//   ui_control_plane_input_moved() to wake the control plane immediately.
// - Credential_Snapshot and all State/Settings/env inputs are snapshotted ONCE on the main thread
//   into a heap-owned Discovery_Job; the worker thread NEVER reads State, Settings, or env vars.
// - disc.mu is strictly a LEAF lock: never held across disk I/O, credential_snapshot, or
//   ui_control_plane_input_moved(), and never nests with any other core mutex.
// - Clean coalescing/cancellation on rapid switches and clean shutdown (discovery_stop()) with
//   zero thread, FD, or memory leaks.

import "base:runtime"
import "core:fmt"
import "core:hash"
import "core:mem"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:thread"
import "core:time"

DISCOVERY_MAX_WORKSPACES :: 32

Discovery_Native_Instruction :: struct {
	info:   Native_Instruction_File,
	source: Instruction_Source,
}

Discovery_Workspace_Native_File :: struct {
	harness: string,
	source:  Instruction_Source,
}

Discovery_Prompt_Item :: struct {
	id:      string,
	name:    string,
	harness: string,
	owner:   string,
	origin:  string,
	project: string,
}

Discovery_Codex_Account_Plugins :: struct {
	dir:     string,
	label:   string,
	plugins: []Codex_Plugin_Entry,
}

Discovery_Stats :: struct {
	requests:      int,
	coalesced:     int,
	cancelled:     int,
	scans:         int,
	published:     int,
	invalidations: int,
	hits:          int,
}

@(private = "file")
Discovery_Project :: struct {
	cwd:     string,
	label:   string,
	temp:    bool,
	missing: bool,
}

@(private = "file")
Discovery_Prompt_Root :: struct {
	harness: string,
	ws:      string,
	dir:     string,
	owner:   string,
}

@(private = "file")
Discovery_Codex_Account :: struct {
	dir:   string,
	label: string,
}

@(private = "file")
Discovery_Adapter_Native_Files :: struct {
	harness:      string,
	builtin:      bool,
	native_files: []string,
}

@(private = "file")
Discovery_Job :: struct {
	arena:          ^virtual.Arena,
	gen:            u64,
	inv_gen:        u64,
	sync_mode:      bool,
	view_driven:    bool,
	scan_global:    bool,
	scan_workspace: bool,
	workspace:      string,
	home:           string,
	env_home:       string,
	notes_root:     string,
	data_root:      string,
	home_root_dir:  string,
	projects_hash:  u64,
	accounts_hash:  u64,
	creds:          Credential_Snapshot,
	projects:       []Discovery_Project,
	native_roots:   [Harness][]Native_Root,
	agent_roots:    [Harness][]Native_Root,
	prompt_roots:   []Discovery_Prompt_Root,
	codex_accounts: []Discovery_Codex_Account,
	adapters:       []Discovery_Adapter_Native_Files,
}

@(private = "file")
Discovery_Deps :: struct {
	exact_files: []string, // sorted, deduplicated, disc_norm_path'd exact candidate files
	trees:       []string, // sorted, deduplicated, disc_norm_path'd recursive candidate dirs + physical symlink targets
	watch_dirs:  []string, // sorted, deduplicated, prefix-collapsed physical watch dirs (computed on worker; zero main-thread stat I/O)
}

@(private = "file")
Discovery_Global_Snap :: struct {
	arena:         ^virtual.Arena,
	gen:           u64,
	inv_gen:       u64,
	home:          string,
	notes_root:    string,
	data_root:     string,
	projects_hash: u64,
	accounts_hash: u64,
	instructions:  []Discovery_Native_Instruction,
	skills:        []Native_Skill_Item,
	profiles:      []Subagent_Custom_File,
	prompts:       []Discovery_Prompt_Item,
	codex_plugins: []Discovery_Codex_Account_Plugins,
	codex_mcp:     []Ui_Cp_Mcp,
	deps:          Discovery_Deps,
}

@(private = "file")
Discovery_Workspace_Snap :: struct {
	arena:        ^virtual.Arena,
	workspace:    string,
	gen:          u64,
	inv_gen:      u64,
	home:         string,
	instructions: []Discovery_Native_Instruction,
	native_files: []Discovery_Workspace_Native_File,
	deps:         Discovery_Deps,
}

@(private = "file")
disc: struct {
	mu:                  sync.Mutex, // LEAF lock only — never hold across I/O or other locks
	cond:                sync.Cond,
	done_cond:           sync.Cond,
	worker:              ^thread.Thread,
	running:             bool,
	running_view_driven: bool,
	view_open:           bool,
	stale_on_reopen:     bool,
	stop:                bool, // atomic-read by worker, written under mu
	inv_gen:             u64, // atomic invalidation generation
	req_gen:             u64, // atomic request generation (cancellation)
	pub_gen:             u64, // atomic published snapshot generation
	live_arenas:         int, // atomic count of live ^virtual.Arena instances (global + workspaces + pending)
	pending:             ^Discovery_Job,
	global:              ^Discovery_Global_Snap,
	workspaces:          map[string]^Discovery_Workspace_Snap, // heap map; entries own heap arenas
	last_req_inv:        u64,
	last_req_home:       string, // heap
	last_req_notes:      string, // heap
	last_req_data:       string, // heap
	last_req_proj_hash:  u64,
	last_req_acct_hash:  u64,
	last_req_ws:         string, // heap
	last_req_valid:      bool,
	stats:               Discovery_Stats,
}

when ODIN_TEST {
	@(private = "package")
	discovery_test_allocator: runtime.Allocator
	// Optional hook invoked on the worker thread before scanning each family (cancellation tests).
	@(private = "package")
	discovery_test_step_hook: proc(job_gen: u64, workspace: string)
}

@(private = "file")
disc_heap_alloc :: proc() -> runtime.Allocator {
	when ODIN_TEST {
		if discovery_test_allocator.procedure != nil do return discovery_test_allocator
	}
	return runtime.heap_allocator()
}

@(private = "file")
disc_arena_new :: proc() -> ^virtual.Arena {
	h := disc_heap_alloc()
	a := new(virtual.Arena, h)
	if virtual.arena_init_growing(a) != nil {
		free(a, h)
		return nil
	}
	sync.atomic_add(&disc.live_arenas, 1)
	return a
}

@(private = "file")
disc_arena_free :: proc(a: ^^virtual.Arena) {
	if a^ == nil do return
	virtual.arena_destroy(a^)
	free(a^, disc_heap_alloc())
	a^ = nil
	sync.atomic_sub(&disc.live_arenas, 1)
}

@(private = "file")
disc_job_free :: proc(job: ^^Discovery_Job) {
	if job^ == nil do return
	j := job^
	arena := j.arena
	j.arena = nil
	disc_arena_free(&arena)
	free(j, disc_heap_alloc())
	job^ = nil
}

@(private = "file")
disc_global_free :: proc(s: ^^Discovery_Global_Snap) {
	if s^ == nil do return
	g := s^
	arena := g.arena
	g.arena = nil
	disc_arena_free(&arena)
	free(g, disc_heap_alloc())
	s^ = nil
}

@(private = "file")
disc_ws_free :: proc(s: ^^Discovery_Workspace_Snap) {
	if s^ == nil do return
	w := s^
	arena := w.arena
	w.arena = nil
	disc_arena_free(&arena)
	free(w, disc_heap_alloc())
	s^ = nil
}

@(private = "file")
disc_clear_last_req_locked :: proc() {
	h := disc_heap_alloc()
	delete(disc.last_req_home, h)
	delete(disc.last_req_notes, h)
	delete(disc.last_req_data, h)
	delete(disc.last_req_ws, h)
	disc.last_req_home = ""
	disc.last_req_notes = ""
	disc.last_req_data = ""
	disc.last_req_ws = ""
	disc.last_req_inv = 0
	disc.last_req_proj_hash = 0
	disc.last_req_acct_hash = 0
	disc.last_req_valid = false
}

@(private = "file")
disc_clear_workspaces_locked :: proc(free_map := false) {
	h := disc_heap_alloc()
	for k, ws in disc.workspaces {
		w := ws
		disc_ws_free(&w)
		delete(k, h)
	}
	if free_map {
		delete(disc.workspaces)
		disc.workspaces = nil
	} else {
		clear(&disc.workspaces)
	}
}

// ---- deep-clone helpers (arena <-> caller allocator) ----

@(private = "file")
disc_clone_strings_dyn :: proc(src: []string, a: runtime.Allocator) -> (out: [dynamic]string) {
	out.allocator = a
	if len(src) == 0 do return
	reserve(&out, len(src))
	for s in src do append(&out, strings.clone(s, a))
	return
}

@(private = "file")
disc_clone_native_instruction :: proc(src: Discovery_Native_Instruction, a: runtime.Allocator) -> Discovery_Native_Instruction {
	info := Native_Instruction_File {
		harness              = strings.clone(src.info.harness, a),
		account              = strings.clone(src.info.account, a),
		source_path          = strings.clone(src.info.source_path, a),
		filename             = strings.clone(src.info.filename, a),
		bytes                = src.info.bytes,
		digest               = strings.clone(src.info.digest, a),
		has_symlink_ancestor = src.info.has_symlink_ancestor,
		can_archive          = src.info.can_archive,
		read_only            = src.info.read_only,
		linked_paths         = disc_clone_strings_dyn(src.info.linked_paths[:], a),
		has_writable_link    = src.info.has_writable_link,
	}
	source := Instruction_Source {
		path   = strings.clone(src.source.path, a),
		text   = strings.clone(src.source.text, a),
		exists = src.source.exists,
	}
	return Discovery_Native_Instruction{info = info, source = source}
}

@(private = "file")
disc_clone_native_skill :: proc(src: Native_Skill_Item, a: runtime.Allocator) -> Native_Skill_Item {
	return Native_Skill_Item {
		name                 = strings.clone(src.name, a),
		description          = strings.clone(src.description, a),
		harness              = strings.clone(src.harness, a),
		also_codex           = src.also_codex,
		account              = strings.clone(src.account, a),
		source_path          = strings.clone(src.source_path, a),
		real_path            = strings.clone(src.real_path, a),
		is_symlink           = src.is_symlink,
		has_symlink_ancestor = src.has_symlink_ancestor,
		can_archive          = src.can_archive,
		can_remove_cached    = src.can_remove_cached,
		read_only            = src.read_only,
		linked_paths         = disc_clone_strings_dyn(src.linked_paths[:], a),
		has_writable_link    = src.has_writable_link,
		file_count           = src.file_count,
		asset_files          = disc_clone_strings_dyn(src.asset_files[:], a),
	}
}

@(private = "file")
disc_clone_subagent_custom :: proc(src: Subagent_Custom_File, a: runtime.Allocator) -> Subagent_Custom_File {
	return Subagent_Custom_File {
		harness             = strings.clone(src.harness, a),
		name                = strings.clone(src.name, a),
		path                = strings.clone(src.path, a),
		scope_kind          = strings.clone(src.scope_kind, a),
		project_path        = strings.clone(src.project_path, a),
		account             = strings.clone(src.account, a),
		format              = strings.clone(src.format, a),
		can_archive         = src.can_archive,
		already_in_deckhand = src.already_in_deckhand,
		bytes               = src.bytes,
		lines               = src.lines,
		estimated_tokens    = src.estimated_tokens,
	}
}

@(private = "file")
disc_clone_prompt_item :: proc(src: Discovery_Prompt_Item, a: runtime.Allocator) -> Discovery_Prompt_Item {
	return Discovery_Prompt_Item {
		id      = strings.clone(src.id, a),
		name    = strings.clone(src.name, a),
		harness = strings.clone(src.harness, a),
		owner   = strings.clone(src.owner, a),
		origin  = strings.clone(src.origin, a),
		project = strings.clone(src.project, a),
	}
}

@(private = "file")
disc_clone_codex_plugins :: proc(src: []Discovery_Codex_Account_Plugins, a: runtime.Allocator) -> []Discovery_Codex_Account_Plugins {
	if len(src) == 0 do return nil
	out := make([]Discovery_Codex_Account_Plugins, len(src), a)
	for x, i in src {
		pl := make([]Codex_Plugin_Entry, len(x.plugins), a)
		for p, j in x.plugins {
			vs := make([]string, len(p.versions), a)
			for v, k in p.versions do vs[k] = strings.clone(v, a)
			pl[j] = Codex_Plugin_Entry{name = strings.clone(p.name, a), versions = vs}
		}
		out[i] = Discovery_Codex_Account_Plugins {
			dir     = strings.clone(x.dir, a),
			label   = strings.clone(x.label, a),
			plugins = pl,
		}
	}
	return out
}

@(private = "file")
disc_clone_codex_mcp :: proc(src: []Ui_Cp_Mcp, a: runtime.Allocator) -> []Ui_Cp_Mcp {
	if len(src) == 0 do return nil
	out := make([]Ui_Cp_Mcp, len(src), a)
	for m, i in src {
		out[i] = Ui_Cp_Mcp {
			harness   = strings.clone(m.harness, a),
			account   = strings.clone(m.account, a),
			name      = strings.clone(m.name, a),
			transport = strings.clone(m.transport, a),
			origin    = strings.clone(m.origin, a),
		}
	}
	return out
}

// ---- pure in-memory key hashing (main thread, ZERO disk I/O) ----

@(private = "file")
disc_projects_hash :: proc() -> u64 {
	h := hash.fnv64a(nil)
	for &p in state.projects {
		if p.machine != 0 || p.cwd == "" do continue
		flags := [2]u64{p.id, (p.missing ? 1 : 0) | (p.temp ? 2 : 0)}
		h = hash.fnv64a(mem.slice_to_bytes(flags[:]), h)
		h = hash.fnv64a(transmute([]u8)p.cwd, h)
		h = hash.fnv64a(transmute([]u8)p.name, h)
	}
	return h
}

@(private = "file")
disc_accounts_hash :: proc() -> u64 {
	h := hash.fnv64a(nil)
	env_vals := [5]string{
		os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator),
		os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator),
		os.get_env("CODEX_HOME", context.temp_allocator),
		os.get_env("COPILOT_HOME", context.temp_allocator),
		os.get_env("HOME", context.temp_allocator),
	}
	for v in env_vals {
		h = hash.fnv64a(transmute([]u8)v, h)
		sep := [1]u8{0}
		h = hash.fnv64a(sep[:], h)
	}
	h = hash.fnv64a(transmute([]u8)customization_home_override, h)
	for &a in state.settings.claude_accounts {
		h = hash.fnv64a(transmute([]u8)a.dir, h)
		h = hash.fnv64a(transmute([]u8)a.label, h)
	}
	for &a in state.settings.codex_accounts {
		h = hash.fnv64a(transmute([]u8)a.dir, h)
		h = hash.fnv64a(transmute([]u8)a.label, h)
	}
	ag := agy_accounts_gen
	h = hash.fnv64a(mem.ptr_to_bytes(&ag), h)
	return h
}

@(private = "file")
disc_clean_ws :: proc(workspace: string, allocator := context.temp_allocator) -> string {
	if workspace == "" do return ""
	c, _ := filepath.clean(workspace, allocator)
	return strings.trim_right(c, "/")
}

// Focused workspace key from current state (main thread, pure in-memory).
discovery_focus_workspace :: proc(allocator := context.temp_allocator) -> string {
	project, _ := ui_control_plane_focus(&state)
	if project == 0 do return ""
	ws, err := catalog_workspace_key(project)
	if err != "" || ws == "" do return ""
	return disc_clean_ws(ws, allocator)
}

// ---- main-thread request builder (snapshots State, Settings, env & Credential_Snapshot once) ----

@(private = "file")
disc_build_job :: proc(
	workspace: string,
	scan_global: bool,
	scan_workspace: bool,
	inv_gen: u64,
	gen: u64,
	sync_mode: bool,
	view_driven: bool,
	home: string,
	notes_root: string,
	data_root: string,
	proj_hash: u64,
	acct_hash: u64,
) -> ^Discovery_Job {
	misses_before := fsnap_misses()
	arena := disc_arena_new()
	if arena == nil do return nil
	ca := virtual.arena_allocator(arena)
	env_home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	job := new(Discovery_Job, disc_heap_alloc())
	job^ = Discovery_Job {
		arena          = arena,
		gen            = gen,
		inv_gen        = inv_gen,
		sync_mode      = sync_mode,
		view_driven    = view_driven,
		scan_global    = scan_global,
		scan_workspace = scan_workspace,
		workspace      = strings.clone(workspace, ca),
		home           = strings.clone(home, ca),
		env_home       = strings.clone(env_home, ca),
		notes_root     = strings.clone(notes_root, ca),
		data_root      = strings.clone(data_root, ca),
		home_root_dir  = strings.clone(strings.trim_right(home_root, "/"), ca),
		projects_hash  = proj_hash,
		accounts_hash  = acct_hash,
	}

	// Build Credential_Snapshot once on the main thread (allocated inside job.arena).
	job.creds = credential_snapshot(ca)

	// Snapshot registered local projects.
	projs := make([dynamic]Discovery_Project, 0, len(state.projects), ca)
	for &p in state.projects {
		if p.machine != 0 || p.cwd == "" || show_slow_path(p.cwd) do continue
		pr := strings.trim_right(p.cwd, "/")
		lbl := p.name != "" ? p.name : filepath.base(pr)
		append(&projs, Discovery_Project {
			cwd     = strings.clone(pr, ca),
			label   = strings.clone(lbl, ca),
			temp    = p.temp,
			missing = p.missing,
		})
	}
	job.projects = projs[:]

	// Snapshot global harness native roots (reads claude_accounts/env once on main thread).
	for h in Harness {
		nr := harness_native_roots(h, home, agents = false)
		dst_n := make([]Native_Root, len(nr), ca)
		for r, i in nr do dst_n[i] = {dir = strings.clone(r.dir, ca), label = strings.clone(r.label, ca)}
		job.native_roots[h] = dst_n

		ar := harness_native_roots(h, home, agents = true)
		dst_a := make([]Native_Root, len(ar), ca)
		for r, i in ar do dst_a[i] = {dir = strings.clone(r.dir, ca), label = strings.clone(r.label, ca)}
		job.agent_roots[h] = dst_a
	}

	// Snapshot raw candidate native prompt roots (no disk lstat here; worker validates symlinks/creds).
	if scan_global {
		proots := make([dynamic]Discovery_Prompt_Root, 0, 8, ca)
		for h in Harness {
			spec := harness_spec(h)
			if spec.native.prompts == "" do continue
			hid := harness_id(h)
			if gdir := prompt_dir_raw(hid, "", home); gdir != "" {
				append(&proots, Discovery_Prompt_Root{harness = hid, ws = "", dir = strings.clone(gdir, ca), owner = hid})
			}
			for p in projs {
				if p.missing || p.temp do continue
				ws_clean, _ := filepath.clean(p.cwd, context.temp_allocator)
				if pdir := prompt_dir_raw(hid, ws_clean, home); pdir != "" {
					append(&proots, Discovery_Prompt_Root{harness = hid, ws = strings.clone(ws_clean, ca), dir = strings.clone(pdir, ca), owner = hid})
				}
			}
		}
		job.prompt_roots = proots[:]

		// Snapshot Codex accounts for plugin & config.toml MCP discovery.
		codex_accts := claude_accounts(.Codex)
		dst_c := make([]Discovery_Codex_Account, len(codex_accts), ca)
		for a, i in codex_accts {
			dst_c[i] = {dir = strings.clone(a.dir, ca), label = strings.clone(a.label, ca)}
		}
		job.codex_accounts = dst_c
	}

	// Snapshot harness adapters' workspace native_files list.
	if scan_workspace && workspace != "" {
		ads := harness_adapters()
		dst_ad := make([]Discovery_Adapter_Native_Files, len(ads), ca)
		for a, i in ads {
			nf := make([]string, len(a.native_files), ca)
			for rel, j in a.native_files do nf[j] = strings.clone(rel, ca)
			dst_ad[i] = {harness = strings.clone(a.id, ca), builtin = a.builtin, native_files = nf}
		}
		job.adapters = dst_ad
	}

	// Refresh accounts_hash after credential_snapshot / harness_native_roots / claude_accounts
	// in case the first-time agy_accounts file_load bumped agy_accounts_gen on this call.
	job.accounts_hash = disc_accounts_hash()

	// Under fsnap_reading, never start a worker job with incomplete credentials or account lists.
	if !sync_mode && fsnap_reading && fsnap_misses() != misses_before {
		disc_job_free(&job)
		return nil
	}
	return job
}

// ---- worker-side pure security & disk helpers (NO State/Settings/env reads!) ----

@(private = "file")
disc_cancelled :: proc(job: ^Discovery_Job) -> bool {
	if sync.atomic_load(&disc.stop) do return true
	if sync.atomic_load(&disc.inv_gen) != job.inv_gen do return true
	if !job.sync_mode && sync.atomic_load(&disc.req_gen) != job.gen do return true
	return false
}

@(private = "file")
disc_path_under :: proc(cand, root: string) -> bool {
	if cand == "" || root == "" do return false
	c := strings.trim_right(cand, "/")
	r := strings.trim_right(root, "/")
	if c == "" || r == "" do return false
	if c == r do return true
	return len(c) > len(r) && c[len(r)] == '/' && strings.has_prefix(c, r)
}

@(private = "file")
disc_is_agy_profile_path :: proc(path, real_path: string, creds: ^Credential_Snapshot) -> bool {
	if path == "" && real_path == "" do return false
	for base in ([2]string{creds.agy_profiles_root, creds.agy_profiles_root_real}) {
		if base == "" do continue
		if path != "" && disc_path_under(path, base) do return true
		if real_path != "" && disc_path_under(real_path, base) do return true
	}
	return false
}

@(private = "file")
disc_is_deckhand_owned :: proc(path, real_path: string, owned_roots: []string) -> bool {
	for root in owned_roots {
		if root == "" do continue
		if path != "" && disc_path_under(path, root) do return true
		if real_path != "" && disc_path_under(real_path, root) do return true
	}
	return false
}

// Worker-local pure credential matcher: uses ONLY the job-owned Credential_Snapshot (built on
// the main thread) and the worker-stack Credential_Mark_Cache. NEVER calls settings_credential_name,
// settings_credential, credential_path, credential_fd, or live_cred_marks.
@(private = "file")
disc_cred_match_path :: proc(path: string, creds: ^Credential_Snapshot, marks: ^Credential_Mark_Cache) -> bool {
	if path == "" do return false
	clean, _ := filepath.clean(path, context.temp_allocator)
	return fsio_cred_match_path(clean, creds, marks)
}

@(private = "file")
disc_is_copilot_home :: proc(path, real_path: string, creds: ^Credential_Snapshot) -> bool {
	if creds == nil || len(creds.copilot_dirs) == 0 do return false
	lp := path != "" ? strings.to_lower(strings.trim_right(path, "/"), context.temp_allocator) : ""
	lrp := real_path != "" ? strings.to_lower(strings.trim_right(real_path, "/"), context.temp_allocator) : ""
	for c in creds.copilot_dirs {
		if c == "" do continue
		if lp != "" && disc_path_under(lp, c) do return true
		if lrp != "" && disc_path_under(lrp, c) do return true
	}
	return false
}

// Worker-local equivalent of native_skill_can_remove + customization_is_writable_harness_path,
// using only job.creds, worker marks, owned_roots, and pre-resolved writable_roots.
@(private = "file")
disc_native_skill_can_remove :: proc(
	sdir, real_s, harness: string,
	read_only, can_arch: bool,
	job: ^Discovery_Job,
	marks: ^Credential_Mark_Cache,
	real_home: string,
	owned_roots, writable_roots: []string,
) -> bool {
	if read_only || harness == "copilot" || disc_is_copilot_home(sdir, real_s, &job.creds) {
		return false
	}
	if sdir == "" || !strings.has_prefix(sdir, "/") || strings.index_byte(sdir, 0) >= 0 || customization_path_has_dotdot(sdir) {
		return false
	}
	if disc_is_agy_profile_path(sdir, real_s, &job.creds) || disc_is_deckhand_owned(sdir, real_s, owned_roots) {
		return false
	}
	if disc_cred_match_path(sdir, &job.creds, marks) || (real_s != "" && real_s != sdir && disc_cred_match_path(real_s, &job.creds, marks)) {
		return false
	}
	if k, st := path_stat(sdir); k == .File && fsio_cred_inode_match(st.dev, st.inode, job.creds.ids[:]) {
		return false
	}
	clean, _ := filepath.clean(sdir, context.temp_allocator)
	in_writable := false
	for root in writable_roots {
		if root == "" do continue
		if len(clean) > len(root) && clean[len(root)] == '/' && strings.has_prefix(clean, root) {
			in_writable = true
			break
		}
	}
	if !in_writable do return false
	parent := filepath.dir(sdir)
	if disc_path_has_symlink_ancestor(parent, job.home, real_home, stop_at_home = true) {
		return false
	}
	return can_arch || memory_is_symlink_path(sdir)
}

@(private = "file")
disc_path_has_symlink_ancestor :: proc(path, home, real_home: string, stop_at_home := true) -> bool {
	if path == "" || !strings.has_prefix(path, "/") || strings.index_byte(path, 0) >= 0 {
		return true
	}
	clean, _ := filepath.clean(path, context.temp_allocator)
	if !strings.has_prefix(clean, "/") do return true

	start_prefix := ""
	if stop_at_home && home != "" {
		if disc_path_under(clean, home) {
			start_prefix = home
		} else if real_home != "" && disc_path_under(clean, real_home) {
			start_prefix = real_home
		}
	}

	if start_prefix != "" {
		if memory_is_symlink_path(start_prefix) do return true
		if clean == start_prefix do return false
		rest := clean[len(start_prefix):]
		if strings.has_prefix(rest, "/") do rest = rest[1:]
		if rest == "" do return false
		cur := start_prefix
		for part in strings.split(rest, "/", context.temp_allocator) {
			if part == "" || part == "." do continue
			cur = fmt.tprintf("%s/%s", cur, part)
			if memory_is_symlink_path(cur) do return true
		}
		return false
	}

	rest := strings.trim_left(clean, "/")
	if rest == "" do return false
	cur := ""
	for part in strings.split(rest, "/", context.temp_allocator) {
		if part == "" || part == "." do continue
		cur = fmt.tprintf("%s/%s", cur, part)
		if memory_is_symlink_path(cur) do return true
	}
	return false
}

@(private = "file")
disc_list_dir :: proc(dir: string, allocator := context.temp_allocator) -> (ents: []os.File_Info, ok: bool) {
	infos, err := os.read_all_directory_by_path(fio(dir), allocator)
	return infos, err == nil
}

@(private = "file")
disc_read_native_bounded :: proc(
	path: string,
	max_bytes: int,
	nofollow: bool,
	job: ^Discovery_Job,
	marks: ^Credential_Mark_Cache,
	allocator := context.temp_allocator,
) -> (text: string, exists: bool, is_regular: bool, err: string) {
	if path == "" || !strings.has_prefix(path, "/") || strings.index_byte(path, 0) >= 0 || customization_path_has_dotdot(path) {
		return "", false, false, "invalid path"
	}
	if disc_is_agy_profile_path(path, "", &job.creds) {
		return "", false, false, "antigravity profile paths are refused"
	}
	if disc_cred_match_path(path, &job.creds, marks) {
		return "", false, false, "credential path refused"
	}
	r := fsio_read(path, {
		max_bytes    = max_bytes,
		nofollow     = nofollow,
		creds        = &job.creds,
		marks        = marks,
		resolve_real = true,
		use_fsnap    = false,
	}, allocator)
	if r.err == .None && r.real != "" && disc_is_agy_profile_path(r.real, r.real, &job.creds) {
		return "", true, true, "antigravity profile paths are refused"
	}
	switch r.err {
	case .None:
		return r.text, true, true, ""
	case .Missing:
		if r.errno == .ENOENT do return "", false, false, ""
		return "", false, false, "cannot open file"
	case .Symlink:
		return "", true, false, "refused symlink"
	case .Not_Regular:
		return "", true, false, "path is not a regular file"
	case .Refused:
		return "", true, true, r.refused
	case .Too_Large:
		return "", true, true, "file exceeds size limit"
	case .Uid_Mismatch, .Hard_Linked, .Changed, .Io_Error:
		return "", r.stat_ok, r.regular, "cannot read file"
	}
	return "", true, true, "cannot read file"
}

// ---- Exact dependency recording & watch-dir derivation (single source of truth) ----

@(private = "file")
Discovery_Dep_Entry :: struct {
	path:  string,
	floor: string,
}

@(private = "file")
Discovery_Dep_Builder :: struct {
	exact_files: [dynamic]Discovery_Dep_Entry,
	trees:       [dynamic]Discovery_Dep_Entry,
}

@(private = "file")
disc_deps_builder_init :: proc(a := context.temp_allocator) -> Discovery_Dep_Builder {
	return Discovery_Dep_Builder {
		exact_files = make([dynamic]Discovery_Dep_Entry, 0, 16, a),
		trees       = make([dynamic]Discovery_Dep_Entry, 0, 16, a),
	}
}

@(private = "file")
disc_strip_private :: proc(p: string) -> string {
	when ODIN_OS == .Darwin {
		if strings.has_prefix(p, "/private/var/") || p == "/private/var" ||
		   strings.has_prefix(p, "/private/tmp/") || p == "/private/tmp" ||
		   strings.has_prefix(p, "/private/etc/") || p == "/private/etc" {
			return p[len("/private"):]
		}
	}
	return p
}

@(private = "file")
disc_norm_path :: proc(p: string) -> string {
	if p == "" do return ""
	c := p
	if len(c) > 1 do c = strings.trim_right(c, "/")
	return disc_strip_private(c)
}

@(private = "file")
disc_deps_add_file :: proc(b: ^Discovery_Dep_Builder, path: string, floor := "") {
	if b == nil || path == "" || !strings.has_prefix(path, "/") do return
	clean, _ := filepath.clean(path, context.temp_allocator)
	if len(clean) > 1 do clean = strings.trim_right(clean, "/")
	if clean == "" || clean == "/" do return
	fl := floor
	if len(fl) > 1 do fl = strings.trim_right(fl, "/")
	append(&b.exact_files, Discovery_Dep_Entry{path = clean, floor = fl})
}

@(private = "file")
disc_deps_add_tree :: proc(b: ^Discovery_Dep_Builder, path: string, floor := "") {
	if b == nil || path == "" || !strings.has_prefix(path, "/") do return
	clean, _ := filepath.clean(path, context.temp_allocator)
	if len(clean) > 1 do clean = strings.trim_right(clean, "/")
	if clean == "" || clean == "/" do return
	fl := floor
	if len(fl) > 1 do fl = strings.trim_right(fl, "/")
	append(&b.trees, Discovery_Dep_Entry{path = clean, floor = fl})
}

// Floor for a global native root: for standard dotdir roots under $HOME (e.g. ~/.pi/agent),
// allow walking up to the top dotdir (~/.pi) without ever widening to $HOME; for custom
// directories (e.g. ~/work/my-claude or /opt/claude), never widen above the root itself.
@(private = "file")
disc_global_root_floor :: proc(root_dir, home: string) -> string {
	r := strings.trim_right(root_dir, "/")
	h := strings.trim_right(home, "/")
	if h != "" && len(r) > len(h) + 1 && r[len(h)] == '/' && strings.has_prefix(r, h) {
		rel := r[len(h) + 1:]
		first, _, _ := strings.partition(rel, "/")
		if strings.has_prefix(first, ".") {
			return fmt.tprintf("%s/%s", h, first)
		}
	}
	return r
}

// Floor for an unfocused project's harness subdir (e.g. <proj>/.github/skills -> <proj>/.github)
// so missing harness dirs do not widen watches onto every unfocused project's whole source tree.
@(private = "file")
disc_project_dot_floor :: proc(cwd, rel: string) -> string {
	c := strings.trim_right(cwd, "/")
	r := strings.trim_left(rel, "/")
	first, _, _ := strings.partition(r, "/")
	if c != "" && first != "" do return fmt.tprintf("%s/%s", c, first)
	return c
}

@(private = "file")
disc_dir_too_wide :: proc(dir, home, real_home, env_home, real_env_home: string) -> bool {
	if dir == "" || dir == "/" do return true
	switch dir {
	case "/tmp", "/private/tmp", "/var", "/private/var", "/private", "/Users", "/home", "/etc", "/private/etc":
		return true
	}
	for h in ([4]string{home, real_home, env_home, real_env_home}) {
		if h == "" do continue
		if dir == h || disc_path_under(h, dir) do return true
	}
	return false
}

@(private = "file")
disc_watch_dir_for_dep :: proc(
	path: string,
	is_tree: bool,
	floor: string,
	home, real_home, env_home, real_env_home: string,
) -> string {
	if path == "" || !strings.has_prefix(path, "/") do return ""
	cand := is_tree ? path : filepath.dir(path)
	if len(cand) > 1 do cand = strings.trim_right(cand, "/")
	if disc_dir_too_wide(cand, home, real_home, env_home, real_env_home) do return ""

	fl := len(floor) > 1 ? strings.trim_right(floor, "/") : floor
	cur := cand
	for path_kind(cur) != .Dir {
		if fl != "" && (cur == fl || !disc_path_under(cur, fl)) do break
		parent := filepath.dir(cur)
		if len(parent) > 1 do parent = strings.trim_right(parent, "/")
		if parent == cur || disc_dir_too_wide(parent, home, real_home, env_home, real_env_home) do break
		if fl != "" && !disc_path_under(parent, fl) do break
		cur = parent
	}

	real := strings.trim_right(fs_real(cur), "/")
	if real == "" || disc_dir_too_wide(real, home, real_home, env_home, real_env_home) do return ""
	if path_kind(real) == .Dir do return real
	// Allow watching a direct child of an existing directory (e.g. ~/.pi when ~/.pi doesn't exist
	// yet, or <proj>/.github when <proj> exists) without widening to $HOME or <proj>.
	pdir := filepath.dir(real)
	if len(pdir) > 1 do pdir = strings.trim_right(pdir, "/")
	if pdir != "" && path_kind(pdir) == .Dir do return real
	return ""
}

@(private = "file")
disc_collapse_watch_dirs :: proc(raw: []string, alloc: runtime.Allocator) -> []string {
	if len(raw) == 0 do return nil
	tmp := make([dynamic]string, 0, len(raw), context.temp_allocator)
	for d in raw {
		if d != "" do append(&tmp, d)
	}
	if len(tmp) == 0 do return nil
	slice.sort(tmp[:])
	kept := make([dynamic]string, 0, len(tmp), alloc)
	outer: for d in tmp {
		for prev in kept {
			if d == prev || disc_path_under(d, prev) do continue outer
		}
		append(&kept, strings.clone(d, alloc))
	}
	return kept[:]
}

@(private = "file")
disc_sort_dedup_norm :: proc(
	entries: []Discovery_Dep_Entry,
	job: ^Discovery_Job,
	marks: ^Credential_Mark_Cache,
	alloc: runtime.Allocator,
) -> []string {
	if len(entries) == 0 do return nil
	tmp := make([dynamic]string, 0, len(entries) * 2, context.temp_allocator)
	for e in entries {
		norm := disc_norm_path(e.path)
		if norm != "" && norm != "/" do append(&tmp, norm)
		// Also include canonical physical path so symlinked workspaces/homes match FSEvents
		// even for candidate files/dirs that did not exist during the initial scan.
		if real := strings.trim_right(fs_real(e.path), "/"); real != "" {
			rnorm := disc_norm_path(real)
			if rnorm != "" && rnorm != "/" && rnorm != norm &&
				!disc_is_agy_profile_path(real, real, &job.creds) &&
				!disc_cred_match_path(real, &job.creds, marks) {
				append(&tmp, rnorm)
			}
		}
	}
	if len(tmp) == 0 do return nil
	slice.sort(tmp[:])
	out := make([dynamic]string, 0, len(tmp), alloc)
	for s in tmp {
		if len(out) > 0 && out[len(out) - 1] == s do continue
		append(&out, strings.clone(s, alloc))
	}
	return out[:]
}

@(private = "file")
disc_deps_finalize :: proc(
	b: ^Discovery_Dep_Builder,
	job: ^Discovery_Job,
	marks: ^Credential_Mark_Cache,
	home, real_home, env_home, real_env_home: string,
	alloc: runtime.Allocator,
) -> Discovery_Deps {
	raw_watch := make([dynamic]string, 0, len(b.exact_files) + len(b.trees), context.temp_allocator)
	for e in b.exact_files {
		if wd := disc_watch_dir_for_dep(e.path, false, e.floor, home, real_home, env_home, real_env_home); wd != "" {
			if !disc_is_agy_profile_path(wd, wd, &job.creds) && !disc_cred_match_path(wd, &job.creds, marks) {
				append(&raw_watch, wd)
			}
		}
	}
	for e in b.trees {
		if wd := disc_watch_dir_for_dep(e.path, true, e.floor, home, real_home, env_home, real_env_home); wd != "" {
			if !disc_is_agy_profile_path(wd, wd, &job.creds) && !disc_cred_match_path(wd, &job.creds, marks) {
				append(&raw_watch, wd)
			}
			// If a tree dep is a symlink (or traverses a symlink to another location), also
			// watch the logical link's parent directory (never widening to $HOME or /) so
			// retargeting the symlink invalidates discovery even without another overlapping watch.
			_, is_link, _ := path_lstat(e.path)
			enorm := disc_norm_path(e.path)
			wnorm := disc_norm_path(wd)
			if is_link || (enorm != wnorm && !disc_path_under(enorm, wnorm)) {
				if pwd := disc_watch_dir_for_dep(e.path, false, e.floor, home, real_home, env_home, real_env_home); pwd != "" && pwd != wd {
					if !disc_is_agy_profile_path(pwd, pwd, &job.creds) && !disc_cred_match_path(pwd, &job.creds, marks) {
						append(&raw_watch, pwd)
					}
				}
			}
		}
	}
	return Discovery_Deps {
		exact_files = disc_sort_dedup_norm(b.exact_files[:], job, marks, alloc),
		trees       = disc_sort_dedup_norm(b.trees[:], job, marks, alloc),
		watch_dirs  = disc_collapse_watch_dirs(raw_watch[:], alloc),
	}
}

@(private = "file")
disc_deps_match_event :: proc(deps: ^Discovery_Deps, norm: string, ancestor_event: bool) -> bool {
	if norm == "" do return false
	for f in deps.exact_files {
		if norm == f do return true
		if ancestor_event && (norm == "/" || disc_path_under(f, norm)) do return true
	}
	for tr in deps.trees {
		if disc_path_under(norm, tr) do return true
		if ancestor_event && (norm == "/" || disc_path_under(tr, norm)) do return true
	}
	return false
}

// ---- Family 1: Native instructions + workspace a.native_files ----

@(private = "file")
disc_probe_instruction_file :: proc(
	out: ^[dynamic]Discovery_Native_Instruction,
	seen: ^map[string]bool,
	deps: ^Discovery_Dep_Builder,
	dep_floor: string,
	harness, account, source_path: string,
	read_only: bool,
	job: ^Discovery_Job,
	marks: ^Credential_Mark_Cache,
	real_home: string,
	alloc: runtime.Allocator,
) {
	if source_path == "" do return
	clean, _ := filepath.clean(source_path, context.temp_allocator)
	// Record exact candidate BEFORE existence checks so missing files created later are tracked.
	disc_deps_add_file(deps, clean, dep_floor)

	key := fmt.tprintf("%s\x00%s", clean, account)
	if seen^[key] do return
	seen^[key] = true

	if disc_is_agy_profile_path(clean, "", &job.creds) || disc_cred_match_path(clean, &job.creds, marks) do return
	if path_kind(clean) != .File do return
	if real := strings.trim_right(fs_real(clean), "/"); real != "" && disc_norm_path(real) != disc_norm_path(clean) {
		if !disc_is_agy_profile_path(real, real, &job.creds) && !disc_cred_match_path(real, &job.creds, marks) {
			disc_deps_add_file(deps, real)
		}
	}
	has_sym := disc_path_has_symlink_ancestor(clean, job.home, real_home, stop_at_home = true)
	text, exists, is_reg, rerr := disc_read_native_bounded(clean, CUSTOMIZATION_INSTRUCTION_MAX_BYTES, nofollow = false, job = job, marks = marks, allocator = context.temp_allocator)
	if !exists || rerr != "" || !is_reg do return

	leaf_sym := memory_is_symlink_path(clean)
	can_arch := !read_only && !has_sym && !leaf_sym
	path_cloned := strings.clone(clean, alloc)
	// Also read with nofollow semantics for Instruction_Source (w08_read uses nofollow = true),
	// matching instruction_plan_input_with_natives's instruction_read_source(nf.source_path).
	src: Instruction_Source
	if !leaf_sym {
		sr := fsio_read(clean, {
			max_bytes    = LEDGER_FILE_CAP,
			nofollow     = true,
			creds        = &job.creds,
			marks        = marks,
			resolve_real = true,
			use_fsnap    = false,
		}, context.temp_allocator)
		if sr.err == .None && !(sr.real != "" && disc_is_agy_profile_path(sr.real, sr.real, &job.creds)) {
			src = Instruction_Source{path = path_cloned, text = strings.clone(sr.text, alloc), exists = true}
		} else {
			src = Instruction_Source{path = path_cloned}
		}
	} else {
		src = Instruction_Source{path = path_cloned}
	}

	append(out, Discovery_Native_Instruction {
		info = Native_Instruction_File {
			harness              = strings.clone(harness, alloc),
			account              = strings.clone(account, alloc),
			source_path          = path_cloned,
			filename             = strings.clone(filepath.base(clean), alloc),
			bytes                = len(text),
			digest               = customization_sha256_hex(text, alloc),
			has_symlink_ancestor = has_sym || leaf_sym,
			can_archive          = can_arch,
			read_only            = read_only,
		},
		source = src,
	})
}

@(private = "file")
disc_scan_copilot_instructions_dir :: proc(
	out: ^[dynamic]Discovery_Native_Instruction,
	seen: ^map[string]bool,
	deps: ^Discovery_Dep_Builder,
	dep_floor: string,
	dir, account: string,
	depth: int,
	remaining: ^int,
	job: ^Discovery_Job,
	marks: ^Credential_Mark_Cache,
	real_home: string,
	alloc: runtime.Allocator,
) {
	if dir == "" || depth > 4 || remaining^ <= 0 do return
	if depth == 0 {
		// Record recursive tree candidate BEFORE existence check.
		disc_deps_add_tree(deps, dir, dep_floor)
	}
	if path_kind(dir) != .Dir do return
	if real_dir := strings.trim_right(fs_real(dir), "/"); real_dir != "" && disc_norm_path(real_dir) != disc_norm_path(dir) {
		if !disc_is_agy_profile_path(real_dir, real_dir, &job.creds) && !disc_cred_match_path(real_dir, &job.creds, marks) {
			disc_deps_add_tree(deps, real_dir)
		}
	}
	ents, ok := disc_list_dir(dir, context.temp_allocator)
	if !ok do return
	slice.sort_by(ents, proc(a, b: os.File_Info) -> bool {
		return a.name < b.name
	})
	for e in ents {
		if remaining^ <= 0 || disc_cancelled(job) do break
		if e.name == "" || e.name == "." || e.name == ".." do continue
		full := fmt.tprintf("%s/%s", strings.trim_right(dir, "/"), e.name)
		if e.type == .Directory {
			disc_scan_copilot_instructions_dir(out, seen, deps, dep_floor, full, account, depth + 1, remaining, job, marks, real_home, alloc)
		} else if strings.has_suffix(strings.to_lower(e.name, context.temp_allocator), ".instructions.md") {
			remaining^ -= 1
			disc_probe_instruction_file(out, seen, deps, dep_floor, "copilot", account, full, true, job, marks, real_home, alloc)
		}
	}
}

@(private = "file")
disc_dedup_instructions :: proc(raw: []Discovery_Native_Instruction, alloc: runtime.Allocator) -> []Discovery_Native_Instruction {
	out := make([dynamic]Discovery_Native_Instruction, 0, len(raw), alloc)
	real_to_idx := make(map[string]int, len(raw), context.temp_allocator)

	add_linked :: proc(dst: ^Native_Instruction_File, path: string, read_only: bool, a: runtime.Allocator) {
		if path == "" || path == dst.source_path do return
		for lp in dst.linked_paths do if lp == path do return
		if dst.linked_paths == nil do dst.linked_paths = make([dynamic]string, 0, 2, a)
		append(&dst.linked_paths, strings.clone(path, a))
		if !read_only do dst.has_writable_link = true
	}

	for item in raw {
		nf := item.info
		rp := strings.trim_right(fs_real(nf.source_path), "/")
		if rp == "" do rp = nf.source_path
		if idx, found := real_to_idx[rp]; found {
			ex := &out[idx]
			prefer_new := false
			if ex.info.has_symlink_ancestor && !nf.has_symlink_ancestor {
				prefer_new = true
			} else if ex.info.has_symlink_ancestor == nf.has_symlink_ancestor && ex.info.read_only && !nf.read_only {
				prefer_new = true
			}
			if prefer_new {
				old_path := ex.info.source_path
				old_ro := ex.info.read_only
				ex.info.harness = nf.harness
				ex.info.account = nf.account
				ex.info.source_path = nf.source_path
				ex.info.filename = nf.filename
				ex.info.bytes = nf.bytes
				ex.info.digest = nf.digest
				ex.info.has_symlink_ancestor = nf.has_symlink_ancestor
				ex.info.can_archive = nf.can_archive
				ex.info.read_only = nf.read_only
				ex.source = item.source
				add_linked(&ex.info, old_path, old_ro, alloc)
			} else {
				add_linked(&ex.info, nf.source_path, nf.read_only, alloc)
			}
		} else {
			cloned := item
			cloned.info.linked_paths = make([dynamic]string, 0, 0, alloc)
			real_to_idx[rp] = len(out)
			append(&out, cloned)
		}
	}
	return out[:]
}

@(private = "file")
disc_scan_global_instructions :: proc(
	job: ^Discovery_Job,
	deps: ^Discovery_Dep_Builder,
	marks: ^Credential_Mark_Cache,
	real_home: string,
	alloc: runtime.Allocator,
) -> []Discovery_Native_Instruction {
	raw := make([dynamic]Discovery_Native_Instruction, 0, 8, context.temp_allocator)
	seen := make(map[string]bool, 16, context.temp_allocator)
	for h in Harness {
		if disc_cancelled(job) do return nil
		n := harness_spec(h).native
		for root in job.native_roots[h] {
			if disc_cancelled(job) do return nil
			fl := disc_global_root_floor(root.dir, job.home)
			for file in n.instructions {
				disc_probe_instruction_file(&raw, &seen, deps, fl, harness_id(h), root.label, fmt.tprintf("%s/%s", root.dir, file), n.read_only, job, marks, real_home, alloc)
			}
			if n.instruction_tree != "" {
				rem := 64
				disc_scan_copilot_instructions_dir(&raw, &seen, deps, fl, fmt.tprintf("%s/%s", root.dir, n.instruction_tree), root.label, 0, &rem, job, marks, real_home, alloc)
			}
		}
	}
	return disc_dedup_instructions(raw[:], alloc)
}

@(private = "file")
disc_scan_workspace_instructions :: proc(
	job: ^Discovery_Job,
	deps: ^Discovery_Dep_Builder,
	global_instructions: []Discovery_Native_Instruction,
	marks: ^Credential_Mark_Cache,
	real_home: string,
	alloc: runtime.Allocator,
) -> (combined: []Discovery_Native_Instruction, native_files: []Discovery_Workspace_Native_File) {
	raw := make([dynamic]Discovery_Native_Instruction, 0, len(global_instructions) + 8, context.temp_allocator)
	seen := make(map[string]bool, 16, context.temp_allocator)
	for g in global_instructions {
		c := disc_clone_native_instruction(g, alloc)
		seen[fmt.tprintf("%s\x00%s", c.info.source_path, c.info.account)] = true
		append(&raw, c)
	}

	target_clean := disc_clean_ws(job.workspace, context.temp_allocator)
	target_real := target_clean != "" ? strings.trim_right(fs_real(target_clean), "/") : ""
	for p in job.projects {
		if disc_cancelled(job) do return nil, nil
		if target_clean != "" && !customization_project_matches_target(p.cwd, target_clean, target_real) do continue
		for h in Harness {
			n := harness_spec(h).native
			if n.project_instructions == "" do continue
			dir := fmt.tprintf("%s/%s", p.cwd, n.project_instructions)
			// Record missing project instruction candidates BEFORE checking if dir exists!
			for file in n.instructions {
				disc_deps_add_file(deps, fmt.tprintf("%s/%s", dir, file), p.cwd)
			}
			if n.instruction_tree != "" {
				disc_deps_add_tree(deps, fmt.tprintf("%s/%s", dir, n.instruction_tree), p.cwd)
			}
			if path_kind(dir) != .Dir do continue
			for file in n.instructions {
				disc_probe_instruction_file(&raw, &seen, deps, p.cwd, harness_id(h), p.label, fmt.tprintf("%s/%s", dir, file), n.read_only, job, marks, real_home, alloc)
			}
			if n.instruction_tree != "" {
				rem := 64
				disc_scan_copilot_instructions_dir(&raw, &seen, deps, p.cwd, fmt.tprintf("%s/%s", dir, n.instruction_tree), p.label, 0, &rem, job, marks, real_home, alloc)
			}
		}
	}
	combined = disc_dedup_instructions(raw[:], alloc)

	// Workspace adapter native_files (CLAUDE.md, CLAUDE.local.md, .claude/CLAUDE.md, AGENTS.override.md, GEMINI.md, ...).
	// Absent entries are kept with exists = false to match instruction_plan_input_with_natives.
	nf_out := make([dynamic]Discovery_Workspace_Native_File, 0, 8, alloc)
	for a in job.adapters {
		if disc_cancelled(job) do return nil, nil
		for rel in a.native_files {
			fpath := fmt.tprintf("%s/%s", job.workspace, rel)
			disc_deps_add_file(deps, fpath, job.workspace)
			p_owned := strings.clone(fpath, alloc)
			src := Instruction_Source{path = p_owned}
			if !disc_is_agy_profile_path(fpath, "", &job.creds) && !disc_cred_match_path(fpath, &job.creds, marks) {
				r := fsio_read(fpath, {
					max_bytes    = LEDGER_FILE_CAP,
					nofollow     = true,
					creds        = &job.creds,
					marks        = marks,
					resolve_real = true,
					use_fsnap    = false,
				}, context.temp_allocator)
				if r.err == .None && !(r.real != "" && disc_is_agy_profile_path(r.real, r.real, &job.creds)) {
					src.text = strings.clone(r.text, alloc)
					src.exists = true
				}
			}
			append(&nf_out, Discovery_Workspace_Native_File{harness = strings.clone(a.harness, alloc), source = src})
		}
	}
	native_files = nf_out[:]
	return
}

// ---- Family 2: Native skills (customization_discover_native_skills_raw) ----

@(private = "file")
disc_scan_skill_dir :: proc(
	out: ^[dynamic]Native_Skill_Item,
	seen: ^map[string]bool,
	deps: ^Discovery_Dep_Builder,
	dep_floor: string,
	skills_root, harness: string,
	also_codex: bool,
	account: string,
	read_only: bool,
	job: ^Discovery_Job,
	marks: ^Credential_Mark_Cache,
	real_home: string,
	owned_roots, writable_roots: []string,
	alloc: runtime.Allocator,
) {
	if skills_root == "" || disc_cancelled(job) do return
	clean_root, _ := filepath.clean(skills_root, context.temp_allocator)
	if clean_root == "" || !strings.has_prefix(clean_root, "/") do return
	// Record skills tree candidate BEFORE existence checks.
	disc_deps_add_tree(deps, clean_root, dep_floor)

	if disc_is_agy_profile_path(clean_root, "", &job.creds) || disc_cred_match_path(clean_root, &job.creds, marks) do return
	if path_kind(clean_root) != .Dir do return
	if real_root := strings.trim_right(fs_real(clean_root), "/"); real_root != "" {
		if disc_is_agy_profile_path(real_root, real_root, &job.creds) || disc_cred_match_path(real_root, &job.creds, marks) do return
		if disc_norm_path(real_root) != disc_norm_path(clean_root) {
			disc_deps_add_tree(deps, real_root)
		}
	}

	entries, ok := disc_list_dir(clean_root, context.temp_allocator)
	if !ok do return

	names := make([dynamic]string, 0, min(len(entries), NATIVE_SKILL_DIR_MAX), context.temp_allocator)
	for e in entries {
		if len(names) >= NATIVE_SKILL_DIR_MAX do break
		if e.name == "" || e.name == "." || e.name == ".." do continue
		if e.name == ".DS_Store" || e.name == ".localized" || strings.has_prefix(e.name, "._") do continue
		append(&names, e.name)
	}
	slice.sort(names[:])

	for nm in names {
		if disc_cancelled(job) do break
		sdir := fmt.tprintf("%s/%s", strings.trim_right(clean_root, "/"), nm)
		key := fmt.tprintf("%s\x00%s", sdir, account)
		if seen^[key] do continue

		if disc_is_agy_profile_path(sdir, "", &job.creds) || disc_cred_match_path(sdir, &job.creds, marks) do continue
		if path_kind(sdir) != .Dir do continue

		// Record physical target directory of symlinked skills BEFORE reading SKILL.md so external
		// edits to /opt/shared/foo/SKILL.md or new assets invalidate and refresh discovery.
		real_s := strings.trim_right(fs_real(sdir), "/")
		if real_s == "" do real_s = sdir
		real_s_safe := !disc_is_agy_profile_path(real_s, real_s, &job.creds) && !disc_cred_match_path(real_s, &job.creds, marks)
		if real_s_safe && disc_norm_path(real_s) != disc_norm_path(sdir) {
			disc_deps_add_tree(deps, real_s)
		}

		skill_md := fmt.tprintf("%s/SKILL.md", sdir)
		if memory_is_symlink_path(skill_md) {
			if real_md := strings.trim_right(fs_real(skill_md), "/"); real_md != "" &&
				!disc_is_agy_profile_path(real_md, real_md, &job.creds) && !disc_cred_match_path(real_md, &job.creds, marks) &&
				!disc_path_under(disc_norm_path(real_md), disc_norm_path(real_s)) {
				disc_deps_add_file(deps, real_md)
			}
		}
		is_sym := memory_is_symlink_path(sdir) || memory_is_symlink_path(skill_md)
		has_sym_anc := disc_path_has_symlink_ancestor(sdir, job.home, real_home, stop_at_home = true) ||
			disc_path_has_symlink_ancestor(skill_md, job.home, real_home, stop_at_home = true)
		any_sym := is_sym || has_sym_anc

		raw_md, exists, is_reg, rerr := disc_read_native_bounded(
			skill_md,
			CUSTOMIZATION_INSTRUCTION_MAX_BYTES,
			nofollow = !any_sym,
			job = job,
			marks = marks,
			allocator = context.temp_allocator,
		)
		if !exists || !is_reg || rerr != "" do continue

		seen^[key] = true

		slug := ""
		desc := ""
		meta, body, fm_ok, _ := skill_parse_frontmatter(raw_md, context.temp_allocator)
		if fm_ok {
			if skill_name_ok(meta.name) do slug = meta.name
			desc = strings.trim_space(meta.description)
			if desc == "" do desc = native_skill_first_desc_line(body, context.temp_allocator)
		} else {
			desc = native_skill_first_desc_line(raw_md, context.temp_allocator)
		}
		if slug == "" {
			low_nm := strings.to_lower(nm, context.temp_allocator)
			slug = skill_name_ok(low_nm) ? low_nm : nm
		}

		asset_files := make([dynamic]string, 0, 4, alloc)
		scan_dir := sdir
		if is_sym {
			if real_s != "" && real_s_safe {
				scan_dir = real_s
			} else {
				scan_dir = ""
			}
		}
		if scan_dir != "" {
			if scan, serr := skill_scan_assets(scan_dir, context.temp_allocator); serr == "" {
				for af in scan.files {
					append(&asset_files, strings.clone(af.rel_path, alloc))
				}
			}
		}

		can_arch := !read_only && !any_sym
		can_rm := disc_native_skill_can_remove(sdir, real_s, harness, read_only, can_arch, job, marks, real_home, owned_roots, writable_roots)
		append(out, Native_Skill_Item {
			name                 = strings.clone(slug, alloc),
			description          = strings.clone(desc, alloc),
			harness              = strings.clone(harness, alloc),
			also_codex           = also_codex,
			account              = strings.clone(account, alloc),
			source_path          = strings.clone(sdir, alloc),
			real_path            = strings.clone(real_s, alloc),
			is_symlink           = is_sym,
			has_symlink_ancestor = has_sym_anc || is_sym,
			can_archive          = can_arch,
			can_remove_cached    = can_rm,
			read_only            = read_only,
			file_count           = len(asset_files),
			asset_files          = asset_files,
		})
	}
}

@(private = "file")
disc_scan_native_skills :: proc(
	job: ^Discovery_Job,
	deps: ^Discovery_Dep_Builder,
	marks: ^Credential_Mark_Cache,
	real_home: string,
	owned_roots, writable_roots: []string,
	alloc: runtime.Allocator,
) -> []Native_Skill_Item {
	raw := make([dynamic]Native_Skill_Item, 0, 16, alloc)
	seen := make(map[string]bool, 32, context.temp_allocator)

	for h in Harness {
		if disc_cancelled(job) do return nil
		n := harness_spec(h).native
		for root in job.native_roots[h] {
			fl := disc_global_root_floor(root.dir, job.home)
			disc_scan_skill_dir(&raw, &seen, deps, fl, fmt.tprintf("%s/%s", root.dir, n.skills), harness_id(h), false, root.label, n.read_only, job, marks, real_home, owned_roots, writable_roots, alloc)
		}
		if n.shared_root != "" && job.home != "" {
			pi_n := harness_spec(.Pi).native
			shared_fl := fmt.tprintf("%s/%s", job.home, pi_n.shared_root)
			disc_scan_skill_dir(&raw, &seen, deps, shared_fl, fmt.tprintf("%s/%s/%s", job.home, pi_n.shared_root, pi_n.skills), harness_id(.Pi), true, "default", false, job, marks, real_home, owned_roots, writable_roots, alloc)
		}
	}

	for p in job.projects {
		if disc_cancelled(job) do return nil
		for h in Harness {
			n := harness_spec(h).native
			for rel in n.project_skills {
				fl := disc_project_dot_floor(p.cwd, rel)
				disc_scan_skill_dir(&raw, &seen, deps, fl, fmt.tprintf("%s/%s", p.cwd, rel), harness_id(h), false, p.label, n.read_only, job, marks, real_home, owned_roots, writable_roots, alloc)
			}
		}
	}
	return raw[:]
}

// ---- Family 3: Native Crew profiles (subagent_discover_custom_files) ----

@(private = "file")
disc_scan_subagent_tree :: proc(
	out: ^[dynamic]Subagent_Custom_File,
	seen_dirs: ^map[string]bool,
	root_count: ^int,
	harness, dir, account, scope_kind, project_path: string,
	ext_mode: Subagent_Scan_Ext,
	can_archive_root: bool,
	depth: int,
	job: ^Discovery_Job,
	marks: ^Credential_Mark_Cache,
	real_home: string,
	owned_roots: []string,
	alloc: runtime.Allocator,
) {
	if dir == "" || depth > SUBAGENT_SCAN_MAX_DEPTH || disc_cancelled(job) do return
	if root_count^ >= SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT || len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do return
	real_dir := strings.trim_right(fs_real(dir), "/")
	if disc_is_agy_profile_path(dir, real_dir, &job.creds) || disc_is_deckhand_owned(dir, real_dir, owned_roots) do return
	ok_dir, _, _ := subagent_verify_dir_nofollow(dir)
	if !ok_dir do return
	stop_home := scope_kind == "global"
	if disc_path_has_symlink_ancestor(dir, job.home, real_home, stop_at_home = stop_home) do return
	if real_dir == "" do return

	dedup_key := fmt.tprintf("%s:%s:%s", harness, scope_kind, real_dir)
	if seen_dirs^[dedup_key] do return
	seen_dirs^[strings.clone(dedup_key, context.temp_allocator)] = true

	entries, ok := disc_list_dir(dir, context.temp_allocator)
	if !ok do return

	names := make([dynamic]string, 0, len(entries), context.temp_allocator)
	for e in entries {
		if e.name == "" || strings.has_prefix(e.name, ".") do continue
		append(&names, e.name)
	}
	slice.sort(names[:])

	clean_dir := strings.trim_right(dir, "/")
	for ename in names {
		if root_count^ >= SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT || len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL || disc_cancelled(job) do break
		full := fmt.tprintf("%s/%s", clean_dir, ename)
		if disc_cred_match_path(full, &job.creds, marks) do continue
		if memory_is_symlink_path(full) || disc_path_has_symlink_ancestor(full, job.home, real_home, stop_at_home = stop_home) do continue

		kind, link, _ := path_lstat(full)
		if kind == .Missing || link do continue

		if kind == .Dir {
			if strings.equal_fold(ename, "skills") do continue
			disc_scan_subagent_tree(out, seen_dirs, root_count, harness, full, account, scope_kind, project_path, ext_mode, can_archive_root, depth + 1, job, marks, real_home, owned_roots, alloc)
			continue
		}
		if kind != .File do continue

		stem := ""
		fmt_tag := "md"
		switch ext_mode {
		case .Markdown:
			if !strings.has_suffix(ename, ".md") || strings.has_suffix(ename, ".chain.md") do continue
			if subagent_is_non_agent_doc(ename) do continue
			stem = strings.trim_suffix(ename, ".md")
		case .Copilot_Md:
			if strings.has_suffix(ename, ".chain.md") do continue
			if strings.has_suffix(ename, ".agent.md") {
				stem = strings.trim_suffix(ename, ".agent.md")
			} else if strings.has_suffix(ename, ".md") {
				if subagent_is_non_agent_doc(ename) do continue
				stem = strings.trim_suffix(ename, ".md")
			} else {
				continue
			}
		case .Codex_Toml:
			if !strings.has_suffix(ename, ".toml") do continue
			stem = strings.trim_suffix(ename, ".toml")
			fmt_tag = "toml"
		}
		if stem == "" do continue

		r := fsio_read(full, {
			max_bytes    = SUBAGENT_CUSTOM_READ_CAP,
			nofollow     = true,
			allow_cut    = true,
			creds        = &job.creds,
			marks        = marks,
			resolve_real = true,
			use_fsnap    = false,
		}, context.temp_allocator)
		if r.err != .None do continue
		if r.real != "" && disc_is_agy_profile_path(r.real, r.real, &job.creds) do continue

		raw_bytes := r.bytes
		if r.cut do raw_bytes = subagent_trim_incomplete_utf8(raw_bytes)
		raw := string(raw_bytes)
		bcount := int(max(i64(0), r.size))
		append(out, Subagent_Custom_File {
			harness          = strings.clone(harness, alloc),
			name             = strings.clone(stem, alloc),
			path             = strings.clone(full, alloc),
			scope_kind       = strings.clone(scope_kind, alloc),
			project_path     = strings.clone(project_path, alloc),
			account          = strings.clone(account != "" ? account : "default", alloc),
			format           = fmt_tag,
			can_archive      = can_archive_root,
			bytes            = bcount,
			lines            = subagent_line_count(raw),
			estimated_tokens = (bcount + 3) / 4,
		})
		root_count^ += 1
	}
}

@(private = "file")
disc_scan_native_profiles :: proc(
	job: ^Discovery_Job,
	deps: ^Discovery_Dep_Builder,
	marks: ^Credential_Mark_Cache,
	real_home: string,
	owned_roots: []string,
	alloc: runtime.Allocator,
) -> []Subagent_Custom_File {
	out := make([dynamic]Subagent_Custom_File, 0, 8, alloc)
	seen := make(map[string]bool, 16, context.temp_allocator)

	order := [len(Harness)]Harness{.Pi, .Claude, .Agy, .Copilot, .Codex}
	for h in order {
		if disc_cancelled(job) do return nil
		n := harness_spec(h).native
		for root in job.agent_roots[h] {
			rc := 0
			dir := fmt.tprintf("%s/%s", root.dir, n.agents)
			disc_deps_add_tree(deps, dir, disc_global_root_floor(root.dir, job.home))
			disc_scan_subagent_tree(&out, &seen, &rc, harness_id(h), dir, root.label, "global", "", n.format, !n.read_only, 0, job, marks, real_home, owned_roots, alloc)
		}
		if job.home != "" && n.shared_root != "" {
			rc := 0
			dir := fmt.tprintf("%s/%s", job.home, n.shared_root)
			disc_deps_add_tree(deps, dir, dir)
			disc_scan_subagent_tree(&out, &seen, &rc, harness_id(h), dir, "default", "global", "", n.format, !n.read_only, 0, job, marks, real_home, owned_roots, alloc)
		}
	}

	seen_projs := make(map[string]bool, 8, context.temp_allocator)
	for p in job.projects {
		if disc_cancelled(job) do break
		if p.temp do continue
		for h in order {
			n := harness_spec(h).native
			for rel in n.project_agents {
				disc_deps_add_tree(deps, fmt.tprintf("%s/%s", p.cwd, rel), disc_project_dot_floor(p.cwd, rel))
			}
		}
		if len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do continue
		if path_kind(p.cwd) != .Dir do continue
		real_cwd := strings.trim_right(fs_real(p.cwd), "/")
		if real_cwd == "" || memory_is_symlink_path(real_cwd) do continue
		if seen_projs[real_cwd] do continue
		seen_projs[strings.clone(real_cwd, context.temp_allocator)] = true

		plbl := p.label != "" ? p.label : filepath.base(real_cwd)
		for h in order {
			n := harness_spec(h).native
			for rel in n.project_agents {
				rc := 0
				dir := fmt.tprintf("%s/%s", real_cwd, rel)
				if disc_norm_path(real_cwd) != disc_norm_path(p.cwd) {
					disc_deps_add_tree(deps, dir, disc_project_dot_floor(real_cwd, rel))
				}
				disc_scan_subagent_tree(&out, &seen, &rc, harness_id(h), dir, plbl, "project", real_cwd, n.format, !n.read_only, 0, job, marks, real_home, owned_roots, alloc)
			}
		}
	}

	slice.sort_by(out[:], proc(a, b: Subagent_Custom_File) -> bool {
		if a.harness != b.harness do return a.harness < b.harness
		if a.scope_kind != b.scope_kind do return a.scope_kind < b.scope_kind
		if a.name != b.name do return a.name < b.name
		return a.path < b.path
	})
	return out[:]
}

// ---- Family 4: Native prompt folders ----

@(private = "file")
disc_scan_native_prompts :: proc(
	job: ^Discovery_Job,
	deps: ^Discovery_Dep_Builder,
	marks: ^Credential_Mark_Cache,
	real_home: string,
	alloc: runtime.Allocator,
) -> []Discovery_Prompt_Item {
	out := make([dynamic]Discovery_Prompt_Item, 0, 8, alloc)
	for root in job.prompt_roots {
		if disc_cancelled(job) do return nil
		if root.dir == "" do continue
		// Record prompt folder BEFORE existence checks so newly created prompt folders/files match.
		fl := ""
		if root.ws != "" {
			ws_c := strings.trim_right(root.ws, "/")
			if len(root.dir) > len(ws_c) + 1 && root.dir[len(ws_c)] == '/' && strings.has_prefix(root.dir, ws_c) {
				fl = disc_project_dot_floor(ws_c, root.dir[len(ws_c) + 1:])
			} else {
				fl = ws_c
			}
		} else {
			fl = disc_global_root_floor(root.dir, job.home)
		}
		disc_deps_add_tree(deps, root.dir, fl)

		if disc_path_has_symlink_ancestor(root.dir, job.home, real_home, stop_at_home = true) do continue
		real_dir := fs_real(root.dir)
		if disc_is_agy_profile_path(root.dir, real_dir, &job.creds) do continue
		entries, ok := disc_list_dir(root.dir, context.temp_allocator)
		if !ok do continue
		for entry in entries {
			if entry.type != .Regular || !strings.has_suffix(entry.name, ".md") || strings.has_prefix(entry.name, ".") do continue
			name := strings.trim_suffix(entry.name, ".md")
			id := fmt.tprintf("prompt:%s:%s", root.harness, name)
			if !catalog_id_ok(id) || disc_cred_match_path(entry.fullpath, &job.creds, marks) do continue
			append(&out, Discovery_Prompt_Item {
				id      = strings.clone(id, alloc),
				name    = strings.clone(name, alloc),
				harness = strings.clone(root.harness, alloc),
				owner   = strings.clone(root.owner, alloc),
				origin  = strings.clone(entry.fullpath, alloc),
				project = strings.clone(root.ws, alloc),
			})
		}
	}
	return out[:]
}

// ---- Family 5: Codex plugins + Codex config.toml MCP names ----

@(private = "file")
disc_scan_codex :: proc(
	job: ^Discovery_Job,
	deps: ^Discovery_Dep_Builder,
	marks: ^Credential_Mark_Cache,
	alloc: runtime.Allocator,
) -> (plugins_out: []Discovery_Codex_Account_Plugins, mcp_out: []Ui_Cp_Mcp) {
	if len(job.codex_accounts) == 0 do return nil, nil
	p_list := make([dynamic]Discovery_Codex_Account_Plugins, 0, len(job.codex_accounts), alloc)
	m_list := make([dynamic]Ui_Cp_Mcp, 0, 4, alloc)

	for a in job.codex_accounts {
		if disc_cancelled(job) do return nil, nil
		fl := disc_global_root_floor(a.dir, job.home)
		disc_deps_add_tree(deps, fmt.tprintf("%s/plugins/cache", strings.trim_right(a.dir, "/")), fl)
		scanned := codex_plugins_scan_dir(a.dir, alloc)
		append(&p_list, Discovery_Codex_Account_Plugins {
			dir     = strings.clone(a.dir, alloc),
			label   = strings.clone(a.label, alloc),
			plugins = scanned,
		})
		path, _ := filepath.join({a.dir, "config.toml"}, context.temp_allocator)
		disc_deps_add_file(deps, path, fl)
		if !disc_is_agy_profile_path(path, "", &job.creds) {
			r := fsio_read(path, {
				max_bytes    = 1 << 20,
				nofollow     = true,
				allow_cut    = true,
				creds        = &job.creds,
				marks        = marks,
				resolve_real = true,
				use_fsnap    = false,
			}, context.temp_allocator)
			if r.err == .None && r.text != "" && !(r.real != "" && disc_is_agy_profile_path(r.real, r.real, &job.creds)) {
				ui_cp_codex_mcp_parse(&m_list, a.label, r.text, path, alloc)
			}
		}
	}
	return p_list[:], m_list[:]
}

// ---- Worker execution & publication ----

@(private = "file")
disc_execute_job :: proc(job: ^Discovery_Job) -> (published: bool) {
	scratch: virtual.Arena
	if virtual.arena_init_growing(&scratch) != nil do return false
	defer virtual.arena_destroy(&scratch)

	old_temp := context.temp_allocator
	context.temp_allocator = virtual.arena_allocator(&scratch)
	defer context.temp_allocator = old_temp

	sync.lock(&disc.mu)
	disc.stats.scans += 1
	sync.unlock(&disc.mu)

	marks := credential_mark_cache_init(virtual.arena_allocator(&scratch))
	defer credential_mark_cache_free(&marks)

	real_home := job.home != "" ? strings.trim_right(fs_real(job.home), "/") : ""
	real_env_home := job.env_home != "" ? strings.trim_right(fs_real(job.env_home), "/") : ""

	// Precompute deckhand-owned roots (logical + real) once per job without touching globals.
	owned_buf: [6]string
	owned_n := 0
	for raw_r in ([3]string{job.notes_root, job.data_root, job.home_root_dir}) {
		if raw_r == "" do continue
		owned_buf[owned_n] = raw_r
		owned_n += 1
		if rr := strings.trim_right(fs_real(raw_r), "/"); rr != "" && rr != raw_r {
			owned_buf[owned_n] = rr
			owned_n += 1
		}
	}
	owned_roots := owned_buf[:owned_n]

	// Precompute writable native harness roots (logical + real) once per job for can_remove.
	writable_dyn := make([dynamic]string, 0, 16, context.temp_allocator)
	add_writable :: proc(dst: ^[dynamic]string, raw_r: string) {
		r := strings.trim_right(raw_r, "/")
		if r == "" do return
		if !slice.contains(dst[:], r) do append(dst, r)
		if rr := strings.trim_right(fs_real(r), "/"); rr != "" && !slice.contains(dst[:], rr) {
			append(dst, rr)
		}
	}
	for h in ([3]Harness{.Pi, .Claude, .Codex}) {
		for r in job.native_roots[h] do add_writable(&writable_dyn, r.dir)
	}
	if job.home != "" {
		add_writable(&writable_dyn, fmt.tprintf("%s/.agents", job.home))
		add_writable(&writable_dyn, fmt.tprintf("%s/.gemini", job.home))
	}
	writable_roots := writable_dyn[:]

	when ODIN_TEST {
		if discovery_test_step_hook != nil do discovery_test_step_hook(job.gen, job.workspace)
	}
	if disc_cancelled(job) {
		sync.lock(&disc.mu)
		disc.stats.cancelled += 1
		sync.unlock(&disc.mu)
		return false
	}

	next_global: ^Discovery_Global_Snap
	global_ins_for_ws: []Discovery_Native_Instruction

	if job.scan_global {
		g_arena := disc_arena_new()
		if g_arena == nil do return false
		ga := virtual.arena_allocator(g_arena)
		g_deps_b := disc_deps_builder_init(context.temp_allocator)

		g_ins := disc_scan_global_instructions(job, &g_deps_b, &marks, real_home, ga)
		if disc_cancelled(job) {
			disc_arena_free(&g_arena)
			sync.lock(&disc.mu)
			disc.stats.cancelled += 1
			sync.unlock(&disc.mu)
			return false
		}
		g_skills := disc_scan_native_skills(job, &g_deps_b, &marks, real_home, owned_roots, writable_roots, ga)
		if disc_cancelled(job) {
			disc_arena_free(&g_arena)
			sync.lock(&disc.mu)
			disc.stats.cancelled += 1
			sync.unlock(&disc.mu)
			return false
		}
		g_profiles := disc_scan_native_profiles(job, &g_deps_b, &marks, real_home, owned_roots, ga)
		if disc_cancelled(job) {
			disc_arena_free(&g_arena)
			sync.lock(&disc.mu)
			disc.stats.cancelled += 1
			sync.unlock(&disc.mu)
			return false
		}
		g_prompts := disc_scan_native_prompts(job, &g_deps_b, &marks, real_home, ga)
		if disc_cancelled(job) {
			disc_arena_free(&g_arena)
			sync.lock(&disc.mu)
			disc.stats.cancelled += 1
			sync.unlock(&disc.mu)
			return false
		}
		g_codex_plugins, g_codex_mcp := disc_scan_codex(job, &g_deps_b, &marks, ga)
		if disc_cancelled(job) {
			disc_arena_free(&g_arena)
			sync.lock(&disc.mu)
			disc.stats.cancelled += 1
			sync.unlock(&disc.mu)
			return false
		}

		g_deps := disc_deps_finalize(&g_deps_b, job, &marks, job.home, real_home, job.env_home, real_env_home, ga)
		next_global = new(Discovery_Global_Snap, disc_heap_alloc())
		next_global^ = Discovery_Global_Snap {
			arena         = g_arena,
			inv_gen       = job.inv_gen,
			home          = strings.clone(job.home, ga),
			notes_root    = strings.clone(job.notes_root, ga),
			data_root     = strings.clone(job.data_root, ga),
			projects_hash = job.projects_hash,
			accounts_hash = job.accounts_hash,
			instructions  = g_ins,
			skills        = g_skills,
			profiles      = g_profiles,
			prompts       = g_prompts,
			codex_plugins = g_codex_plugins,
			codex_mcp     = g_codex_mcp,
			deps          = g_deps,
		}
		global_ins_for_ws = g_ins
	} else if job.scan_workspace && job.workspace != "" {
		// Copy cached global instructions under leaf lock for merging with workspace instructions.
		sync.lock(&disc.mu)
		if disc.global != nil && disc.global.inv_gen == job.inv_gen {
			tmp := make([]Discovery_Native_Instruction, len(disc.global.instructions), context.temp_allocator)
			for g, i in disc.global.instructions do tmp[i] = disc_clone_native_instruction(g, context.temp_allocator)
			global_ins_for_ws = tmp
		}
		sync.unlock(&disc.mu)
	}

	next_ws: ^Discovery_Workspace_Snap
	if job.scan_workspace && job.workspace != "" {
		w_arena := disc_arena_new()
		if w_arena == nil {
			disc_global_free(&next_global)
			return false
		}
		wa := virtual.arena_allocator(w_arena)
		w_deps_b := disc_deps_builder_init(context.temp_allocator)
		w_ins, w_nf := disc_scan_workspace_instructions(job, &w_deps_b, global_ins_for_ws, &marks, real_home, wa)
		if disc_cancelled(job) {
			disc_arena_free(&w_arena)
			disc_global_free(&next_global)
			sync.lock(&disc.mu)
			disc.stats.cancelled += 1
			sync.unlock(&disc.mu)
			return false
		}
		w_deps := disc_deps_finalize(&w_deps_b, job, &marks, job.home, real_home, job.env_home, real_env_home, wa)
		next_ws = new(Discovery_Workspace_Snap, disc_heap_alloc())
		next_ws^ = Discovery_Workspace_Snap {
			arena        = w_arena,
			workspace    = strings.clone(job.workspace, wa),
			inv_gen      = job.inv_gen,
			home         = strings.clone(job.home, wa),
			instructions = w_ins,
			native_files = w_nf,
			deps         = w_deps,
		}
	}

	// Publish atomically under LEAF lock (reject if invalidated or superseded during scan).
	old_global: ^Discovery_Global_Snap
	old_ws: ^Discovery_Workspace_Snap
	evicted_ws: ^Discovery_Workspace_Snap
	evicted_key: string
	h := disc_heap_alloc()

	sync.lock(&disc.mu)
	if sync.atomic_load(&disc.stop) || sync.atomic_load(&disc.inv_gen) != job.inv_gen || (!job.sync_mode && sync.atomic_load(&disc.req_gen) != job.gen) {
		disc.stats.cancelled += 1
		sync.unlock(&disc.mu)
		disc_global_free(&next_global)
		disc_ws_free(&next_ws)
		return false
	}

	gen := sync.atomic_add(&disc.pub_gen, 1) + 1
	if next_global != nil {
		next_global.gen = gen
		old_global = disc.global
		disc.global = next_global
		next_global = nil
	}
	if next_ws != nil {
		next_ws.gen = gen
		if disc.workspaces == nil do disc.workspaces = make(map[string]^Discovery_Workspace_Snap, 8, h)
		if existing, ok := disc.workspaces[next_ws.workspace]; ok {
			old_ws = existing
			disc.workspaces[next_ws.workspace] = next_ws
		} else {
			if len(disc.workspaces) >= DISCOVERY_MAX_WORKSPACES {
				// Evict oldest generation entry to keep memory strictly bounded.
				oldest_k := ""
				oldest_gen := max(u64)
				for k, v in disc.workspaces {
					if v.gen < oldest_gen {
						oldest_gen = v.gen
						oldest_k = k
					}
				}
				if oldest_k != "" {
					evicted_ws = disc.workspaces[oldest_k]
					evicted_key = oldest_k
					delete_key(&disc.workspaces, oldest_k)
				}
			}
			disc.workspaces[strings.clone(next_ws.workspace, h)] = next_ws
		}
		next_ws = nil
	}
	disc.stats.published += 1
	sync.unlock(&disc.mu)

	// Destroy replaced arenas outside disc.mu.
	disc_global_free(&old_global)
	disc_ws_free(&old_ws)
	if evicted_ws != nil {
		disc_ws_free(&evicted_ws)
		delete(evicted_key, h)
	}
	return true
}

// Control-plane parts that read discovery_cached_* snapshots.
@(private = "file")
DISCOVERY_CP_PARTS :: Ui_Cp_Parts{.Catalog, .Instructions, .Settings_Skills, .Settings_Profiles, .Settings_Plugins}

@(private = "file")
disc_worker_proc :: proc() {
	for {
		sync.lock(&disc.mu)
		for !sync.atomic_load(&disc.stop) && disc.pending == nil {
			sync.cond_wait(&disc.cond, &disc.mu)
		}
		if sync.atomic_load(&disc.stop) {
			disc.running = false
			sync.cond_broadcast(&disc.done_cond)
			sync.unlock(&disc.mu)
			return
		}
		job := disc.pending
		disc.pending = nil
		disc.running = true
		disc.running_view_driven = job.view_driven
		sync.unlock(&disc.mu)

		published := disc_execute_job(job)
		disc_job_free(&job)

		// Bump control-plane input generation BEFORE marking idle and broadcasting done_cond,
		// so any waiter (including discovery_flush_for_test) always observes the bumped generation.
		// ui_control_plane_input_moved() is strictly lock-free and never acquires disc.mu.
		if published {
			ui_control_plane_input_moved(DISCOVERY_CP_PARTS)
		}

		sync.lock(&disc.mu)
		disc.running = false
		disc.running_view_driven = false
		if disc.pending == nil do sync.cond_broadcast(&disc.done_cond)
		sync.unlock(&disc.mu)
	}
}

// ---- Public trigger, invalidation, lifecycle, and invariant API ----

// Requests on-demand native discovery for (global, workspace) on the background worker.
// Main thread only. O(1) no-op (zero allocations, zero disk I/O) when already warm or queued
// for the exact same (inv_gen, home, projects, accounts, workspace).
discovery_want :: proc(workspace := "", force := false, view_driven := false) {
	ws := disc_clean_ws(workspace, context.temp_allocator)
	home := strings.trim_right(customization_home_dir(context.temp_allocator), "/")
	notes_root := strings.trim_right(memory_notes_root_dir(context.temp_allocator), "/")
	droot := strings.trim_right(data_dir(context.temp_allocator), "/")
	proj_h := disc_projects_hash()
	acct_h := disc_accounts_hash()

	need_global := force
	need_ws := force && ws != ""

	sync.lock(&disc.mu)
	if sync.atomic_load(&disc.stop) {
		sync.unlock(&disc.mu)
		return
	}
	if view_driven {
		if !disc.view_open {
			disc.view_open = true
			if disc.stale_on_reopen {
				disc.stale_on_reopen = false
				sync.atomic_add(&disc.inv_gen, 1)
				disc_clear_last_req_locked()
			}
		}
	}
	inv := sync.atomic_load(&disc.inv_gen)
	if !force {
		global_warm := disc.global != nil &&
			disc.global.inv_gen == inv &&
			disc.global.home == home &&
			disc.global.notes_root == notes_root &&
			disc.global.data_root == droot &&
			disc.global.projects_hash == proj_h &&
			disc.global.accounts_hash == acct_h
		ws_warm := ws == ""
		if !ws_warm {
			if w, ok := disc.workspaces[ws]; ok && w.inv_gen == inv && w.home == home {
				ws_warm = true
			}
		}
		if global_warm && ws_warm {
			sync.unlock(&disc.mu)
			return
		}
		// Already requested/in-flight for this exact key?
		if disc.last_req_valid &&
			disc.last_req_inv == inv &&
			disc.last_req_home == home &&
			disc.last_req_notes == notes_root &&
			disc.last_req_data == droot &&
			disc.last_req_proj_hash == proj_h &&
			disc.last_req_acct_hash == acct_h &&
			(ws == "" || disc.last_req_ws == ws) &&
			(disc.running || disc.pending != nil) {
			sync.unlock(&disc.mu)
			return
		}
		need_global = !global_warm
		need_ws = (!ws_warm || need_global) && ws != ""
	}
	sync.unlock(&disc.mu)

	gen := sync.atomic_add(&disc.req_gen, 1) + 1
	job := disc_build_job(ws, need_global, need_ws, inv, gen, false, view_driven, home, notes_root, droot, proj_h, acct_h)
	if job == nil do return

	superseded: ^Discovery_Job
	h := disc_heap_alloc()
	sync.lock(&disc.mu)
	if sync.atomic_load(&disc.stop) || sync.atomic_load(&disc.inv_gen) != inv {
		sync.unlock(&disc.mu)
		disc_job_free(&job)
		return
	}
	if disc.pending != nil {
		superseded = disc.pending
		disc.stats.coalesced += 1
	}
	disc.pending = job
	disc.stats.requests += 1

	disc_clear_last_req_locked()
	disc.last_req_inv = inv
	disc.last_req_home = strings.clone(home, h)
	disc.last_req_notes = strings.clone(notes_root, h)
	disc.last_req_data = strings.clone(droot, h)
	disc.last_req_proj_hash = proj_h
	disc.last_req_acct_hash = job.accounts_hash
	disc.last_req_ws = strings.clone(ws, h)
	disc.last_req_valid = true

	if disc.worker == nil {
		prev_alloc := context.allocator
		context.allocator = disc_heap_alloc()
		disc.worker = thread.create_and_start(disc_worker_proc, runtime.default_context())
		context.allocator = prev_alloc
	}
	sync.cond_signal(&disc.cond)
	sync.unlock(&disc.mu)

	disc_job_free(&superseded)
}

// Handles discovery view open -> close transition (leaving Tools/Settings/Instructions/Setup to
// .Sessions/.Files/.Jobs/Atlas): cancels view-driven pending/in-flight work and marks warm
// snapshots stale WITHOUT discarding cached rows (so UI stays warm/zero-flash on reopen and
// asynchronously revalidates). Active watch dirs drop immediately via discovery_watch_dirs().
discovery_note_closed :: proc() {
	old_pending: ^Discovery_Job
	sync.lock(&disc.mu)
	if !disc.view_open {
		sync.unlock(&disc.mu)
		return
	}
	disc.view_open = false
	if disc.pending != nil && disc.pending.view_driven {
		old_pending = disc.pending
		disc.pending = nil
		disc.stats.cancelled += 1
	}
	if disc.running && disc.running_view_driven {
		new_gen := sync.atomic_add(&disc.req_gen, 1) + 1
		// Preserve any queued mutation-driven scan so cancelling the in-flight view scan
		// does not cause the mutation scan to fail disc_cancelled().
		if disc.pending != nil && !disc.pending.view_driven {
			disc.pending.gen = new_gen
		}
	}
	has_mutation_job := (disc.running && !disc.running_view_driven) || (disc.pending != nil && !disc.pending.view_driven)
	has_warm := disc.global != nil || len(disc.workspaces) > 0
	if has_mutation_job {
		// Let an explicit mutation-driven scan finish, but mark stale on reopen since we are not watching while closed.
		disc.stale_on_reopen = true
	} else if has_warm || old_pending != nil || disc.last_req_valid {
		sync.atomic_add(&disc.inv_gen, 1)
		disc_clear_last_req_locked()
	}
	sync.unlock(&disc.mu)
	disc_job_free(&old_pending)
}

// Invalidates cached native discovery snapshots and cancels any in-flight scan.
// When keep_warm is true, cached snapshots stay readable (marked stale via inv_gen) so UI rows
// stay warm without flashing and discovery_watch_dirs() retains coverage during an in-flight refresh.
// If retrigger is true, schedules a fresh discovery scan immediately.
discovery_invalidate :: proc(retrigger := false, workspace := "", keep_warm := false, view_driven := false) {
	sync.atomic_add(&disc.inv_gen, 1)
	sync.atomic_add(&disc.req_gen, 1)

	old_global: ^Discovery_Global_Snap
	old_pending: ^Discovery_Job
	sync.lock(&disc.mu)
	if !keep_warm {
		old_global = disc.global
		disc.global = nil
		disc_clear_workspaces_locked(free_map = false)
	}
	old_pending = disc.pending
	disc.pending = nil
	disc_clear_last_req_locked()
	disc.stats.invalidations += 1
	sync.unlock(&disc.mu)

	disc_global_free(&old_global)
	disc_job_free(&old_pending)

	if retrigger {
		ws := workspace != "" ? workspace : discovery_focus_workspace()
		discovery_want(ws, force = true, view_driven = view_driven)
	}
}

// Returns the sorted, deduplicated physical watch directories derived from the active
// discovery snapshot's exact dependencies ONLY while a discovery view is open.
// Returns nil when closed (zero watch_roots_check stat I/O on .Sessions).
// Retains active watch coverage during an in-flight refresh while open so watches do not flap.
discovery_watch_dirs :: proc(allocator := context.temp_allocator) -> []string {
	if !ui_supervisor_wants_discovery() {
		discovery_note_closed()
		return nil
	}
	ws := discovery_focus_workspace(context.temp_allocator)
	raw := make([dynamic]string, 0, 16, context.temp_allocator)
	sync.lock(&disc.mu)
	if disc.global != nil {
		for d in disc.global.deps.watch_dirs do append(&raw, d)
	}
	if ws != "" {
		if w, ok := disc.workspaces[ws]; ok {
			for d in w.deps.watch_dirs do append(&raw, d)
		}
	}
	out := disc_collapse_watch_dirs(raw[:], allocator)
	sync.unlock(&disc.mu)
	return out
}

// Batch notification from core_note_fs_events (both in-process editor_watch and separate-core
// Fs_Changed): matches incoming paths ONLY against the published exact-file and recursive-tree
// dependency sets recorded at scan sites (parent watch coverage is NEVER matching authority).
// Handles dropped/rescan flags (FSE_USER_DROPPED/FSE_KERNEL_DROPPED/FSE_MUST_SCAN_SUBDIRS/
// FSE_ROOT_CHANGED) and watch-install reconciliation (FSE_WATCH_INSTALLED while open).
discovery_note_fs_changed :: proc(paths: []string, flags: []u32 = nil) {
	if len(paths) == 0 do return
	wants := ui_supervisor_wants_discovery()

	sync.lock(&disc.mu)
	have_state := disc.global != nil || len(disc.workspaces) > 0 || disc.running || disc.pending != nil
	if !have_state && !wants {
		sync.unlock(&disc.mu)
		return
	}

	matched := false
	for p, i in paths {
		fl := i < len(flags) ? flags[i] : 0
		is_install := (fl & FSE_WATCH_INSTALLED) != 0
		if is_install && !wants do continue
		if (fl & (FSE_USER_DROPPED | FSE_KERNEL_DROPPED)) != 0 {
			matched = true
			break
		}
		norm := disc_norm_path(p)
		if norm == "" do continue
		ancestor_event := is_install ||
			(fl & (FSE_MUST_SCAN_SUBDIRS | FSE_ROOT_CHANGED | FSE_MOUNT | FSE_UNMOUNT | FSE_ITEM_REMOVED | FSE_ITEM_RENAMED)) != 0 ||
			((fl & FSE_ITEM_CREATED) != 0 && (fl & FSE_ITEM_IS_SYMLINK) != 0)
		if disc.global != nil && disc_deps_match_event(&disc.global.deps, norm, ancestor_event) {
			matched = true
			break
		}
		for _, ws in disc.workspaces {
			if disc_deps_match_event(&ws.deps, norm, ancestor_event) {
				matched = true
				break
			}
		}
		if matched do break
	}
	sync.unlock(&disc.mu)

	if !matched do return
	discovery_invalidate(retrigger = wants, keep_warm = true, view_driven = wants)
}

// Hook called from ui_control_plane_note after a successful command.
// Retriggers discovery on Rescan and native-file mutations; otherwise only invalidates
// (and retriggers ONLY when a discovery view is currently open — never on .Sessions!).
discovery_note_command :: proc(cmd: Command) {
	wants := ui_supervisor_wants_discovery()
	#partial switch _ in cmd {
	case Rescan, Rescan_Done,
	     Instructions_Adopt,
	     Skill_Adopt, Skills_Adopt_All, Skill_Remove, Skill_Purge,
	     Subagent_Adopt, Subagents_Adopt_All, Subagent_Profile_Archive, Subagent_Profile_Delete, Subagent_Profile_Purge,
	     Adoption_Restore, Adoption_Purge,
	     Prompt_Create:
		discovery_invalidate(retrigger = true, keep_warm = wants)
	case Add_Claude_Account, Rename_Claude_Account, Remove_Claude_Account,
	     Add_Antigravity_Account, Rename_Antigravity_Account, Remove_Antigravity_Account,
	     Ledger_Undo, Proposal_Approve,
	     Set_Home_Dir, Set_Folder,
	     Add_Project, Forget_Workspace, Projects_Forget_Missing:
		discovery_invalidate(retrigger = wants, keep_warm = wants, view_driven = wants)
	}
	if !wants {
		discovery_note_closed()
	}
}

// Cleanly stops the background worker thread and frees every cached snapshot and heap map.
// Safe to call repeatedly; leaves discovery ready to start again in tests.
discovery_stop :: proc() {
	sync.atomic_add(&disc.inv_gen, 1)
	sync.atomic_add(&disc.req_gen, 1)

	sync.lock(&disc.mu)
	sync.atomic_store(&disc.stop, true)
	w := disc.worker
	disc.worker = nil
	old_pending := disc.pending
	disc.pending = nil
	sync.cond_broadcast(&disc.cond)
	sync.unlock(&disc.mu)

	disc_job_free(&old_pending)

	if w != nil {
		thread.join(w)
		prev_alloc := context.allocator
		context.allocator = disc_heap_alloc()
		thread.destroy(w)
		context.allocator = prev_alloc
	}

	sync.lock(&disc.mu)
	old_global := disc.global
	disc.global = nil
	disc_clear_workspaces_locked(free_map = true)
	disc_clear_last_req_locked()
	disc.running = false
	disc.running_view_driven = false
	disc.view_open = false
	disc.stale_on_reopen = false
	sync.atomic_store(&disc.stop, false)
	sync.cond_broadcast(&disc.done_cond)
	sync.unlock(&disc.mu)

	disc_global_free(&old_global)
}

// Stops worker, frees all memory, and resets stats (tests).
discovery_reset :: proc() {
	discovery_stop()
	sync.guard(&disc.mu)
	disc.stats = {}
}

discovery_busy :: proc() -> bool {
	sync.guard(&disc.mu)
	return disc.running || disc.pending != nil
}

discovery_stats :: proc() -> Discovery_Stats {
	sync.guard(&disc.mu)
	return disc.stats
}

discovery_published_gen :: proc() -> u64 {
	return sync.atomic_load(&disc.pub_gen)
}

discovery_live_arenas :: proc() -> int {
	return sync.atomic_load(&disc.live_arenas)
}

@(private = "file")
disc_deps_check :: proc(deps: ^Discovery_Deps) -> string {
	for s, i in deps.exact_files {
		if s == "" || s == "/" do return "exact_files contains empty or root path"
		if i > 0 && deps.exact_files[i - 1] >= s do return "exact_files not strictly sorted/deduplicated"
	}
	for s, i in deps.trees {
		if s == "" || s == "/" do return "trees contains empty or root path"
		if i > 0 && deps.trees[i - 1] >= s do return "trees not strictly sorted/deduplicated"
	}
	for s, i in deps.watch_dirs {
		if s == "" || s == "/" do return "watch_dirs contains empty or root path"
		if i > 0 && deps.watch_dirs[i - 1] >= s do return "watch_dirs not strictly sorted/deduplicated"
	}
	return ""
}

// Structural invariant verifier for tests and assertions. Returns "" when all invariants hold.
discovery_check :: proc() -> string {
	sync.guard(&disc.mu)
	expected_arenas := 0
	cur_inv := sync.atomic_load(&disc.inv_gen)

	if disc.pending != nil {
		if disc.pending.arena == nil do return "pending job has nil arena"
		expected_arenas += 1
	}
	if disc.global != nil {
		if disc.global.arena == nil do return "global snapshot has nil arena"
		if disc.global.gen == 0 do return "global snapshot has zero gen"
		if disc.global.inv_gen > cur_inv do return "global snapshot inv_gen ahead of store"
		if err := disc_deps_check(&disc.global.deps); err != "" do return err
		expected_arenas += 1
	}
	if len(disc.workspaces) > DISCOVERY_MAX_WORKSPACES do return "workspaces cache exceeds max"
	for k, ws in disc.workspaces {
		if k == "" || ws == nil || ws.arena == nil do return "workspace snapshot invalid entry"
		if ws.workspace != k do return "workspace snapshot key mismatch"
		if ws.gen == 0 do return "workspace snapshot has zero gen"
		if ws.inv_gen > cur_inv do return "workspace snapshot inv_gen ahead of store"
		if err := disc_deps_check(&ws.deps); err != "" do return err
		expected_arenas += 1
	}
	if sync.atomic_load(&disc.stop) && (disc.worker != nil || disc.pending != nil) {
		return "stopped discovery still has worker or pending job"
	}
	// Note: an in-flight worker job (not in disc.pending) holds its own arena plus optional
	// work-in-progress arenas, so live_arenas >= expected_arenas while running, and exact when idle.
	live := sync.atomic_load(&disc.live_arenas)
	if !disc.running && live != expected_arenas do return "live_arenas count mismatch while idle"
	if disc.running && live < expected_arenas do return "live_arenas below expected while running"
	if disc.stats.requests < 0 || disc.stats.coalesced < 0 || disc.stats.cancelled < 0 ||
		disc.stats.scans < 0 || disc.stats.published < 0 || disc.stats.invalidations < 0 || disc.stats.hits < 0 {
		return "negative discovery stats"
	}
	if disc.stats.published > disc.stats.scans do return "published exceeds scans"
	return ""
}

// ---- Snapshot readers (O(1) under LEAF lock, ZERO disk I/O) ----

discovery_cached_instructions :: proc(
	workspace: string,
	has_project: bool,
	allocator := context.temp_allocator,
) -> (items: []Discovery_Native_Instruction, ws_files: []Discovery_Workspace_Native_File, have_ws: bool) {
	home := strings.trim_right(customization_home_dir(context.temp_allocator), "/")
	ws := has_project ? disc_clean_ws(workspace, context.temp_allocator) : ""

	sync.guard(&disc.mu)
	if has_project && ws != "" {
		if w, ok := disc.workspaces[ws]; ok && w.home == home {
			disc.stats.hits += 1
			out_i := make([]Discovery_Native_Instruction, len(w.instructions), allocator)
			for x, i in w.instructions do out_i[i] = disc_clone_native_instruction(x, allocator)
			out_f := make([]Discovery_Workspace_Native_File, len(w.native_files), allocator)
			for f, i in w.native_files {
				out_f[i] = Discovery_Workspace_Native_File {
					harness = strings.clone(f.harness, allocator),
					source  = Instruction_Source {
						path   = strings.clone(f.source.path, allocator),
						text   = strings.clone(f.source.text, allocator),
						exists = f.source.exists,
					},
				}
			}
			return out_i, out_f, true
		}
	}
	if disc.global != nil && disc.global.home == home {
		disc.stats.hits += 1
		out_i := make([]Discovery_Native_Instruction, len(disc.global.instructions), allocator)
		for x, i in disc.global.instructions do out_i[i] = disc_clone_native_instruction(x, allocator)
		return out_i, nil, false
	}
	return nil, nil, false
}

discovery_cached_skills :: proc(allocator := context.temp_allocator) -> (items: [dynamic]Native_Skill_Item, ok: bool) {
	home := strings.trim_right(customization_home_dir(context.temp_allocator), "/")
	items.allocator = allocator
	sync.guard(&disc.mu)
	if disc.global == nil || disc.global.home != home do return items, false
	disc.stats.hits += 1
	reserve(&items, len(disc.global.skills))
	for s in disc.global.skills do append(&items, disc_clone_native_skill(s, allocator))
	return items, true
}

discovery_cached_profiles :: proc(allocator := context.temp_allocator) -> (items: [dynamic]Subagent_Custom_File, ok: bool) {
	home := strings.trim_right(customization_home_dir(context.temp_allocator), "/")
	items.allocator = allocator
	sync.guard(&disc.mu)
	if disc.global == nil || disc.global.home != home do return items, false
	disc.stats.hits += 1
	reserve(&items, len(disc.global.profiles))
	for p in disc.global.profiles do append(&items, disc_clone_subagent_custom(p, allocator))
	return items, true
}

discovery_cached_prompts :: proc(
	only_workspace := "",
	global_only := false,
	allocator := context.temp_allocator,
) -> (items: []Discovery_Prompt_Item, ok: bool) {
	home := strings.trim_right(customization_home_dir(context.temp_allocator), "/")
	ws_filter := disc_clean_ws(only_workspace, context.temp_allocator)

	sync.guard(&disc.mu)
	if disc.global == nil || disc.global.home != home do return nil, false
	disc.stats.hits += 1
	out := make([dynamic]Discovery_Prompt_Item, 0, len(disc.global.prompts), allocator)
	for p in disc.global.prompts {
		if p.project != "" {
			if global_only do continue
			if ws_filter != "" && p.project != ws_filter do continue
		}
		append(&out, disc_clone_prompt_item(p, allocator))
	}
	return out[:], true
}

discovery_cached_codex :: proc(allocator := context.temp_allocator) -> (plugins: []Discovery_Codex_Account_Plugins, mcp: []Ui_Cp_Mcp, ok: bool) {
	home := strings.trim_right(customization_home_dir(context.temp_allocator), "/")
	sync.guard(&disc.mu)
	if disc.global == nil || disc.global.home != home do return nil, nil, false
	disc.stats.hits += 1
	return disc_clone_codex_plugins(disc.global.codex_plugins, allocator), disc_clone_codex_mcp(disc.global.codex_mcp, allocator), true
}

// ---- Deterministic synchronous test hooks ----

// Waits until any queued or in-flight background discovery job completes (false on timeout).
discovery_flush_for_test :: proc(timeout := 10 * time.Second) -> bool {
	deadline := time.tick_add(time.tick_now(), timeout)
	sync.lock(&disc.mu)
	defer sync.unlock(&disc.mu)
	for disc.running || disc.pending != nil {
		rem := time.tick_diff(time.tick_now(), deadline)
		if rem <= 0 do return false
		sync.cond_wait_with_timeout(&disc.done_cond, &disc.mu, min(rem, 50 * time.Millisecond))
	}
	return true
}

// Runs a full discovery pass synchronously on the calling thread (no background thread spawn),
// publishes the immutable snapshot, and bumps ui_control_plane_input_moved().
discovery_run_sync_for_test :: proc(workspace := "") {
	ws := disc_clean_ws(workspace, context.temp_allocator)
	home := strings.trim_right(customization_home_dir(context.temp_allocator), "/")
	notes_root := strings.trim_right(memory_notes_root_dir(context.temp_allocator), "/")
	droot := strings.trim_right(data_dir(context.temp_allocator), "/")
	inv := sync.atomic_load(&disc.inv_gen)
	gen := sync.atomic_add(&disc.req_gen, 1) + 1
	proj_h := disc_projects_hash()
	acct_h := disc_accounts_hash()

	job := disc_build_job(ws, true, ws != "", inv, gen, true, false, home, notes_root, droot, proj_h, acct_h)
	if job == nil do return
	published := disc_execute_job(job)
	disc_job_free(&job)
	if published {
		ui_control_plane_input_moved(DISCOVERY_CP_PARTS)
	}
}
