package core

import "core:fmt"

// Panes: an open session's tabs side by side (docs/plans/split-panes.md).
//
// Each session owns two binary layout trees. A pane shows one tab (Pane.active);
// Tab.pane identifies its leaf and pane ids are unique across both trees. The
// device's mode chooses which focused pane has the keyboard, never which tree
// owns a tab. The session's flat tabs array still owns every tab exactly once.
// Which tree is the tab's kind's and its session's (ide_tab): editors and Changes in the IDE, a
// Markdown preview in the Session set unless the user opened it in the IDE (Markdown_Tab.ide), and
// nothing in the IDE of a session that has no IDE view to show it (Atlas, another machine's:
// session_has_ide).
//
// Two words, two helpers, nothing implicit:
//   - focused (tab_focused): the focused pane's active tab of the current session;
//   - on screen (tab_on_screen): the active tab of any pane of the current session.
// Ticks loop over tabs and ask one of them. With one pane they are the same tab.
//
// All writes go through these helpers: session_panes_init (a new session), session_show_tab
// (a tab comes to the front), pane_add_tab (a new tab), pane_tab_gone (a tab closed),
// pane_split / pane_remove / pane_close / pane_move_tab (the tree). session_check says whether a
// session keeps the invariants (tests run it after commands).
//
// A session with no panes at all (a test's literal, a session read back from a snapshot, one
// being built) reads as one implicit pane holding every tab, its active tab s.active_tab; its
// first write gives it its real pane.

PANES_MAX :: 8 // panes per tree
RATIO_MIN :: 0.05 // a split's share of either child, at least

Pane_Tree :: struct {
	panes: [dynamic]Pane,
	nodes: [dynamic]Layout_Node,
	root: int,
	focused_pane: u64,
	pane_mru: [dynamic]u64,
	zoomed_pane: u64,
}

// The IDE is for editing code: editors and Changes. A Markdown preview is read beside the agent,
// in the session's own strip, unless the user opened it while working in the IDE (it can sit in an
// IDE split beside the code), and in a Files session, which is all IDE.
ide_kind :: proc(s: ^Open_Session, kind: Tab_Kind) -> bool {
	switch k in kind {
	case Editor_Tab, Changes_Tab: return true
	case Markdown_Tab: return s.agent == .Files || k.ide
	case Pi_Tab, Claude_Tab, Shell_Tab, Browser_Tab, App_Tab, Atlas_View_Tab: return false
	}
	return false
}

// Whether s has an IDE view to show its IDE tree in. Atlas (Home) has none: its page stands in
// for the panes and lists its own tabs; another machine's session shows only its Session set.
session_has_ide :: proc(s: ^Open_Session) -> bool {
	return s != nil && s.machine == 0 && !s.home
}

ide_tab :: proc(s: ^Open_Session, kind: Tab_Kind) -> bool {
	return session_has_ide(s) && ide_kind(s, kind)
}

// Whether caller's open is the user's in the IDE: the user (or their script), never an agent,
// with this device in IDE mode. A Markdown preview opened so stays in the IDE (Markdown_Tab.ide);
// one an agent shows, or the user opens from a session or chat, goes to the Session set.
opened_in_ide :: proc(caller: Caller) -> bool {
	return caller_is_user(caller) && state.layout.left_tab == .Files
}

// The user opens from the IDE a file whose preview is in the Session set (an agent showed it, or
// the user opened it from Session): that preview comes into the IDE, the same tab (its id, its
// scroll), into the IDE's focused pane. Never the other way: an agent does not move the user's IDE
// tab. False: not a Session-set preview of a session with an IDE (nothing moved).
markdown_to_ide :: proc(s: ^Open_Session, tab_id: u64) -> bool {
	if !session_has_ide(s) do return false
	for &t in s.tabs do if t.id == tab_id {
		mt, is := &t.kind.(Markdown_Tab)
		if !is || ide_tab(s, t.kind) do return false
		session_panes_init(s)
		mt.ide = true
		tree_init(&s.ide)
		if pane_move_tab(s, tab_id, s.ide.focused_pane) do return true
		mt.ide = false // refused: it stays a Session preview, flag and tree agreeing (session_check)
		return false
	}
	return false
}

tree_for_set :: proc(s: ^Open_Session, ide: bool) -> ^Pane_Tree {
	if s == nil do return nil
	assert(!ide || session_has_ide(s), "the IDE tree of a session with no IDE view")
	return ide ? &s.ide : &s.session_tree
}

visible_tree :: proc(s: ^Open_Session, desk: ^State = nil) -> ^Pane_Tree {
	if s == nil do return nil
	// A background session keeps the set it last focused. The current
	// device's mode must never redirect a background agent's open.
	if !session_has_ide(s) do return &s.session_tree
	if s.agent == .Files do return &s.ide
	view := desk != nil ? desk : &state
	if s.id == view.current_session && (view.layout.left_tab == .Files || view.layout.left_tab == .Sessions) do return tree_for_set(s, view.layout.left_tab == .Files)
	// During a handover the old tab still belongs to its set, even though
	// it no longer heads the focused pane.
	for t in s.tabs do if t.id == s.active_tab do return tree_for_set(s, ide_tab(s, t.kind))
	return &s.session_tree
}

tree_for_pane :: proc(s: ^Open_Session, id: u64) -> ^Pane_Tree {
	if s == nil do return nil
	for tree in ([]^Pane_Tree{&s.session_tree, &s.ide}) do if tree_pane(tree, id) != nil do return tree
	return nil
}

tree_pane :: proc(tree: ^Pane_Tree, id: u64) -> ^Pane {
	if tree != nil do for &p in tree.panes do if p.id == id do return &p
	return nil
}

tree_active :: proc(tree: ^Pane_Tree) -> u64 {
	if tree == nil do return 0
	if p := tree_pane(tree, tree.focused_pane); p != nil do return p.active
	return len(tree.panes) > 0 ? tree.panes[0].active : 0
}

Pane :: struct {
	id:     u64, // new_id(); runtime only
	active: u64, // the tab it shows (always one of its tabs)
	rect:   [4]f32, // its content's last laid-out rect, pid(p, "pane_body") (framebuffer px: x, y, w, h; not the inner "terminal" element a Changes tab's list narrows); {} = not laid out
	frame:  [4]f32, // the whole pane's: its strip, its tab's bars and the content (pointer routing)
	slot:   int, // its place among the session's leaves, left to right, top to bottom (Clay ids, scripts)
}

// Right: children side by side (a vertical divider); Down: stacked.
Split_Dir :: enum {
	Right,
	Down,
}

// Directions to a neighbouring pane, and where split_pane puts the new one.
Pane_Dir :: enum {
	Left,
	Right,
	Up,
	Down,
}

pane_dir_parse :: proc(s: string) -> (Pane_Dir, bool) {
	for name, d in enum_wire_name([Pane_Dir]string)^ do if name == s do return d, true
	return .Right, false
}

Layout_Node :: struct {
	id:     u64, // a leaf: its pane's id; a split: its own (a divider is addressed by it)
	leaf:   bool,
	pane:   u64, // leaf
	dir:    Split_Dir, // split
	ratio:  f32, // split: child a's share, in [RATIO_MIN, 1 - RATIO_MIN]
	a, b:   int, // split: indices into nodes
	parent: int, // -1 = the root
}

// ---- reading ----

session_pane :: proc(s: ^Open_Session, id: u64) -> ^Pane {
	if s == nil do return nil
	if p := tree_pane(&s.session_tree, id); p != nil do return p
	return tree_pane(&s.ide, id)
}

// The session's focused pane (nil: no session). A session with no panes yet gets its implicit
// one (id 0, slot 0, showing s.active_tab): a copy, only for reading.
session_focused_pane :: proc(s: ^Open_Session, desk: ^State = nil) -> ^Pane {
	if s == nil do return nil
	tree := visible_tree(s, desk)
	if p := tree_pane(tree, tree.focused_pane); p != nil do return p
	if len(tree.panes) > 0 do return &tree.panes[0]
	implicit_pane = Pane{}
	if len(s.panes) + len(s.ide.panes) == 0 do implicit_pane.active = s.active_tab
	return &implicit_pane
}

@(private = "file")
implicit_pane: Pane

// The current session's focused pane, or nil.
focused_pane :: proc() -> ^Pane {return session_focused_pane(cur())}

// The pane holding tab `tab_id` of s, or nil.
pane_of_tab :: proc(s: ^Open_Session, tab_id: u64) -> ^Pane {
	if s == nil do return nil
	for t in s.tabs do if t.id == tab_id do return session_pane(s, t.pane)
	return nil
}

// The id of the tab the session's focused pane shows (0 = none).
session_focused_id :: proc(s: ^Open_Session, desk: ^State = nil) -> u64 {
	if s == nil do return 0
	if p := session_focused_pane(s, desk); p != nil do return p.active
	return s.active_tab // no panes yet: the one implicit pane
}

// The session's focused tab, or nil.
session_focused_tab :: proc(s: ^Open_Session, desk: ^State = nil) -> ^Tab {
	id := session_focused_id(s, desk)
	if id == 0 do return nil
	for &t in s.tabs do if t.id == id do return &t
	return nil
}

// Tab `tab_id` is the active tab of one of s's panes (shown when s is on screen); not of a pane
// another pane's zoom hides.
session_tab_shown :: proc(s: ^Open_Session, tab_id: u64) -> bool {
	if s == nil || tab_id == 0 do return false
	if len(s.panes) + len(s.ide.panes) == 0 do return s.active_tab == tab_id
	for p in visible_tree(s).panes do if p.active == tab_id do return !pane_zoom_hidden(s, p.id) // every pane's: pages and apps too (live in every pane)
	return false
}

// ---- zoom (zoom_pane, panes_commands.odin) ----
//
// One pane may fill the session's whole pane area for a while (s.zoomed_pane): the others are
// not laid out, drawn or hit, and keep running at their sizes. It follows the session (State,
// not the saved layout) and ends when the tree changes (pane_split, pane_remove) or the keyboard
// moves to another pane (pane_focus).

// The session's zoomed pane (0: none): one of its panes, while it has more than one.
session_zoomed :: proc(os: ^Open_Session) -> u64 {
	s := visible_tree(os)
	if s == nil || s.zoomed_pane == 0 || len(s.panes) <= 1 do return 0
	if tree_pane(s, s.zoomed_pane) == nil do return 0
	return s.zoomed_pane
}

// The zoom ends (pane_focus, pane_split, pane_remove, zoom_pane false): every pane is drawn
// again. True when one was zoomed: the caller marks what shows now seen (pane_zoom_seen) once
// the tree is as it will be.
pane_zoom_end :: proc(s: ^Pane_Tree) -> bool {
	was := s.zoomed_pane != 0
	s.zoomed_pane = 0
	return was
}

// The panes hidden by a zoom are on screen again: their shown tabs are seen and the session's
// bell entries read, as when a tab comes on screen any other way (focus_session).
pane_zoom_seen :: proc(s: ^Open_Session) {
	if s == nil || s.id != state.current_session do return
	notify_seen(s.id)
	status_seen(s)
}

// Pane `pane_id` of s is hidden by another pane's zoom.
pane_zoom_hidden :: proc(s: ^Open_Session, pane_id: u64) -> bool {
	z := session_zoomed(s)
	return z != 0 && z != pane_id
}

// The tab gets the keyboard's actions: the focused pane's active tab of the current session.
tab_focused :: proc(tab_id: u64) -> bool {
	return tab_id != 0 && session_focused_id(cur()) == tab_id
}

// The tab is on screen: the active tab of any pane of the current session.
tab_on_screen :: proc(tab_id: u64) -> bool {
	return session_tab_shown(cur(), tab_id)
}

// The tab a pane shows, or nil.
pane_tab :: proc(s: ^Open_Session, p: ^Pane) -> ^Tab {
	if s == nil || p == nil do return nil
	for &t in s.tabs do if t.id == p.active do return &t
	return nil
}

// What pane p of the current session shows (the layout's panes are always the current
// session's), by kind; nil when it shows another kind or nothing. The bars and handlers of the
// layout and event layer resolve their tab through these, never through the focused accessors.
pane_shown :: proc(p: ^Pane) -> ^Tab {return pane_tab(cur(), p)}
pane_term :: proc(p: ^Pane) -> ^Term {
	if t := pane_shown(p); t != nil do return term_of(t.id)
	return nil
}
pane_changes :: proc(p: ^Pane) -> ^Changes_View {
	t := pane_shown(p)
	if t == nil do return nil
	if _, is := t.kind.(Changes_Tab); !is do return nil
	return changes_view(t.id)
}

// The ids in strip order (p nil or implicit: every tab of the visible set). Temp-allocated.
pane_strip :: proc(s: ^Open_Session, p: ^Pane) -> []u64 {
	out := make([dynamic]u64, context.temp_allocator)
	if s == nil do return out[:]
	for t in s.tabs {
		if p == nil || p.id == 0 {
			if tree_for_set(s, ide_tab(s, t.kind)) != visible_tree(s) do continue
		} else if t.pane != p.id do continue
		append(&out, t.id)
	}
	return out[:]
}

// How many tabs pane `pane_id` holds.
pane_tab_count :: proc(s: ^Open_Session, pane_id: u64) -> int {
	n := 0
	for t in s.tabs do if t.pane == pane_id do n += 1
	return n
}

// ---- writing ----

// The first tab in a set gives it a leaf. An empty IDE has no pane, so it
// cannot inherit the Session keyboard target or accidentally start a shell.
tree_init :: proc(tree: ^Pane_Tree) {
	if len(tree.panes) != 0 do return
	id := new_id()
	append(&tree.panes, Pane{id = id})
	append(&tree.nodes, Layout_Node{id = id, leaf = true, pane = id, parent = -1})
	tree.focused_pane = id
	append(&tree.pane_mru, id)
}

session_panes_init :: proc(s: ^Open_Session) {
	if len(s.panes) + len(s.ide.panes) > 0 do return
	if len(s.tabs) == 0 && s.agent != .Files do tree_init(&s.session_tree)
	for &t in s.tabs {
		tree := tree_for_set(s, ide_tab(s, t.kind))
		tree_init(tree)
		t.pane = tree.focused_pane
		if tree.panes[0].active == 0 || t.id == s.active_tab do tree.panes[0].active = t.id
	}
	mirror_sync(s)
}

tree_free :: proc(tree: ^Pane_Tree) {
	delete(tree.panes)
	delete(tree.nodes)
	delete(tree.pane_mru)
	tree^ = {}
}

session_panes_free :: proc(s: ^Open_Session) {
	tree_free(&s.session_tree)
	tree_free(&s.ide)
}

// Only the legacy active_tab mirror is device-relative. Never exchange trees.
mirror_sync :: proc(s: ^Open_Session) {
	if s == nil do return
	// Atlas is a global page hosted by Sessions, not the folder's canvas.
	if s.machine == 0 && s.agent == .Files && s.id == state.current_session && state.layout.left_tab == .Sessions &&
	   ui_focus_widget(state.focus_widget) != "atlas" && !s.home {
		state.layout.left_tab = .Files
	}
	if len(s.panes) + len(s.ide.panes) == 0 do return
	s.active_tab = tree_active(visible_tree(s))
}

// Choose the device's canvas only after the foreground focus was allowed.
// Background opens and restore select a leaf without navigating the user.
reveal_tab_set :: proc(s: ^Open_Session, ide: bool, caller: Caller) {
	if caller.kind != .UI && state.layout.left_tab != .Files && state.layout.left_tab != .Sessions do return
	if s == nil || s.id != state.current_session do return
	state.layout.left_tab = ide && session_has_ide(s) ? .Files : .Sessions
	mirror_sync(s)
}

// Explorer insert/drop and project harness information address the Session
// selection even when the device is looking at the IDE.
session_work_tab :: proc(s: ^Open_Session) -> ^Tab {
	if s == nil do return nil
	if len(s.panes) + len(s.ide.panes) == 0 do return session_focused_tab(s)
	return pane_tab(s, tree_pane(&s.session_tree, s.focused_pane))
}

// Tab `tab_id` comes to the front of its pane; focus: its pane is focused too (the tab gets the
// keyboard: s.active_tab). A background open never calls this (pane_add_tab alone).
session_show_tab :: proc(s: ^Open_Session, tab_id: u64, focus := true) {
	if s == nil do return
	session_panes_init(s)
	p := pane_adopt(s, tab_id)
	if p == nil do return
	p.active = tab_id
	if focus {
		if s.id != state.current_session do s.active_tab = tab_id
		pane_focus(s, p.id)
	}
	mirror_sync(s)
}

// The pane of tab `tab_id` of s. A tab in no pane of a session that has panes (one added around
// pane_add_tab) is adopted by the focused pane; when s.active_tab names it, it is that pane's
// shown tab (what the mirror said). nil: no such tab, or s has no panes.
pane_adopt :: proc(s: ^Open_Session, tab_id: u64) -> ^Pane {
	if p := pane_of_tab(s, tab_id); p != nil do return p
	for &t in s.tabs do if t.id == tab_id {
		tree := tree_for_set(s, ide_tab(s, t.kind))
		tree_init(tree)
		fp := tree_pane(tree, tree.focused_pane)
		if fp == nil do return nil
		t.pane = fp.id
		if s.active_tab == tab_id do fp.active = tab_id
		return fp
	}
	return nil
}

// Pane `pane_id` gets the keyboard (most recent in pane_mru).
pane_focus :: proc(s: ^Open_Session, pane_id: u64) {
	tree := tree_for_pane(s, pane_id)
	if tree == nil do return
	ended := tree.zoomed_pane != pane_id && pane_zoom_end(tree) // the keyboard leaves the zoomed pane: the layout comes back
	defer if ended do pane_zoom_seen(s)
	tree.focused_pane = pane_id
	for id, i in tree.pane_mru do if id == pane_id {
		ordered_remove(&tree.pane_mru, i)
		break
	}
	append(&tree.pane_mru, pane_id)
	mirror_sync(s)
}

// The pane a tab opened for `caller` in s goes into (pane_add_tab's `pane`): an agent's (a pi or
// Claude tab's bridge or CLI, or a control caller tied to a tab) goes to the pane holding the
// agent's own tab, where that tab is now (moved, or its pane closed and its tabs joined another);
// the user's and scripts' opens, and an agent whose tab is not in s (Atlas opening in another
// session), get 0: the focused pane. Where it lands only: whether it is shown is the caller's.
open_pane :: proc(s: ^Open_Session, caller: Caller) -> u64 {
	if caller.kind != .Panel && caller.kind != .Control do return 0
	if caller.tab_id == 0 do return 0
	if p := pane_of_tab(s, caller.tab_id); p != nil do return p.id
	return 0
}

// Adds a new tab to s and returns it. It goes into pane `pane` (0: the focused one) at the end of
// s.tabs, or, with `after`, right after that tab in its pane. It is not shown: the caller brings
// it to the front with session_show_tab (a background open does not).
pane_add_tab :: proc(s: ^Open_Session, tab: Tab, pane: u64 = 0, after: u64 = 0) -> ^Tab {
	session_panes_init(s)
	t := tab
	tree := tree_for_set(s, ide_tab(s, t.kind))
	tree_init(tree)
	at := len(s.tabs)
	t.pane = pane
	if after != 0 do for o, i in s.tabs do if o.id == after {
		at = i + 1
		t.pane = o.pane
		break
	}
	if tree_pane(tree, t.pane) == nil do t.pane = tree.focused_pane
	assert(tree_pane(tree, t.pane) != nil)
	at = max(at, session_pinned_count(s)) // pinned leading tabs stay at the front in canonical order
	inject_at(&s.tabs, at, t)
	if p := session_pane(s, t.pane); p != nil && p.active == 0 do p.active = t.id // an empty pane (being built) shows it
	mirror_sync(s)
	return &s.tabs[at]
}

// Tab `tab_id` (at index i of s.tabs, still there) is about to be removed: when its pane shows
// it, the pane's next tab takes over (else its previous one: the last tab's rule), within the
// pane. A pane it leaves empty closes (pane_remove). Call before removing it from s.tabs.
pane_tab_gone :: proc(s: ^Open_Session, tab_id: u64) {
	p := pane_adopt(s, tab_id)
	if p == nil do return
	pane_id := p.id
	if p.active != tab_id do return
	p.active = pane_next_tab(s, pane_id, tab_id)
	tree := tree_for_pane(s, pane_id)
	// Keep the old mirror through an empty leaf's removal: it identifies
	// which set a background session was showing until pane_remove syncs it.
	if p.active == 0 && len(tree.panes) > 1 {
		pane_remove(s, pane_id)
		return
	}
	mirror_sync(s)
	if p.active == 0 && tree == &s.ide {
		tree_free(tree)
		mirror_sync(s)
	}
}

// The tab of pane `pane_id` that takes over from `gone`: the one after it in the pane, else the
// one before (0: none left).
@(private = "file")
pane_next_tab :: proc(s: ^Open_Session, pane_id, gone: u64) -> u64 {
	prev: u64
	past := false
	for t in s.tabs {
		if t.pane != pane_id do continue
		if t.id == gone {
			past = true
			continue
		}
		if past do return t.id
		prev = t.id
	}
	return prev
}

// ---- the tree ----

// Splits pane `pane_id` in direction dir: its leaf becomes a split of the old pane and a new,
// empty pane (ratio 0.5); first: the new pane comes first (left of or above the old one). Returns
// the new pane's id, 0 when refused (Home, no such pane, `limit` panes: PANES_MAX, one more
// only when the caller then closes one). The caller gives the new
// pane a tab (pane_add_tab or pane_move_tab) before anything reads it.
pane_split :: proc(s: ^Open_Session, pane_id: u64, dir: Split_Dir, first := false, limit := PANES_MAX) -> u64 {
	tree := tree_for_pane(s, pane_id)
	if tree == nil || len(tree.panes) >= limit do return 0
	leaf := node_of_pane(tree, pane_id)
	if leaf < 0 do return 0
	np := Pane{id = new_id()}
	append(&tree.panes, np)
	if pane_zoom_end(tree) do pane_zoom_seen(s) // a new pane is seen (it gets its tab next)
	old := tree.nodes[leaf]
	nl := len(tree.nodes)
	append(&tree.nodes, Layout_Node{id = old.id, leaf = true, pane = old.pane, parent = leaf}) // the old pane, moved down
	append(&tree.nodes, Layout_Node{id = np.id, leaf = true, pane = np.id, parent = leaf})
	a, b := nl, nl + 1
	if first do a, b = b, a
	tree.nodes[leaf] = Layout_Node{id = new_id(), dir = dir, ratio = 0.5, a = a, b = b, parent = old.parent}
	panes_reslot(tree)
	return np.id
}

// Removes pane `pane_id` from the tree (its tabs must have gone or moved): its sibling takes the
// parent's place. Focus, if it had it, goes to the most recently focused pane left. The last pane
// is never removed.
pane_remove :: proc(s: ^Open_Session, pane_id: u64) {
	tree := tree_for_pane(s, pane_id)
	if tree == nil || len(tree.panes) <= 1 do return
	leaf := node_of_pane(tree, pane_id)
	if leaf < 0 do return
	parent := tree.nodes[leaf].parent
	if parent < 0 do return
	ended := pane_zoom_end(tree) // the tree changes: every pane is seen again
	defer if ended do pane_zoom_seen(s)
	sib := tree.nodes[parent].a == leaf ? tree.nodes[parent].b : tree.nodes[parent].a
	// the sibling's subtree moves up into the parent's slot
	moved := tree.nodes[sib]
	moved.parent = tree.nodes[parent].parent
	tree.nodes[parent] = moved
	if !moved.leaf {
		tree.nodes[moved.a].parent = parent
		tree.nodes[moved.b].parent = parent
	}
	nodes_drop(tree, {leaf, sib})
	for p, i in tree.panes do if p.id == pane_id {
		ordered_remove(&tree.panes, i)
		break
	}
	for id, i in tree.pane_mru do if id == pane_id {
		ordered_remove(&tree.pane_mru, i)
		break
	}
	if tree.focused_pane == pane_id {
		next: u64
		if len(tree.pane_mru) > 0 do next = tree.pane_mru[len(tree.pane_mru) - 1]
		if session_pane(s, next) == nil do next = tree.panes[0].id
		pane_focus(s, next)
	}
	panes_reslot(tree)
	mirror_sync(s)
}

// Unsplits pane `pane_id`: its tabs join the nearest pane of its sibling (after that pane's
// tabs; the pane's active tab is active there), then it is removed. Nothing stops.
pane_close :: proc(s: ^Open_Session, pane_id: u64) {
	tree := tree_for_pane(s, pane_id)
	if tree == nil || len(tree.panes) <= 1 do return
	leaf := node_of_pane(tree, pane_id)
	if leaf < 0 || tree.nodes[leaf].parent < 0 do return
	parent := tree.nodes[leaf].parent
	is_a := tree.nodes[parent].a == leaf
	sib := is_a ? tree.nodes[parent].b : tree.nodes[parent].a
	// the sibling's leaf next to the closing pane: its first when the pane was before it, else its last
	to := sib
	for !tree.nodes[to].leaf do to = is_a ? tree.nodes[to].a : tree.nodes[to].b
	target := tree.nodes[to].pane
	p := session_pane(s, pane_id)
	shown := p.active
	moving := make([dynamic]u64, context.temp_allocator)
	for t in s.tabs do if t.pane == pane_id do append(&moving, t.id)
	for id in moving do pane_move_tab(s, id, target, remove_empty = false)
	if tp := session_pane(s, target); tp != nil && shown != 0 do tp.active = shown
	focused := tree.focused_pane == pane_id
	pane_remove(s, pane_id)
	if focused do pane_focus(s, target)
	mirror_sync(s)
}

// Moves tab `tab_id` into pane `to` of its session, at strip position `index` there (-1: the
// end), or reorders it within its pane. It is shown in `to`; the pane it left hands over (the
// same rule as a close) and closes when empty (remove_empty). The main tab stays tabs[0]: it is
// never moved within s.tabs (only its pane changes), and another tab never lands before it.
pane_move_tab :: proc(s: ^Open_Session, tab_id: u64, to: u64, index := -1, remove_empty := true) -> bool {
	if s == nil || session_pane(s, to) == nil do return false
	from_i := -1
	for t, i in s.tabs do if t.id == tab_id do from_i = i
	if from_i < 0 || tree_pane(tree_for_set(s, ide_tab(s, s.tabs[from_i].kind)), to) == nil do return false
	from := s.tabs[from_i].pane
	if from != to {
		if p := session_pane(s, from); p != nil && p.active == tab_id do p.active = pane_next_tab(s, from, tab_id)
	}
	pinned := session_pinned_count(s)
	if from_i >= pinned {
		tab := s.tabs[from_i]
		ordered_remove(&s.tabs, from_i)
		// strip position `index` in `to` (without the tab): before the index-th tab of that pane, else after its last
		at := -1
		n, last := 0, -1
		for t, i in s.tabs {
			if t.pane != to do continue
			if n == index do at = i
			n += 1
			last = i
		}
		if at < 0 do at = last >= 0 ? last + 1 : len(s.tabs)
		at = max(at, session_pinned_count(s))
		tab.pane = to
		inject_at(&s.tabs, at, tab)
	} else {
		s.tabs[from_i].pane = to
	}
	if tp := session_pane(s, to); tp != nil do tp.active = tab_id
	if !remove_empty do return true // pane_close syncs after all tabs move and their leaf is removed
	if from != to {
		if fp := session_pane(s, from); fp != nil && fp.active == 0 do pane_remove(s, from)
	}
	mirror_sync(s)
	return true
}

// The neighbouring pane of `pane_id` in direction dir: of the panes whose centre lies that way,
// the nearest (by the tree's geometry, not the window's). 0 = none.
pane_neighbour :: proc(s: ^Open_Session, pane_id: u64, dir: Pane_Dir) -> u64 {
	rects := pane_rects(tree_for_pane(s, pane_id), {0, 0, 1000, 1000}, 0, 0, 0)
	from: [4]f32
	found := false
	for r in rects do if r.pane == pane_id {
		from = r.rect
		found = true
	}
	if !found do return 0
	cx, cy := from.x + from.z / 2, from.y + from.w / 2
	best: u64
	best_d := f32(1e9)
	for r in rects {
		if r.pane == pane_id do continue
		x, y := r.rect.x + r.rect.z / 2, r.rect.y + r.rect.w / 2
		dx, dy := x - cx, y - cy
		ok := false
		switch dir {
		case .Left:  ok = r.rect.x + r.rect.z <= from.x + 0.5
		case .Right: ok = r.rect.x >= from.x + from.z - 0.5
		case .Up:    ok = r.rect.y + r.rect.w <= from.y + 0.5
		case .Down:  ok = r.rect.y >= from.y + from.w - 0.5
		}
		if !ok do continue
		d := dx * dx + dy * dy
		if d < best_d {
			best, best_d = r.pane, d
		}
	}
	return best
}

Pane_Rect :: struct {
	pane: u64,
	rect: [4]f32,
}

// Every pane's rect inside `rect` (x, y, w, h), in leaf order: a split gives child a its ratio of
// the room left after the divider (`divider` px), kept so neither child is under its minimum
// (min_w, min_h per pane, summed along the split); when the room is too small for both minimums,
// the ratio alone decides (panes are squeezed, never hidden). Temp-allocated.
pane_rects :: proc(s: ^Pane_Tree, rect: [4]f32, divider, min_w, min_h: f32) -> []Pane_Rect {
	out := make([dynamic]Pane_Rect, context.temp_allocator)
	if s == nil do return out[:]
	if len(s.nodes) == 0 {
		for p in s.panes do append(&out, Pane_Rect{p.id, rect})
		return out[:]
	}
	walk :: proc(s: ^Pane_Tree, n: int, r: [4]f32, div, mw, mh: f32, out: ^[dynamic]Pane_Rect) {
		node := s.nodes[n]
		if node.leaf {
			append(out, Pane_Rect{node.pane, r})
			return
		}
		ra, rb := split_sides(s, node, r, div, mw, mh)
		walk(s, node.a, ra, div, mw, mh, out)
		walk(s, node.b, rb, div, mw, mh, out)
	}
	walk(s, s.root, rect, divider, min_w, min_h, &out)
	return out[:]
}

// Split node's two children's rects inside r, as pane_rects lays them out.
@(private = "file")
split_sides :: proc(s: ^Pane_Tree, node: Layout_Node, r: [4]f32, div, mw, mh: f32) -> (a, b: [4]f32) {
	across := node.dir == .Right
	total := (across ? r.z : r.w) - div
	ma := node_min(s, node.a, across, div, across ? mw : mh)
	mb := node_min(s, node.b, across, div, across ? mw : mh)
	la := total * node.ratio
	if total >= ma + mb do la = clamp(la, ma, total - mb)
	la = max(la, 0)
	lb := max(total - la, 0)
	if across do return {r.x, r.y, la, r.w}, {r.x + la + div, r.y, lb, r.w}
	return {r.x, r.y, r.z, la}, {r.x, r.y + la + div, r.z, lb}
}

// Split `split`'s rect inside `rect`, as pane_rects lays the tree out. False: no such split.
pane_split_rect :: proc(s: ^Pane_Tree, split: u64, rect: [4]f32, divider, min_w, min_h: f32) -> ([4]f32, bool) {
	if s == nil || len(s.nodes) == 0 do return {}, false
	walk :: proc(s: ^Pane_Tree, n: int, r: [4]f32, split: u64, div, mw, mh: f32) -> ([4]f32, bool) {
		node := s.nodes[n]
		if node.leaf do return {}, false
		if node.id == split do return r, true
		ra, rb := split_sides(s, node, r, div, mw, mh)
		if x, ok := walk(s, node.a, ra, split, div, mw, mh); ok do return x, true
		return walk(s, node.b, rb, split, div, mw, mh)
	}
	return walk(s, s.root, rect, split, divider, min_w, min_h)
}

// The least size of node n's subtree along one axis (across: widths), m per pane.
@(private = "file")
node_min :: proc(s: ^Pane_Tree, n: int, across: bool, div, m: f32) -> f32 {
	node := s.nodes[n]
	if node.leaf do return m
	a, b := node_min(s, node.a, across, div, m), node_min(s, node.b, across, div, m)
	if (node.dir == .Right) == across do return a + div + b
	return max(a, b)
}

// Sets a split's ratio, clamped to [RATIO_MIN, 1 - RATIO_MIN]. False: no such split.
pane_set_ratio :: proc(s: ^Pane_Tree, split: u64, ratio: f32) -> bool {
	for &n in s.nodes do if !n.leaf && n.id == split {
		n.ratio = clamp(ratio, RATIO_MIN, 1 - RATIO_MIN)
		return true
	}
	return false
}

// The leaves' panes in order (left to right, top to bottom). Temp-allocated.
pane_leaf_order :: proc(s: ^Pane_Tree) -> []u64 {
	out := make([dynamic]u64, context.temp_allocator)
	if s == nil || len(s.nodes) == 0 do return out[:]
	walk :: proc(s: ^Pane_Tree, n: int, out: ^[dynamic]u64) {
		if s.nodes[n].leaf {
			append(out, s.nodes[n].pane)
			return
		}
		walk(s, s.nodes[n].a, out)
		walk(s, s.nodes[n].b, out)
	}
	walk(s, s.root, &out)
	return out[:]
}

// Puts s.panes in leaf order and numbers their slots.
@(private = "file")
panes_reslot :: proc(s: ^Pane_Tree) {
	order := pane_leaf_order(s)
	for id, i in order {
		for j in i ..< len(s.panes) do if s.panes[j].id == id {
			if j != i do s.panes[i], s.panes[j] = s.panes[j], s.panes[i]
			break
		}
		s.panes[i].slot = i
	}
}

// The index in s.nodes of pane `pane_id`'s leaf, -1 = none.
@(private = "file")
node_of_pane :: proc(s: ^Pane_Tree, pane_id: u64) -> int {
	for n, i in s.nodes do if n.leaf && n.pane == pane_id do return i
	return -1
}

// Takes nodes out of s.nodes, fixing every index into it.
@(private = "file")
nodes_drop :: proc(s: ^Pane_Tree, drop: []int) {
	remap := make([]int, len(s.nodes), context.temp_allocator)
	j := 0
	for i in 0 ..< len(s.nodes) {
		gone := false
		for d in drop do if d == i do gone = true
		remap[i] = gone ? -1 : j
		if !gone do j += 1
	}
	kept := make([dynamic]Layout_Node, 0, j)
	for n, i in s.nodes {
		if remap[i] < 0 do continue
		m := n
		if m.parent >= 0 do m.parent = remap[m.parent]
		if !m.leaf {
			m.a, m.b = remap[m.a], remap[m.b]
		}
		append(&kept, m)
	}
	s.root = remap[s.root]
	delete(s.nodes)
	s.nodes = kept
}

// ---- checks ----

// What is wrong with s's panes ("" = nothing; a session with no panes yet is whole): every tab in
// one of its panes, in the tree its kind belongs to (ide_tab); no IDE panes, and no Markdown tab
// opened in the IDE, in a session with no IDE view (a tab there is one the user cannot reach); every pane with a
// tab, showing one of its own; s.active_tab the focused pane's; the tree's leaves exactly the
// panes, parents and ratios right; at most PANES_MAX; Home one pane; the main tab first.
session_check :: proc(s: ^Open_Session) -> string {
	if s == nil || len(s.panes) + len(s.ide.panes) == 0 do return ""
	for t in s.tabs {
		if mt, is := t.kind.(Markdown_Tab); is && mt.ide && !session_has_ide(s) do return fmt.tprintf("Markdown tab %d opened in an IDE its session has not", t.id)
		tree := tree_for_set(s, ide_tab(s, t.kind))
		if tree_pane(tree, t.pane) == nil do return fmt.tprintf("tab %d in wrong tree (%d)", t.id, t.pane)
	}
	if s.active_tab != tree_active(visible_tree(s)) do return "active tab is not the visible tree’s focused tab"
	if !session_has_ide(s) && len(s.ide.panes) > 0 do return "IDE panes in a session with no IDE view"
	for p in s.ide.panes do if tree_pane(&s.session_tree, p.id) != nil do return "duplicate pane id across sets"
	if why := tree_check(s, &s.session_tree); why != "" do return why
	return tree_check(s, &s.ide)
}

tree_check :: proc(os: ^Open_Session, s: ^Pane_Tree) -> string {
	if len(s.panes) == 0 do return ""
	if len(s.panes) > PANES_MAX do return fmt.tprintf("%d panes", len(s.panes))
	for p in s.panes {
		n := pane_tab_count(os, p.id)
		if n == 0 do return fmt.tprintf("pane %d has no tab", p.id)
		owner := pane_of_tab(os, p.active)
		if owner == nil || owner.id != p.id do return fmt.tprintf("pane %d shows tab %d, not one of its own", p.id, p.active)
	}
	fp := tree_pane(s, s.focused_pane)
	if fp == nil do return "no focused pane"
	if s.root < 0 || s.root >= len(s.nodes) || s.nodes[s.root].parent != -1 do return "bad root"
	leaves := 0
	for n, i in s.nodes {
		if n.leaf {
			leaves += 1
			if tree_pane(s, n.pane) == nil do return fmt.tprintf("leaf %d: no pane %d", i, n.pane)
			continue
		}
		if n.a < 0 || n.a >= len(s.nodes) || n.b < 0 || n.b >= len(s.nodes) do return fmt.tprintf("split %d: bad children", i)
		if s.nodes[n.a].parent != i || s.nodes[n.b].parent != i do return fmt.tprintf("split %d: children's parent", i)
		if n.ratio < RATIO_MIN || n.ratio > 1 - RATIO_MIN do return fmt.tprintf("split %d: ratio %v", i, n.ratio)
	}
	if leaves != len(s.panes) || len(pane_leaf_order(s)) != len(s.panes) do return "leaves are not the panes"
	for p, i in s.panes do if p.slot != i do return fmt.tprintf("pane %d: slot %d at %d", p.id, p.slot, i)
	return ""
}

// At a command boundary: the Deck may have no current session; a selected one can be
// remote (cur_view, not cur). Tab ids identify tabs across the whole workspace.
workspace_panes_check :: proc() -> string {
	if state.current_session != 0 && cur_view() == nil do return fmt.tprintf("no current session %d", state.current_session)
	seen := make(map[u64]bool, context.temp_allocator)
	for &s in state.open_sessions {
		active := false
		for tab in s.tabs {
			if tab.id in seen do return fmt.tprintf("tab %d twice", tab.id)
			seen[tab.id] = true
			if tab.id == s.active_tab do active = true
		}
		if why := session_check(&s); why != "" do return fmt.tprintf("panes of session %d: %s", s.id, why)
		// An implicit pane has no id, but any active tab still belongs to this session.
		if len(s.panes) == 0 && s.focused_pane != 0 do return fmt.tprintf("session %d: no pane %d", s.id, s.focused_pane)
		if s.active_tab != 0 && !active do return fmt.tprintf("session %d: no tab %d", s.id, s.active_tab)
	}
	return ""
}

// The least sizes along split node n's direction of its two children (min_w or min_h per pane,
// dividers between them).
pane_split_mins :: proc(s: ^Pane_Tree, n: int, divider, min_w, min_h: f32) -> (a, b: f32) {
	node := s.nodes[n]
	across := node.dir == .Right
	m := across ? min_w : min_h
	return node_min(s, node.a, across, divider, m), node_min(s, node.b, across, divider, m)
}

// The share split node n gives child a in `total` px (its size less the divider): its ratio, kept
// so neither side is under its minimum when there is room for both, as pane_rects does.
pane_split_share :: proc(s: ^Pane_Tree, n: int, ratio, total, scale: f32) -> f32 {
	if total <= 0 do return ratio
	div, mw, mh := pane_mins(scale)
	ma, mb := pane_split_mins(s, n, div, mw, mh)
	la := total * ratio
	if total >= ma + mb do la = clamp(la, ma, total - mb)
	return la / total
}

// Pane p has the keyboard: its session's focused pane (or the implicit one). A field in another
// pane's bars shows as static text; a click there focuses that pane first (ui_panes.odin).
pane_keys :: proc(p: ^Pane) -> bool {
	fp := focused_pane()
	return p != nil && fp != nil && p.id == fp.id
}

// The terminals the current session's panes show (drawn this frame). Temp-allocated.
terms_on_screen :: proc() -> []^Term {
	out := make([dynamic]^Term, context.temp_allocator)
	s := cur()
	if s == nil do return out[:]
	for &p in visible_tree(s).panes do if !pane_zoom_hidden(s, p.id) do if t := pane_term(&p); t != nil do append(&out, t)
	return out[:]
}

// The least size of s's whole tree along one axis (across: widths) with pane `grow` split that way
// (two panes and a divider where it is), min_w or min_h per pane: what the centre needs for it.
pane_room_need :: proc(s: ^Pane_Tree, grow: u64, across: bool, divider, min_w, min_h: f32) -> f32 {
	if s == nil || len(s.nodes) == 0 do return across ? 2 * min_w + divider : 2 * min_h + divider
	walk :: proc(s: ^Pane_Tree, n: int, grow: u64, across: bool, div, m: f32) -> f32 {
		node := s.nodes[n]
		if node.leaf do return node.pane == grow ? 2 * m + div : m
		a, b := walk(s, node.a, grow, across, div, m), walk(s, node.b, grow, across, div, m)
		if (node.dir == .Right) == across do return a + div + b
		return max(a, b)
	}
	return walk(s, s.root, grow, across, divider, across ? min_w : min_h)
}

when ODIN_TEST {
// Pure read-only structural invariant deepening session_check(s): checks unique non-zero
// tab/pane/node ids, exact 2*L-1 full binary tree reachability & acyclicity, leaf order matching
// s.panes, clean pane_mru (no duplicates or unknown panes), and valid zoomed_pane.
// Performs zero disk I/O and mutates no state; uses context.temp_allocator scratch only.
panes_tree_check :: proc(s: ^Open_Session) -> string {
	if s == nil do return "nil session"
	if why := session_check(s); why != "" do return why
	seen_tabs := make(map[u64]bool, len(s.tabs), context.temp_allocator)
	for tab in s.tabs {
		if tab.id == 0 do return "tab with zero id"
		if seen_tabs[tab.id] do return fmt.tprintf("duplicate tab id %d", tab.id)
		seen_tabs[tab.id] = true
	}
	if why := tree_shape_check(&s.session_tree); why != "" do return why
	return tree_shape_check(&s.ide)
}

tree_shape_check :: proc(s: ^Pane_Tree) -> string {
	if len(s.panes) == 0 do return ""

	n_panes := len(s.panes)
	if len(s.nodes) != 2 * n_panes - 1 {
		return fmt.tprintf("expected %d layout nodes for %d panes, got %d", 2 * n_panes - 1, n_panes, len(s.nodes))
	}

	seen_panes := make(map[u64]bool, n_panes, context.temp_allocator)
	for p in s.panes {
		if p.id == 0 do return "pane with zero id"
		if seen_panes[p.id] do return fmt.tprintf("duplicate pane id %d", p.id)
		seen_panes[p.id] = true
	}

	visited := make([]bool, len(s.nodes), context.temp_allocator)
	seen_nodes := make(map[u64]bool, len(s.nodes), context.temp_allocator)
	walk :: proc(s: ^Pane_Tree, idx, expected_parent: int, visited: []bool, seen_nodes: ^map[u64]bool) -> string {
		if idx < 0 || idx >= len(s.nodes) do return fmt.tprintf("node index %d out of range", idx)
		if visited[idx] do return fmt.tprintf("cycle or shared child at node %d", idx)
		visited[idx] = true
		n := s.nodes[idx]
		if n.parent != expected_parent do return fmt.tprintf("node %d parent=%d, expected %d", idx, n.parent, expected_parent)
		if n.id == 0 do return fmt.tprintf("node %d has zero id", idx)
		if seen_nodes[n.id] do return fmt.tprintf("duplicate node id %d", n.id)
		seen_nodes[n.id] = true
		if n.leaf {
			if n.id != n.pane do return fmt.tprintf("leaf %d id %d != pane %d", idx, n.id, n.pane)
			return ""
		}
		if n.a == n.b do return fmt.tprintf("split %d has identical children %d", idx, n.a)
		if err := walk(s, n.a, idx, visited, seen_nodes); err != "" do return err
		return walk(s, n.b, idx, visited, seen_nodes)
	}
	if err := walk(s, s.root, -1, visited, &seen_nodes); err != "" do return err
	for v, i in visited do if !v do return fmt.tprintf("unreachable orphan layout node %d", i)

	order := pane_leaf_order(s)
	if len(order) != n_panes do return "leaf order count mismatch"
	for id, i in order do if s.panes[i].id != id {
		return fmt.tprintf("pane[%d]=%d disagrees with leaf order %d", i, s.panes[i].id, id)
	}

	seen_mru := make(map[u64]bool, len(s.pane_mru), context.temp_allocator)
	for id in s.pane_mru {
		if !seen_panes[id] do return fmt.tprintf("pane_mru references unknown pane %d", id)
		if seen_mru[id] do return fmt.tprintf("duplicate pane %d in pane_mru", id)
		seen_mru[id] = true
	}

	if s.zoomed_pane != 0 {
		if n_panes <= 1 || !seen_panes[s.zoomed_pane] {
			return fmt.tprintf("invalid zoomed_pane %d with %d panes", s.zoomed_pane, n_panes)
		}
	}
	return ""
}
}

