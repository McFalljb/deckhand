package core

// In-memory managed library store (Step 3 PR 3.1): keeps Deckhand's own managed library parsed
// in memory alongside skills_snapshot so warm control-plane gathers (ui_cp_harnesses,
// ui_cp_catalog, ui_cp_instructions, ui_cp_settings) and warm launches (catalog_launch,
// catalog_skill_on, project_harness_for) perform zero disk reads.
//
// Cached slots (each backed by its own heap-allocated growing ^virtual.Arena so internal
// allocator pointers remain stable across atomic swaps, keyed on resolved path/root):
//   - tool-catalog.json               (Catalog_File)
//   - setup-templates.json            (Templates_File)
//   - project-harnesses.json          (Project_Harness_File)
//   - instruction-plans/evidence.json (Instruction_Evidence_File)
//   - <notes_root>/instructions/{AGENTS,pi,CLAUDE,codex,agy,copilot}.md + overrides.json
//   - Managed Crew profiles: 4 built-in roles + <notes_root>/instructions/agents/*.md
//     + <project>/.deckhand/agents/*.md + .archived/ (per workspace)
//   - Resolved physical notes_root (realpath) and watched library dirs (<notes_root>/{skills,instructions})
//
// Locking invariant: lib_store.mu is strictly a LEAF lock. Disk/fsnap I/O, w08_lock, skills_mu,
// rules_mu and ledger_mu are NEVER acquired while holding lib_store.mu. Concurrent cold loads check
// per-slot atomic invalidation generations (inv_gen) so a stale read can never overwrite an
// invalidation, and fsnap_reading misses are never latched into the store (fsnap_no_latching).

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sync"

Library_Slot :: enum u8 {
	Catalog,
	Templates,
	Project_Harnesses,
	Evidence,
	Instructions,
	Profiles_Global,
	Profiles_Global_Archived,
	Profiles_Project,
	Profiles_Project_Archived,
	Notes_Real,
	Watch_Dirs,
}

Library_Slots :: bit_set[Library_Slot]

LIBRARY_ALL_SLOTS :: Library_Slots {
	.Catalog,
	.Templates,
	.Project_Harnesses,
	.Evidence,
	.Instructions,
	.Profiles_Global,
	.Profiles_Global_Archived,
	.Profiles_Project,
	.Profiles_Project_Archived,
	.Notes_Real,
	.Watch_Dirs,
}

LIBRARY_PROFILE_SLOTS :: Library_Slots {
	.Profiles_Global,
	.Profiles_Global_Archived,
	.Profiles_Project,
	.Profiles_Project_Archived,
}

Library_Store_Stats :: struct {
	hits:          [Library_Slot]int,
	loads:         [Library_Slot]int,
	invalidations: int,
}

Library_Text_File :: struct {
	path:   string,
	text:   string,
	err:    string,
	exists: bool,
}

@(private = "file")
Library_Catalog_Slot :: struct {
	valid:  bool,
	arena:  ^virtual.Arena,
	path:   string,
	file:   Catalog_File,
	text:   string,
	exists: bool,
	err:    string,
}

@(private = "file")
Library_Templates_Slot :: struct {
	valid:  bool,
	arena:  ^virtual.Arena,
	path:   string,
	file:   Templates_File,
	text:   string,
	exists: bool,
	err:    string,
}

@(private = "file")
Library_Project_Harnesses_Slot :: struct {
	valid:  bool,
	arena:  ^virtual.Arena,
	path:   string,
	file:   Project_Harness_File,
	text:   string,
	exists: bool,
	err:    string,
}

@(private = "file")
Library_Evidence_Slot :: struct {
	valid: bool,
	arena: ^virtual.Arena,
	path:  string,
	file:  Instruction_Evidence_File,
}

@(private = "file")
Library_Instructions_Slot :: struct {
	valid:           bool,
	arena:           ^virtual.Arena,
	idir:            string,
	idir_symlink:    bool,
	idir_is_dir:     bool,
	files:           map[string]Library_Text_File,
	effective_modes: map[string]Instruction_Override_Mode,
}

@(private = "file")
Library_Profiles_Global_Slot :: struct {
	valid:      bool,
	arena:      ^virtual.Arena,
	notes_root: string,
	builtins:   [len(SUBAGENT_ROLES)]Subagent_Profile_View,
	custom:     [dynamic]Subagent_Profile_View,
}

@(private = "file")
Library_Profiles_Global_Archived_Slot :: struct {
	valid:      bool,
	arena:      ^virtual.Arena,
	notes_root: string,
	archived:   [dynamic]Subagent_Profile_View,
}

@(private = "file")
Library_Project_Profile_Entry :: struct {
	arena:    ^virtual.Arena,
	ws_key:   string,
	real_cwd: string,
	profiles: [dynamic]Subagent_Profile_View,
}

@(private = "file")
Library_Notes_Real_Slot :: struct {
	valid: bool,
	arena: ^virtual.Arena,
	root:  string,
	real:  string,
}

@(private = "file")
Library_Watch_Dirs_Slot :: struct {
	valid:      bool,
	arena:      ^virtual.Arena,
	notes_root: string,
	dirs:       [dynamic]string,
}

@(private = "file")
LIBRARY_STANDARD_INSTRUCTION_FILES := [6]string {
	"AGENTS.md",
	"pi.md",
	"CLAUDE.md",
	"codex.md",
	"agy.md",
	"copilot.md",
}

@(private = "file")
LIBRARY_BUILTIN_HARNESSES := [5]string{"pi", "claude", "codex", "agy", "copilot"}

@(private = "file")
lib_store: struct {
	mu:                        sync.Mutex, // LEAF lock only — never hold across I/O or other locks
	inv_gen:                   [Library_Slot]u64, // atomic
	live_arenas:               int, // atomic count of currently live ^virtual.Arena instances
	stats:                     Library_Store_Stats,
	catalog:                   Library_Catalog_Slot,
	templates:                 Library_Templates_Slot,
	project_harnesses:         Library_Project_Harnesses_Slot,
	evidence:                  Library_Evidence_Slot,
	instructions:              Library_Instructions_Slot,
	profiles_global:           Library_Profiles_Global_Slot,
	profiles_global_archived:  Library_Profiles_Global_Archived_Slot,
	profiles_project:          map[string]Library_Project_Profile_Entry, // heap map; entries own heap arenas
	profiles_project_archived: map[string]Library_Project_Profile_Entry, // heap map; entries own heap arenas
	notes_real:                Library_Notes_Real_Slot,
	watch_dirs:                Library_Watch_Dirs_Slot,
}

when ODIN_TEST {
	@(private = "package")
	lib_store_test_allocator: runtime.Allocator
}

@(private = "file")
lib_store_heap_alloc :: proc() -> runtime.Allocator {
	when ODIN_TEST {
		if lib_store_test_allocator.procedure != nil do return lib_store_test_allocator
	}
	return runtime.heap_allocator()
}

// ---- heap-allocated arena helpers (stable address for arena_allocator) ----

@(private = "file")
lib_arena_new :: proc() -> ^virtual.Arena {
	h := lib_store_heap_alloc()
	a := new(virtual.Arena, h)
	if virtual.arena_init_growing(a) != nil {
		free(a, h)
		return nil
	}
	sync.atomic_add(&lib_store.live_arenas, 1)
	return a
}

@(private = "file")
lib_arena_free :: proc(a: ^^virtual.Arena) {
	if a^ == nil do return
	virtual.arena_destroy(a^)
	free(a^, lib_store_heap_alloc())
	a^ = nil
	sync.atomic_sub(&lib_store.live_arenas, 1)
}

// ---- deep-clone helpers (arena <-> temp/caller allocator) ----
// Every [dynamic] field sets .allocator = a even when empty so mutating callers
// (catalog_workspace, setup_template_save, etc.) append into `a`, never context.allocator.

@(private = "file")
lib_clone_dyn_strings :: proc(src: []string, a: runtime.Allocator) -> (out: [dynamic]string) {
	out.allocator = a
	if len(src) == 0 do return
	reserve(&out, len(src))
	for s in src do append(&out, strings.clone(s, a))
	return
}

@(private = "file")
lib_clone_slice_strings :: proc(src: []string, a: runtime.Allocator) -> []string {
	if len(src) == 0 do return nil
	out := make([]string, len(src), a)
	for s, i in src do out[i] = strings.clone(s, a)
	return out
}

@(private = "file")
lib_clone_tool_def :: proc(d: Tool_Def, a: runtime.Allocator) -> Tool_Def {
	return Tool_Def {
		id              = strings.clone(d.id, a),
		name            = strings.clone(d.name, a),
		kind            = strings.clone(d.kind, a),
		owner           = strings.clone(d.owner, a),
		origin          = strings.clone(d.origin, a),
		version         = strings.clone(d.version, a),
		project         = strings.clone(d.project, a),
		harnesses       = lib_clone_dyn_strings(d.harnesses[:], a),
		projects        = lib_clone_dyn_strings(d.projects[:], a),
		models          = lib_clone_dyn_strings(d.models[:], a),
		review_required = d.review_required,
		review          = strings.clone(d.review, a),
		locked          = d.locked,
		default_on      = d.default_on,
		invalid         = d.invalid,
	}
}

@(private = "file")
lib_clone_catalog_entry :: proc(e: Catalog_Entry, a: runtime.Allocator) -> Catalog_Entry {
	return Catalog_Entry {
		id     = strings.clone(e.id, a),
		mode   = strings.clone(e.mode, a),
		origin = strings.clone(e.origin, a),
	}
}

@(private = "file")
lib_clone_catalog_file :: proc(src: Catalog_File, a: runtime.Allocator) -> Catalog_File {
	out := Catalog_File{v = src.v}
	out.defs.allocator = a
	out.globals.allocator = a
	out.workspaces.allocator = a
	if len(src.defs) > 0 {
		reserve(&out.defs, len(src.defs))
		for d in src.defs do append(&out.defs, lib_clone_tool_def(d, a))
	}
	if len(src.globals) > 0 {
		reserve(&out.globals, len(src.globals))
		for e in src.globals do append(&out.globals, lib_clone_catalog_entry(e, a))
	}
	if len(src.workspaces) > 0 {
		reserve(&out.workspaces, len(src.workspaces))
		for w in src.workspaces {
			cw := Catalog_Workspace{key = strings.clone(w.key, a)}
			cw.tools.allocator = a
			if len(w.tools) > 0 {
				reserve(&cw.tools, len(w.tools))
				for e in w.tools do append(&cw.tools, lib_clone_catalog_entry(e, a))
			}
			append(&out.workspaces, cw)
		}
	}
	return out
}

@(private = "file")
lib_clone_template_selections :: proc(src: []Template_Selection, a: runtime.Allocator) -> (out: [dynamic]Template_Selection) {
	out.allocator = a
	if len(src) == 0 do return
	reserve(&out, len(src))
	for s in src do append(&out, Template_Selection{id = strings.clone(s.id, a), mode = strings.clone(s.mode, a)})
	return
}

@(private = "file")
lib_clone_templates_file :: proc(src: Templates_File, a: runtime.Allocator) -> Templates_File {
	out := Templates_File{v = src.v}
	out.templates.allocator = a
	out.links.allocator = a
	if len(src.templates) > 0 {
		reserve(&out.templates, len(src.templates))
		for t in src.templates {
			st := Setup_Template {
				id         = strings.clone(t.id, a),
				rev        = t.rev,
				name       = strings.clone(t.name, a),
				harness    = strings.clone(t.harness, a),
				model      = strings.clone(t.model, a),
				selections = lib_clone_template_selections(t.selections[:], a),
				provenance = {
					source       = strings.clone(t.provenance.source, a),
					author       = strings.clone(t.provenance.author, a),
					created_from = strings.clone(t.provenance.created_from, a),
				},
			}
			st.history.allocator = a
			if len(t.history) > 0 {
				reserve(&st.history, len(t.history))
				for h in t.history {
					append(&st.history, Template_Revision{rev = h.rev, selections = lib_clone_template_selections(h.selections[:], a)})
				}
			}
			append(&out.templates, st)
		}
	}
	if len(src.links) > 0 {
		reserve(&out.links, len(src.links))
		for l in src.links {
			append(&out.links, Template_Link {
				project_id  = strings.clone(l.project_id, a),
				template_id = strings.clone(l.template_id, a),
				mode        = strings.clone(l.mode, a),
				pinned_rev  = l.pinned_rev,
				applied_rev = l.applied_rev,
				overrides   = lib_clone_template_selections(l.overrides[:], a),
			})
		}
	}
	return out
}

@(private = "file")
lib_clone_project_harness_file :: proc(src: Project_Harness_File, a: runtime.Allocator) -> Project_Harness_File {
	out := Project_Harness_File{v = src.v}
	out.choices.allocator = a
	if len(src.choices) > 0 {
		reserve(&out.choices, len(src.choices))
		for x in src.choices {
			append(&out.choices, Project_Harness {
				workspace = strings.clone(x.workspace, a),
				harness   = strings.clone(x.harness, a),
				account   = strings.clone(x.account, a),
				model     = strings.clone(x.model, a),
				thinking  = strings.clone(x.thinking, a),
				flags     = strings.clone(x.flags, a),
			})
		}
	}
	return out
}

@(private = "file")
lib_clone_evidence_file :: proc(src: Instruction_Evidence_File, a: runtime.Allocator) -> Instruction_Evidence_File {
	out := Instruction_Evidence_File{v = src.v}
	out.targets.allocator = a
	if len(src.targets) > 0 {
		reserve(&out.targets, len(src.targets))
		for t in src.targets {
			ev := Instruction_Evidence {
				harness     = strings.clone(t.harness, a),
				workspace   = strings.clone(t.workspace, a),
				destination = strings.clone(t.destination, a),
				digest      = strings.clone(t.digest, a),
				change_id   = t.change_id,
				status      = strings.clone(t.status, a),
				error       = strings.clone(t.error, a),
				ts          = t.ts,
			}
			ev.sources.allocator = a
			if len(t.sources) > 0 {
				reserve(&ev.sources, len(t.sources))
				for s in t.sources {
					append(&ev.sources, Instruction_Evidence_Source{path = strings.clone(s.path, a), digest = strings.clone(s.digest, a)})
				}
			}
			append(&out.targets, ev)
		}
	}
	return out
}

@(private = "file")
lib_clone_text_file :: proc(src: Library_Text_File, a: runtime.Allocator) -> Library_Text_File {
	return Library_Text_File {
		path   = strings.clone(src.path, a),
		text   = strings.clone(src.text, a),
		err    = strings.clone(src.err, a),
		exists = src.exists,
	}
}

@(private = "file")
lib_clone_profile_view :: proc(src: Subagent_Profile_View, a: runtime.Allocator) -> Subagent_Profile_View {
	out := Subagent_Profile_View {
		role             = strings.clone(src.role, a),
		slug             = strings.clone(src.slug, a),
		is_builtin       = src.is_builtin,
		scope_kind       = strings.clone(src.scope_kind, a),
		project_path     = strings.clone(src.project_path, a),
		title            = strings.clone(src.title, a),
		description      = strings.clone(src.description, a),
		read_only        = src.read_only,
		mode             = strings.clone(src.mode, a),
		model            = strings.clone(src.model, a),
		thinking         = strings.clone(src.thinking, a),
		fallback_models  = lib_clone_slice_strings(src.fallback_models, a),
		cross_provider   = src.cross_provider,
		tools            = lib_clone_slice_strings(src.tools, a),
		exclude_tools    = lib_clone_slice_strings(src.exclude_tools, a),
		skills           = lib_clone_slice_strings(src.skills, a),
		mcp_servers      = lib_clone_slice_strings(src.mcp_servers, a),
		harnesses        = lib_clone_slice_strings(src.harnesses, a),
		projects         = lib_clone_slice_strings(src.projects, a),
		async            = src.async,
		timeout_ms       = src.timeout_ms,
		path             = strings.clone(src.path, a),
		exists           = src.exists,
		customized       = src.customized,
		text             = strings.clone(src.text, a),
		default_text     = strings.clone(src.default_text, a),
		hash             = strings.clone(src.hash, a),
		bytes            = src.bytes,
		lines            = src.lines,
		estimated_tokens = src.estimated_tokens,
		archived_ts      = src.archived_ts,
	}
	if len(src.shadowed_by) > 0 {
		sh := make([]Subagent_Shadow_Info, len(src.shadowed_by), a)
		for s, i in src.shadowed_by {
			sh[i] = Subagent_Shadow_Info {
				harness        = strings.clone(s.harness, a),
				account        = strings.clone(s.account, a),
				source_path    = strings.clone(s.source_path, a),
				scope_kind     = strings.clone(s.scope_kind, a),
				pi_native_wins = s.pi_native_wins,
				reason         = strings.clone(s.reason, a),
			}
		}
		out.shadowed_by = sh
	}
	return out
}

// ---- slot destruction helpers (caller holds lib_store.mu) ----

@(private = "file")
lib_clear_project_map_locked :: proc(m: ^map[string]Library_Project_Profile_Entry, free_map := false) {
	h := lib_store_heap_alloc()
	for k, &e in m {
		lib_arena_free(&e.arena)
		delete(k, h)
	}
	if free_map {
		delete(m^)
		m^ = nil
	} else {
		clear(m)
	}
}

@(private = "file")
lib_clear_slots_locked :: proc(slots: Library_Slots, free_maps := false) {
	if .Catalog in slots {
		lib_arena_free(&lib_store.catalog.arena)
		lib_store.catalog = {}
	}
	if .Templates in slots {
		lib_arena_free(&lib_store.templates.arena)
		lib_store.templates = {}
	}
	if .Project_Harnesses in slots {
		lib_arena_free(&lib_store.project_harnesses.arena)
		lib_store.project_harnesses = {}
	}
	if .Evidence in slots {
		lib_arena_free(&lib_store.evidence.arena)
		lib_store.evidence = {}
	}
	if .Instructions in slots {
		lib_arena_free(&lib_store.instructions.arena)
		lib_store.instructions = {}
	}
	if .Profiles_Global in slots {
		lib_arena_free(&lib_store.profiles_global.arena)
		lib_store.profiles_global = {}
	}
	if .Profiles_Global_Archived in slots {
		lib_arena_free(&lib_store.profiles_global_archived.arena)
		lib_store.profiles_global_archived = {}
	}
	if .Profiles_Project in slots {
		lib_clear_project_map_locked(&lib_store.profiles_project, free_maps)
	}
	if .Profiles_Project_Archived in slots {
		lib_clear_project_map_locked(&lib_store.profiles_project_archived, free_maps)
	}
	if .Notes_Real in slots {
		lib_arena_free(&lib_store.notes_real.arena)
		lib_store.notes_real = {}
	}
	if .Watch_Dirs in slots {
		lib_arena_free(&lib_store.watch_dirs.arena)
		lib_store.watch_dirs = {}
	}
}

// ---- invalidation & lifecycle ----

library_store_invalidate :: proc(slots: Library_Slots) {
	if slots == {} do return
	for s in Library_Slot do if s in slots do sync.atomic_add(&lib_store.inv_gen[s], 1)
	sync.guard(&lib_store.mu)
	lib_clear_slots_locked(slots, free_maps = false)
	lib_store.stats.invalidations += 1
}

library_store_invalidate_all :: proc() {
	library_store_invalidate(LIBRARY_ALL_SLOTS)
}

// Frees every cached arena and heap map cleanly (tests and shutdown).
library_store_reset :: proc() {
	for s in Library_Slot do sync.atomic_add(&lib_store.inv_gen[s], 1)
	sync.guard(&lib_store.mu)
	lib_clear_slots_locked(LIBRARY_ALL_SLOTS, free_maps = true)
	lib_store.stats = {}
}

library_store_stats :: proc() -> Library_Store_Stats {
	sync.guard(&lib_store.mu)
	return lib_store.stats
}

library_store_live_arenas :: proc() -> int {
	return sync.atomic_load(&lib_store.live_arenas)
}

// Structural invariant verifier for tests and assertions. Returns "" when all invariants hold.
library_store_check :: proc() -> string {
	sync.guard(&lib_store.mu)
	expected_arenas := 0
	if lib_store.catalog.valid != (lib_store.catalog.arena != nil) do return "catalog valid/arena mismatch"
	if lib_store.catalog.valid {
		expected_arenas += 1
		if lib_store.catalog.path == "" do return "catalog valid with empty path"
		if lib_store.catalog.err == "" {
			if lib_store.catalog.file.v != 0 && lib_store.catalog.file.v != CATALOG_VERSION do return "catalog bad version"
			if len(lib_store.catalog.file.defs) > CATALOG_MAX_DEFS do return "catalog defs over max"
			if len(lib_store.catalog.file.workspaces) > CATALOG_MAX_WORKSPACES do return "catalog workspaces over max"
		}
	}
	if lib_store.templates.valid != (lib_store.templates.arena != nil) do return "templates valid/arena mismatch"
	if lib_store.templates.valid {
		expected_arenas += 1
		if lib_store.templates.path == "" do return "templates valid with empty path"
		if lib_store.templates.err == "" {
			if lib_store.templates.file.v != 0 && lib_store.templates.file.v != TEMPLATES_VERSION do return "templates bad version"
			if len(lib_store.templates.file.templates) > TEMPLATE_MAX do return "templates count over max"
		}
	}
	if lib_store.project_harnesses.valid != (lib_store.project_harnesses.arena != nil) do return "project_harnesses valid/arena mismatch"
	if lib_store.project_harnesses.valid {
		expected_arenas += 1
		if lib_store.project_harnesses.path == "" do return "project_harnesses valid with empty path"
		if lib_store.project_harnesses.err == "" {
			if lib_store.project_harnesses.file.v != 1 do return "project_harnesses bad version"
			if len(lib_store.project_harnesses.file.choices) > CATALOG_MAX_WORKSPACES * len(Harness) do return "project_harnesses choices over max"
		}
	}
	if lib_store.evidence.valid != (lib_store.evidence.arena != nil) do return "evidence valid/arena mismatch"
	if lib_store.evidence.valid {
		expected_arenas += 1
		if lib_store.evidence.path == "" do return "evidence valid with empty path"
		if lib_store.evidence.file.v != 0 && lib_store.evidence.file.v != 1 do return "evidence bad version"
	}
	if lib_store.instructions.valid != (lib_store.instructions.arena != nil) do return "instructions valid/arena mismatch"
	if lib_store.instructions.valid {
		expected_arenas += 1
		if lib_store.instructions.idir == "" do return "instructions valid with empty idir"
		if lib_store.instructions.idir_symlink && lib_store.instructions.idir_is_dir do return "instructions symlink cannot be is_dir"
		if lib_store.instructions.idir_symlink && (len(lib_store.instructions.files) > 0 || len(lib_store.instructions.effective_modes) > 0) {
			return "instructions symlink cached files or modes"
		}
		for _, tf in lib_store.instructions.files {
			if tf.path == "" do return "instructions cached file has empty path"
		}
	}
	if lib_store.profiles_global.valid != (lib_store.profiles_global.arena != nil) do return "profiles_global valid/arena mismatch"
	if lib_store.profiles_global.valid {
		expected_arenas += 1
		if lib_store.profiles_global.notes_root == "" do return "profiles_global valid with empty notes_root"
		for m, i in SUBAGENT_ROLES {
			b := lib_store.profiles_global.builtins[i]
			if !b.is_builtin || b.role != m.role do return "profiles_global builtin role mismatch"
		}
		if len(lib_store.profiles_global.custom) > SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT do return "profiles_global custom over limit"
		prev := ""
		for p in lib_store.profiles_global.custom {
			if p.is_builtin || p.scope_kind != "global" do return "profiles_global custom bad flags"
			if prev != "" && p.slug <= prev do return "profiles_global custom not strictly sorted"
			prev = p.slug
		}
	}
	if lib_store.profiles_global_archived.valid != (lib_store.profiles_global_archived.arena != nil) do return "profiles_global_archived valid/arena mismatch"
	if lib_store.profiles_global_archived.valid {
		expected_arenas += 1
		if lib_store.profiles_global_archived.notes_root == "" do return "profiles_global_archived valid with empty notes_root"
		if len(lib_store.profiles_global_archived.archived) > SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT do return "profiles_global_archived over limit"
		prev := ""
		for p in lib_store.profiles_global_archived.archived {
			if p.is_builtin || p.scope_kind != "global" do return "profiles_global_archived bad flags"
			if prev != "" && p.slug <= prev do return "profiles_global_archived not strictly sorted"
			prev = p.slug
		}
	}
	for k, e in lib_store.profiles_project {
		if k == "" || e.arena == nil || e.ws_key != k do return "profiles_project invalid entry"
		expected_arenas += 1
		if len(e.profiles) > SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT do return "profiles_project entry over limit"
		prev := ""
		for p in e.profiles {
			if p.is_builtin || p.scope_kind != "project" do return "profiles_project bad flags"
			if prev != "" && p.slug <= prev do return "profiles_project entry not strictly sorted"
			prev = p.slug
		}
	}
	for k, e in lib_store.profiles_project_archived {
		if k == "" || e.arena == nil || e.ws_key != k do return "profiles_project_archived invalid entry"
		expected_arenas += 1
		if len(e.profiles) > SUBAGENT_CUSTOM_FILES_MAX_PER_ROOT do return "profiles_project_archived entry over limit"
		prev := ""
		for p in e.profiles {
			if p.is_builtin || p.scope_kind != "project" do return "profiles_project_archived bad flags"
			if prev != "" && p.slug <= prev do return "profiles_project_archived entry not strictly sorted"
			prev = p.slug
		}
	}
	if lib_store.notes_real.valid != (lib_store.notes_real.arena != nil) do return "notes_real valid/arena mismatch"
	if lib_store.notes_real.valid {
		expected_arenas += 1
		if lib_store.notes_real.root == "" || lib_store.notes_real.real == "" do return "notes_real empty root/real"
	}
	if lib_store.watch_dirs.valid != (lib_store.watch_dirs.arena != nil) do return "watch_dirs valid/arena mismatch"
	if lib_store.watch_dirs.valid {
		expected_arenas += 1
		if lib_store.watch_dirs.notes_root == "" do return "watch_dirs empty notes_root"
	}
	if sync.atomic_load(&lib_store.live_arenas) != expected_arenas do return "live_arenas count mismatch"
	if lib_store.stats.invalidations < 0 do return "negative invalidations"
	for s in Library_Slot {
		if lib_store.stats.hits[s] < 0 || lib_store.stats.loads[s] < 0 do return "negative slot stats"
	}
	return ""
}

// ---- cached JSON stores: catalog, templates, project-harnesses, evidence ----

library_catalog_load :: proc(fresh := false, allocator := context.temp_allocator) -> (f: Catalog_File, text: string, exists: bool, err: string) {
	path := catalog_file_path()
	if path == "" do return {}, "", false, "no data directory"

	if !fresh {
		sync.lock(&lib_store.mu)
		if lib_store.catalog.valid && lib_store.catalog.path == path {
			lib_store.stats.hits[.Catalog] += 1
			f = lib_clone_catalog_file(lib_store.catalog.file, allocator)
			text = strings.clone(lib_store.catalog.text, allocator)
			exists = lib_store.catalog.exists
			err = strings.clone(lib_store.catalog.err, allocator)
			sync.unlock(&lib_store.mu)
			return
		}
		sync.unlock(&lib_store.mu)
	}

	gen_before := sync.atomic_load(&lib_store.inv_gen[.Catalog])
	misses_before := fsnap_misses()
	arena := lib_arena_new()
	if arena == nil do return catalog_load_disk(path, allocator)
	ca := virtual.arena_allocator(arena)
	df, dtext, dexists, derr := catalog_load_disk(path, ca)
	missed := fsnap_reading && fsnap_misses() != misses_before

	f = lib_clone_catalog_file(df, allocator)
	text = strings.clone(dtext, allocator)
	exists = dexists
	err = strings.clone(derr, allocator)

	if missed {
		lib_arena_free(&arena)
		return
	}

	sync.lock(&lib_store.mu)
	lib_store.stats.loads[.Catalog] += 1
	if sync.atomic_load(&lib_store.inv_gen[.Catalog]) == gen_before {
		lib_arena_free(&lib_store.catalog.arena)
		lib_store.catalog = {
			valid  = true,
			arena  = arena,
			path   = strings.clone(path, ca),
			file   = df,
			text   = dtext,
			exists = dexists,
			err    = derr,
		}
		sync.unlock(&lib_store.mu)
		return
	}
	sync.unlock(&lib_store.mu)
	lib_arena_free(&arena)
	return
}

library_templates_load :: proc(fresh := false, allocator := context.temp_allocator) -> (f: Templates_File, text: string, exists: bool, err: string) {
	path := templates_file_path()
	if path == "" do return {}, "", false, "no data directory"

	if !fresh {
		sync.lock(&lib_store.mu)
		if lib_store.templates.valid && lib_store.templates.path == path {
			lib_store.stats.hits[.Templates] += 1
			f = lib_clone_templates_file(lib_store.templates.file, allocator)
			text = strings.clone(lib_store.templates.text, allocator)
			exists = lib_store.templates.exists
			err = strings.clone(lib_store.templates.err, allocator)
			sync.unlock(&lib_store.mu)
			return
		}
		sync.unlock(&lib_store.mu)
	}

	gen_before := sync.atomic_load(&lib_store.inv_gen[.Templates])
	misses_before := fsnap_misses()
	arena := lib_arena_new()
	if arena == nil do return templates_load_disk(path, allocator)
	ca := virtual.arena_allocator(arena)
	df, dtext, dexists, derr := templates_load_disk(path, ca)
	missed := fsnap_reading && fsnap_misses() != misses_before

	f = lib_clone_templates_file(df, allocator)
	text = strings.clone(dtext, allocator)
	exists = dexists
	err = strings.clone(derr, allocator)

	if missed {
		lib_arena_free(&arena)
		return
	}

	sync.lock(&lib_store.mu)
	lib_store.stats.loads[.Templates] += 1
	if sync.atomic_load(&lib_store.inv_gen[.Templates]) == gen_before {
		lib_arena_free(&lib_store.templates.arena)
		lib_store.templates = {
			valid  = true,
			arena  = arena,
			path   = strings.clone(path, ca),
			file   = df,
			text   = dtext,
			exists = dexists,
			err    = derr,
		}
		sync.unlock(&lib_store.mu)
		return
	}
	sync.unlock(&lib_store.mu)
	lib_arena_free(&arena)
	return
}

library_project_harness_load :: proc(fresh := false, allocator := context.temp_allocator) -> (f: Project_Harness_File, write: W08_Write, err: string) {
	dir := catalog_dir()
	if dir == "" do return {}, {}, "no data directory"
	path := fmt.tprintf("%s/project-harnesses.json", dir)
	write.id, write.path = PROJECT_HARNESS_LEDGER, strings.clone(path, allocator)

	if !fresh {
		sync.lock(&lib_store.mu)
		if lib_store.project_harnesses.valid && lib_store.project_harnesses.path == path {
			lib_store.stats.hits[.Project_Harnesses] += 1
			f = lib_clone_project_harness_file(lib_store.project_harnesses.file, allocator)
			write.before = strings.clone(lib_store.project_harnesses.text, allocator)
			write.exists = lib_store.project_harnesses.exists
			err = strings.clone(lib_store.project_harnesses.err, allocator)
			sync.unlock(&lib_store.mu)
			return
		}
		sync.unlock(&lib_store.mu)
	}

	gen_before := sync.atomic_load(&lib_store.inv_gen[.Project_Harnesses])
	misses_before := fsnap_misses()
	arena := lib_arena_new()
	if arena == nil {
		df, dtext, dexists, derr := project_harness_load_disk(path, allocator)
		write.before, write.exists = dtext, dexists
		return df, write, derr
	}
	ca := virtual.arena_allocator(arena)
	df, dtext, dexists, derr := project_harness_load_disk(path, ca)
	missed := fsnap_reading && fsnap_misses() != misses_before

	f = lib_clone_project_harness_file(df, allocator)
	write.before = strings.clone(dtext, allocator)
	write.exists = dexists
	err = strings.clone(derr, allocator)

	if missed {
		lib_arena_free(&arena)
		return
	}

	sync.lock(&lib_store.mu)
	lib_store.stats.loads[.Project_Harnesses] += 1
	if sync.atomic_load(&lib_store.inv_gen[.Project_Harnesses]) == gen_before {
		lib_arena_free(&lib_store.project_harnesses.arena)
		lib_store.project_harnesses = {
			valid  = true,
			arena  = arena,
			path   = strings.clone(path, ca),
			file   = df,
			text   = dtext,
			exists = dexists,
			err    = derr,
		}
		sync.unlock(&lib_store.mu)
		return
	}
	sync.unlock(&lib_store.mu)
	lib_arena_free(&arena)
	return
}

library_evidence_load :: proc(fresh := false, allocator := context.temp_allocator) -> (f: Instruction_Evidence_File) {
	pdir := instruction_plans_dir()
	if pdir == "" do return Instruction_Evidence_File{v = 1}
	path := fmt.tprintf("%s/%s", pdir, INSTRUCTION_EVIDENCE_FILE)

	if !fresh {
		sync.lock(&lib_store.mu)
		if lib_store.evidence.valid && lib_store.evidence.path == path {
			lib_store.stats.hits[.Evidence] += 1
			f = lib_clone_evidence_file(lib_store.evidence.file, allocator)
			sync.unlock(&lib_store.mu)
			return
		}
		sync.unlock(&lib_store.mu)
	}

	gen_before := sync.atomic_load(&lib_store.inv_gen[.Evidence])
	misses_before := fsnap_misses()
	arena := lib_arena_new()
	if arena == nil do return instruction_evidence_load_disk(path, allocator)
	ca := virtual.arena_allocator(arena)
	df := instruction_evidence_load_disk(path, ca)
	missed := fsnap_reading && fsnap_misses() != misses_before

	f = lib_clone_evidence_file(df, allocator)

	if missed {
		lib_arena_free(&arena)
		return
	}

	sync.lock(&lib_store.mu)
	lib_store.stats.loads[.Evidence] += 1
	if sync.atomic_load(&lib_store.inv_gen[.Evidence]) == gen_before {
		lib_arena_free(&lib_store.evidence.arena)
		lib_store.evidence = {
			valid = true,
			arena = arena,
			path  = strings.clone(path, ca),
			file  = df,
		}
		sync.unlock(&lib_store.mu)
		return
	}
	sync.unlock(&lib_store.mu)
	lib_arena_free(&arena)
	return
}

// ---- cached managed instructions (<notes_root>/instructions/* + overrides.json) ----

@(private = "file")
lib_load_instructions_slot_disk :: proc(idir: string, ca: runtime.Allocator) -> (slot: Library_Instructions_Slot) {
	slot.idir = strings.clone(idir, ca)
	slot.files = make(map[string]Library_Text_File, 8, ca)
	slot.effective_modes = make(map[string]Instruction_Override_Mode, 8, ca)

	if memory_is_symlink_path(idir) {
		slot.idir_symlink = true
		slot.idir_is_dir = false
		return
	}
	slot.idir_is_dir = path_kind(idir) == .Dir
	if !slot.idir_is_dir do return

	for name in LIBRARY_STANDARD_INSTRUCTION_FILES {
		fpath := fmt.tprintf("%s/%s", idir, name)
		text, exists, err := w08_read(fpath)
		tf := Library_Text_File {
			path   = strings.clone(fpath, ca),
			text   = err == "" && exists ? strings.clone(text, ca) : "",
			err    = strings.clone(err, ca),
			exists = err == "" && exists,
		}
		slot.files[strings.clone(name, ca)] = tf
	}

	opath := fmt.tprintf("%s/overrides.json", idir)
	oraw, oexists, oerr := memory_read_text_nofollow(opath, context.temp_allocator)
	parsed: map[string]Instruction_Override_Mode
	if oerr == "" && oexists {
		parsed = instruction_read_overrides_map(oraw, context.temp_allocator)
	}

	for h in LIBRARY_BUILTIN_HARNESSES {
		if m, found := parsed[h]; found {
			slot.effective_modes[h] = m
			continue
		}
		fname := instruction_harness_filename(h)
		if tf, ok := slot.files[fname]; ok && tf.err == "" && tf.exists && strings.trim_space(tf.text) != "" {
			slot.effective_modes[h] = .Append
		} else {
			slot.effective_modes[h] = .Inherit
		}
	}
	return
}

// Ensures the .Instructions slot is warm for `idir`.
// When locked == true, returns WITH lib_store.mu HELD and lib_store.instructions valid for `idir`;
// the caller MUST call sync.unlock(&lib_store.mu).
// When locked == false, lib_store.mu is NOT held and `fallback` holds the uncached load (caller
// must call lib_arena_free(&fallback.arena)).
@(private = "file")
lib_instructions_ensure_locked :: proc(idir: string) -> (locked: bool, fallback: Library_Instructions_Slot) {
	if idir == "" do return false, {}

	sync.lock(&lib_store.mu)
	if lib_store.instructions.valid && lib_store.instructions.idir == idir {
		lib_store.stats.hits[.Instructions] += 1
		return true, {}
	}
	sync.unlock(&lib_store.mu)

	gen_before := sync.atomic_load(&lib_store.inv_gen[.Instructions])
	misses_before := fsnap_misses()
	arena := lib_arena_new()
	if arena == nil do return false, {}
	ca := virtual.arena_allocator(arena)
	next := lib_load_instructions_slot_disk(idir, ca)
	next.arena = arena
	next.valid = true
	missed := fsnap_reading && fsnap_misses() != misses_before
	if missed do return false, next

	sync.lock(&lib_store.mu)
	lib_store.stats.loads[.Instructions] += 1
	if sync.atomic_load(&lib_store.inv_gen[.Instructions]) == gen_before {
		lib_arena_free(&lib_store.instructions.arena)
		lib_store.instructions = next
		return true, {}
	}
	sync.unlock(&lib_store.mu)
	return false, next
}

// Reads one managed file `<notes_root>/instructions/<filename>` from the in-memory store.
// Supports the 6 standard files eagerly and any custom/fixture adapter addition_file lazily.
// Reports `idir_symlink` distinctly from `!idir_ok` so callers never leak symlinked paths.
library_instructions_file :: proc(filename: string, allocator := context.temp_allocator) -> (tf: Library_Text_File, idir_ok: bool, idir_symlink: bool) {
	idir := strings.trim_right(rule_instructions_dir(context.temp_allocator), "/")
	if idir == "" || filename == "" do return {}, false, false

	locked, fb := lib_instructions_ensure_locked(idir)
	if !locked {
		defer lib_arena_free(&fb.arena)
		if !fb.valid do return {}, false, false
		if fb.idir_symlink do return {}, false, true
		if !fb.idir_is_dir do return {}, false, false
		if found, ok := fb.files[filename]; ok {
			return lib_clone_text_file(found, allocator), true, false
		}
		fpath := fmt.tprintf("%s/%s", idir, filename)
		text, exists, err := w08_read(fpath)
		return Library_Text_File {
			path   = strings.clone(fpath, allocator),
			text   = err == "" && exists ? strings.clone(text, allocator) : "",
			err    = strings.clone(err, allocator),
			exists = err == "" && exists,
		}, true, false
	}

	// lib_store.mu is held and lib_store.instructions.valid && lib_store.instructions.idir == idir.
	if lib_store.instructions.idir_symlink {
		sync.unlock(&lib_store.mu)
		return {}, false, true
	}
	if !lib_store.instructions.idir_is_dir {
		sync.unlock(&lib_store.mu)
		return {}, false, false
	}
	if found, ok := lib_store.instructions.files[filename]; ok {
		tf = lib_clone_text_file(found, allocator)
		sync.unlock(&lib_store.mu)
		return tf, true, false
	}
	gen_before := sync.atomic_load(&lib_store.inv_gen[.Instructions])
	sync.unlock(&lib_store.mu)

	// Extra custom/fixture adapter file (e.g. fixturebox.md): load lazily once and cache in slot.
	if memory_is_symlink_path(idir) do return {}, false, true
	misses_before := fsnap_misses()
	fpath := fmt.tprintf("%s/%s", idir, filename)
	text, exists, err := w08_read(fpath)
	missed := fsnap_reading && fsnap_misses() != misses_before
	res := Library_Text_File {
		path   = strings.clone(fpath, allocator),
		text   = err == "" && exists ? strings.clone(text, allocator) : "",
		err    = strings.clone(err, allocator),
		exists = err == "" && exists,
	}
	if !missed {
		sync.lock(&lib_store.mu)
		if lib_store.instructions.valid && lib_store.instructions.idir == idir && !lib_store.instructions.idir_symlink && lib_store.instructions.idir_is_dir && sync.atomic_load(&lib_store.inv_gen[.Instructions]) == gen_before {
			ca := virtual.arena_allocator(lib_store.instructions.arena)
			lib_store.instructions.files[strings.clone(filename, ca)] = lib_clone_text_file(res, ca)
		}
		sync.unlock(&lib_store.mu)
	}
	return res, true, false
}

// If `path` is directly under `<notes_root>/instructions/` (or its physical realpath),
// answers from the in-memory instructions slot with zero disk I/O once warm.
library_instructions_read_if_managed :: proc(path: string, allocator := context.temp_allocator) -> (src: Instruction_Source, managed: bool) {
	if path == "" do return {}, false
	notes_root := strings.trim_right(memory_notes_root_dir(context.temp_allocator), "/")
	if notes_root == "" do return {}, false
	idir := fmt.tprintf("%s/instructions", notes_root)

	fname := ""
	prefix := fmt.tprintf("%s/", idir)
	if strings.has_prefix(path, prefix) {
		rest := path[len(prefix):]
		if rest != "" && !strings.contains(rest, "/") do fname = rest
	} else if real_root := lib_cached_notes_real_in_memory(notes_root, context.temp_allocator); real_root != "" {
		rprefix := fmt.tprintf("%s/instructions/", real_root)
		if strings.has_prefix(path, rprefix) {
			rest := path[len(rprefix):]
			if rest != "" && !strings.contains(rest, "/") do fname = rest
		}
	}
	if fname == "" do return {}, false

	tf, ok, _ := library_instructions_file(fname, allocator)
	if !ok do return Instruction_Source{path = strings.clone(path, allocator)}, true
	if tf.err != "" do return Instruction_Source{path = strings.clone(path, allocator)}, true
	return Instruction_Source{path = strings.clone(path, allocator), text = tf.text, exists = tf.exists}, true
}

library_instruction_override_mode :: proc(harness: string) -> Instruction_Override_Mode {
	h := strings.to_lower(strings.trim_space(harness), context.temp_allocator)
	if instruction_harness_filename(h) == "" do return .Inherit
	idir := strings.trim_right(rule_instructions_dir(context.temp_allocator), "/")
	if idir == "" do return .Inherit

	locked, fb := lib_instructions_ensure_locked(idir)
	if !locked {
		defer lib_arena_free(&fb.arena)
		if !fb.valid || fb.idir_symlink || !fb.idir_is_dir do return .Inherit
		if m, found := fb.effective_modes[h]; found do return m
		return .Inherit
	}
	defer sync.unlock(&lib_store.mu)

	if lib_store.instructions.idir_symlink || !lib_store.instructions.idir_is_dir do return .Inherit
	if m, found := lib_store.instructions.effective_modes[h]; found do return m
	return .Inherit
}

// ---- cached managed Crew profiles (4 built-ins + global custom + per-project + archived) ----

@(private = "file")
lib_profiles_global_ensure :: proc(notes_root: string) -> (cached: bool, fallback: Library_Profiles_Global_Slot) {
	if notes_root == "" do return false, {}

	sync.lock(&lib_store.mu)
	if lib_store.profiles_global.valid && lib_store.profiles_global.notes_root == notes_root {
		lib_store.stats.hits[.Profiles_Global] += 1
		sync.unlock(&lib_store.mu)
		return true, {}
	}
	sync.unlock(&lib_store.mu)

	gen_before := sync.atomic_load(&lib_store.inv_gen[.Profiles_Global])
	misses_before := fsnap_misses()
	arena := lib_arena_new()
	if arena == nil do return false, {}
	ca := virtual.arena_allocator(arena)

	next := Library_Profiles_Global_Slot {
		valid      = true,
		arena      = arena,
		notes_root = strings.clone(notes_root, ca),
	}
	for m, i in SUBAGENT_ROLES {
		next.builtins[i] = subagent_load_role_profile_disk(m, ca)
	}
	next.custom = subagent_load_custom_managed_profiles_disk(ca, archived = false)

	missed := fsnap_reading && fsnap_misses() != misses_before
	if missed do return false, next

	sync.lock(&lib_store.mu)
	lib_store.stats.loads[.Profiles_Global] += 1
	if sync.atomic_load(&lib_store.inv_gen[.Profiles_Global]) == gen_before {
		lib_arena_free(&lib_store.profiles_global.arena)
		lib_store.profiles_global = next
		sync.unlock(&lib_store.mu)
		return true, {}
	}
	sync.unlock(&lib_store.mu)
	return false, next
}

library_subagent_role_profile :: proc(m: Subagent_Role_Meta, allocator := context.temp_allocator) -> Subagent_Profile_View {
	notes_root := strings.trim_right(memory_notes_root_dir(context.temp_allocator), "/")
	if notes_root == "" do return subagent_load_role_profile_disk(m, allocator)

	idx := -1
	for r, i in SUBAGENT_ROLES do if r.role == m.role {
		idx = i
		break
	}
	if idx < 0 do return subagent_load_role_profile_disk(m, allocator)

	cached, fb := lib_profiles_global_ensure(notes_root)
	if !cached {
		defer lib_arena_free(&fb.arena)
		if !fb.valid do return subagent_load_role_profile_disk(m, allocator)
		return lib_clone_profile_view(fb.builtins[idx], allocator)
	}

	sync.lock(&lib_store.mu)
	if lib_store.profiles_global.valid && lib_store.profiles_global.notes_root == notes_root {
		out := lib_clone_profile_view(lib_store.profiles_global.builtins[idx], allocator)
		sync.unlock(&lib_store.mu)
		return out
	}
	sync.unlock(&lib_store.mu)
	return subagent_load_role_profile_disk(m, allocator)
}

library_subagent_custom_profiles :: proc(allocator := context.temp_allocator, archived := false) -> [dynamic]Subagent_Profile_View {
	notes_root := strings.trim_right(memory_notes_root_dir(context.temp_allocator), "/")
	if notes_root == "" do return make([dynamic]Subagent_Profile_View, 0, 0, allocator)

	if !archived {
		cached, fb := lib_profiles_global_ensure(notes_root)
		if !cached {
			defer lib_arena_free(&fb.arena)
			out := make([dynamic]Subagent_Profile_View, 0, len(fb.custom), allocator)
			for p in fb.custom do append(&out, lib_clone_profile_view(p, allocator))
			return out
		}
		sync.lock(&lib_store.mu)
		if lib_store.profiles_global.valid && lib_store.profiles_global.notes_root == notes_root {
			out := make([dynamic]Subagent_Profile_View, 0, len(lib_store.profiles_global.custom), allocator)
			for p in lib_store.profiles_global.custom do append(&out, lib_clone_profile_view(p, allocator))
			sync.unlock(&lib_store.mu)
			return out
		}
		sync.unlock(&lib_store.mu)
		return subagent_load_custom_managed_profiles_disk(allocator, archived = false)
	}

	// Archived global custom profiles (loaded only when Settings/Profiles requests archived).
	sync.lock(&lib_store.mu)
	if lib_store.profiles_global_archived.valid && lib_store.profiles_global_archived.notes_root == notes_root {
		lib_store.stats.hits[.Profiles_Global_Archived] += 1
		out := make([dynamic]Subagent_Profile_View, 0, len(lib_store.profiles_global_archived.archived), allocator)
		for p in lib_store.profiles_global_archived.archived do append(&out, lib_clone_profile_view(p, allocator))
		sync.unlock(&lib_store.mu)
		return out
	}
	sync.unlock(&lib_store.mu)

	gen_before := sync.atomic_load(&lib_store.inv_gen[.Profiles_Global_Archived])
	misses_before := fsnap_misses()
	arena := lib_arena_new()
	if arena == nil do return subagent_load_custom_managed_profiles_disk(allocator, archived = true)
	ca := virtual.arena_allocator(arena)
	loaded := subagent_load_custom_managed_profiles_disk(ca, archived = true)
	missed := fsnap_reading && fsnap_misses() != misses_before

	out := make([dynamic]Subagent_Profile_View, 0, len(loaded), allocator)
	for p in loaded do append(&out, lib_clone_profile_view(p, allocator))
	if missed {
		lib_arena_free(&arena)
		return out
	}

	sync.lock(&lib_store.mu)
	lib_store.stats.loads[.Profiles_Global_Archived] += 1
	if sync.atomic_load(&lib_store.inv_gen[.Profiles_Global_Archived]) == gen_before {
		lib_arena_free(&lib_store.profiles_global_archived.arena)
		lib_store.profiles_global_archived = {
			valid      = true,
			arena      = arena,
			notes_root = strings.clone(notes_root, ca),
			archived   = loaded,
		}
		sync.unlock(&lib_store.mu)
		return out
	}
	sync.unlock(&lib_store.mu)
	lib_arena_free(&arena)
	return out
}

library_subagent_project_profiles :: proc(allocator := context.temp_allocator, archived := false, only_workspace := "") -> [dynamic]Subagent_Profile_View {
	out := make([dynamic]Subagent_Profile_View, 0, 4, allocator)
	seen_projs := make(map[string]bool, 8, context.temp_allocator)
	slot_id := archived ? Library_Slot.Profiles_Project_Archived : Library_Slot.Profiles_Project

	for p in state.projects {
		if len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do break
		if p.machine != 0 || p.missing || p.temp || p.cwd == "" || show_slow_path(p.cwd) do continue
		ws_key, _ := filepath.clean(p.cwd, context.temp_allocator)
		if only_workspace != "" && ws_key != only_workspace do continue

		// Try warm hit in per-workspace cache (0 disk calls).
		hit := false
		cached_real := ""
		sync.lock(&lib_store.mu)
		m := archived ? &lib_store.profiles_project_archived : &lib_store.profiles_project
		if e, ok := m[ws_key]; ok {
			hit = true
			lib_store.stats.hits[slot_id] += 1
			cached_real = strings.clone(e.real_cwd, context.temp_allocator)
			if cached_real != "" && !seen_projs[cached_real] {
				seen_projs[cached_real] = true
				for prof in e.profiles {
					if len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do break
					append(&out, lib_clone_profile_view(prof, allocator))
				}
			}
		}
		sync.unlock(&lib_store.mu)
		if hit do continue

		// Cold miss for this workspace only (never scans unrelated projects).
		gen_before := sync.atomic_load(&lib_store.inv_gen[slot_id])
		misses_before := fsnap_misses()
		arena := lib_arena_new()
		if arena == nil {
			real_cwd, loaded := subagent_load_project_managed_profiles_one_disk(p.cwd, context.temp_allocator, archived)
			if real_cwd != "" && !seen_projs[real_cwd] {
				seen_projs[real_cwd] = true
				for prof in loaded {
					if len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do break
					append(&out, lib_clone_profile_view(prof, allocator))
				}
			}
			continue
		}
		ca := virtual.arena_allocator(arena)
		real_cwd, loaded := subagent_load_project_managed_profiles_one_disk(p.cwd, ca, archived)
		missed := fsnap_reading && fsnap_misses() != misses_before

		if real_cwd != "" {
			rc_tmp := strings.clone(real_cwd, context.temp_allocator)
			if !seen_projs[rc_tmp] {
				seen_projs[rc_tmp] = true
				for prof in loaded {
					if len(out) >= SUBAGENT_CUSTOM_FILES_MAX_TOTAL do break
					append(&out, lib_clone_profile_view(prof, allocator))
				}
			}
		}

		if missed {
			lib_arena_free(&arena)
			continue
		}

		sync.lock(&lib_store.mu)
		lib_store.stats.loads[slot_id] += 1
		if sync.atomic_load(&lib_store.inv_gen[slot_id]) == gen_before {
			m2 := archived ? &lib_store.profiles_project_archived : &lib_store.profiles_project
			h := lib_store_heap_alloc()
			if m2^ == nil do m2^ = make(map[string]Library_Project_Profile_Entry, 8, h)
			if old, exists := &m2^[ws_key]; exists {
				lib_arena_free(&old.arena)
				old^ = Library_Project_Profile_Entry {
					arena    = arena,
					ws_key   = strings.clone(ws_key, ca),
					real_cwd = real_cwd,
					profiles = loaded,
				}
			} else {
				m2^[strings.clone(ws_key, h)] = Library_Project_Profile_Entry {
					arena    = arena,
					ws_key   = strings.clone(ws_key, ca),
					real_cwd = real_cwd,
					profiles = loaded,
				}
			}
			sync.unlock(&lib_store.mu)
			continue
		}
		sync.unlock(&lib_store.mu)
		lib_arena_free(&arena)
	}

	slice.sort_by(out[:], proc(a, b: Subagent_Profile_View) -> bool {
		if a.project_path != b.project_path do return a.project_path < b.project_path
		return a.slug < b.slug
	})
	return out
}

// ---- cached notes_root realpath & watched library dirs ----

@(private = "file")
lib_cached_notes_real_in_memory :: proc(notes_root: string, allocator := context.temp_allocator) -> string {
	clean := strings.trim_right(notes_root, "/")
	if clean == "" do return ""
	sync.guard(&lib_store.mu)
	if lib_store.notes_real.valid && lib_store.notes_real.root == clean && lib_store.notes_real.real != "" {
		return strings.clone(lib_store.notes_real.real, allocator)
	}
	if lib_store.watch_dirs.valid && lib_store.watch_dirs.notes_root == clean && len(lib_store.watch_dirs.dirs) > 0 {
		return strings.clone(filepath.dir(lib_store.watch_dirs.dirs[0]), allocator)
	}
	return ""
}

// Resolves fs_real(root) with zero disk calls once warm for the same notes_root.
library_notes_real_root :: proc(root: string, allocator := context.temp_allocator) -> string {
	clean := strings.trim_right(root, "/")
	if clean == "" do return ""

	sync.lock(&lib_store.mu)
	if lib_store.notes_real.valid && lib_store.notes_real.root == clean {
		lib_store.stats.hits[.Notes_Real] += 1
		out := strings.clone(lib_store.notes_real.real, allocator)
		sync.unlock(&lib_store.mu)
		return out
	}
	sync.unlock(&lib_store.mu)

	gen_before := sync.atomic_load(&lib_store.inv_gen[.Notes_Real])
	misses_before := fsnap_misses()
	real := strings.trim_right(fs_real(clean), "/")
	missed := fsnap_reading && fsnap_misses() != misses_before
	if real == "" || missed do return strings.clone(real, allocator)

	arena := lib_arena_new()
	if arena == nil do return strings.clone(real, allocator)
	ca := virtual.arena_allocator(arena)
	r_owned := strings.clone(real, ca)
	root_owned := strings.clone(clean, ca)

	sync.lock(&lib_store.mu)
	lib_store.stats.loads[.Notes_Real] += 1
	if sync.atomic_load(&lib_store.inv_gen[.Notes_Real]) == gen_before {
		lib_arena_free(&lib_store.notes_real.arena)
		lib_store.notes_real = {
			valid = true,
			arena = arena,
			root  = root_owned,
			real  = r_owned,
		}
		sync.unlock(&lib_store.mu)
		return strings.clone(real, allocator)
	}
	sync.unlock(&lib_store.mu)
	lib_arena_free(&arena)
	return strings.clone(real, allocator)
}

// Returns physical paths for <notes_root>/skills and <notes_root>/instructions when they exist
// as non-symlink directories, for reload_watch_dirs() / FSEvents. Cached per notes_root so
// core_live_tick / watch_sync do zero disk calls in steady state.
library_store_watch_dirs :: proc(allocator := context.temp_allocator) -> []string {
	notes_root := strings.trim_right(memory_notes_root_dir(context.temp_allocator), "/")
	if notes_root == "" do return nil

	sync.lock(&lib_store.mu)
	if lib_store.watch_dirs.valid && lib_store.watch_dirs.notes_root == notes_root {
		lib_store.stats.hits[.Watch_Dirs] += 1
		out := lib_clone_slice_strings(lib_store.watch_dirs.dirs[:], allocator)
		sync.unlock(&lib_store.mu)
		return out
	}
	sync.unlock(&lib_store.mu)

	gen_before := sync.atomic_load(&lib_store.inv_gen[.Watch_Dirs])
	misses_before := fsnap_misses()
	arena := lib_arena_new()
	if arena == nil do return nil
	ca := virtual.arena_allocator(arena)
	dirs := make([dynamic]string, 0, 2, ca)

	if !memory_is_symlink_path(notes_root) || path_kind(notes_root) == .Dir {
		for sub in ([2]string{"skills", "instructions"}) {
			cand := fmt.tprintf("%s/%s", notes_root, sub)
			if memory_is_symlink_path(cand) || path_kind(cand) != .Dir do continue
			real := strings.trim_right(fs_real(cand), "/")
			if real == "" || memory_is_symlink_path(real) || path_kind(real) != .Dir do continue
			if !slice.contains(dirs[:], real) do append(&dirs, strings.clone(real, ca))
		}
	}
	missed := fsnap_reading && fsnap_misses() != misses_before
	out := lib_clone_slice_strings(dirs[:], allocator)
	if missed {
		lib_arena_free(&arena)
		return out
	}

	sync.lock(&lib_store.mu)
	lib_store.stats.loads[.Watch_Dirs] += 1
	if sync.atomic_load(&lib_store.inv_gen[.Watch_Dirs]) == gen_before {
		lib_arena_free(&lib_store.watch_dirs.arena)
		lib_store.watch_dirs = {
			valid      = true,
			arena      = arena,
			notes_root = strings.clone(notes_root, ca),
			dirs       = dirs,
		}
		sync.unlock(&lib_store.mu)
		return out
	}
	sync.unlock(&lib_store.mu)
	lib_arena_free(&arena)
	return out
}

// ---- invalidation hooks (commands, w08 writes, Doc_Save, editor file ops, Fs_Changed) ----

library_store_note_w08_writes :: proc(writes: []W08_Write) {
	slots: Library_Slots
	for w in writes {
		switch {
		case w.id == "setup:catalog" || strings.has_suffix(w.path, "/" + CATALOG_FILE):
			slots += {.Catalog}
		case w.id == "setup:templates" || strings.has_suffix(w.path, "/" + TEMPLATES_FILE):
			slots += {.Templates}
		case w.id == PROJECT_HARNESS_LEDGER || strings.has_suffix(w.path, "/project-harnesses.json"):
			slots += {.Project_Harnesses}
		case strings.has_prefix(w.id, "instruction-plan:") || strings.contains(w.path, "/" + INSTRUCTION_PLANS_DIR + "/"):
			slots += {.Evidence}
		}
	}
	library_store_invalidate(slots)
}

library_store_note_command :: proc(cmd: Command) {
	#partial switch c in cmd {
	case Catalog_Set_Activation, Catalog_Set_Activations,
	     Setup_Template_Save, Setup_Template_Apply, Setup_Template_Sync, Setup_Template_Unlink:
		library_store_invalidate({.Catalog, .Templates})
	case Dry_Dock_Create:
		library_store_invalidate({.Catalog, .Profiles_Project, .Profiles_Project_Archived})
	case Set_Project_Harness, Reset_Project_Harnesses:
		library_store_invalidate({.Project_Harnesses})
	case Skill_Write, Skill_Graduate, Skill_Record_Use, Skill_Set_Scope, Skill_Trust_Assets,
	     Skill_Adopt, Skills_Adopt_All, Skills_Trust_All, Skill_Remove, Skill_Purge:
		library_store_invalidate({.Catalog, .Watch_Dirs})
	case Subagent_Profile_Set, Subagent_Profile_Create, Subagent_Profile_Clone,
	     Subagent_Profile_Delete, Subagent_Profile_Archive, Subagent_Profile_Purge,
	     Subagent_Adopt, Subagents_Adopt_All:
		library_store_invalidate(LIBRARY_PROFILE_SLOTS + {.Watch_Dirs})
	case Instructions_Set, Instructions_Adopt:
		library_store_invalidate({.Instructions, .Evidence, .Watch_Dirs})
	case Instruction_Plan:
		if c.apply do library_store_invalidate({.Evidence, .Instructions})
	case Prompt_Create, Set_Pi_Extension,
	     Mod_Approve, Mod_Disable, Mod_Revert, Mod_Reload, Mod_Propose:
		library_store_invalidate({.Catalog})
	case Ledger_Undo, Proposal_Approve:
		library_store_invalidate_all()
	case Adoption_Restore, Adoption_Purge:
		library_store_invalidate({.Instructions, .Evidence, .Watch_Dirs} + LIBRARY_PROFILE_SLOTS)
	case Add_Project:
		library_store_invalidate({.Profiles_Project, .Profiles_Project_Archived})
	case Forget_Workspace:
		library_store_invalidate({.Project_Harnesses, .Profiles_Project, .Profiles_Project_Archived})
	case Projects_Forget_Missing:
		library_store_invalidate({.Profiles_Project, .Profiles_Project_Archived})
	case Set_Home_Dir, Set_Folder:
		library_store_invalidate_all()
		skills_snapshot_invalidate()
		fsnap_poke()
		ui_control_plane_bump({.Stores, .Atlas})
	case Rescan:
		library_store_invalidate_all()
		skills_snapshot_invalidate()
	case Rescan_Done:
		library_store_invalidate_all()
		ui_control_plane_bump({.Stores})
	}
}

@(private = "file")
lib_path_under :: proc(path, dir: string) -> bool {
	if path == "" || dir == "" do return false
	if path == dir do return true
	return len(path) > len(dir) && path[len(dir)] == '/' && strings.has_prefix(path, dir)
}

// Pure O(1) string-check classifier (zero disk I/O): maps a changed path to affected library
// slots, whether skills_snapshot is affected, and whether a project's AGENTS.md/CLAUDE.md changed.
@(private = "file")
lib_classify_path :: proc(path, notes_root, real_notes, cat_dir: string) -> (slots: Library_Slots, touch_skills: bool, cp_relevant: bool) {
	clean := strings.trim_right(path, "/")
	if clean == "" do return

	if strings.has_suffix(clean, "/" + CATALOG_FILE) || (cat_dir != "" && clean == cat_dir) {
		slots += {.Catalog}
	}
	if strings.has_suffix(clean, "/" + TEMPLATES_FILE) || (cat_dir != "" && clean == cat_dir) {
		slots += {.Templates}
	}
	if strings.has_suffix(clean, "/project-harnesses.json") || (cat_dir != "" && clean == cat_dir) {
		slots += {.Project_Harnesses}
	}
	if strings.contains(clean, "/" + INSTRUCTION_PLANS_DIR + "/") || strings.has_suffix(clean, "/" + INSTRUCTION_PLANS_DIR) {
		slots += {.Evidence}
	}

	// Managed instructions, global agents, and managed skills under notes_root (or its cached realpath).
	for root in ([2]string{notes_root, real_notes}) {
		if root == "" do continue
		idir := fmt.tprintf("%s/instructions", root)
		if lib_path_under(clean, idir) {
			if clean == idir {
				slots += {.Instructions, .Evidence, .Profiles_Global, .Profiles_Global_Archived, .Watch_Dirs}
			} else {
				ag_dir := fmt.tprintf("%s/agents", idir)
				arch_dir := fmt.tprintf("%s/%s", ag_dir, SUBAGENT_ARCHIVED_DIR)
				if lib_path_under(clean, arch_dir) {
					slots += {.Profiles_Global_Archived}
				} else if lib_path_under(clean, ag_dir) {
					slots += {.Profiles_Global, .Profiles_Global_Archived}
				} else {
					slots += {.Instructions, .Evidence}
				}
			}
		}
		sdir := fmt.tprintf("%s/skills", root)
		if lib_path_under(clean, sdir) {
			touch_skills = true
			if clean == sdir do slots += {.Watch_Dirs}
		}
		if clean == root {
			slots += {.Instructions, .Evidence, .Notes_Real, .Watch_Dirs} + LIBRARY_PROFILE_SLOTS
			touch_skills = true
		}
	}

	// Project-scoped managed profiles (<project>/.deckhand/agents/...).
	if strings.contains(clean, "/.deckhand/agents/" + SUBAGENT_ARCHIVED_DIR) {
		slots += {.Profiles_Project_Archived}
	} else if strings.contains(clean, "/.deckhand/agents") || strings.has_suffix(clean, "/.deckhand") {
		slots += {.Profiles_Project, .Profiles_Project_Archived}
	}

	// Project-level AGENTS.md / CLAUDE.md edits via editor commands also affect cp.plans/present.
	if strings.has_suffix(clean, "/AGENTS.md") || strings.has_suffix(clean, "/CLAUDE.md") {
		cp_relevant = true
	}

	return
}

// Notifies the store that a single path changed (Doc_Save, Save_File, Create_File, Rename_Path,
// Delete_Path, Restore_Path, Fs_Copy_Done, or tests). Resolves notes_root realpath on cold miss
// so canonical physical paths under symlinked roots always invalidate.
library_store_note_path_changed :: proc(path: string, bump_cp := false, touch_skills := true) -> bool {
	notes_root := strings.trim_right(memory_notes_root_dir(context.temp_allocator), "/")
	real_notes := notes_root != "" ? library_notes_real_root(notes_root, context.temp_allocator) : ""
	cat_dir := catalog_dir(context.temp_allocator)
	slots, hit_skills, cp_rel := lib_classify_path(path, notes_root, real_notes, cat_dir)
	if slots != {} do library_store_invalidate(slots)
	if hit_skills && touch_skills do skills_snapshot_invalidate()
	matched := slots != {} || hit_skills || cp_rel
	if bump_cp && matched do ui_control_plane_bump({.Stores})
	return matched
}

// Batch notification for Fs_Changed / in-process FSEvents: O(N) string classification with at most
// one invalidation + one control-plane bump per batch even during large filesystem bursts.
library_store_note_fs_changed :: proc(paths: []string) {
	if len(paths) == 0 do return
	notes_root := strings.trim_right(memory_notes_root_dir(context.temp_allocator), "/")
	real_notes := notes_root != "" ? library_notes_real_root(notes_root, context.temp_allocator) : ""
	cat_dir := catalog_dir(context.temp_allocator)

	all_slots: Library_Slots
	any_skills := false
	for p in paths {
		slots, hit_skills, _ := lib_classify_path(p, notes_root, real_notes, cat_dir)
		all_slots += slots
		if hit_skills do any_skills = true
	}
	if all_slots != {} do library_store_invalidate(all_slots)
	if any_skills do skills_snapshot_invalidate()
	if all_slots != {} || any_skills do ui_control_plane_bump({.Stores})
}
