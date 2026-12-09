package main

// The Files tab's checkout switcher (worktrees.odin has the model): a button
// under the project's name showing branch-first which checkout the tree shows
// ("main · main", "feature · worktree"), and its searchable virtualized picker
// (ui_picker.odin): the repository's checkouts (main first) with their state,
// then local branches without a checkout. Picking a checkout shows it in the
// tree (files_set_root); each row's "…" (or right-click / →) opens its actions
// (Menu_Worktree in ui_sidebar.odin). Branches are listed, never checked out here.

import "core:fmt"
import "core:strings"
import "core:time"
import "core"
import clay "../build/clay-odin"

WT_SWITCH_H   :: BUTTON_H // the switcher's button
WT_MENU_W     :: 320
WT_MENU_W_MAX :: 460

Wt_Menu :: struct {
	anchor: [4]f32, // framebuffer px bounding box of wt_switch button
	sig:    u64,    // last rendered worktree/branch/badge signature
}
wt_menu: Wt_Menu

wt_menu_is_open :: proc() -> bool {
	return picker_is(.Worktrees)
}

// A worktree row's context menu (ui_sidebar.odin draws it).
Menu_Worktree :: struct {
	path:   string, // owned; "" = a branch without a checkout
	branch: string, // owned
}

// The repository of the Files tab's project and the folder its tree shows
// (nil: not in git). counts: see wt_repo_for.
wt_current :: proc(counts := true) -> (r: ^core.Wt_Repo, root: string) {
	base := core.files_base()
	if base == "" do return nil, ""
	return core.wt_repo_for(base, counts), core.files_root_for(base)
}

// A piece of state shown after a name: its text and colour.
Wt_Badge :: struct {
	text: string,
	col:  core.Rgba,
}

// A checkout's state: ahead/behind, changed files, merged, gone, locked.
wt_checkout_badges :: proc(c: core.Wt_Checkout) -> []Wt_Badge {
	th := theme()
	out := make([dynamic]Wt_Badge, context.temp_allocator)
	switch core.wt_cleanup_phase(c.path) {
	case "checking": append(&out, Wt_Badge{"Checking…", th.text_muted})
	case "removing": append(&out, Wt_Badge{"Removing…", th.text_muted})
	}
	if e := core.wt_cleanup_error(c.path); e != "" do append(&out, Wt_Badge{fmt.tprintf("⚠ %s", e), th.error})
	if c.missing || c.prunable do append(&out, Wt_Badge{c.missing ? "⚠ missing" : "⚠ prunable", th.error})
	if c.ahead > 0 do append(&out, Wt_Badge{fmt.tprintf("↑%d", c.ahead), th.text_secondary})
	if c.behind > 0 do append(&out, Wt_Badge{fmt.tprintf("↓%d", c.behind), th.text_secondary})
	if c.dirty > 0 do append(&out, Wt_Badge{fmt.tprintf("● %d", c.dirty), th.waiting})
	if c.merged do append(&out, Wt_Badge{"✓ merged", th.done})
	if c.locked do append(&out, Wt_Badge{"locked", th.text_muted})
	return out[:]
}

// A branch's state against the default branch, and its last commit's age.
wt_branch_badges :: proc(b: core.Wt_Branch) -> []Wt_Badge {
	th := theme()
	out := make([dynamic]Wt_Badge, context.temp_allocator)
	if b.ahead > 0 do append(&out, Wt_Badge{fmt.tprintf("↑%d", b.ahead), th.text_secondary})
	if b.behind > 0 do append(&out, Wt_Badge{fmt.tprintf("↓%d", b.behind), th.text_secondary})
	if b.merged do append(&out, Wt_Badge{"✓ merged", th.done})
	if b.date > 0 do append(&out, Wt_Badge{core.ago(time.unix(b.date, 0)), th.text_muted})
	return out[:]
}

@(private = "file")
wt_badges_summary :: proc(bs: []Wt_Badge) -> (text: string, col: core.Rgba) {
	if len(bs) == 0 do return "", {}
	th := theme()
	b := strings.builder_make(context.temp_allocator)
	col = bs[0].col
	for item, i in bs {
		if i > 0 do strings.write_string(&b, "  ")
		strings.write_string(&b, item.text)
		// Highlight error > dirty > merged over plain secondary/muted.
		if item.col == th.error {
			col = th.error
		} else if item.col == th.waiting && col != th.error {
			col = th.waiting
		} else if item.col == th.done && col != th.error && col != th.waiting {
			col = th.done
		}
	}
	return strings.to_string(b), col
}

@(private = "file")
wt_checkout_tip :: proc(r: ^core.Wt_Repo, c: core.Wt_Checkout) -> string {
	if c.missing do return fmt.tprintf("%s is gone (git worktree prune drops it)", core.fs_display(c.path))
	if !core.wt_switchable_base(core.files_base()) do return fmt.tprintf("%s · the tree shows a checkout only for a project at its repository's top folder", core.fs_display(c.path))
	vs := c.upstream != "" && !c.gone ? c.upstream : r.default_branch
	if c.main && c.upstream == "" do return core.fs_display(c.path)
	return fmt.tprintf("%s · ahead/behind %s", core.fs_display(c.path), vs)
}

@(private = "file")
wt_branch_tip :: proc(b: core.Wt_Branch) -> string {
	if b.subject != "" do return fmt.tprintf("%s: %s", b.name, b.subject)
	return b.name
}

// The switcher's label: branch first so narrow sidebars never clip the branch name
// (e.g. "feature · worktree", "main · main").
wt_switch_label :: proc(r: ^core.Wt_Repo, root: string) -> string {
	if c := core.wt_checkout(r, root); c != nil {
		kind := c.main ? "main" : "worktree"
		return fmt.tprintf("%s · %s", core.wt_branch_label(c^), kind)
	}
	return core.wt_where(root).linked ? "worktree" : "main"
}

// ---- layout ----

// The button under the Files header (only in a git repository).
wt_switcher :: proc(row_w: f32) {
	open := wt_menu_is_open()
	r, root := wt_current(counts = open)
	if r == nil {
		if open do picker_close()
		return
	}
	th := theme()
	id := clay.ID("wt_switch")
	hovered := ui_hover == Hit(Hit_Files{what = .Switcher})
	bg, em := overlay(id, open, hovered)
	label := wt_switch_label(r, root)
	room := max(row_w - px(2 * PAD_ROW + ICON_SIZE_SM + 2 * GAP_INLINE + ICON_SIZE_SM), px(24))
	if clay.UI(id)({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(WT_SWITCH_H))}, padding = {pu(PAD_ROW), pu(PAD_ROW), 0, 0}, childGap = pu(GAP_INLINE), childAlignment = {y = .Center}},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		icon(.Branch, mix(th.text_muted, th.text_secondary, em), ICON_SIZE_SM)
		clay.TextDynamic(clip(label, room), txt_single(mix(th.text_secondary, th.text, em)))
		spacer()
		icon(.Chevron_Down, th.text_muted, ICON_SIZE_SM)
	}
	if d := clay.GetElementData(id); d.found && (d.boundingBox.width > 0 || d.boundingBox.height > 0) {
		b := d.boundingBox
		wt_menu.anchor = {b.x, b.y, b.width, b.height}
	}
}

// ---- picker wiring ----

wt_picker_options :: proc(r: ^core.Wt_Repo, root: string) -> []Picker_Option {
	opts := make([dynamic]Picker_Option, 0, len(r.checkouts) + len(r.branches), context.temp_allocator)
	wt_group := r.loaded ? "Worktrees" : "Worktrees (reading git…)"
	for c in r.checkouts {
		badge_txt, badge_col := wt_badges_summary(wt_checkout_badges(c))
		branch_lbl := core.wt_branch_label(c)
		disp_path := core.fs_display(c.path)
		append(&opts, Picker_Option{
			id           = fmt.tprintf("c:%s", c.path),
			label        = branch_lbl,
			detail       = fmt.tprintf("%s · %s", core.wt_kind(c), disp_path),
			group        = wt_group,
			badge        = badge_txt,
			badge_col    = badge_col,
			search_extra = fmt.tprintf("%s %s %s", branch_lbl, core.wt_kind(c), disp_path),
			tip          = wt_checkout_tip(r, c),
			checked      = c.path == root,
			has_more     = true,
			two_line     = true,
		})
	}
	br_group := fmt.tprintf("Branches without a worktree · vs %s", r.default_branch != "" ? r.default_branch : "?")
	for b in r.branches {
		if b.checkout do continue
		badge_txt, badge_col := wt_badges_summary(wt_branch_badges(b))
		append(&opts, Picker_Option{
			id           = fmt.tprintf("b:%s", b.name),
			label        = b.name,
			detail       = b.subject != "" ? b.subject : "branch (no worktree)",
			group        = br_group,
			badge        = badge_txt,
			badge_col    = badge_col,
			search_extra = fmt.tprintf("%s %s", b.name, b.subject),
			tip          = wt_branch_tip(b),
			icon         = .Branch,
			has_more     = true,
			two_line     = true,
		})
	}
	return opts[:]
}

// Computes a change signature over repo state, root, and checkout/branch badges so async
// dirty/ahead/behind/merged/cleanup updates refresh the open picker while preserving scroll.
wt_picker_sig :: proc(r: ^core.Wt_Repo, root: string) -> u64 {
	h: u64 = 14695981039346656037
	mix_u64 :: proc(h: ^u64, v: u64) {
		h^ = (h^ ~ v) * 1099511628211
	}
	mix_str :: proc(h: ^u64, s: string) {
		mix_u64(h, u64(len(s)))
		for i in 0 ..< len(s) do mix_u64(h, u64(s[i]))
	}
	mix_u64(&h, r.loaded ? 1 : 0)
	mix_str(&h, r.err)
	mix_str(&h, r.default_branch)
	mix_str(&h, root)
	mix_u64(&h, u64(len(r.checkouts)))
	for c in r.checkouts {
		mix_str(&h, c.path)
		mix_str(&h, c.branch)
		mix_u64(&h, u64(c.ahead) | (u64(c.behind) << 16) | (u64(c.dirty) << 32))
		flags: u64 = (c.merged ? 1 : 0) | (c.missing ? 2 : 0) | (c.prunable ? 4 : 0) | (c.locked ? 8 : 0) | (c.main ? 16 : 0) | (c.bare ? 32 : 0) | (c.gone ? 64 : 0)
		mix_u64(&h, flags)
		mix_str(&h, core.wt_cleanup_phase(c.path))
		mix_str(&h, core.wt_cleanup_error(c.path))
	}
	mix_u64(&h, u64(len(r.branches)))
	for b in r.branches {
		mix_str(&h, b.name)
		mix_u64(&h, (b.checkout ? 1 : 0) | (b.merged ? 2 : 0))
		mix_u64(&h, u64(b.ahead) | (u64(b.behind) << 16))
		mix_u64(&h, u64(b.date))
		mix_str(&h, b.subject)
	}
	return h
}

wt_menu_toggle :: proc() {
	if wt_menu_is_open() {
		wt_menu_close()
		return
	}
	r, root := wt_current(counts = true)
	if r == nil do return
	anchor := wt_menu.anchor
	if anchor == {} do anchor = anchor_of(clay.ID("wt_switch"), app.pointer)
	opts := wt_picker_options(r, root)
	wt_menu.sig = wt_picker_sig(r, root)
	on_pick :: proc(opt_id: string, _: bool, at: [2]f32, _: rawptr) {
		wt_picker_pick(opt_id, at)
	}
	on_more :: proc(opt_id: string, at: [2]f32, _: rawptr) {
		wt_picker_actions(opt_id, at)
	}
	on_sync :: proc(_: rawptr) -> bool {
		return wt_picker_sync()
	}
	picker_open_with({
		mode           = .Single,
		kind           = .Worktrees,
		cb             = {on_pick = on_pick, on_more = on_more, on_sync = on_sync},
		anchor         = anchor,
		searchable     = true,
		two_line       = true,
		placeholder    = "Filter worktrees & branches…",
		empty_text     = "No matching worktrees or branches",
		error_note     = r.err,
		min_w          = WT_MENU_W,
		max_w          = WT_MENU_W_MAX,
		row_id_prefix  = "wtrow",
		more_id_prefix = "wtmore",
	}, opts)
}

wt_menu_close :: proc() {
	if !wt_menu_is_open() do return
	picker_close()
}

// Keeps the open worktrees picker synced with live git scans and closes it if Files tab hides.
wt_picker_sync :: proc() -> bool {
	if !files_shown() {
		picker_close()
		return false
	}
	r, root := wt_current(counts = true)
	if r == nil {
		picker_close()
		return false
	}
	sig := wt_picker_sig(r, root)
	if sig != wt_menu.sig {
		wt_menu.sig = sig
		picker_replace_options(wt_picker_options(r, root), r.err)
	}
	return true
}

// A row picked: a checkout shows in the tree; a branch opens its actions.
wt_picker_pick :: proc(opt_id: string, at: [2]f32) {
	r, _ := wt_current()
	if r == nil do return
	if strings.has_prefix(opt_id, "b:") {
		wt_picker_actions(opt_id, at)
		return
	}
	if !strings.has_prefix(opt_id, "c:") do return
	path := opt_id[2:]
	c := core.wt_checkout(r, path)
	if c == nil || c.missing || c.bare do return
	// A project in a subfolder of its repository shows none of its other checkouts
	// (the core refuses: wt_sibling_err): open the row's actions instead.
	if !core.wt_switchable_base(core.files_base()) {
		wt_picker_actions(opt_id, at)
		return
	}
	ui_do(core.Files_Set_Root{base = core.files_base(), path = c.path})
}

// Row actions (the context menu) at `at` (framebuffer px).
wt_picker_actions :: proc(opt_id: string, at: [2]f32) {
	r, _ := wt_current()
	if r == nil do return
	if strings.has_prefix(opt_id, "c:") {
		path := opt_id[2:]
		if c := core.wt_checkout(r, path); c != nil {
			menu_open(Menu_Worktree{path = c.path, branch = c.branch}, at)
		}
		return
	}
	if strings.has_prefix(opt_id, "b:") {
		branch := opt_id[2:]
		for b in r.branches {
			if b.name == branch && !b.checkout {
				menu_open(Menu_Worktree{branch = b.name}, at)
				return
			}
		}
	}
}

// A worktree row's actions: open a terminal or a session there, Reveal,
// copy its path or branch; Clean up for a merged, clean worktree.
wt_menu_items :: proc(t: Menu_Worktree, items: ^[dynamic]core.Menu_Item) {
	sep :: proc(items: ^[dynamic]core.Menu_Item) {append(items, core.Menu_Item{sep = true})}
	r, _ := wt_current()
	c := core.wt_checkout(r, t.path)
	if t.path != "" && c != nil && !c.missing && !c.bare {
		if cs := core.cur(); cs != nil && !cs.home do append(items, core.Menu_Item{label = "Open terminal here", cmd = core.New_Shell_Tab{session = cs.id, cwd = t.path}})
		if p := files_project(); p != nil {
			// a session in the checkout: the installed harnesses' picker (harness.odin; pi: a worktree
			// session, Claude: a Claude-only session kept with the project's)
			append(items, core.Menu_Item{label = "New session here", picker = core.Menu_New_Session{project_id = p.id, cwd = t.path}})
		}
		if cs := core.cur(); cs != nil && !cs.home do append(items, core.Menu_Item{label = "Show changes", cmd = core.Changes_Open{session = cs.id, path = t.path}})
		append(items, core.Menu_Item{label = "Reveal in Finder", cmd = core.Reveal_In_Finder{path = t.path}})
		sep(items)
	}
	if t.path != "" do append(items, core.Menu_Item{label = "Copy path", copy = t.path})
	if t.branch != "" do append(items, core.Menu_Item{label = "Copy branch name", copy = t.branch})
	if c != nil && core.wt_cleanable(r, c^) {
		sep(items)
		append(items, core.Menu_Item{label = "Clean up…", cmd = core.Worktree_Cleanup{path = t.path}})
	}
}

// The project of the Files tab: the session on screen's, else the selected one.
files_project :: proc() -> ^core.Project {
	if cs := core.cur(); cs != nil && !cs.home do return core.find_project(cs.project_id)
	if p := core.find_project(state.selected_project); p != nil && p.machine == 0 do return p
	return nil
}

// Tooltips of the switcher button.
wt_tip :: proc(h: Hit_Files) -> (label, keys: string) {
	if h.what == .Switcher do return "Worktrees and branches of this repository", ""
	return "", ""
}
