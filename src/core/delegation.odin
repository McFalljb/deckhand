package core

// D16 delegated agent access (W08A; docs/programmable-ide/W01-ARCHITECTURE.md §2, Release-Plan §04).
//
// One decision point for what an agent may change without asking: a Grant names the user, a
// stable agent identity (a harness and a named profile, never a pid), this machine, the actions
// and the target ids it covers, how long it lasts, where it came from and its state. It is kept
// in <data_dir>/grants.json (0600, written through an O_EXCL|O_NOFOLLOW temp file, fsync'd and
// renamed: json_store.odin), so a revocation survives a relaunch.
//
// Rules this file holds (each has a refusal test in delegation_test.odin):
// - Only the user grants: the local UI, Deckhand itself, or a paired browser whose pairing is
//   fresh (GRANT_WEB_FRESH_SECS) may create or widen (resume) a grant. Agents, scripts, mods and
//   another machine's core never do (caller_may refuses a hub; delegation_route refuses the rest):
//   a customization never authorizes itself.
// - Provenance: only an explicit Deckhand action (Ui_Action) or a verified harness user request
//   carries scope. A bare tool call, a pasted document, a repo file, terminal text, generated Lua
//   or an agent's own assertion never creates or widens a grant; a request that came from one of
//   the injected sources is denied even where a grant exists.
// - delegation_check is re-run at commit (delegation_commit_check) against the target's revision
//   on disk: a pause, revocation or narrowing between the check and the write declines it.
// - Every write under a grant joins one history group per (grant, target, launch) until the user
//   or someone else edits the target, the launch ends or it idles: 20 saves are one Undo. Undo
//   restores the group's base only while the target is still what the agent last wrote; after a
//   later edit it returns a comparison and writes nothing. A group's base files are kept outside
//   grants.json, in <data_dir>/grant-bases/<group>/ (0700, files 0600, never through a symlink),
//   and grants.json is never saved larger than it is loaded (GRANTS_FILE_MAX). An undo is
//   recorded before its files are written, and nothing is written when that record fails.
// - An agent is one account: a tab of a named account is its folder's name and a digest of its
//   whole path (delegation_account_profile); the shared "default" profile (every tab on the
//   default account) is covered only by a grant naming the tab's project.
// - An explicit Strict Safety Dial, now or as migrated, makes agents only propose in its area; a
//   Strict set now holds over every grant.
// - The undo-rate breaker suspends only the grant whose groups were undone (Suspended_Breaker),
//   never every agent's or every mod's work; ledger changes made under a grant ("grant:<id>")
//   are left out of the global mod and learning breakers (ledger.odin).
// - Migration from the Safety Dial is conservative: an explicit Strict becomes a standing
//   "agents only propose here" preference, Balanced becomes nothing, and Free is never read as a
//   grant for any operation.
// - Hard invariants stay outside any grant: credential paths are never a target, a remote caller
//   never uses one, and a mod's executable payload or capabilities never change inside one
//   (mod_host.odin asks instead).

import "base:runtime"
import "core:crypto"
import "core:crypto/hash"
import "core:encoding/hex"
import "core:fmt"
import "core:mem/virtual"
import "core:path/filepath"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"

GRANTS_FILE :: "grants.json"
GRANT_BASES_DIR :: "grant-bases" // <data_dir>/grant-bases/<group id>/<file>: each group's base copies
AGENT_PROFILE_SHARED :: "default" // every tab on a harness's default account: per project only
GRANTS_VERSION :: 1
GRANTS_FILE_MAX :: 16 * 1024 * 1024
GRANTS_MAX :: 256 // records kept, revoked ones dropped oldest first
GRANT_GROUPS_MAX :: 64 // history groups kept (with their base copies), oldest finished first
GRANT_TARGETS_MAX :: 32
GRANT_TEXT_MAX :: 128
GRANT_GROUP_IDLE_SECS :: 30 * 60 // a save after this long starts a new history group
GRANT_WEB_FRESH_SECS :: 10 * 60 // a paired browser creates or widens a grant only this soon after pairing
GRANT_BREAKER_MIN_GROUPS :: 10
GRANT_BREAKER_UNDO_RATIO :: 0.50

Grant_Action :: enum u8 {
	Ui_Layout,
	Theme,
	Keybinding,
	Mod_Source,
	Mod_Reload,
	Skill,
	Subagent,
	Prompt,
	Instruction,
	Tool_Setting,
}
Grant_Actions :: bit_set[Grant_Action; u16]

GRANT_ACTION_NAMES := [Grant_Action]string {
	.Ui_Layout    = "ui_layout",
	.Theme        = "theme",
	.Keybinding   = "keybinding",
	.Mod_Source   = "mod_source",
	.Mod_Reload   = "mod_reload",
	.Skill        = "skill",
	.Subagent     = "subagent",
	.Prompt       = "prompt",
	.Instruction  = "instruction",
	.Tool_Setting = "tool_setting",
}

Grant_Target_Kind :: enum u8 {
	Mod, // a mod id (mod_id_ok)
	Project, // a project's stable id (Project.id, never its path)
	Component, // a UI component id
	Theme,
	Keymap,
	Skill,
	Subagent,
	Instruction,
	Tool,
	File, // an absolute path; never a credential path
}

GRANT_TARGET_KIND_NAMES := [Grant_Target_Kind]string {
	.Mod         = "mod",
	.Project     = "project",
	.Component   = "component",
	.Theme       = "theme",
	.Keymap      = "keymap",
	.Skill       = "skill",
	.Subagent    = "subagent",
	.Instruction = "instruction",
	.Tool        = "tool",
	.File        = "file",
}

Grant_Target :: struct {
	kind: Grant_Target_Kind,
	id:   string,
}

Grant_Duration :: enum u8 {
	Once, // consumed by its first committed write
	Session, // ends with this launch of the core
	Until_Revoked,
}

GRANT_DURATION_NAMES := [Grant_Duration]string {
	.Once          = "once",
	.Session       = "session",
	.Until_Revoked = "until_revoked",
}

// Where a request came from. Only the first two carry the user's scope.
Grant_Source :: enum u8 {
	Ui_Action, // an explicit Deckhand action ("Edit with this agent", Settings › Agent access)
	Harness_User_Request, // a harness's verified user-originated request, relayed by the trusted route
	Tool_Call, // an agent's bare tool call: uses a grant, never makes one
	Pasted_Document,
	Repo_File,
	Terminal_Text,
	Generated_Lua,
	Agent_Assertion,
}

GRANT_SOURCE_NAMES := [Grant_Source]string {
	.Ui_Action            = "ui_action",
	.Harness_User_Request = "harness_user_request",
	.Tool_Call            = "tool_call",
	.Pasted_Document      = "pasted_document",
	.Repo_File            = "repo_file",
	.Terminal_Text        = "terminal_text",
	.Generated_Lua        = "generated_lua",
	.Agent_Assertion      = "agent_assertion",
}

Grant_State :: enum u8 {
	Active,
	Paused,
	Revoked,
	Suspended_Breaker,
}

GRANT_STATE_NAMES := [Grant_State]string {
	.Active            = "active",
	.Paused            = "paused",
	.Revoked           = "revoked",
	.Suspended_Breaker = "suspended_breaker",
}

// A stable agent identity: the harness and the user-selected profile (an account or a named
// subagent profile; "atlas" for Home). Never a pid, never every agent of that harness.
Agent_Ref :: struct {
	harness: string,
	profile: string,
}

Grant :: struct {
	id:            u64,
	user:          string,
	agent:         Agent_Ref,
	machine:       string,
	actions:       Grant_Actions,
	targets:       [dynamic]Grant_Target,
	duration:      Grant_Duration,
	created_from:  Grant_Source,
	created_ts:    i64,
	last_used_ts:  i64,
	state:         Grant_State,
	ended:         string, // why it is not active ("" while active)
	boot:          string, // the core launch that made it (a Session grant ends with it)
	groups:        int, // history groups opened under it (the breaker's denominator)
	undone_groups: int,
}

Grant_Group_State :: enum u8 {
	Open,
	Closed,
	Undone,
}

GRANT_GROUP_STATE_NAMES := [Grant_Group_State]string {
	.Open   = "open",
	.Closed = "closed",
	.Undone = "undone",
}

// A file's content before the group's first write (its base, restored by Undo). Kept in
// grant-bases/<group>/<name>; a group records only the names.
Grant_Group_File :: struct {
	name: string,
	base: string,
}

// One undoable history entry: every write under one grant to one target in one run of edits.
Grant_Group :: struct {
	id:        u64,
	grant_id:  u64,
	target:    Grant_Target,
	boot:      string,
	opened_ts: i64,
	last_ts:   i64,
	commits:   int,
	state:     Grant_Group_State,
	base_hash: string, // the target's revision before the first write
	last_hash: string, // and after the last one: Undo restores only while the target still is this
	files:     [dynamic]string, // its base files' names (grant-bases/<id>/<name>)
}

Delegation_File :: struct {
	v:            int,
	next_id:      u64,
	next_group:   u64,
	migrated:     bool, // the Safety Dial was read once (delegation_migrate)
	propose_only: bit_set[Safety_Area; u8], // standing "agents only propose here" (an explicit Strict)
	grants:       [dynamic]Grant,
	groups:       [dynamic]Grant_Group,
}

Delegation_Store :: struct {
	mu:         sync.Mutex,
	dir:        string, // heap: tests' data dir ("" = the core's)
	boot:       string, // heap: this launch's id
	loaded:     bool,
	sig:        Grants_Sig, // grants.json as last loaded or saved here: another one is read again
	unreadable: string, // heap: grants.json is there but unusable: nothing allowed, nothing written
	arena:      virtual.Arena,
	arena_init: bool,
	data:       Delegation_File, // every string and array in arena
}

// The core's store.
delegation: Delegation_Store

// grants.json's identity by lstat ({} when absent): a change made outside this process (the core's
// save seen by a window, the user's fix or edit seen by both) moves it.
Grants_Sig :: struct {
	dev, ino:          u64,
	size:              i64,
	mtime_s, mtime_ns: i64,
	exists:            bool,
}

Grant_Allow :: struct {
	grant_id: u64,
}
Grant_Propose :: struct {
	why: string,
}
Grant_Ask_Material :: struct {
	why: string,
}
Grant_Deny :: struct {
	why: string,
}
Grant_Decision :: union {
	Grant_Allow,
	Grant_Propose,
	Grant_Ask_Material,
	Grant_Deny,
}

// Who asks to act, as the delegation service sees it.
Grant_Caller :: struct {
	agent:   Agent_Ref,
	project: u64, // the caller's project (stable id; 0 = none)
	source:  Grant_Source,
	remote:  bool, // another machine's core or a browser: never an agent of this Mac
}

// What delegation_begin allowed, re-checked at commit.
Grant_Ticket :: struct {
	grant_id: u64,
	caller:   Grant_Caller,
	action:   Grant_Action,
	target:   Grant_Target,
	file_rev: string,
}

// ---- commands (trusted route only: the user here, Deckhand, a freshly paired browser) ----

Grant_Create :: struct {
	harness:      string,
	profile:      string,
	actions:      []string,
	targets:      []string, // "kind:id" (mod:compact-sidebar, project:42)
	duration:     Grant_Duration,
	created_from: Grant_Source,
}

Grant_List :: struct {
	all: bool `cmd:"omit"`, // revoked grants and finished groups too
}

Grant_Pause :: struct {
	id: u64,
}

Grant_Resume :: struct {
	id: u64,
}

Grant_Revoke :: struct {
	id: u64,
}

Grant_Narrow :: struct {
	id:      u64,
	actions: []string `cmd:"omit"`, // the actions to keep (a subset; empty: all kept)
	targets: []string `cmd:"omit"`, // the targets to keep (a subset; empty: all kept)
}

Grant_Undo_Group :: struct {
	group: u64,
}

// ---- store lifecycle ----

@(private = "file")
delegation_alloc :: proc(s: ^Delegation_Store) -> runtime.Allocator {
	if !s.arena_init {
		_ = virtual.arena_init_growing(&s.arena)
		s.arena_init = true
	}
	return virtual.arena_allocator(&s.arena)
}

@(private = "file")
delegation_new_boot :: proc() -> string {
	rnd: [8]u8
	crypto.rand_bytes(rnd[:])
	return strings.clone(string(hex.encode(rnd[:], context.temp_allocator)), runtime.heap_allocator())
}

// Forgets the store (the next use loads it again) and starts a new launch id: what a relaunch
// does. dir: the data dir to use (tests). s: nil = the core's.
delegation_reset :: proc(dir := "", s: ^Delegation_Store = nil) {
	s := s
	if s == nil do s = &delegation
	heap := runtime.heap_allocator()
	sync.lock(&s.mu)
	defer sync.unlock(&s.mu)
	if s.arena_init do virtual.arena_destroy(&s.arena)
	s.arena_init = false
	s.data = {}
	s.loaded = false
	s.sig = {}
	delete(s.unreadable, heap)
	s.unreadable = ""
	delete(s.dir, heap)
	s.dir = dir != "" ? strings.clone(dir, heap) : ""
	delete(s.boot, heap)
	s.boot = delegation_new_boot()
}

@(private = "file")
delegation_dir :: proc(s: ^Delegation_Store) -> string {
	d := s.dir
	if d == "" do d = home_root
	if d == "" do d = data_dir(context.temp_allocator)
	return strings.trim_right(d, "/")
}

delegation_path :: proc(s: ^Delegation_Store, allocator := context.temp_allocator) -> string {
	d := delegation_dir(s)
	if d == "" do return ""
	return fmt.aprintf("%s/%s", d, GRANTS_FILE, allocator = allocator)
}

// ---- group bases: <data_dir>/grant-bases/<group>/<name> ----

GRANT_BASE_WORKER :: "worker-main.js" // a mod's worker/main.js: a base folder is flat

@(private = "file")
grant_base_name_ok :: proc(name: string) -> bool {
	return name == MOD_MANIFEST_FILE || name == MOD_ENTRY_FILE || name == GRANT_BASE_WORKER
}

// The bases folder (made 0700, never a symlink); "" with why when it cannot be used.
@(private = "file")
delegation_bases_root :: proc(s: ^Delegation_Store, create: bool) -> (root, err: string) {
	d := delegation_dir(s)
	if d == "" do return "", "no data directory"
	root = fmt.tprintf("%s/%s", d, GRANT_BASES_DIR)
	if memory_is_symlink_path(root) do return "", "refused a symlink for the grant bases folder"
	if create && !private_dir(root) do return "", "cannot create the grant bases folder"
	if memory_is_symlink_path(root) do return "", "refused a symlink for the grant bases folder"
	return root, ""
}

// Writes a new group's base files (0600, each through an O_EXCL|O_NOFOLLOW temp file) into a
// fresh 0700 folder of its own.
@(private = "file")
delegation_bases_write :: proc(s: ^Delegation_Store, group: u64, files: []Grant_Group_File) -> string {
	root, err := delegation_bases_root(s, create = true)
	if err != "" do return err
	dir := fmt.tprintf("%s/%d", root, group)
	if why := adoption_remove_recursive_nofollow(dir); why != "" do return fmt.tprintf("grant bases: %s", why) // a store reset left it
	if posix.mkdir(strings.clone_to_cstring(dir, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR}) != .OK do return "cannot create a grant base folder"
	for f in files {
		if !grant_base_name_ok(f.name) do return "invalid grant base file"
		if why := json_store_write(fmt.tprintf("%s/%s", dir, f.name), f.base); why != "" do return why
	}
	return ""
}

// Reads a group's base files back (temp), never through a symlink.
@(private = "file")
delegation_bases_read :: proc(s: ^Delegation_Store, grp: Grant_Group) -> (files: [dynamic]Grant_Group_File, err: string) {
	root, rerr := delegation_bases_root(s, create = false)
	if rerr != "" do return nil, rerr
	dir := fmt.tprintf("%s/%d", root, grp.id)
	if memory_is_symlink_path(dir) do return nil, "refused a symlink for a grant base folder"
	files = make([dynamic]Grant_Group_File, 0, len(grp.files), context.temp_allocator)
	for name in grp.files {
		if !grant_base_name_ok(name) do return nil, "invalid grant base file"
		text, exists, why := memory_read_text_nofollow(fmt.tprintf("%s/%s", dir, name))
		if why != "" do return nil, fmt.tprintf("grant base: %s", why)
		if !exists do return nil, "this history group's saved base is gone: it cannot be undone"
		append(&files, Grant_Group_File{name = name, base = text})
	}
	return files, ""
}

@(private = "file")
delegation_bases_remove :: proc(s: ^Delegation_Store, group: u64) {
	root, err := delegation_bases_root(s, create = false)
	if err == "" do _ = adoption_remove_recursive_nofollow(fmt.tprintf("%s/%d", root, group))
}

@(private = "file")
delegation_sig :: proc(path: string) -> Grants_Sig {
	if path == "" do return {}
	kind, _, st := path_lstat(path)
	if kind == .Missing do return {}
	return {st.dev, st.inode, st.size, st.mtime / 1e9, st.mtime % 1e9, true}
}

// Loads grants.json, and again whenever it is not the file last loaded or saved here (one lstat
// while it is): missing = migrate the Safety Dial; Session grants of another launch end; open
// groups of another launch close. So the core and a window agree after an edit outside Deckhand,
// and an unreadable file fixed or removed gives access back without a restart. The core is its
// only writer: a window attached to a background core (replica_process) only reads it, as the
// core last saved it (no migration, no launch ending, no save; its own launch id is not the core's).
@(private = "file")
delegation_load_locked :: proc(s: ^Delegation_Store) {
	path := delegation_path(s)
	sig := delegation_sig(path)
	if s.loaded && sig == s.sig do return
	if s.boot == "" do s.boot = delegation_new_boot()
	s.loaded = true
	s.sig = sig // before the read: a change during it is read again next time
	// the control plane's gather (fsnap.odin) reads from the snapshot and never writes: nothing it
	// read is kept (a miss is not "missing"); the next command's load migrates, ends the other
	// launch's grants and saves
	defer if fsnap_reading do s.loaded = false
	if s.arena_init do virtual.arena_destroy(&s.arena)
	s.arena_init = false
	delete(s.unreadable, runtime.heap_allocator())
	s.unreadable = ""
	a := delegation_alloc(s)
	s.data = {v = GRANTS_VERSION, next_id = 1, next_group = 1}
	if path == "" {
		s.unreadable = strings.clone("no data directory", runtime.heap_allocator())
		return
	}
	rerr: Json_Read_Error
	got := json_store_load(path, &s.data, GRANTS_FILE_MAX, nofollow = true, allocator = a, read_error = &rerr, sweep = !replica_process)
	switch got {
	case .Missing:
		s.data = {v = GRANTS_VERSION, next_id = 1, next_group = 1}
	case .Unreadable:
		s.data = {v = GRANTS_VERSION, next_id = 1, next_group = 1}
		s.unreadable = strings.clone("grants.json is unreadable: agent access is off until it is fixed or removed", runtime.heap_allocator())
		return
	case .Ok:
		if s.data.v != GRANTS_VERSION || delegation_data_check(&s.data) != "" {
			s.data = {v = GRANTS_VERSION, next_id = 1, next_group = 1}
			s.unreadable = strings.clone("grants.json failed its check: agent access is off until it is fixed or removed", runtime.heap_allocator())
			return
		}
	}
	if replica_process || fsnap_reading do return
	changed := false
	if !s.data.migrated {
		delegation_migrate(&s.data)
		changed = true
	}
	for &g in s.data.grants {
		if g.duration == .Session && g.boot != s.boot && g.state != .Revoked {
			g.state = .Revoked
			g.ended = "session ended"
			changed = true
		}
	}
	for &grp in s.data.groups {
		if grp.state == .Open && grp.boot != s.boot {
			grp.state = .Closed
			changed = true
		}
	}
	if changed do _ = delegation_save_locked(s)
}

// The legacy Safety Dial, read once (W01 §2.1): an explicit Strict stays as "agents only propose
// in this area"; Balanced (the default) and Free make no grant: Free is never permission for a
// new operation.
@(private = "file")
delegation_migrate :: proc(d: ^Delegation_File) {
	for area in Safety_Area {
		if safety_dial_of(area) == .Strict do d.propose_only += {area}
	}
	d.migrated = true
}

@(private = "file")
delegation_save_locked :: proc(s: ^Delegation_Store) -> string {
	if s.unreadable != "" do return s.unreadable
	if err := delegation_data_check(&s.data); err != "" do return fmt.tprintf("grants: %s", err)
	text := json_store_encode(s.data)
	if text == "" do return "grants: could not encode them"
	// never a file the next launch refuses to load (and so loses every grant and history group)
	if len(text) > GRANTS_FILE_MAX do return "grants: too large to save: revoke some access first"
	return delegation_write_locked(s, text)
}

// Every write of grants.json: the core's only. Its own save is the file it loaded (its signature
// moves with the rename), so it is not read again.
@(private = "file")
delegation_write_locked :: proc(s: ^Delegation_Store, text: string) -> string {
	if replica_process {
		when TEST_HOOKS do replica_core_runs += 1 // autotest fails the scene (commands.odin)
		log_ln("Deckhand: BUG: the window process tried to write grants.json (it is the core's to write)")
		return "grants: only Deckhand's core saves them"
	}
	path := delegation_path(s)
	if err := json_store_write(path, text); err != "" do return err
	s.sig = delegation_sig(path)
	return ""
}

// The core's store, loaded.
delegation_store :: proc() -> ^Delegation_Store {
	return &delegation
}

// The core loads its store at its start (coremain/serve.odin): Session grants and open groups of
// an earlier launch end on disk before a window reads it (delegation_view_snapshot).
delegation_load :: proc() {
	s := delegation_store()
	sync.lock(&s.mu)
	defer sync.unlock(&s.mu)
	delegation_load_locked(s)
}

// Pure structural invariant over the grants and groups (no disk): "" when sound.
@(private = "package")
delegation_data_check :: proc(d: ^Delegation_File) -> string {
	if d == nil do return "nil"
	if len(d.grants) > GRANTS_MAX do return "too many grants"
	if len(d.groups) > GRANT_GROUPS_MAX do return "too many groups"
	seen := make(map[u64]bool, len(d.grants), context.temp_allocator)
	for g in d.grants {
		if g.id == 0 || g.id >= d.next_id || seen[g.id] do return "invalid or duplicate grant id"
		seen[g.id] = true
		if int(g.duration) > int(max(Grant_Duration)) || int(g.created_from) > int(max(Grant_Source)) || int(g.state) > int(max(Grant_State)) {
			return "grant enum out of range"
		}
		if g.created_from != .Ui_Action && g.created_from != .Harness_User_Request do return "grant from a source that carries no scope"
		if agent_ref_refusal(g.agent) != "" do return "grant without a stable agent identity"
		if g.actions == {} || transmute(u16)g.actions >= (1 << uint(len(Grant_Action))) do return "grant actions empty or unknown"
		if len(g.targets) == 0 || len(g.targets) > GRANT_TARGETS_MAX do return "grant targets empty or too many"
		for tg in g.targets do if grant_target_refusal(tg) != "" do return "invalid grant target"
		if (g.state == .Active) != (g.ended == "") && g.state != .Paused do return "grant ended mismatch"
		if g.groups < 0 || g.undone_groups < 0 || g.undone_groups > g.groups do return "grant group counts"
		if g.duration == .Once && g.groups > 0 && g.state == .Active do return "a used once grant still active"
		if len(g.user) > GRANT_TEXT_MAX || len(g.machine) > GRANT_TEXT_MAX || len(g.ended) > GRANT_TEXT_MAX do return "grant text too long"
	}
	gseen := make(map[u64]bool, len(d.groups), context.temp_allocator)
	open := make(map[string]bool, len(d.groups), context.temp_allocator)
	for grp in d.groups {
		if grp.id == 0 || grp.id >= d.next_group || gseen[grp.id] do return "invalid or duplicate group id"
		gseen[grp.id] = true
		if int(grp.state) > int(max(Grant_Group_State)) do return "group state out of range"
		if grp.commits < 1 do return "group without a commit"
		if grant_target_refusal(grp.target) != "" do return "invalid group target"
		if len(grp.base_hash) != 64 || len(grp.last_hash) != 64 do return "group revision hashes"
		if len(grp.files) > 2 do return "group base files"
		for name in grp.files do if !grant_base_name_ok(name) do return "group base files"
		if grp.state == .Open {
			if !seen[grp.grant_id] do return "open group of an unknown grant"
			key := fmt.tprintf("%d/%d/%s", grp.grant_id, int(grp.target.kind), grp.target.id)
			if open[key] do return "two open groups for one grant and target"
			open[key] = true
		}
	}
	return ""
}

// ---- identity, targets, provenance ----

@(private = "file")
grant_text_ok :: proc(s: string, max_len := GRANT_TEXT_MAX) -> bool {
	if s == "" || len(s) > max_len do return false
	for i in 0 ..< len(s) {
		c := s[i]
		if c < 0x21 || c == 0x7f || c == '"' || c == '\\' do return false
	}
	return true
}

// Why ref is no stable agent identity ("" = it is one). A profile of digits only looks like a
// pid: the user is asked which named profile to remember instead.
agent_ref_refusal :: proc(ref: Agent_Ref) -> string {
	if !grant_text_ok(ref.harness, 32) || !grant_text_ok(ref.profile) do return "no stable agent identity: name the harness and profile to remember"
	digits := true
	for i in 0 ..< len(ref.profile) do if ref.profile[i] < '0' || ref.profile[i] > '9' do digits = false
	if digits || strings.has_prefix(ref.profile, "pid:") do return "a process id is not an agent identity: name the profile to remember"
	return ""
}

// Why tg can never be a grant's target ("" = it can).
grant_target_refusal :: proc(tg: Grant_Target) -> string {
	if int(tg.kind) > int(max(Grant_Target_Kind)) do return "unknown target kind"
	switch tg.kind {
	case .Mod:
		if !mod_id_ok(tg.id) do return "invalid mod id"
	case .Project:
		n, ok := strconv.parse_u64(tg.id)
		if !ok || n == 0 do return "a project target is its id"
	case .File:
		if !filepath.is_abs(tg.id) || len(tg.id) > LEDGER_PATH_MAX do return "a file target is an absolute path"
		clean, _ := filepath.clean(tg.id, context.temp_allocator)
		if settings_credential(clean) do return "credential path refused"
	case .Component, .Theme, .Keymap, .Skill, .Subagent, .Instruction, .Tool:
		if !grant_text_ok(tg.id) || strings.contains(tg.id, "/") do return "invalid target id"
	}
	return ""
}

grant_target_parse :: proc(s: string) -> (tg: Grant_Target, err: string) {
	colon := strings.index_byte(s, ':')
	if colon <= 0 do return {}, fmt.tprintf("target %q is not kind:id", s)
	kind := s[:colon]
	for name, k in GRANT_TARGET_KIND_NAMES {
		if name == kind {
			tg = {kind = k, id = s[colon + 1:]}
			if why := grant_target_refusal(tg); why != "" do return {}, why
			return tg, ""
		}
	}
	return {}, fmt.tprintf("unknown target kind %q", kind)
}

grant_target_name :: proc(tg: Grant_Target) -> string {
	return fmt.tprintf("%s:%s", GRANT_TARGET_KIND_NAMES[tg.kind], tg.id)
}

@(private = "file")
grant_actions_parse :: proc(names: []string) -> (out: Grant_Actions, err: string) {
	outer: for n in names {
		for name, a in GRANT_ACTION_NAMES {
			if name == n {
				out += {a}
				continue outer
			}
		}
		return {}, fmt.tprintf("unknown action %q", n)
	}
	return out, ""
}

// Which Safety Dial area an action fell under (a migrated Strict there makes agents only propose).
@(private = "file")
grant_action_area :: proc(a: Grant_Action) -> Safety_Area {
	switch a {
	case .Ui_Layout, .Theme, .Keybinding, .Mod_Source, .Mod_Reload: return .Mods
	case .Skill, .Subagent, .Tool_Setting:                          return .Atlas_Skills
	case .Prompt, .Instruction:                                     return .Atlas_Memory
	}
	return .Mods
}

// The agent a command's caller is: its tab's harness and account (or Home's "atlas"); a mod is
// generated Lua and a hub or browser is remote. A caller with no tab has no stable identity.
delegation_caller_of :: proc(caller: Caller) -> (gc: Grant_Caller) {
	gc.source = .Tool_Call
	gc.remote = caller_from_hub(caller) || caller_from_web(caller)
	switch caller.kind {
	case .Mod:
		gc.source = .Generated_Lua
		gc.agent = {harness = "mod", profile = caller.mod_id}
		return
	case .Control, .Script, .Panel:
		if caller.tab_id == 0 do return
		s, tab, _ := find_tab(caller.tab_id)
		if s == nil || tab == nil || tab.machine != 0 do return
		gc.project = s.project_id
		if s.home {
			gc.agent = {harness = "pi", profile = "atlas"}
			return
		}
		account := ""
		if ct, is := tab.kind.(Agent_Tab); is do account = ct.account
		gc.agent = {harness = enum_wire_name(tab_harness(tab^)), profile = account != "" ? delegation_account_profile(account) : AGENT_PROFILE_SHARED}
	case .None, .Internal, .UI, .App, .Tab_Host:
	}
	return
}

// The profile of a tab on a named account (an account folder): the folder's name, for people,
// and a digest of its whole path, so two folders of one name are two agents ("work-1a2b...").
delegation_account_profile :: proc(account: string) -> string {
	clean, _ := filepath.clean(account, context.temp_allocator)
	sum := hash.hash_string(.SHA256, clean, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	for c in transmute([]u8)filepath.base(clean) {
		if strings.builder_len(b) >= 48 do break
		ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-'
		strings.write_byte(&b, ok ? c : '_')
	}
	if strings.builder_len(b) == 0 do strings.write_string(&b, "account")
	fmt.sbprintf(&b, "-%s", hex.encode(sum[:8], context.temp_allocator))
	return strings.to_string(b)
}

// ---- the decision ----

@(private = "file")
grant_has_target :: proc(g: Grant, tg: Grant_Target) -> bool {
	for x in g.targets do if x.kind == tg.kind && x.id == tg.id do return true
	return false
}

// A grant naming projects holds only in them; one naming none is not bound to a workspace,
// except for the shared default profile (every tab on the default account), held per project.
@(private = "file")
grant_project_ok :: proc(g: Grant, project: u64, shared: bool) -> bool {
	named := false
	for x in g.targets {
		if x.kind != .Project do continue
		named = true
		if n, ok := strconv.parse_u64(x.id); ok && n == project && project != 0 do return true
	}
	return !named && !shared
}

@(private = "file")
grant_names_project :: proc(targets: []Grant_Target) -> bool {
	for x in targets do if x.kind == .Project do return true
	return false
}

@(private = "file")
grant_live :: proc(s: ^Delegation_Store, g: Grant) -> bool {
	if g.state != .Active do return false
	if g.duration == .Session && g.boot != s.boot do return false
	return true
}

// May caller do action to target (whose revision is file_rev) without asking? Allow names the
// grant; Propose: write nothing, show a preview; Ask_Material: one plain decision for the
// difference; Deny: never (a hard invariant). Run again at commit (delegation_commit_check).
delegation_check :: proc(s: ^Delegation_Store, caller: Grant_Caller, action: Grant_Action, target: Grant_Target, file_rev: string) -> Grant_Decision {
	sync.lock(&s.mu)
	defer sync.unlock(&s.mu)
	delegation_load_locked(s)
	return delegation_check_locked(s, caller, action, target, file_rev)
}

@(private = "file")
delegation_check_locked :: proc(s: ^Delegation_Store, caller: Grant_Caller, action: Grant_Action, target: Grant_Target, file_rev: string) -> Grant_Decision {
	if caller.remote do return Grant_Deny{"another machine or a browser never acts as this Mac's agent"}
	if why := agent_ref_refusal(caller.agent); why != "" do return Grant_Deny{why}
	switch caller.source {
	case .Ui_Action, .Harness_User_Request, .Tool_Call:
	case .Pasted_Document, .Repo_File, .Terminal_Text, .Generated_Lua, .Agent_Assertion:
		return Grant_Deny{fmt.tprintf("a request from %s is not the user's", GRANT_SOURCE_NAMES[caller.source])}
	}
	if why := grant_target_refusal(target); why != "" do return Grant_Deny{why}
	if s.unreadable != "" do return Grant_Propose{s.unreadable}
	// a Strict dial set now (after the one-time migration) holds over every grant
	if safety_dial_of(grant_action_area(action)) == .Strict do return Grant_Propose{"agents only propose changes here (your Strict setting)"}
	shared := caller.agent.profile == AGENT_PROFILE_SHARED
	other_place, held := "", ""
	for g in s.data.grants {
		if g.agent != caller.agent || action not_in g.actions do continue
		if !grant_has_target(g, target) do continue
		if !grant_project_ok(g, caller.project, shared) {
			other_place = shared ? "the default account's access is kept per project: allow this project too?" : "this would extend the agent's access to another workspace"
			continue
		}
		if grant_live(s, g) do return Grant_Allow{g.id}
		if g.state == .Paused do held = "the access for this is paused"
		if g.state == .Suspended_Breaker do held = "the access for this is suspended: too many of its changes were undone"
	}
	if other_place != "" do return Grant_Ask_Material{other_place}
	if held != "" do return Grant_Propose{held}
	if grant_action_area(action) in s.data.propose_only do return Grant_Propose{"agents only propose changes here (your Strict setting)"}
	if caller.source == .Harness_User_Request do return Grant_Ask_Material{"remember this change's scope for this agent?"}
	return Grant_Propose{"no agent access covers this: a preview, nothing written"}
}

delegation_begin :: proc(s: ^Delegation_Store, caller: Grant_Caller, action: Grant_Action, target: Grant_Target, file_rev: string) -> (Grant_Ticket, Grant_Decision) {
	d := delegation_check(s, caller, action, target, file_rev)
	t := Grant_Ticket{caller = caller, action = action, target = target, file_rev = file_rev}
	if allow, ok := d.(Grant_Allow); ok do t.grant_id = allow.grant_id
	return t, d
}

// The check again at commit: the same grant still allows it and the target is still at the
// revision checked. A pause, revocation or narrowing since declines the write.
delegation_commit_check :: proc(s: ^Delegation_Store, t: Grant_Ticket, file_rev_now: string) -> Grant_Decision {
	if t.grant_id == 0 do return Grant_Deny{"nothing was allowed"}
	if file_rev_now != t.file_rev do return Grant_Deny{"the target changed since it was checked: read it again"}
	d := delegation_check(s, t.caller, t.action, t.target, file_rev_now)
	if allow, ok := d.(Grant_Allow); ok && allow.grant_id != t.grant_id do return Grant_Deny{"the access changed since it was checked"}
	if _, ok := d.(Grant_Allow); !ok {
		#partial switch x in d {
		case Grant_Deny: return x
		case Grant_Propose: return Grant_Deny{fmt.tprintf("declined at commit: %s", x.why)}
		case Grant_Ask_Material: return Grant_Deny{fmt.tprintf("declined at commit: %s", x.why)}
		}
	}
	return d
}

decision_name :: proc(d: Grant_Decision) -> (name, why: string) {
	switch x in d {
	case Grant_Allow:        return "allow", ""
	case Grant_Propose:      return "propose", x.why
	case Grant_Ask_Material: return "ask_material", x.why
	case Grant_Deny:         return "deny", x.why
	}
	return "deny", "no decision"
}

// ---- history groups ----

// Records a committed write under t (made before the write itself, so a failed save writes
// nothing): joins the open group of that grant and target while the target is still what it
// last wrote, else opens a new one holding base (the files before this write). A Once grant is
// used up. undo_text: the file as it was, for delegation_rollback when the write then fails.
delegation_record :: proc(s: ^Delegation_Store, t: Grant_Ticket, before_hash, after_hash: string, base: []Grant_Group_File, now: i64) -> (group_id: u64, undo_text: string, err: string) {
	sync.lock(&s.mu)
	defer sync.unlock(&s.mu)
	delegation_load_locked(s)
	if s.unreadable != "" do return 0, "", s.unreadable
	g := delegation_grant_locked(s, t.grant_id)
	if g == nil || !grant_live(s, g^) do return 0, "", "the access ended before the write"
	undo_text = json_store_encode(s.data)
	a := delegation_alloc(s)
	open: ^Grant_Group
	for &grp in s.data.groups {
		if grp.state == .Open && grp.grant_id == t.grant_id && grp.target == t.target do open = &grp
	}
	if open != nil && (open.boot != s.boot || open.last_hash != before_hash || now - open.last_ts > GRANT_GROUP_IDLE_SECS) {
		open.state = .Closed
		open = nil
	}
	pruned: [dynamic]u64
	pruned.allocator = context.temp_allocator
	new_group := false
	if open != nil {
		open.commits += 1
		open.last_ts = now
		open.last_hash = strings.clone(after_hash, a)
	} else {
		delegation_prune_groups(&s.data, &pruned)
		grp := Grant_Group{
			id = s.data.next_group, grant_id = t.grant_id, target = {t.target.kind, strings.clone(t.target.id, a)},
			boot = strings.clone(s.boot, a), opened_ts = now, last_ts = now, commits = 1, state = .Open,
			base_hash = strings.clone(before_hash, a), last_hash = strings.clone(after_hash, a),
			files = make([dynamic]string, 0, len(base), a),
		}
		for f in base do append(&grp.files, strings.clone(f.name, a))
		if err = delegation_bases_write(s, grp.id, base); err != "" {
			delegation_bases_remove(s, grp.id)
			delegation_restore_locked(s, undo_text)
			return 0, "", err
		}
		new_group = true
		s.data.next_group += 1
		append(&s.data.groups, grp)
		g.groups += 1
		open = &s.data.groups[len(s.data.groups) - 1]
	}
	g.last_used_ts = now
	if g.duration == .Once {
		g.state = .Revoked
		g.ended = "used once"
		open.state = .Closed
	}
	group_id = open.id
	if err = delegation_save_locked(s); err != "" {
		if new_group do delegation_bases_remove(s, group_id)
		delegation_restore_locked(s, undo_text)
		return 0, "", err
	}
	for id in pruned do delegation_bases_remove(s, id)
	return group_id, undo_text, ""
}

// Puts back the store as undo_text had it (delegation_record's): the write it recorded failed.
// group: the group that write joined or opened (its base copies go when it is gone).
delegation_rollback :: proc(s: ^Delegation_Store, undo_text: string, group: u64) {
	sync.lock(&s.mu)
	defer sync.unlock(&s.mu)
	if undo_text == "" do return
	_ = delegation_write_locked(s, undo_text)
	delegation_restore_locked(s, undo_text)
	kept := false
	for grp in s.data.groups do if grp.id == group do kept = true
	if !kept do delegation_bases_remove(s, group)
}

@(private = "file")
delegation_restore_locked :: proc(s: ^Delegation_Store, text: string) {
	data: Delegation_File
	if json_store_decode(text, &data, delegation_alloc(s)) do s.data = data
}

// Drops finished groups, oldest first, to make room for one more; pruned: their ids (their base
// copies are removed once the store without them is saved).
@(private = "file")
delegation_prune_groups :: proc(d: ^Delegation_File, pruned: ^[dynamic]u64) {
	for len(d.groups) >= GRANT_GROUPS_MAX {
		drop := -1
		for grp, i in d.groups do if grp.state != .Open && (drop < 0 || grp.last_ts < d.groups[drop].last_ts) do drop = i
		if drop < 0 do drop = 0
		append(pruned, d.groups[drop].id)
		ordered_remove(&d.groups, drop)
	}
}

@(private = "file")
delegation_grant_locked :: proc(s: ^Delegation_Store, id: u64) -> ^Grant {
	for &g in s.data.grants do if g.id == id do return &g
	return nil
}

// Closes a grant's open groups: its next write starts a new history entry.
delegation_close_groups :: proc(s: ^Delegation_Store, grant_id: u64) {
	sync.lock(&s.mu)
	defer sync.unlock(&s.mu)
	delegation_load_locked(s)
	for &grp in s.data.groups do if grp.grant_id == grant_id && grp.state == .Open do grp.state = .Closed
	_ = delegation_save_locked(s)
}

// The undo-rate breaker for one grant: thresholds follow permission_level() (undo_breaker_thresholds):
// Strict >= 5 & > 30%, Balanced >= 10 & > 50%, Free off.
@(private = "file")
delegation_breaker_locked :: proc(g: ^Grant) -> bool {
	min_groups, max_ratio, enabled := undo_breaker_thresholds()
	if !enabled || g.state != .Active || g.groups < min_groups do return false
	if f64(g.undone_groups) / f64(g.groups) <= max_ratio do return false
	g.state = .Suspended_Breaker
	g.ended = "suspended: too many of its changes were undone"
	return true
}

// ---- the trusted route ----

// Whether caller is the user on the trusted route ("" = it is). widen: creating or resuming
// access, which a paired browser may do only soon after pairing (W01 Q2).
@(private = "file")
delegation_route :: proc(caller: Caller, widen: bool) -> string {
	if caller_from_hub(caller) do return "agent access is changed at this machine, never from another machine"
	if caller.kind == .Internal do return ""
	if caller.kind != .UI do return "only the user changes agent access: an agent never authorizes itself"
	if caller_from_web(caller) && widen && !delegation_web_fresh(caller) {
		return "pair this browser again to give agent access from it"
	}
	return ""
}

@(private = "file")
delegation_web_fresh :: proc(caller: Caller) -> bool {
	key := caller.web_device != 0 ? caller.web_device : web_device_key(window_link_web_device())
	now := time.time_to_unix(time.now())
	sync.lock(&web.mu)
	defer sync.unlock(&web.mu)
	for d in web.devices do if web_device_key(d.id) == key do return now - d.paired <= GRANT_WEB_FRESH_SECS
	return false
}

@(private = "file")
delegation_local_user :: proc() -> string {
	return fmt.tprintf("uid:%d", int(posix.getuid()))
}

@(private = "file")
delegation_local_machine :: proc() -> string {
	host: [256]u8
	if posix.gethostname(&host[0], len(host) - 1) == .OK {
		name := string(cstring(&host[0]))
		if grant_text_ok(name) do return strings.clone(name, context.temp_allocator)
	}
	return "this-mac"
}

delegation_now :: proc() -> i64 {return time.time_to_unix(time.now())}

// Makes a grant (the user's decision). Returns its id; an identical live grant is returned as is.
delegation_grant_create :: proc(s: ^Delegation_Store, caller: Caller, c: Grant_Create) -> (id: u64, err: string) {
	if why := delegation_route(caller, widen = true); why != "" do return 0, why
	if c.created_from != .Ui_Action && c.created_from != .Harness_User_Request {
		return 0, fmt.tprintf("a %s never grants access: only a Deckhand action or a verified user request does", GRANT_SOURCE_NAMES[c.created_from])
	}
	if int(c.duration) > int(max(Grant_Duration)) do return 0, "unknown duration"
	agent := Agent_Ref{c.harness, c.profile}
	if why := agent_ref_refusal(agent); why != "" do return 0, why
	if len(c.actions) == 0 do return 0, "name the actions to allow"
	actions, aerr := grant_actions_parse(c.actions)
	if aerr != "" do return 0, aerr
	if len(c.targets) == 0 do return 0, "name the targets (a grant is never for everything)"
	if len(c.targets) > GRANT_TARGETS_MAX do return 0, "too many targets"
	targets := make([dynamic]Grant_Target, 0, len(c.targets), context.temp_allocator)
	for raw in c.targets {
		tg, terr := grant_target_parse(raw)
		if terr != "" do return 0, terr
		if !grant_has_target(Grant{targets = targets}, tg) do append(&targets, tg)
	}
	if agent.profile == AGENT_PROFILE_SHARED && !grant_names_project(targets[:]) {
		return 0, "the default account is every such tab: name the project (project:<id>) this access is for"
	}

	sync.lock(&s.mu)
	defer sync.unlock(&s.mu)
	delegation_load_locked(s)
	if s.unreadable != "" do return 0, s.unreadable
	same :: proc(g: Grant, agent: Agent_Ref, actions: Grant_Actions, targets: []Grant_Target, duration: Grant_Duration) -> bool {
		if g.agent != agent || g.actions != actions || g.duration != duration || len(g.targets) != len(targets) do return false
		for tg in targets do if !grant_has_target(g, tg) do return false
		return true
	}
	for g in s.data.grants do if grant_live(s, g) && same(g, agent, actions, targets[:], c.duration) do return g.id, ""
	for len(s.data.grants) >= GRANTS_MAX {
		drop := -1
		for g, i in s.data.grants do if g.state == .Revoked && (drop < 0 || g.created_ts < s.data.grants[drop].created_ts) do drop = i
		if drop < 0 do return 0, "too many grants: revoke some first"
		ordered_remove(&s.data.grants, drop)
	}
	a := delegation_alloc(s)
	now := delegation_now()
	g := Grant{
		id = s.data.next_id, user = strings.clone(delegation_local_user(), a), machine = strings.clone(delegation_local_machine(), a),
		agent = {strings.clone(agent.harness, a), strings.clone(agent.profile, a)}, actions = actions,
		targets = make([dynamic]Grant_Target, 0, len(targets), a), duration = c.duration, created_from = c.created_from,
		created_ts = now, state = .Active, boot = strings.clone(s.boot, a),
	}
	for tg in targets do append(&g.targets, Grant_Target{tg.kind, strings.clone(tg.id, a)})
	s.data.next_id += 1
	append(&s.data.grants, g)
	if err = delegation_save_locked(s); err != "" {
		pop(&s.data.grants)
		s.data.next_id -= 1
		return 0, err
	}
	return g.id, ""
}

Grant_Change :: enum u8 {Pause, Resume, Revoke}

// Pause, resume or revoke a grant. A revoked grant stays revoked (a new grant is a new decision);
// revoking closes its history groups (undo stays separate: grant_undo_group).
delegation_grant_set :: proc(s: ^Delegation_Store, caller: Caller, id: u64, change: Grant_Change) -> (changed: bool, err: string) {
	if why := delegation_route(caller, widen = change == .Resume); why != "" do return false, why
	sync.lock(&s.mu)
	defer sync.unlock(&s.mu)
	delegation_load_locked(s)
	if s.unreadable != "" do return false, s.unreadable
	g := delegation_grant_locked(s, id)
	if g == nil do return false, "no such grant"
	before := g^
	switch change {
	case .Pause:
		if g.state == .Paused do return false, ""
		if g.state != .Active do return false, "only active access can be paused"
		g.state = .Paused
		g.ended = ""
	case .Resume:
		if g.state == .Active do return false, ""
		if g.state == .Revoked do return false, "revoked access stays revoked: give it again instead"
		if g.duration == .Session && g.boot != s.boot do return false, "that access ended with its session"
		g.state = .Active
		g.ended = ""
		if before.state == .Suspended_Breaker do g.groups, g.undone_groups = 0, 0
	case .Revoke:
		if g.state == .Revoked do return false, ""
		g.state = .Revoked
		g.ended = "revoked by the user"
		for &grp in s.data.groups do if grp.grant_id == id && grp.state == .Open do grp.state = .Closed
	}
	if err = delegation_save_locked(s); err != "" {
		g^ = before
		return false, err
	}
	return true, ""
}

// Narrows a grant to a subset of its actions and targets (never wider).
delegation_grant_narrow :: proc(s: ^Delegation_Store, caller: Caller, c: Grant_Narrow) -> (changed: bool, err: string) {
	if why := delegation_route(caller, widen = false); why != "" do return false, why
	actions, aerr := grant_actions_parse(c.actions)
	if aerr != "" do return false, aerr
	keep := make([dynamic]Grant_Target, 0, len(c.targets), context.temp_allocator)
	for raw in c.targets {
		tg, terr := grant_target_parse(raw)
		if terr != "" do return false, terr
		if !grant_has_target(Grant{targets = keep}, tg) do append(&keep, tg)
	}
	sync.lock(&s.mu)
	defer sync.unlock(&s.mu)
	delegation_load_locked(s)
	if s.unreadable != "" do return false, s.unreadable
	g := delegation_grant_locked(s, c.id)
	if g == nil do return false, "no such grant"
	if g.state == .Revoked do return false, "revoked access stays revoked"
	if len(c.actions) > 0 {
		if actions - g.actions != {} do return false, "narrowing never adds an action"
		if actions == {} do return false, "nothing left: revoke it instead"
	} else do actions = g.actions
	for tg in keep do if !grant_has_target(g^, tg) do return false, fmt.tprintf("narrowing never adds a target (%s)", grant_target_name(tg))
	// a project target is also where the grant holds: without one it holds in every workspace
	if len(keep) > 0 && grant_names_project(g.targets[:]) && !grant_names_project(keep[:]) {
		return false, "keep at least one of its projects: without one this access would hold in every workspace (revoke it instead)"
	}
	same_targets := true
	if len(keep) > 0 do for tg in g.targets do if !grant_has_target(Grant{targets = keep}, tg) do same_targets = false
	if actions == g.actions && same_targets do return false, ""
	before_actions, before_targets := g.actions, g.targets
	g.actions = actions
	if len(keep) > 0 {
		a := delegation_alloc(s)
		nt := make([dynamic]Grant_Target, 0, len(keep), a)
		for tg in keep do append(&nt, Grant_Target{tg.kind, strings.clone(tg.id, a)})
		g.targets = nt
	}
	if err = delegation_save_locked(s); err != "" {
		g.actions, g.targets = before_actions, before_targets
		return false, err
	}
	return true, ""
}

// ---- command handlers ----

apply_grant_create :: proc(c: Grant_Create, caller: Caller) -> (Result, bool) {
	id, err := delegation_grant_create(delegation_store(), caller, c)
	if err != "" do return fail(err), false
	return {ok = true, created_id = id, data = fmt.tprintf(`{{"id":%d}}`, id)}, false
}

apply_grant_set :: proc(id: u64, change: Grant_Change, caller: Caller) -> (Result, bool) {
	changed, err := delegation_grant_set(delegation_store(), caller, id, change)
	if err != "" do return fail(err), false
	return {ok = true, data = fmt.tprintf(`{{"id":%d,"changed":%v}}`, id, changed)}, false
}

apply_grant_narrow :: proc(c: Grant_Narrow, caller: Caller) -> (Result, bool) {
	changed, err := delegation_grant_narrow(delegation_store(), caller, c)
	if err != "" do return fail(err), false
	return {ok = true, data = fmt.tprintf(`{{"id":%d,"changed":%v}}`, c.id, changed)}, false
}

apply_grant_list :: proc(c: Grant_List, caller: Caller) -> (Result, bool) {
	if why := delegation_route(caller, widen = false); why != "" do return fail(why), false
	s := delegation_store()
	sync.lock(&s.mu)
	defer sync.unlock(&s.mu)
	delegation_load_locked(s)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"grants":[`)
	n := 0
	for g in s.data.grants {
		if !c.all && g.state == .Revoked do continue
		if n > 0 do strings.write_byte(&b, ',')
		n += 1
		state := GRANT_STATE_NAMES[g.state]
		if g.state == .Active && !grant_live(s, g) do state = "expired"
		fmt.sbprintf(&b, `{{"id":%d,"user":`, g.id)
		json_quote(&b, g.user)
		strings.write_string(&b, `,"agent":{"harness":`)
		json_quote(&b, g.agent.harness)
		strings.write_string(&b, `,"profile":`)
		json_quote(&b, g.agent.profile)
		strings.write_string(&b, `},"machine":`)
		json_quote(&b, g.machine)
		strings.write_string(&b, `,"actions":[`)
		i := 0
		for a in g.actions {
			if i > 0 do strings.write_byte(&b, ',')
			i += 1
			fmt.sbprintf(&b, `"%s"`, GRANT_ACTION_NAMES[a])
		}
		strings.write_string(&b, `],"targets":[`)
		for tg, j in g.targets {
			if j > 0 do strings.write_byte(&b, ',')
			json_quote(&b, grant_target_name(tg))
		}
		fmt.sbprintf(&b, `],"duration":"%s","created_from":"%s","created_ts":%d,"last_used_ts":%d,"state":"%s","ended":`,
			GRANT_DURATION_NAMES[g.duration], GRANT_SOURCE_NAMES[g.created_from], g.created_ts, g.last_used_ts, state)
		json_quote(&b, g.ended)
		fmt.sbprintf(&b, `,"groups":%d,"undone_groups":%d}}`, g.groups, g.undone_groups)
	}
	strings.write_string(&b, `],"groups":[`)
	n = 0
	for grp in s.data.groups {
		if !c.all && grp.state != .Open && grp.state != .Closed do continue
		if n > 0 do strings.write_byte(&b, ',')
		n += 1
		fmt.sbprintf(&b, `{{"id":%d,"grant":%d,"target":`, grp.id, grp.grant_id)
		json_quote(&b, grant_target_name(grp.target))
		fmt.sbprintf(&b, `,"opened_ts":%d,"last_ts":%d,"commits":%d,"state":"%s"}}`, grp.opened_ts, grp.last_ts, grp.commits, GRANT_GROUP_STATE_NAMES[grp.state])
	}
	strings.write_string(&b, `],"propose_only":[`)
	n = 0
	for area in s.data.propose_only {
		if n > 0 do strings.write_byte(&b, ',')
		n += 1
		fmt.sbprintf(&b, `"%s"`, SAFETY_AREA_NAMES[area])
	}
	strings.write_string(&b, "]")
	if s.unreadable != "" {
		strings.write_string(&b, `,"error":`)
		json_quote(&b, s.unreadable)
	}
	strings.write_string(&b, "}")
	return {ok = true, data = strings.to_string(b)}, false
}

// Undoes one history group: restores its target's base unless it changed after the agent's last
// write (then a comparison, nothing written). Separate from revoking: undo works on any group.
apply_grant_undo_group :: proc(c: Grant_Undo_Group, caller: Caller) -> (Result, bool) {
	if why := delegation_route(caller, widen = false); why != "" do return fail(why), false
	s := delegation_store()
	sync.lock(&s.mu)
	delegation_load_locked(s)
	if s.unreadable != "" {
		sync.unlock(&s.mu)
		return fail(s.unreadable), false
	}
	idx := -1
	for grp, i in s.data.groups do if grp.id == c.group do idx = i
	if idx < 0 {
		sync.unlock(&s.mu)
		return fail("no such history group"), false
	}
	grp := s.data.groups[idx]
	fail_locked :: proc(s: ^Delegation_Store, why: string) -> (Result, bool) {
		sync.unlock(&s.mu)
		return fail(why), false
	}
	if grp.state == .Undone do return fail_locked(s, "that history group is already undone")
	if grp.target.kind != .Mod do return fail_locked(s, "undo for this kind of target is not available yet")
	files, ferr := delegation_bases_read(s, grp)
	if ferr != "" do return fail_locked(s, ferr)
	toml, lua, js := mod_grant_base_sources(files[:])
	// the base's hash covers the mod's ui/ files, which a granted edit never writes: the ones on
	// disk while the folder is still the agent's last write; changed since (ui/ too), a comparison
	disk, _, dok, derr := mod_snapshot_read(mod_mods_dir(context.temp_allocator), grp.target.id, false, context.temp_allocator)
	if !dok do return fail_locked(s, derr)
	if disk.hash != grp.last_hash {
		sync.unlock(&s.mu)
		return delegation_undo_conflict(grp, disk.hash), false
	}
	if mod_snapshot_hash(toml, lua, ui_src = disk.ui_src, js_src = js) != grp.base_hash do return fail_locked(s, "this history group's saved base was changed: it cannot be undone")

	// Record the undo (and its breaker count) first: when that cannot be saved, nothing is written.
	grant_before: Grant
	g := delegation_grant_locked(s, grp.grant_id)
	if g != nil do grant_before = g^
	tripped := false
	s.data.groups[idx].state = .Undone
	if g != nil {
		g.undone_groups = min(g.undone_groups + 1, g.groups)
		tripped = delegation_breaker_locked(g)
	}
	// takes back only what this undo changed (another command may have changed the grant since)
	put_back :: proc(s: ^Delegation_Store, group: u64, state: Grant_Group_State, g: ^Grant, before: Grant, tripped: bool) {
		for &x in s.data.groups do if x.id == group do x.state = state
		if g == nil do return
		g.undone_groups = min(before.undone_groups, g.groups)
		if tripped && g.state == .Suspended_Breaker do g.state, g.ended = before.state, before.ended
	}
	if err := delegation_save_locked(s); err != "" {
		put_back(s, grp.id, grp.state, g, grant_before, tripped)
		return fail_locked(s, fmt.tprintf("nothing undone: %s", err))
	}
	sync.unlock(&s.mu)

	why := fmt.tprintf("undo agent change group %d (grant %d)", grp.id, grp.grant_id)
	current, conflict, err := mod_grant_restore(grp.target.id, files[:], grp.last_hash, why)
	if err != "" || conflict {
		sync.lock(&s.mu)
		put_back(s, grp.id, grp.state, g != nil ? delegation_grant_locked(s, grp.grant_id) : nil, grant_before, tripped)
		serr := delegation_save_locked(s)
		sync.unlock(&s.mu)
		if err == "" && serr != "" do err = fmt.tprintf("nothing undone, but its record could not be put back: %s", serr)
	}
	if err != "" do return fail(err), false
	if conflict do return delegation_undo_conflict(grp, current), false

	if tripped {
		notify_atlas_warning(fmt.tprintf("grant-breaker-%d", grp.grant_id), "Agent access suspended (high undo rate)",
			"More than 30% of this agent's changes under one grant were undone: only that access is suspended. Resume or revoke it in Settings › Agent access.")
	}
	return {ok = true, data = fmt.tprintf(`{{"undone":true,"conflict":false,"group":%d,"suspended":%v}}`, grp.id, tripped)}, false
}

// An undo's target changed after the agent's last write: the comparison, nothing written.
@(private = "file")
delegation_undo_conflict :: proc(grp: Grant_Group, current: string) -> Result {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"undone":false,"conflict":true,"group":%d,"target":`, grp.id)
	json_quote(&b, grant_target_name(grp.target))
	fmt.sbprintf(&b, `,"base_hash":"%s","agent_hash":"%s","current_hash":"%s","why":"changed after the agent's last write: compare before restoring"}}`,
		grp.base_hash, grp.last_hash, current)
	return {ok = true, data = strings.to_string(b)}
}

// The grants that are not revoked and the open or closed history groups, for deck.view
// (ui_control_plane.odin): temp copies, without a launch id, base copies or revision hashes.
// A window attached to a background core reads the core's file again when it changed, changing
// nothing: the states are the core's (its launch id is not this process's).
delegation_view_snapshot :: proc() -> (grants: []Ui_Cp_Grant, groups: []Grant_Group, propose_only: []string, err: string) {
	s := delegation_store()
	sync.lock(&s.mu)
	defer sync.unlock(&s.mu)
	delegation_load_locked(s)
	a := context.temp_allocator
	if s.unreadable != "" do err = strings.clone(s.unreadable, a)
	gs := make([dynamic]Ui_Cp_Grant, 0, len(s.data.grants), a)
	for g in s.data.grants {
		if g.state == .Revoked do continue
		x := g
		x.user, x.machine, x.ended, x.boot = strings.clone(g.user, a), strings.clone(g.machine, a), strings.clone(g.ended, a), ""
		x.agent = {strings.clone(g.agent.harness, a), strings.clone(g.agent.profile, a)}
		x.targets = make([dynamic]Grant_Target, 0, len(g.targets), a)
		for tg in g.targets do append(&x.targets, Grant_Target{tg.kind, strings.clone(tg.id, a)})
		st := GRANT_STATE_NAMES[g.state]
		if g.state == .Active && !replica_process && !grant_live(s, g) do st = "expired"
		append(&gs, Ui_Cp_Grant{x, st})
	}
	grs := make([dynamic]Grant_Group, 0, len(s.data.groups), a)
	for grp in s.data.groups {
		if grp.state != .Open && grp.state != .Closed do continue
		x := grp
		x.target = {grp.target.kind, strings.clone(grp.target.id, a)}
		x.boot, x.base_hash, x.last_hash, x.files = "", "", "", nil
		append(&grs, x)
	}
	po := make([dynamic]string, a)
	for area in s.data.propose_only do append(&po, SAFETY_AREA_NAMES[area])
	return gs[:], grs[:], po[:], err
}
