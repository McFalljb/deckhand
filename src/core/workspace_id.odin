package core

// Persistent identities for what a project's files live in (W07):
//
// - Workspace_Id: a repository (its common git folder, shared by every worktree of it), or a
//   standalone folder (no repository).
// - Checkout_Id: one checkout of it (a worktree's top folder; a standalone folder's own).
//
// Both are numbers from a registry in <data_dir>/workspace-ids.json, found by the folder's device
// and inode first (a moved or renamed folder keeps its id; the path is updated), then by its path.
// Doc_Key.checkout is the Checkout_Id of a file's checkout (doc_service.odin).
//
// Project_IDE_Working_Set: a project IDE's open documents for one checkout. It belongs to the
// checkout, not to a session: focusing another session changes nothing in it, and a session or
// folder anywhere inside a checkout gets that checkout's set (inheritance). A document of another
// checkout (a sibling worktree's copy of the file) is refused as a mismatch. A standalone folder's
// set that becomes a repository (git init, or it was made a project's checkout) is promoted: it
// takes the checkout's ids and keeps its documents (the same Doc_Ids, re-keyed).

import "core:encoding/json"
import "core:os"
import "core:path/filepath"
import "core:strings"
import jg "../jsonguard"

Workspace_Id :: distinct u64
Checkout_Id :: distinct u64

Workspace_Ids_Entry :: struct {
	id:        u64,
	checkout:  bool, // a Checkout_Id (else a Workspace_Id)
	path:      string,
	dev:       u64,
	ino:       u64,
	workspace: u64, // a checkout's workspace
}

@(private = "file")
Workspace_Ids_File :: struct {
	next:    u64,
	entries: [dynamic]Workspace_Ids_Entry,
}

@(private = "file")
ws_reg: struct {
	loaded: bool,
	file:   Workspace_Ids_File,
}

workspace_ids_path :: proc() -> string {
	d := data_dir(context.temp_allocator)
	return d != "" ? strings.concatenate({d, "/workspace-ids.json"}, context.temp_allocator) : ""
}

@(private = "file")
ws_reg_load :: proc() {
	if ws_reg.loaded do return
	ws_reg.loaded = true
	p := workspace_ids_path()
	if p == "" do return
	data, err := os.read_entire_file_from_path(p, context.temp_allocator)
	if err != nil do return
	f: Workspace_Ids_File
	if jg.unmarshal(data, &f, .JSON) != nil do return
	ws_reg.file = f
}

@(private = "file")
ws_reg_save :: proc() {
	p := workspace_ids_path()
	if p == "" do return
	data, err := json.marshal(ws_reg.file, {pretty = true}, context.temp_allocator)
	if err != nil do return
	if e := write_atomic(p, string(data)); e != "" do log_ln("Deckhand: could not save workspace ids:", e)
}

// Forgets the registry in memory (tests; the next use reads the file again).
workspace_ids_reset :: proc() {
	for e in ws_reg.file.entries do delete(e.path)
	delete(ws_reg.file.entries)
	ws_reg = {}
}

// The id of a folder (by its dev and inode, then its path), made when new. 0: no such folder.
@(private = "file")
ws_reg_id :: proc(path: string, checkout: bool, workspace: u64 = 0) -> u64 {
	ws_reg_load()
	kind, st := path_stat(path)
	if kind == .Missing do return 0
	for &e in ws_reg.file.entries {
		if e.checkout != checkout || e.ino == 0 || e.dev != st.dev || e.ino != st.inode do continue
		if e.path != path || (checkout && e.workspace != workspace) {
			delete(e.path)
			e.path = strings.clone(path)
			if checkout do e.workspace = workspace
			ws_reg_save()
		}
		return e.id
	}
	for &e in ws_reg.file.entries {
		if e.checkout != checkout || e.path != path do continue
		e.dev, e.ino = st.dev, st.inode // the folder was made again
		if checkout do e.workspace = workspace
		ws_reg_save()
		return e.id
	}
	ws_reg.file.next += 1
	append(&ws_reg.file.entries, Workspace_Ids_Entry{id = ws_reg.file.next, checkout = checkout, path = strings.clone(path), dev = st.dev, ino = st.inode, workspace = workspace})
	ws_reg_save()
	return ws_reg.file.next
}

// The checkout holding path: its top folder and the repository's common git folder (real paths,
// temp). git false: no repository holds it.
checkout_locate :: proc(path: string) -> (top, common: string, git: bool) {
	dir := fs_real(path)
	if dir == "" do dir = path
	if path_kind(dir) != .Dir do dir = filepath.dir(dir)
	for {
		dot := strings.concatenate({dir, "/.git"}, context.temp_allocator)
		switch path_kind(dot) {
		case .Dir:
			return dir, fs_real(dot), true
		case .File:
			data, err := os.read_entire_file_from_path(dot, context.temp_allocator)
			if err != nil do break
			line := strings.trim_space(string(data))
			if !strings.has_prefix(line, "gitdir:") do break
			gd := strings.trim_space(line[len("gitdir:"):])
			if !filepath.is_abs(gd) do gd = strings.concatenate({dir, "/", gd}, context.temp_allocator)
			gd = fs_real(gd)
			if gd == "" do break
			common = gd
			if cd, cerr := os.read_entire_file_from_path(strings.concatenate({gd, "/commondir"}, context.temp_allocator), context.temp_allocator); cerr == nil {
				c := strings.trim_space(string(cd))
				if !filepath.is_abs(c) do c = strings.concatenate({gd, "/", c}, context.temp_allocator)
				if r := fs_real(c); r != "" do common = r
			}
			return dir, common, true
		case .Missing, .Other:
		}
		parent := filepath.dir(dir)
		if parent == dir || dir == "/" || dir == "" do return "", "", false
		dir = parent
	}
}

// The workspace and checkout of a path inside a repository (0, 0 outside any).
workspace_ids_for :: proc(path: string) -> (Workspace_Id, Checkout_Id) {
	top, common, git := checkout_locate(path)
	if !git do return 0, 0
	ws := ws_reg_id(common, false)
	return Workspace_Id(ws), Checkout_Id(ws_reg_id(top, true, ws))
}

// A standalone folder's own ids.
folder_ids_for :: proc(folder: string) -> (Workspace_Id, Checkout_Id) {
	f := fs_real(folder)
	if f == "" do f = folder
	ws := ws_reg_id(f, false)
	return Workspace_Id(ws), Checkout_Id(ws_reg_id(f, true, ws))
}

// ---- working sets ----

Project_IDE_Working_Set :: struct {
	workspace:  Workspace_Id,
	checkout:   Checkout_Id,
	root:       string, // the checkout's top folder, or the standalone folder (owned)
	standalone: bool, // no repository: the folder is its own workspace and checkout
	docs:       [dynamic]Doc_Id, // open documents, in the order they were added
	active:     Doc_Id,
}

@(private = "file")
working_sets: [dynamic]^Project_IDE_Working_Set

// The working set for a folder (a project's, a session's, any folder inside a checkout): its
// checkout's, made when there is none. Never depends on which session is current.
working_set_for :: proc(folder: string) -> ^Project_IDE_Working_Set {
	top, _, git := checkout_locate(folder)
	root := top
	ws: Workspace_Id
	co: Checkout_Id
	if git {
		ws, co = workspace_ids_for(top)
	} else {
		root = fs_real(folder)
		if root == "" do root = folder
		ws, co = folder_ids_for(root)
	}
	if co == 0 do return nil
	for s in working_sets do if s.checkout == co do return s
	s := new(Project_IDE_Working_Set)
	s^ = {workspace = ws, checkout = co, root = strings.clone(root), standalone = !git}
	append(&working_sets, s)
	return s
}

// Whether a document belongs in the set: the same checkout (a standalone set: a file inside its
// folder, in no repository).
working_set_doc_matches :: proc(s: ^Project_IDE_Working_Set, d: ^Doc) -> bool {
	if s.standalone do return d.key.checkout == 0 && within(d.key.path, s.root)
	return d.key.checkout == u64(s.checkout)
}

// Adds an open document to the set ("" = added or there already); a document of another checkout
// is refused (its row would edit a different copy of the file than the set's checkout).
working_set_add_doc :: proc(s: ^Project_IDE_Working_Set, id: Doc_Id) -> string {
	d := doc_find(id)
	if d == nil do return "no such document"
	if !working_set_doc_matches(s, d) {
		if s.standalone do return "checkout mismatch: the file is not in this folder"
		ws, _ := workspace_ids_for(d.key.path)
		if ws == s.workspace do return "checkout mismatch: the file is in another checkout of this repository"
		return "checkout mismatch: the file is in another repository"
	}
	for x in s.docs do if x == id do return ""
	append(&s.docs, id)
	s.active = id
	return ""
}

// The set's documents that no longer match it (closed ones go), for the IDE to flag.
working_set_mismatches :: proc(s: ^Project_IDE_Working_Set) -> []Doc_Id {
	out := make([dynamic]Doc_Id, context.temp_allocator)
	for i := len(s.docs) - 1; i >= 0; i -= 1 {
		d := doc_find(s.docs[i])
		if d == nil {
			ordered_remove(&s.docs, i)
			continue
		}
		if !working_set_doc_matches(s, d) do append(&out, s.docs[i])
	}
	return out[:]
}

// A standalone folder's set that is in a repository now takes its checkout's ids; its documents
// stay (the same Doc_Ids, re-keyed to the checkout). False: not standalone, or still no repository.
working_set_promote :: proc(s: ^Project_IDE_Working_Set) -> bool {
	if !s.standalone do return false
	top, _, git := checkout_locate(s.root)
	if !git do return false
	ws, co := workspace_ids_for(top)
	if co == 0 do return false
	for other in working_sets do if other != s && other.checkout == co do return false // the checkout has its own set already
	s.workspace, s.checkout, s.standalone = ws, co, false
	if top != s.root {
		delete(s.root)
		s.root = strings.clone(top)
	}
	for id in s.docs {
		d := doc_find(id)
		if d != nil && within(d.key.path, top) do d.key.checkout = u64(co)
	}
	doc_rows_sync()
	return true
}

working_sets_reset :: proc() {
	for s in working_sets {
		delete(s.root)
		delete(s.docs)
		free(s)
	}
	delete(working_sets)
	working_sets = nil
}
