package core

// Dry Dock (Release-Plan D12, W12): one named folder that gathers folders from several places,
// so an ordinary session can start there. Small on purpose: a way to start work, not a process
// for finishing it.
//
//   Dry_Dock{id, workspace_id, name, root_dir, resources, recipe_id?, created_at, last_opened_at}
//     root_dir: <data_dir>/docks/<id> (real path); each resource is root_dir/<alias>.
//   Dry_Dock_Resource{alias, method, source_path, mount_path, branch?, live_write_warning}
//     exactly four methods:
//       clone    — git clone of a local repository (committed work; isolated)
//       worktree — git worktree add in the source repository (a separate checkout sharing its Git
//                  data: LIVE — commits, branches and stashes land in the source repository)
//       copy     — a snapshot of a folder (isolated; .git and secrets left out; links stay links)
//       symlink  — a link to the folder or file itself (LIVE — writes change the original)
//     live_write_warning is the text the UI shows for worktree and symlink, "" for clone and copy.
//   Dry_Dock_Recipe{id, name, description, resources [{alias, method, source_path, branch?}],
//     tool_overrides ["tool_id=on|off"]}: a saved way to make a dock again; no running state, no
//     approvals. Its tool overrides go into the new dock's own catalog workspace (tool_catalog.odin,
//     keyed by the dock's folder, never a source project's), so a dock gets its own tool choices
//     and a local change never rewrites a source project.
//
// Aliases: trimmed, [A-Za-z0-9._-], not starting with '.' or '-', at most 64 bytes; two aliases
// that differ only in case are one (a duplicate is refused). Every check runs before anything is
// written, so a refusal leaves the disk and the file as they were. A create materializes the
// resources one by one; one failing undoes the ones made before it (the worktrees removed with
// git, a branch it made deleted, links unlinked, its own clones and copies removed) and the dock's
// folder goes: a failed create leaves nothing behind.
//
// Removing a resource: a symlink's link only (never its target); a worktree through git worktree
// remove without --force (a worktree with changes is refused: commit or discard them first; the
// source repository and its branches stay); a clone or a copy (the dock's own files) after the
// user confirms. Closing a dock's session is an ordinary close: nothing here watches sessions,
// and no dock is ever cleaned up, merged or archived by itself.
//
// Storage: <data_dir>/dry_docks.json (0600, atomic). Unreadable or from a newer Deckhand: never
// overwritten, every command refuses (fail closed). State.dry_docks and State.dock_recipes
// mirror it for the views (ui_view.odin "workspaces"; paths only for this Mac's window).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"

DRY_DOCKS_FILE :: "dry_docks.json"
DRY_DOCKS_DIR :: "docks"
DRY_DOCKS_VERSION :: 1
DRY_DOCKS_MAX_BYTES :: 4 << 20
DRY_DOCK_MAX :: 256
DRY_DOCK_RECIPE_MAX :: 256
DRY_DOCK_RESOURCES_MAX :: 32
DRY_DOCK_ALIAS_MAX :: 64
DRY_DOCK_NAME_MAX :: 120
DRY_DOCK_TEXT_MAX :: 2000
// The core runs a command's git and copy work on its own thread, and its caller waits for the
// reply, so one command's work is bounded as a whole: every git call of one create, add or remove
// shares DRY_DOCK_BUDGET (not a timeout each), a resource is not started once it is spent, and a
// copy is bounded by FS_COPY_MAX_* (2 GB). Undoing what a failed command made still gets
// DRY_DOCK_UNDO_TIMEOUT per git call when the budget is spent. Each git runs in its own process
// group, killed whole on its timeout (helpers such as index-pack included) before a rollback
// removes its folder.
DRY_DOCK_BUDGET := 120 * time.Second // a var: tests shorten it
DRY_DOCK_UNDO_TIMEOUT :: 10 * time.Second
DRY_DOCK_OUT_OF_TIME :: "out of time: a Dry Dock command's git work is limited to two minutes in all"

@(private = "file")
dry_dock_deadline: time.Tick // this command's (dry_dock_apply)

DRY_DOCK_METHODS := [?]string{"clone", "worktree", "copy", "symlink"}

DRY_DOCK_LIVE_SYMLINK :: "Live: this is a link to the original. Every write here changes the original folder or file."
DRY_DOCK_LIVE_WORKTREE :: "Live: a worktree shares the source repository's Git data. Commits, branches and stashes made here are in the source repository."

Dry_Dock_Resource :: struct {
	alias:              string,
	method:             string, // clone | worktree | copy | symlink
	source_path:        string,
	mount_path:         string, // root_dir/alias
	branch:             string, // clone: the branch checked out; worktree: the branch (made when new)
	live_write_warning: string, // worktree and symlink: what writing here does; "" = isolated
	made_branch:        bool, // worktree: the create made the branch (it is left alone afterwards)
}

Dry_Dock :: struct {
	id:             string,
	workspace_id:   u64, // folder_ids_for(root_dir) (workspace_id.odin)
	name:           string,
	root_dir:       string,
	resources:      [dynamic]Dry_Dock_Resource,
	recipe_id:      string,
	created_at:     i64, // Unix seconds
	last_opened_at: i64,
}

Dry_Dock_Recipe_Resource :: struct {
	alias:       string,
	method:      string,
	source_path: string,
	branch:      string,
}

Dry_Dock_Recipe :: struct {
	id:             string,
	name:           string,
	description:    string,
	resources:      [dynamic]Dry_Dock_Recipe_Resource,
	tool_overrides: [dynamic]string, // "tool_id=on" | "tool_id=off"
}

Dry_Docks_File :: struct {
	v:       int,
	docks:   [dynamic]Dry_Dock,
	recipes: [dynamic]Dry_Dock_Recipe,
}

// ---- commands ----

Dry_Dock_Create :: struct {
	name:      string   `cmd:"omit,red=bytes"`, // "" = the recipe's name
	resources: []string `cmd:"omit,red=len,codec=raw_list"`, // [{alias, method, source_path, branch?}]; none = the recipe's. Whole in the (local) log: a parked confirmation (live resources) is its log form and must parse back; a count when redacted
	recipe_id: string   `cmd:"omit,red=bytes"`,
	open:      bool     `cmd:"omit"`, // then add the dock's folder as a project and select it
	confirm:   string   `cmd:"omit,red=token"`, // a live resource (worktree, symlink): the user's confirmation
}

Dry_Dock_List :: struct {
	query: string `cmd:"omit,red=bytes"`,
}

Dry_Dock_Add_Resource :: struct {
	dock_id:     string `cmd:"red=bytes"`,
	alias:       string `cmd:"red=bytes"`,
	method:      string `cmd:"red=bytes"`,
	source_path: string `cmd:"red=bytes"`,
	branch:      string `cmd:"omit,red=bytes"`,
	confirm:     string `cmd:"omit,red=token"`,
}

Dry_Dock_Remove_Resource :: struct {
	dock_id: string `cmd:"red=bytes"`,
	alias:   string `cmd:"red=bytes"`,
	confirm: string `cmd:"omit,red=token"`,
}

Dry_Dock_Recipe_Save :: struct {
	id:             string   `cmd:"omit,red=bytes"`, // "" = a new recipe (its id from the name)
	name:           string   `cmd:"red=bytes"`,
	description:    string   `cmd:"omit,red=bytes"`,
	resources:      []string `cmd:"log=len,full,codec=raw_list"`, // [{alias, method, source_path, branch?}]
	tool_overrides: []string `cmd:"omit,red=len"`, // "tool_id=on" | "tool_id=off"
	confirm:        string   `cmd:"omit,red=token"`,
}

Dry_Dock_Recipe_Delete :: struct {
	id:      string `cmd:"red=bytes"`,
	confirm: string `cmd:"omit,red=token"`,
}

// ---- storage ----

dry_docks_path :: proc() -> string {
	d := data_dir(context.temp_allocator)
	return d == "" ? "" : strings.concatenate({d, "/", DRY_DOCKS_FILE}, context.temp_allocator)
}

// The docks' folder, made (0700) when missing; its real path (temp). "" = no data directory.
dry_docks_root :: proc() -> (string, string) {
	d := data_dir(context.temp_allocator)
	if d == "" do return "", "no data directory"
	dir := strings.concatenate({d, "/", DRY_DOCKS_DIR}, context.temp_allocator)
	if !os.is_dir(dir) {
		if err := os.make_directory_all(dir, {.Read_User, .Write_User, .Execute_User}); err != nil do return "", fmt.tprintf("cannot make %s: %v", dir, err)
	}
	r := fs_real(dir)
	if r == "" do return "", "the docks folder cannot be read"
	return r, ""
}

// The file (temp). Missing (lstat says ENOENT, nothing else): empty. Unreadable (any other lstat
// error too: a folder that cannot be searched, a loop, I/O), over its limits or newer: err (fail
// closed: a save never writes over a file it could not read).
dry_docks_load :: proc() -> (f: Dry_Docks_File, err: string) {
	f.v = DRY_DOCKS_VERSION
	p := dry_docks_path()
	if p == "" do return f, "no data directory"
	st: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(p, context.temp_allocator), &st) != .OK {
		if posix.errno() == .ENOENT do return f, "" // none yet
		return {}, fmt.tprintf("dry_docks.json cannot be checked: %s (left as it is)", strings.to_lower(string(posix.strerror(posix.errno())), context.temp_allocator))
	}
	if !posix.S_ISREG(st.st_mode) do return {}, "dry_docks.json is not a file (left as it is)"
	if i64(st.st_size) > DRY_DOCKS_MAX_BYTES do return {}, "dry_docks.json is over its size limit (left as it is)"
	data, rerr := fsio_read_bytes(p, {max_bytes = DRY_DOCKS_MAX_BYTES, nofollow = true, use_fsnap = false})
	if rerr == .Too_Large do return {}, "dry_docks.json is over its size limit (left as it is)"
	if rerr != .None do return {}, "dry_docks.json cannot be read (left as it is)"
	if jg.unmarshal_string(string(data), &f, allocator = context.temp_allocator) != nil do return {}, "dry_docks.json is unreadable (left as it is)"
	if f.v > DRY_DOCKS_VERSION do return {}, "dry_docks.json is from a newer Deckhand"
	if len(f.docks) > DRY_DOCK_MAX || len(f.recipes) > DRY_DOCK_RECIPE_MAX do return {}, "dry_docks.json is over its limits"
	if e := dry_dock_check(&f); e != "" do return {}, fmt.tprintf("dry_docks.json: %s (left as it is)", e)
	return f, ""
}

// Writes the file (atomic, 0600) after its invariants hold, then State's copy.
dry_docks_save :: proc(f: ^Dry_Docks_File) -> string {
	if e := dry_dock_check(f); e != "" do return fmt.tprintf("not saved: %s", e)
	p := dry_docks_path()
	if p == "" do return "no data directory"
	f.v = DRY_DOCKS_VERSION
	data, merr := json.marshal(f^, {pretty = true}, context.temp_allocator)
	if merr != nil do return "cannot encode dry_docks.json"
	if e := write_atomic(p, string(data)); e != "" do return e
	dry_docks_state_sync(f)
	return ""
}

// State.dry_docks and State.dock_recipes from the file (at start: dry_docks_load_state).
dry_docks_state_sync :: proc(f: ^Dry_Docks_File) {
	for &d in state.dry_docks do dry_dock_free(&d)
	delete(state.dry_docks)
	for &r in state.dock_recipes do dry_dock_recipe_free(&r)
	delete(state.dock_recipes)
	state.dry_docks = make([dynamic]Dry_Dock, 0, len(f.docks))
	for d in f.docks {
		x := Dry_Dock{id = strings.clone(d.id), workspace_id = d.workspace_id, name = strings.clone(d.name), root_dir = strings.clone(d.root_dir), recipe_id = strings.clone(d.recipe_id), created_at = d.created_at, last_opened_at = d.last_opened_at}
		x.resources = make([dynamic]Dry_Dock_Resource, 0, len(d.resources))
		for r in d.resources {
			append(&x.resources, Dry_Dock_Resource{alias = strings.clone(r.alias), method = strings.clone(r.method), source_path = strings.clone(r.source_path), mount_path = strings.clone(r.mount_path), branch = strings.clone(r.branch), live_write_warning = strings.clone(r.live_write_warning), made_branch = r.made_branch})
		}
		append(&state.dry_docks, x)
	}
	state.dock_recipes = make([dynamic]Dry_Dock_Recipe, 0, len(f.recipes))
	for r in f.recipes {
		x := Dry_Dock_Recipe{id = strings.clone(r.id), name = strings.clone(r.name), description = strings.clone(r.description)}
		x.resources = make([dynamic]Dry_Dock_Recipe_Resource, 0, len(r.resources))
		for e in r.resources do append(&x.resources, Dry_Dock_Recipe_Resource{alias = strings.clone(e.alias), method = strings.clone(e.method), source_path = strings.clone(e.source_path), branch = strings.clone(e.branch)})
		x.tool_overrides = make([dynamic]string, 0, len(r.tool_overrides))
		for o in r.tool_overrides do append(&x.tool_overrides, strings.clone(o))
		append(&state.dock_recipes, x)
	}
}

// State's docks and recipes without their paths (temp; strings shared with State): what a browser's
// or a hub's state stream gets (state_wire.odin; paths are this Mac's window's only).
dry_docks_without_paths :: proc(s: ^State) -> (docks: [dynamic]Dry_Dock, recipes: [dynamic]Dry_Dock_Recipe) {
	docks = make([dynamic]Dry_Dock, 0, len(s.dry_docks), context.temp_allocator)
	for d in s.dry_docks {
		x := d
		x.root_dir = ""
		x.resources = make([dynamic]Dry_Dock_Resource, 0, len(d.resources), context.temp_allocator)
		for r in d.resources {
			y := r
			y.source_path, y.mount_path = "", ""
			append(&x.resources, y)
		}
		append(&docks, x)
	}
	recipes = make([dynamic]Dry_Dock_Recipe, 0, len(s.dock_recipes), context.temp_allocator)
	for r in s.dock_recipes {
		x := r
		x.resources = make([dynamic]Dry_Dock_Recipe_Resource, 0, len(r.resources), context.temp_allocator)
		for e in r.resources {
			y := e
			y.source_path = ""
			append(&x.resources, y)
		}
		append(&recipes, x)
	}
	return
}

@(private = "file")
dry_dock_free :: proc(d: ^Dry_Dock) {
	for r in d.resources {
		delete(r.alias); delete(r.method); delete(r.source_path); delete(r.mount_path); delete(r.branch); delete(r.live_write_warning)
	}
	delete(d.resources)
	delete(d.id); delete(d.name); delete(d.root_dir); delete(d.recipe_id)
}

@(private = "file")
dry_dock_recipe_free :: proc(r: ^Dry_Dock_Recipe) {
	for e in r.resources {delete(e.alias); delete(e.method); delete(e.source_path); delete(e.branch)}
	delete(r.resources)
	for o in r.tool_overrides do delete(o)
	delete(r.tool_overrides)
	delete(r.id); delete(r.name); delete(r.description)
}

// At start (main.odin, serve.odin): State's copy of the file; an unreadable one is logged, never
// rewritten.
dry_docks_load_state :: proc() {
	f, err := dry_docks_load()
	if err != "" {
		log_ln("Deckhand: Dry Docks:", err)
		return
	}
	dry_docks_state_sync(&f)
}

// ---- invariants ----

// "" when the file's docks and recipes hold every rule; else the first broken one. A dock's folder
// is exactly <data_dir>/docks/<id> (the data folder's real path): a file edited or restored with
// another can never aim a remove outside it.
dry_dock_check :: proc(f: ^Dry_Docks_File) -> string {
	docks := ""
	if len(f.docks) > 0 {
		d := data_dir(context.temp_allocator)
		if d == "" do return "no data directory for the docks' folders"
		raw := strings.concatenate({d, "/", DRY_DOCKS_DIR}, context.temp_allocator)
		if r := fs_real(raw); r != "" {
			docks = r
		} else {
			dd := fs_real(d)
			if dd == "" do return "no data directory for the docks' folders"
			docks = strings.concatenate({dd, "/", DRY_DOCKS_DIR}, context.temp_allocator)
		}
	}
	for d, i in f.docks {
		if d.id == "" || dry_dock_slug(d.id) != d.id do return fmt.tprintf("dock %d: bad id %q", i, d.id)
		for e in f.docks[:i] do if e.id == d.id do return fmt.tprintf("dock %q twice", d.id)
		if !filepath.is_abs(d.root_dir) do return fmt.tprintf("dock %q: its folder is not absolute", d.id)
		if !within(d.root_dir, docks) || d.root_dir != strings.concatenate({docks, "/", d.id}, context.temp_allocator) do return fmt.tprintf("dock %q: its folder is not %s/%s", d.id, docks, d.id)
		if len(d.resources) > DRY_DOCK_RESOURCES_MAX do return fmt.tprintf("dock %q: too many resources", d.id)
		for r, j in d.resources {
			_, key, aerr := dry_dock_alias_norm(r.alias)
			if aerr != "" do return fmt.tprintf("dock %q: %s", d.id, aerr)
			for o in d.resources[:j] {
				_, okey, _ := dry_dock_alias_norm(o.alias)
				if okey == key do return fmt.tprintf("dock %q: alias %q twice", d.id, r.alias)
			}
			if !dry_dock_method_ok(r.method) do return fmt.tprintf("dock %q: %q: unknown method %q", d.id, r.alias, r.method)
			if (r.live_write_warning != "") != dry_dock_live(r.method) do return fmt.tprintf("dock %q: %q: live-write warning does not match %s", d.id, r.alias, r.method)
			if r.mount_path != strings.concatenate({d.root_dir, "/", r.alias}, context.temp_allocator) do return fmt.tprintf("dock %q: %q is not mounted at its alias", d.id, r.alias)
			if r.made_branch && r.method != "worktree" do return fmt.tprintf("dock %q: %q: only a worktree makes a branch", d.id, r.alias)
		}
	}
	for r, i in f.recipes {
		if r.id == "" || dry_dock_slug(r.id) != r.id do return fmt.tprintf("recipe %d: bad id %q", i, r.id)
		for e in f.recipes[:i] do if e.id == r.id do return fmt.tprintf("recipe %q twice", r.id)
		for x, j in r.resources {
			_, key, aerr := dry_dock_alias_norm(x.alias)
			if aerr != "" do return fmt.tprintf("recipe %q: %s", r.id, aerr)
			for o in r.resources[:j] {
				_, okey, _ := dry_dock_alias_norm(o.alias)
				if okey == key do return fmt.tprintf("recipe %q: alias %q twice", r.id, x.alias)
			}
			if !dry_dock_method_ok(x.method) do return fmt.tprintf("recipe %q: unknown method %q", r.id, x.method)
		}
	}
	return ""
}

// ---- rules ----

dry_dock_method_ok :: proc(m: string) -> bool {
	for x in DRY_DOCK_METHODS do if x == m do return true
	return false
}

// Whether writes in a resource of this method reach something outside the dock.
dry_dock_live :: proc(method: string) -> bool {return method == "worktree" || method == "symlink"}

dry_dock_live_warning :: proc(method: string) -> string {
	switch method {
	case "symlink": return DRY_DOCK_LIVE_SYMLINK
	case "worktree": return DRY_DOCK_LIVE_WORKTREE
	}
	return ""
}

// An alias as kept (trimmed) and its key (lower case: two aliases that differ only in case are
// one); err: why it cannot be a folder name in the dock.
dry_dock_alias_norm :: proc(alias: string) -> (trimmed, key, err: string) {
	trimmed = strings.trim_space(alias)
	if trimmed == "" do return "", "", "an alias is empty"
	if len(trimmed) > DRY_DOCK_ALIAS_MAX do return "", "", fmt.tprintf("alias %q is over %d bytes", trimmed, DRY_DOCK_ALIAS_MAX)
	if strings.index_byte(trimmed, 0) >= 0 do return "", "", "an alias has a NUL byte"
	if trimmed == "." || trimmed == ".." || strings.contains(trimmed, "..") do return "", "", fmt.tprintf("alias %q: no . or .. (it must name a folder inside the dock)", trimmed)
	if trimmed[0] == '.' || trimmed[0] == '-' do return "", "", fmt.tprintf("alias %q: must not start with . or -", trimmed)
	for i in 0 ..< len(trimmed) {
		c := trimmed[i]
		ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.'
		if !ok do return "", "", fmt.tprintf("alias %q: only letters, digits, '.', '-' and '_' (no '/' or spaces)", trimmed)
	}
	return trimmed, strings.to_lower(trimmed, context.temp_allocator), ""
}

// A branch name git could take, without asking git: no option, no space or control character,
// none of git's reserved characters.
@(private = "file")
dry_dock_branch_ok :: proc(b: string) -> bool {
	if b == "" do return true
	if len(b) > 200 || b[0] == '-' || b[0] == '/' || strings.contains(b, "..") || strings.contains(b, "@{") || strings.has_suffix(b, ".lock") || strings.has_suffix(b, "/") || strings.has_suffix(b, ".") do return false
	for i in 0 ..< len(b) {
		c := b[i]
		if c <= ' ' || c == 0x7f || c == '~' || c == '^' || c == ':' || c == '?' || c == '*' || c == '[' || c == '\\' do return false
	}
	return true
}

// A dock's or recipe's id from its name: lower-case letters, digits and '-', at most 48 bytes.
dry_dock_slug :: proc(name: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	dash := false
	for r in strings.to_lower(name, context.temp_allocator) {
		if (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') {
			if dash && strings.builder_len(b) > 0 do strings.write_byte(&b, '-')
			dash = false
			strings.write_rune(&b, r)
			if strings.builder_len(b) >= 48 do break
		} else {
			dash = true
		}
	}
	return strings.to_string(b)
}

// Each {alias, method, source_path, branch?} object (the command's raw_list), checked for shape.
dry_dock_resources_parse :: proc(raw: []string) -> (out: [dynamic]Dry_Dock_Recipe_Resource, err: string) {
	out = make([dynamic]Dry_Dock_Recipe_Resource, 0, len(raw), context.temp_allocator)
	if len(raw) > DRY_DOCK_RESOURCES_MAX do return out, fmt.tprintf("at most %d resources", DRY_DOCK_RESOURCES_MAX)
	for s, i in raw {
		x: Dry_Dock_Recipe_Resource
		if jg.unmarshal_string(s, &x, .JSON, context.temp_allocator) != nil do return out, fmt.tprintf("resource %d: want {alias, method, source_path, branch?}", i + 1)
		append(&out, x)
	}
	return out, ""
}

// The resources checked against each other and against those already in a dock, before anything
// is written: aliases (dry_dock_alias_norm, duplicates by key), methods, branches; sources: an
// absolute path (sources true: one that is there, as its method needs). Methods are taken in
// lower case; aliases and branches trimmed.
dry_dock_validate :: proc(list: []Dry_Dock_Recipe_Resource, existing: []Dry_Dock_Resource, sources: bool) -> (out: [dynamic]Dry_Dock_Recipe_Resource, err: string) {
	out = make([dynamic]Dry_Dock_Recipe_Resource, 0, len(list), context.temp_allocator)
	if len(list) + len(existing) > DRY_DOCK_RESOURCES_MAX do return out, fmt.tprintf("at most %d resources in a dock", DRY_DOCK_RESOURCES_MAX)
	keys := make(map[string]string, context.temp_allocator)
	for e in existing {
		_, k, _ := dry_dock_alias_norm(e.alias)
		keys[k] = e.alias
	}
	for r in list {
		alias, key, aerr := dry_dock_alias_norm(r.alias)
		if aerr != "" do return out, aerr
		if prev, dup := keys[key]; dup do return out, fmt.tprintf("duplicate alias %q (already %q): each resource needs its own folder name", alias, prev)
		keys[key] = alias
		method := strings.to_lower(strings.trim_space(r.method), context.temp_allocator)
		if !dry_dock_method_ok(method) do return out, fmt.tprintf("%q: method must be clone, worktree, copy or symlink", alias)
		branch := strings.trim_space(r.branch)
		if branch != "" && method != "clone" && method != "worktree" do return out, fmt.tprintf("%q: a branch is for clone or worktree only", alias)
		if !dry_dock_branch_ok(branch) do return out, fmt.tprintf("%q: %q is not a branch name", alias, branch)
		src := strings.trim_space(r.source_path)
		if src == "" || !filepath.is_abs(src) || strings.index_byte(src, 0) >= 0 do return out, fmt.tprintf("%q: the source must be an absolute path", alias)
		if sources {
			real, serr := dry_dock_source_check(method, src)
			if serr != "" do return out, fmt.tprintf("%q: %s", alias, serr)
			src = real
		}
		append(&out, Dry_Dock_Recipe_Resource{alias = alias, method = method, source_path = src, branch = branch})
	}
	return out, ""
}

// The source as its method needs it (its real path; clone and worktree: the repository's top
// folder): there, never Deckhand's own data (in it, or a folder holding it), a credential place or
// inside .git.
dry_dock_source_check :: proc(method, src: string) -> (real, err: string) {
	if !os.exists(src) do return "", "the source is missing"
	real = fs_real(src)
	if real == "" do return "", "the source is missing"
	if fs_in_git(real) do return "", "not inside .git"
	if dd := fs_real(data_dir(context.temp_allocator)); dd != "" && (within(real, dd) || within(dd, real)) do return "", "not Deckhand's own data, a folder inside it or one holding it"
	if fs_credential_place(real) do return "", "a credential folder cannot be a resource"
	switch method {
	case "clone", "worktree":
		top, _, git := checkout_locate(real)
		if !git do return "", "not in a git repository"
		return top, ""
	case "copy":
		if path_kind(real) != .Dir do return "", "a copy needs a folder"
	case "symlink":
		k := path_kind(real)
		if k != .Dir && k != .File do return "", "a link needs a folder or a file"
	}
	return real, ""
}

// ---- the disk ----

// git in its own process group, within what is left of the command's budget (undo: at least
// DRY_DOCK_UNDO_TIMEOUT).
@(private = "file")
dry_dock_git :: proc(dir: string, undo: bool, args: ..string) -> (out: string, ok: bool) {
	left := time.tick_diff(time.tick_now(), dry_dock_deadline)
	if undo do left = max(left, DRY_DOCK_UNDO_TIMEOUT)
	if left <= 0 do return DRY_DOCK_OUT_OF_TIME, false
	cmd := make([dynamic]string, context.temp_allocator)
	flags := GIT_FLAGS
	append(&cmd, ..flags[:])
	if dir != "" do append(&cmd, "-C", dir)
	append(&cmd, ..args)
	o, code, ran := run_bounded_exit("", cmd[:], left, pgroup = true, merge_stderr = true)
	if !ran do return time.tick_diff(time.tick_now(), dry_dock_deadline) <= 0 ? DRY_DOCK_OUT_OF_TIME : "git did not run", false
	return one_line(strings.trim_space(o), context.temp_allocator), code == 0
}

@(private = "file")
dry_dock_lstat :: proc(p: string) -> (st: posix.stat_t, ok: bool) {
	ok = posix.lstat(strings.clone_to_cstring(p, context.temp_allocator), &st) == .OK
	return
}

// Makes one resource at root/alias. touched: its folder was free and the call tried (on err, what
// is there now is the attempt's own); made_branch: a worktree's branch the call made.
dry_dock_mount :: proc(root: string, r: Dry_Dock_Recipe_Resource) -> (res: Dry_Dock_Resource, err: string, touched: bool) {
	mount := strings.concatenate({root, "/", r.alias}, context.temp_allocator)
	res = {alias = r.alias, method = r.method, source_path = r.source_path, mount_path = mount, branch = r.branch, live_write_warning = dry_dock_live_warning(r.method)}
	if _, there := dry_dock_lstat(mount); there do return res, "its folder in the dock is taken", false
	if time.tick_diff(time.tick_now(), dry_dock_deadline) <= 0 do return res, DRY_DOCK_OUT_OF_TIME, false
	touched = true
	switch r.method {
	case "clone":
		args := make([dynamic]string, context.temp_allocator)
		append(&args, "clone", "--quiet", "--no-recurse-submodules")
		if r.branch != "" do append(&args, "--branch", r.branch)
		append(&args, "--", r.source_path, mount)
		if out, ok := dry_dock_git("", false, ..args[:]); !ok do return res, fmt.tprintf("git clone failed: %s", out), true
	case "worktree":
		args := make([dynamic]string, context.temp_allocator)
		append(&args, "worktree", "add", "--quiet")
		if r.branch == "" {
			append(&args, "--detach", "--", mount)
		} else if _, exists := dry_dock_git(r.source_path, false, "rev-parse", "--verify", "--quiet", strings.concatenate({"refs/heads/", r.branch}, context.temp_allocator)); exists {
			append(&args, "--", mount, r.branch)
		} else {
			append(&args, "-b", r.branch, "--", mount)
			res.made_branch = true
		}
		if out, ok := dry_dock_git(r.source_path, false, ..args[:]); !ok {
			res.made_branch = false
			return res, fmt.tprintf("git worktree add failed: %s", out), true
		}
	case "copy":
		if e := dry_dock_copy(r.source_path, mount); e != "" do return res, e, true
	case "symlink":
		if posix.symlink(strings.clone_to_cstring(r.source_path, context.temp_allocator), strings.clone_to_cstring(mount, context.temp_allocator)) != .OK {
			return res, fmt.tprintf("cannot make the link: %s", strings.to_lower(string(posix.strerror(posix.errno())), context.temp_allocator)), true
		}
	case:
		return res, "unknown method", false
	}
	return res, "", true
}

// A snapshot of a folder (fs_copy_run's walker: links never followed, made exclusively), within
// FS_COPY_MAX_*. Left out by fs_copy_plan's rules for the user's own copy: .git folders, secrets
// (show_secret) and credentials (copy_credential: sign-in files by name and by inode; every entry
// by the full rule in or below a folder that is a credential place by where it is or what it
// holds: copy_marked_folder, pi's agent folder).
@(private = "file")
dry_dock_copy :: proc(from, to: string) -> string {
	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil do return "out of memory"
	defer virtual.arena_destroy(&arena)
	a := virtual.arena_allocator(&arena)
	st, ok := dry_dock_lstat(from)
	if !ok || !posix.S_ISDIR(st.st_mode) do return "a copy needs a folder"
	home := fs_real(os.get_env("HOME", context.temp_allocator))
	ids := credential_ids() // read once for the whole tree
	none: [1]Cred_Id
	if len(ids) == 0 do ids = none[:0] // never nil (nil reads them again, per entry)
	in_place := fs_credential_place(from)
	for ad in ([2]string{pi_agent_dir(), fs_real(pi_agent_dir())}) do if ad != "" && within(from, strings.trim_right(ad, "/")) do in_place = true
	items := make([dynamic]Fs_Copy_Item, a)
	root, _ := copy_item_of(&st, "", "", 0)
	append(&items, root)
	Frame :: struct {
		path, rel: string,
		depth:     int,
		place:     bool, // it or a folder above it is a credential place: its entries get the full rule
	}
	stack := make([dynamic]Frame, context.temp_allocator)
	append(&stack, Frame{from, "", 0, in_place || copy_marked_folder(from)})
	bytes: i64
	for len(stack) > 0 {
		f := pop(&stack)
		names, lerr, over := copy_read_names(f.path, FS_COPY_MAX_ENTRIES - len(items))
		if over do return fmt.tprintf(FS_COPY_TOO_MANY, FS_COPY_MAX_ENTRIES)
		if lerr != "" do return fmt.tprintf("cannot list %s: %s", f.rel == "" ? "the source" : f.rel, lerr)
		for name in names {
			full := strings.concatenate({f.path, "/", name}, context.temp_allocator)
			rel := f.rel == "" ? name : strings.concatenate({f.rel, "/", name}, context.temp_allocator)
			est, eok := dry_dock_lstat(full)
			if !eok || strings.equal_fold(name, ".git") || show_secret(full, home) do continue
			if !posix.S_ISDIR(est.st_mode) && copy_credential(full, f.place || posix.S_ISLNK(est.st_mode), ids, &est) do continue
			it, kind_ok := copy_item_of(&est, strings.clone(name, a), strings.clone(rel, a), f.depth + 1)
			if !kind_ok do continue
			if it.kind == .File {
				bytes += it.size
				if bytes > FS_COPY_MAX_BYTES do return "too big to copy: more than 2 GB"
			}
			if it.kind == .Dir {
				if it.depth > FS_COPY_MAX_DEPTH do return fmt.tprintf("too deep to copy: more than %d folders inside each other", FS_COPY_MAX_DEPTH)
				append(&stack, Frame{full, rel, it.depth, f.place || copy_marked_folder(full)})
			}
			append(&items, it)
		}
	}
	plan := Fs_Copy_Plan{from = from, to = to, items = copy_preorder(items[:], a), bytes = bytes}
	_, failed, err := fs_copy_run(plan)
	if err != "" do return failed != "" ? fmt.tprintf("copy failed at %s: %s", failed, err) : fmt.tprintf("copy failed: %s", err)
	return ""
}

// Takes one resource out of its dock. rollback: a create undoing what it just made (a worktree
// removed with --force, the branch it made deleted); else the user's remove (a worktree with
// changes refuses). A symlink: the link only, never what it leads to.
dry_dock_unmount :: proc(root: string, r: Dry_Dock_Resource, rollback: bool) -> string {
	if r.mount_path != strings.concatenate({root, "/", r.alias}, context.temp_allocator) do return "not this dock's folder"
	st, there := dry_dock_lstat(r.mount_path)
	switch r.method {
	case "symlink":
		if !there do return ""
		if !posix.S_ISLNK(st.st_mode) do return "it is not a link any more: left as it is"
		if posix.unlink(strings.clone_to_cstring(r.mount_path, context.temp_allocator)) != .OK do return "cannot remove the link"
	case "worktree":
		if there {
			if posix.S_ISLNK(st.st_mode) do return "it is a link now: left as it is"
			if !rollback {
				// git worktree remove only refuses uncommitted changes: commits on a detached HEAD
				// that no branch, tag or remote reaches would be orphaned (and later pruned).
				// Not --all: it counts every worktree's HEAD, this one's too.
				n, ok := dry_dock_git(r.mount_path, false, "rev-list", "--count", "HEAD", "--not", "--branches", "--tags", "--remotes")
				if !ok do return fmt.tprintf("cannot tell whether the worktree's commits are on a branch (%s): nothing was removed", n)
				if n != "0" do return fmt.tprintf("the worktree has %s commit(s) on no branch (a detached HEAD): removing it would lose them. Make a branch for them first (git branch <name> in %s); nothing was removed", n, r.mount_path)
			}
			args := make([dynamic]string, context.temp_allocator)
			append(&args, "worktree", "remove")
			if rollback do append(&args, "--force")
			append(&args, "--", r.mount_path)
			if out, ok := dry_dock_git(r.source_path, rollback, ..args[:]); !ok {
				return rollback ? fmt.tprintf("git worktree remove failed: %s", out) : fmt.tprintf("the worktree has changes or is locked (%s): commit or discard them first; nothing was removed", out)
			}
		} else {
			dry_dock_git(r.source_path, rollback, "worktree", "prune")
		}
		if rollback && r.made_branch && r.branch != "" do dry_dock_git(r.source_path, true, "branch", "-D", "--", r.branch)
	case "clone", "copy":
		if !there do return ""
		if !posix.S_ISDIR(st.st_mode) do return "it is not a folder any more: left as it is"
		if err := os.remove_all(r.mount_path); err != nil do return fmt.tprintf("cannot remove it: %v", err)
	case:
		return "unknown method"
	}
	return ""
}

// Undoes a create: each resource made, newest first, then the dock's folder (only when nothing
// but what the create made was in it).
@(private = "file")
dry_dock_rollback :: proc(root: string, made: []Dry_Dock_Resource) {
	#reverse for r in made {
		if e := dry_dock_unmount(root, r, true); e != "" do log_fln("Deckhand: Dry Dock rollback of %s: %s", r.alias, e)
	}
	if st, ok := dry_dock_lstat(root); ok && posix.S_ISDIR(st.st_mode) {
		if posix.rmdir(strings.clone_to_cstring(root, context.temp_allocator)) != .OK do log_fln("Deckhand: Dry Dock rollback: %s is not empty, left as it is", root)
	}
}

// The new dock's own tool choices from a recipe (tool_catalog.odin: its workspace is its folder,
// never a source project's). Missing tools are listed, not fatal.
@(private = "file")
dry_dock_tools :: proc(root, dock_id: string, overrides: []string, who: string) -> (applied, missing: [dynamic]string, err: string) {
	applied = make([dynamic]string, context.temp_allocator)
	missing = make([dynamic]string, context.temp_allocator)
	if len(overrides) == 0 do return
	w08_lock()
	defer w08_unlock()
	f, before, exists, lerr := catalog_load(fresh = true)
	if lerr != "" do return applied, missing, lerr
	defs := catalog_defs(&f)
	key, _ := filepath.clean(root, context.temp_allocator)
	for o in overrides {
		eq := strings.last_index_byte(o, '=')
		if eq <= 0 {
			append(&missing, o)
			continue
		}
		mode, _ := activation_mode_parse(o[eq + 1:])
		d, found := catalog_def_find(defs, o[:eq])
		if !found || d.locked || (d.project != "" && d.project != key) {
			append(&missing, o[:eq])
			continue
		}
		w := catalog_workspace(&f, key, create = true)
		catalog_put(&w.tools, d.id, mode, strings.concatenate({"dock:", dock_id}, context.temp_allocator))
		append(&applied, o)
	}
	if len(applied) == 0 do return
	_, err = w08_commit([]W08_Write{{id = "setup:catalog", path = catalog_file_path(), before = before, exists = exists, after = w08_encode(f)}}, who, "dry dock tools", fmt.tprintf("%s: %d tool choices", dock_id, len(applied)))
	return
}

@(private = "file")
dry_dock_overrides_check :: proc(list: []string) -> (out: [dynamic]string, err: string) {
	out = make([dynamic]string, 0, len(list), context.temp_allocator)
	for raw in list {
		s := strings.trim_space(raw)
		eq := strings.last_index_byte(s, '=')
		if eq <= 0 do return out, fmt.tprintf("%q: want tool_id=on or tool_id=off", s)
		id, mode := s[:eq], s[eq + 1:]
		if !catalog_id_ok(id) || (mode != "on" && mode != "off") do return out, fmt.tprintf("%q: want tool_id=on or tool_id=off", s)
		append(&out, s)
	}
	return out, ""
}

// ---- JSON ----

dry_dock_write_json :: proc(b: ^strings.Builder, d: ^Dry_Dock, paths: bool) {
	strings.write_string(b, `{"id":`); json_quote(b, d.id)
	strings.write_string(b, `,"name":`); json_quote(b, d.name)
	fmt.sbprintf(b, `,"workspace_id":%d`, d.workspace_id)
	strings.write_string(b, `,"recipe_id":`); json_quote(b, d.recipe_id)
	fmt.sbprintf(b, `,"created_at":%d,"last_opened_at":%d`, max(d.created_at, 0), max(d.last_opened_at, 0))
	if paths {strings.write_string(b, `,"root_dir":`); json_quote(b, d.root_dir)}
	strings.write_string(b, `,"resources":[`)
	for &r, i in d.resources {
		if i > 0 do strings.write_byte(b, ',')
		strings.write_string(b, `{"alias":`); json_quote(b, r.alias)
		strings.write_string(b, `,"method":`); json_quote(b, r.method)
		strings.write_string(b, `,"branch":`); json_quote(b, r.branch)
		fmt.sbprintf(b, `,"live_write":%v`, r.live_write_warning != "")
		strings.write_string(b, `,"live_write_warning":`); json_quote(b, r.live_write_warning)
		if paths {
			strings.write_string(b, `,"source_path":`); json_quote(b, r.source_path)
			strings.write_string(b, `,"mount_path":`); json_quote(b, r.mount_path)
		}
		strings.write_byte(b, '}')
	}
	strings.write_string(b, "]}")
}

dry_dock_recipe_write_json :: proc(b: ^strings.Builder, r: ^Dry_Dock_Recipe, paths: bool) {
	strings.write_string(b, `{"id":`); json_quote(b, r.id)
	strings.write_string(b, `,"name":`); json_quote(b, r.name)
	strings.write_string(b, `,"description":`); json_quote(b, r.description)
	fmt.sbprintf(b, `,"tool_overrides":%d,"resources":[`, len(r.tool_overrides))
	for &x, i in r.resources {
		if i > 0 do strings.write_byte(b, ',')
		strings.write_string(b, `{"alias":`); json_quote(b, x.alias)
		strings.write_string(b, `,"method":`); json_quote(b, x.method)
		strings.write_string(b, `,"branch":`); json_quote(b, x.branch)
		fmt.sbprintf(b, `,"live_write":%v`, dry_dock_live(x.method))
		if paths {strings.write_string(b, `,"source_path":`); json_quote(b, x.source_path)}
		strings.write_byte(b, '}')
	}
	strings.write_string(b, "]}")
}

// Whether a dock or recipe matches every word of query (case-insensitive: names, ids,
// descriptions, aliases, methods).
@(private = "file")
dry_dock_matches :: proc(query: string, fields: ..string) -> bool {
	words := strings.fields(strings.to_lower(query, context.temp_allocator), context.temp_allocator)
	hay := strings.to_lower(strings.join(fields, "\n", context.temp_allocator), context.temp_allocator)
	for w in words do if !strings.contains(hay, w) do return false
	return true
}

// ---- apply ----

@(private = "file")
dry_dock_find :: proc(f: ^Dry_Docks_File, id: string) -> ^Dry_Dock {
	for &d in f.docks do if d.id == id do return &d
	return nil
}

@(private = "file")
dry_dock_recipe_find :: proc(f: ^Dry_Docks_File, id: string) -> (^Dry_Dock_Recipe, int) {
	for &r, i in f.recipes do if r.id == id do return &r, i
	return nil, -1
}

// Dry Dock questions name live sources and mounts. A hub gets only the command
// type and dock name, even if the dock or recipe disappeared after parking.
@(private)
hub_confirmation_summary :: proc(s: ^State, cmd: Command, summary: string) -> string {
	name, id: string
	#partial switch c in cmd {
	case Dry_Dock_Create:
		name = strings.trim_space(c.name)
		if name == "" do for &r in s.dock_recipes do if r.id == c.recipe_id do name = r.name
	case Dry_Dock_Add_Resource:    id = c.dock_id
	case Dry_Dock_Remove_Resource: id = c.dock_id
	case: return summary
	}
	if id != "" do for &d in s.dry_docks do if d.id == id do name = d.name
	if name == "" do return command_type(cmd)
	return fmt.tprintf("%s: %s", command_type(cmd), name)
}

@(private = "file")
dry_dock_live_summary :: proc(what: string, list: []Dry_Dock_Recipe_Resource) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, what)
	strings.write_string(&b, " Live writes:")
	for r in list {
		switch r.method {
		case "symlink": fmt.sbprintf(&b, " %s links to %s (writes change the original);", r.alias, r.source_path)
		case "worktree": fmt.sbprintf(&b, " %s is a worktree of %s (commits and branches land in that repository);", r.alias, r.source_path)
		}
	}
	return strings.trim_right(strings.to_string(b), ";")
}

// confirm_gate (the user's, always asked) bound to key, what the question was about (the resolved
// resources): same_target sees only the command's own fields, so a recipe or resource that
// changed after the user was asked makes the old token refuse (nothing is done), and a new ask
// parks a new question instead of returning the stale one.
@(private = "file")
dry_dock_gate :: proc(cmd: Command, class: Command_Class, caller: Caller, token, what, raw_key: string) -> (r: Result, go_on, changed: bool) {
	// Hash the resolved-resource key so Pending_Confirmation.key never puts filesystem paths on any wire.
	key := doc_hash_hex(doc_hash_bytes(transmute([]u8)raw_key), context.temp_allocator)
	for p, i in state.pending_confirmations {
		if p.key == key || !same_target(p.command, cmd) do continue
		if (token != "" && p.token != token) || (token == "" && !same_confirm_caller(p.caller, caller)) do continue
		pending_confirmation_remove(i)
		window_state_changed()
		if token != "" do return fail("it changed since you were asked: nothing was done; ask again"), false, true
		changed = true
		break
	}
	gr, ok, ch := confirm_gate(cmd, class, caller, token, what, force_ask = caller.kind == .UI)
	if !ok && gr.confirm_id != 0 {
		for &p in state.pending_confirmations do if p.id == gr.confirm_id && p.key == "" do p.key = strings.clone(key, runtime.heap_allocator())
	}
	return gr, ok, changed || ch
}

// A resource's key for dry_dock_gate.
@(private = "file")
dry_dock_key :: proc(b: ^strings.Builder, alias, method, source, branch: string) {
	fmt.sbprintf(b, "%s\x00%s\x00%s\x00%s\n", alias, method, source, branch)
}

dry_dock_apply :: proc(cmd: Command, caller: Caller) -> (Result, bool) {
	paths := !caller_from_web(caller) && !caller_from_hub(caller)
	if _, is_list := cmd.(Dry_Dock_List); !is_list && !paths do return fail("Dry Docks are made on this Mac, from its window"), false
	f, lerr := dry_docks_load()
	if lerr != "" do return fail(lerr), false
	dry_dock_deadline = time.tick_add(time.tick_now(), DRY_DOCK_BUDGET)
	now := time.to_unix_seconds(time.now())
	b := strings.builder_make(context.temp_allocator)
	#partial switch c in cmd {
	case Dry_Dock_List:
		strings.write_string(&b, `{"docks":[`)
		n := 0
		for &d in f.docks {
			fields := make([dynamic]string, context.temp_allocator)
			append(&fields, d.id, d.name, d.recipe_id)
			for r in d.resources do append(&fields, r.alias, r.method)
			if !dry_dock_matches(c.query, ..fields[:]) do continue
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			dry_dock_write_json(&b, &d, paths)
		}
		strings.write_string(&b, `],"recipes":[`)
		n = 0
		for &r in f.recipes {
			fields := make([dynamic]string, context.temp_allocator)
			append(&fields, r.id, r.name, r.description)
			for x in r.resources do append(&fields, x.alias, x.method)
			if !dry_dock_matches(c.query, ..fields[:]) do continue
			if n > 0 do strings.write_byte(&b, ',')
			n += 1
			dry_dock_recipe_write_json(&b, &r, paths)
		}
		strings.write_string(&b, "]}")
		return {ok = true, data = strings.to_string(b)}, false

	case Dry_Dock_Create:
		recipe: ^Dry_Dock_Recipe
		if c.recipe_id != "" {
			recipe, _ = dry_dock_recipe_find(&f, c.recipe_id)
			if recipe == nil do return fail("unknown recipe"), false
		}
		name := strings.trim_space(c.name)
		if name == "" && recipe != nil do name = recipe.name
		if name == "" || len(name) > DRY_DOCK_NAME_MAX do return fail(fmt.tprintf("a Dry Dock needs a name (at most %d bytes)", DRY_DOCK_NAME_MAX)), false
		if len(f.docks) >= DRY_DOCK_MAX do return fail("too many Dry Docks"), false
		raw: [dynamic]Dry_Dock_Recipe_Resource
		if len(c.resources) > 0 {
			perr: string
			raw, perr = dry_dock_resources_parse(c.resources)
			if perr != "" do return fail(perr), false
		} else if recipe != nil {
			raw = make([dynamic]Dry_Dock_Recipe_Resource, context.temp_allocator)
			append(&raw, ..recipe.resources[:])
		}
		if len(raw) == 0 do return fail("a Dry Dock needs at least one resource"), false
		list, verr := dry_dock_validate(raw[:], nil, true)
		if verr != "" do return fail(verr), false
		// a live resource: the user says so first (the summary names what writes reach);
		// non-UI callers also confirm non-live docks under .Fs_Write, bound to the same resolved key.
		changed := false
		live := false
		for r in list do live ||= dry_dock_live(r.method)
		key := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&key, "name\x00%s\n", name)
		for r in list do dry_dock_key(&key, r.alias, r.method, r.source_path, r.branch)
		if recipe != nil do for ov in recipe.tool_overrides do fmt.sbprintf(&key, "tool\x00%s\n", ov)
		if live {
			gr, go_on, ch := dry_dock_gate(cmd, .Fs_Write, caller, c.confirm, dry_dock_live_summary(fmt.tprintf("Create Dry Dock “%s”?", name), list[:]), strings.to_string(key))
			if !go_on do return gr, ch
			changed = ch
		} else if (caller.kind != .UI && caller.kind != .Internal) || c.confirm != "" {
			gr, go_on, ch := dry_dock_gate(cmd, .Fs_Write, caller, c.confirm, fmt.tprintf("create Dry Dock “%s”?", name), strings.to_string(key))
			if !go_on do return gr, ch
			changed = ch
		}
		docks, derr := dry_docks_root()
		if derr != "" do return fail(derr), changed
		base := dry_dock_slug(name)
		if base == "" do base = "dock"
		id, root := base, ""
		for i := 2; ; i += 1 {
			if dry_dock_find(&f, id) == nil {
				root = strings.concatenate({docks, "/", id}, context.temp_allocator)
				if posix.mkdir(strings.clone_to_cstring(root, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR}) == .OK do break
				if posix.errno() != .EEXIST do return fail(fmt.tprintf("cannot make the dock's folder: %s", strings.to_lower(string(posix.strerror(posix.errno())), context.temp_allocator))), changed
			}
			if i > 1000 do return fail("no free name for the dock's folder"), changed
			id = fmt.tprintf("%s-%d", base, i)
		}
		made := make([dynamic]Dry_Dock_Resource, context.temp_allocator)
		for r in list {
			res, merr, touched := dry_dock_mount(root, r)
			if merr != "" {
				if touched do append(&made, res) // what its attempt left at its folder (the folder was free before it)
				dry_dock_rollback(root, made[:])
				return fail(fmt.tprintf("%q (%s): %s; nothing was kept", r.alias, r.method, merr)), changed
			}
			append(&made, res)
		}
		ws, _ := folder_ids_for(root)
		d := Dry_Dock{id = id, workspace_id = u64(ws), name = name, root_dir = root, recipe_id = recipe != nil ? recipe.id : "", created_at = now, last_opened_at = c.open ? now : 0}
		d.resources = made
		append(&f.docks, d)
		if serr := dry_docks_save(&f); serr != "" {
			dry_dock_rollback(root, made[:])
			return fail(serr), changed
		}
		dk := &f.docks[len(f.docks) - 1]
		applied, missing: [dynamic]string
		terr: string
		if recipe != nil do applied, missing, terr = dry_dock_tools(root, id, recipe.tool_overrides[:], customization_ledger_who(caller))
		project: u64
		if c.open {
			pr := run_command(Add_Project{cwd = root}, caller)
			if pr.ok do project = pr.created_id
		}
		strings.write_string(&b, `{"dock":`)
		dry_dock_write_json(&b, dk, paths)
		fmt.sbprintf(&b, `,"project_id":%d,"tools":{{"applied":%d,"missing":[`, project, len(applied))
		for m, i in missing {
			if i > 0 do strings.write_byte(&b, ',')
			json_quote(&b, m)
		}
		strings.write_string(&b, `],"error":`)
		json_quote(&b, terr)
		strings.write_string(&b, "}}")
		return {ok = true, created_id = project, data = strings.to_string(b)}, true

	case Dry_Dock_Add_Resource:
		d := dry_dock_find(&f, c.dock_id)
		if d == nil do return fail("unknown Dry Dock"), false
		one := [1]Dry_Dock_Recipe_Resource{{alias = c.alias, method = c.method, source_path = c.source_path, branch = c.branch}}
		list, verr := dry_dock_validate(one[:], d.resources[:], true)
		if verr != "" do return fail(verr), false
		changed := false
		key := strings.builder_make(context.temp_allocator)
		dry_dock_key(&key, list[0].alias, list[0].method, list[0].source_path, list[0].branch)
		if dry_dock_live(list[0].method) {
			gr, go_on, ch := dry_dock_gate(cmd, .Fs_Write, caller, c.confirm, dry_dock_live_summary(fmt.tprintf("Add %s to Dry Dock “%s”?", list[0].alias, d.name), list[:]), strings.to_string(key))
			if !go_on do return gr, ch
			changed = ch
		} else if (caller.kind != .UI && caller.kind != .Internal) || c.confirm != "" {
			gr, go_on, ch := dry_dock_gate(cmd, .Fs_Write, caller, c.confirm, fmt.tprintf("add %s to Dry Dock “%s”?", list[0].alias, d.name), strings.to_string(key))
			if !go_on do return gr, ch
			changed = ch
		}
		res, merr, touched := dry_dock_mount(d.root_dir, list[0])
		if merr != "" {
			if touched do dry_dock_unmount(d.root_dir, res, true) // what its attempt left at its folder (it was free before)
			return fail(fmt.tprintf("%q (%s): %s; nothing was kept", list[0].alias, list[0].method, merr)), changed
		}
		if d.resources == nil do d.resources = make([dynamic]Dry_Dock_Resource, context.temp_allocator)
		append(&d.resources, res)
		if serr := dry_docks_save(&f); serr != "" {
			dry_dock_unmount(d.root_dir, res, true)
			return fail(serr), changed
		}
		strings.write_string(&b, `{"dock":`)
		dry_dock_write_json(&b, d, paths)
		strings.write_byte(&b, '}')
		return {ok = true, data = strings.to_string(b)}, true

	case Dry_Dock_Remove_Resource:
		d := dry_dock_find(&f, c.dock_id)
		if d == nil do return fail("unknown Dry Dock"), false
		_, key, aerr := dry_dock_alias_norm(c.alias)
		if aerr != "" do return fail(aerr), false
		idx := -1
		for r, i in d.resources {
			_, k, _ := dry_dock_alias_norm(r.alias)
			if k == key {idx = i; break}
		}
		if idx < 0 do return fail("no such resource in this Dry Dock"), false
		r := d.resources[idx]
		changed := false
		rkey := strings.builder_make(context.temp_allocator)
		dry_dock_key(&rkey, r.alias, r.method, r.source_path, r.branch)
		if r.method != "symlink" {
			what := r.method == "worktree" ? fmt.tprintf("Remove the worktree %s from Dry Dock “%s”? Its folder goes; the repository and its branches stay.", r.alias, d.name) : fmt.tprintf("Delete the dock's own %s %s from Dry Dock “%s”? Its files go (the source %s is not touched).", r.method, r.alias, d.name, r.source_path)
			gr, go_on, ch := dry_dock_gate(cmd, .Delete, caller, c.confirm, what, strings.to_string(rkey))
			if !go_on do return gr, ch
			changed = ch
		} else if (caller.kind != .UI && caller.kind != .Internal) || c.confirm != "" {
			gr, go_on, ch := dry_dock_gate(cmd, .Delete, caller, c.confirm, fmt.tprintf("remove symlink %s from Dry Dock “%s”?", r.alias, d.name), strings.to_string(rkey))
			if !go_on do return gr, ch
			changed = ch
		}
		if e := dry_dock_unmount(d.root_dir, r, false); e != "" do return fail(e), changed
		ordered_remove(&d.resources, idx)
		if serr := dry_docks_save(&f); serr != "" do return fail(serr), true
		strings.write_string(&b, `{"removed":`)
		json_quote(&b, r.alias)
		strings.write_string(&b, `,"dock":`)
		dry_dock_write_json(&b, d, paths)
		strings.write_byte(&b, '}')
		return {ok = true, data = strings.to_string(b)}, true

	case Dry_Dock_Recipe_Save:
		name := strings.trim_space(c.name)
		if name == "" || len(name) > DRY_DOCK_NAME_MAX do return fail(fmt.tprintf("a recipe needs a name (at most %d bytes)", DRY_DOCK_NAME_MAX)), false
		desc := strings.trim_space(c.description)
		if len(desc) > DRY_DOCK_TEXT_MAX do return fail(fmt.tprintf("the description is over %d bytes", DRY_DOCK_TEXT_MAX)), false
		raw, perr := dry_dock_resources_parse(c.resources)
		if perr != "" do return fail(perr), false
		if len(raw) == 0 do return fail("a recipe needs at least one resource"), false
		list, verr := dry_dock_validate(raw[:], nil, false)
		if verr != "" do return fail(verr), false
		tools, oerr := dry_dock_overrides_check(c.tool_overrides)
		if oerr != "" do return fail(oerr), false
		r: ^Dry_Dock_Recipe
		if c.id != "" {
			r, _ = dry_dock_recipe_find(&f, c.id)
			if r == nil do return fail("unknown recipe"), false
		} else {
			if len(f.recipes) >= DRY_DOCK_RECIPE_MAX do return fail("too many recipes"), false
			base := dry_dock_slug(name)
			if base == "" do base = "recipe"
			id := base
			for i := 2; ; i += 1 {
				if x, _ := dry_dock_recipe_find(&f, id); x == nil do break
				id = fmt.tprintf("%s-%d", base, i)
			}
			if f.recipes == nil do f.recipes = make([dynamic]Dry_Dock_Recipe, context.temp_allocator)
			append(&f.recipes, Dry_Dock_Recipe{id = id})
			r = &f.recipes[len(f.recipes) - 1]
		}
		r.name, r.description, r.resources, r.tool_overrides = name, desc, list, tools
		if serr := dry_docks_save(&f); serr != "" do return fail(serr), false
		strings.write_string(&b, `{"recipe":`)
		dry_dock_recipe_write_json(&b, r, paths)
		strings.write_byte(&b, '}')
		return {ok = true, data = strings.to_string(b)}, true

	case Dry_Dock_Recipe_Delete:
		_, i := dry_dock_recipe_find(&f, c.id)
		if i < 0 do return fail("unknown recipe"), false
		ordered_remove(&f.recipes, i)
		if serr := dry_docks_save(&f); serr != "" do return fail(serr), false
		strings.write_string(&b, `{"id":`)
		json_quote(&b, c.id)
		strings.write_byte(&b, '}')
		return {ok = true, data = strings.to_string(b)}, true
	}
	return fail("not a Dry Dock command"), false
}
