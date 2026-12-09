package main

// The one project picker of Settings (Skills new and selected, Subagents, Policies, Instructions):
// one option per repository, named after the repository's folder (never a worktree's); its live
// worktrees fold into it (core.scope_canonical_project); a project whose folder is gone shows only
// while it is selected, with a "missing" badge. Sorted selected, focused (the project Settings was
// opened from), open, pinned, newest session, name; searchable by name and path. An empty choice
// reads "All projects".

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core"

SP_PROJECT_PICKER_W :: 440 // the picker, at most (narrower windows: the window's width)

@(private = "file")
Sp_Project_Entry :: struct {
	canon:     string,
	worktrees: int, // live projects other than the repo itself folded in
	live:      bool, // any of its projects' folders is there
	selected:  bool,
	focused:   bool,
	open:      bool,
	pinned:    bool,
	newest:    i64,
}

// The options for `selected` (project paths, canonical or not): ids are canonical paths.
sp_project_options :: proc(selected: []string, allocator := context.temp_allocator) -> []Picker_Option {
	tmp := context.temp_allocator
	canon :: proc(p: string) -> string {return core.scope_canonical_project(p, context.temp_allocator)}
	sel := make(map[string]bool, max(4, len(selected)), tmp)
	for s in selected do if c := canon(s); c != "" do sel[c] = true
	focused := ""
	if f := core.settings_project_cwd(); f != "" do focused = canon(f)
	open := make(map[string]bool, max(4, len(state.open_sessions)), tmp)
	for s in state.open_sessions {
		if s.home || s.machine != 0 do continue
		if p := core.find_project(s.project_id); p != nil && p.machine == 0 && p.cwd != "" do open[canon(p.cwd)] = true
		else if s.cwd != "" do open[canon(s.cwd)] = true
	}
	pinned := make(map[string]bool, max(4, len(state.sidebar.pinned_projects)), tmp)
	for pp in state.sidebar.pinned_projects do if c := canon(pp); c != "" do pinned[c] = true

	entries := make([dynamic]Sp_Project_Entry, 0, len(state.projects) + len(selected), tmp)
	at := make(map[string]int, len(state.projects) + len(selected), tmp)
	entry :: proc(entries: ^[dynamic]Sp_Project_Entry, at: ^map[string]int, c: string) -> ^Sp_Project_Entry {
		if i, ok := at[c]; ok do return &entries[i]
		at[c] = len(entries)
		append(entries, Sp_Project_Entry{canon = c})
		return &entries[len(entries) - 1]
	}
	for p in state.projects {
		if p.machine != 0 || p.group != .Projects || p.temp || p.cwd == "" do continue
		c := canon(p.cwd)
		if c == "" do continue
		e := entry(&entries, &at, c)
		if !p.missing {
			e.live = true
			if core.fs_real(p.cwd) != c do e.worktrees += 1
		}
		e.pinned ||= core.project_pinned(p) >= 0
		e.newest = max(e.newest, p.newest._nsec)
	}
	for c in sel do if !(c in at) {
		e := entry(&entries, &at, c)
		e.live = os.exists(c)
	}

	out := make([dynamic]Picker_Option, 0, len(entries), allocator)
	for &e in entries {
		e.selected, e.focused, e.open = sel[e.canon], e.canon == focused, open[e.canon]
		e.pinned ||= pinned[e.canon]
	}
	slice.sort_by(entries[:], proc(a, b: Sp_Project_Entry) -> bool {
		if a.selected != b.selected do return a.selected
		if a.focused != b.focused do return a.focused
		if a.open != b.open do return a.open
		if a.pinned != b.pinned do return a.pinned
		if a.newest != b.newest do return a.newest > b.newest
		la, lb := strings.to_lower(sp_project_name(a.canon), context.temp_allocator), strings.to_lower(sp_project_name(b.canon), context.temp_allocator)
		if la != lb do return la < lb
		return a.canon < b.canon
	})
	th := theme()
	for e in entries {
		if !e.live && !e.selected do continue
		detail := core.fs_display(e.canon)
		if e.worktrees > 0 do detail = fmt.tprintf("%s · %d %s", detail, e.worktrees, e.worktrees == 1 ? "worktree" : "worktrees")
		append(&out, Picker_Option{
			id           = strings.clone(e.canon, allocator),
			label        = strings.clone(sp_project_name(e.canon), allocator),
			detail       = strings.clone(detail, allocator),
			search_extra = strings.clone(e.canon, allocator),
			badge        = e.live ? "" : "missing",
			badge_col    = th.waiting,
			tip          = e.live ? "" : "This folder is gone",
			checked      = e.selected,
		})
	}
	return out[:]
}

// The repository's (or folder's) own name.
sp_project_name :: proc(canon: string) -> string {
	b := filepath.base(canon)
	return b == "" || b == "/" || b == "." ? canon : b
}

// The picker's widest, for a window `win_w` points wide: never wider than the window.
sp_project_picker_max_w :: proc(win_w: f32) -> f32 {
	return clamp(win_w - 2 * SP_3, 160, SP_PROJECT_PICKER_W)
}

// Opens the picker at `anchor` (anchor_of the button) with `selected` checked; Apply calls
// on_apply with the canonical paths chosen (none: all projects).
sp_project_picker_open :: proc(anchor: [4]f32, selected: []string, on_apply: proc(ids: []string, user_data: rawptr), all_label := "All projects", user_data: rawptr = nil) {
	dpi := app.dpi > 0 ? app.dpi : 1
	max_w := sp_project_picker_max_w(ui_win_w / dpi)
	picker_open_with({
		mode            = .Multi,
		kind            = .Custom,
		cb              = {on_apply = on_apply, user_data = user_data},
		anchor          = anchor,
		searchable      = true,
		empty_means_all = true,
		empty_all_label = all_label,
		placeholder     = "Search projects…",
		empty_text      = "No local projects found",
		apply_label     = "Apply",
		min_w           = min(280, max_w),
		max_w           = max_w,
	}, sp_project_options(selected))
}
