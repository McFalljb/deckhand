package main

// Unit tests for src/ui_picker.odin and all migrated picker surfaces:
//   - Fuzzy filtering, multi-word scoring, ranking & match bitmask
//   - Provider grouping (250+ models, empty search & grouped search results)
//   - Virtualization with 300 items (O(visible) Clay elements + scroll_thumb + smooth wheel scroll)
//   - Single-select keyboard nav (↑/↓/PgUp/PgDn/Home/End/Enter/Esc) & auto-search threshold (>= 8)
//   - allow_custom sticky footer ("Use custom: <query>")
//   - Multi-select toggle (Space/click without closing), All/Clear presets, Apply/Enter/Esc
//   - Modal Z-order over Job Sheet (Z_MODAL_POPOVER, Esc precedence, focused_field, mod_prompt layering)
//   - Worktree branch-first label ("<branch> · main", "<branch> · worktree") & scrollable long branch list
//   - Removal of 40-project Job Owner cap, 12-row Skill Scope cap, and 12-skill Subagent Skills cap
//   - Mod .Pick prompt search filter + virtualization for long option lists
//   - Heap memory hygiene across open/reopen/close cycles (no dangling pointers or leaks)

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
picker_test_type :: proc(s: string) {
	for r in s {
		kd := sapp.Event{type = .KEY_DOWN, key_code = .A}
		_ = picker_event(&kd)
		ch := sapp.Event{type = .CHAR, char_code = u32(r)}
		_ = picker_event(&ch)
	}
}

@(private = "file")
picker_test_key :: proc(code: sapp.Keycode, mods: u32 = 0) -> bool {
	ev := sapp.Event{type = .KEY_DOWN, key_code = code, modifiers = mods}
	return picker_event(&ev)
}

@(test)
ui_picker_fuzzy_ranking_and_provider_grouping :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer picker_destroy()

	opts := [?]Picker_Option{
		{id = "", label = "pi's default"},
		{id = "anthropic/claude-haiku-4-5", label = "claude-haiku-4-5", group = "anthropic", search_extra = "anthropic/claude-haiku-4-5"},
		{id = "anthropic/claude-sonnet-4-5", label = "claude-sonnet-4-5", group = "anthropic", search_extra = "anthropic/claude-sonnet-4-5"},
		{id = "antigravity/gemini-3-pro", label = "gemini-3-pro", group = "antigravity", search_extra = "antigravity/gemini-3-pro"},
		{id = "claude-bridge/claude-opus-4-6", label = "claude-opus-4-6", group = "claude-bridge", search_extra = "claude-bridge/claude-opus-4-6"},
		{id = "openai-codex/gpt-5.4", label = "gpt-5.4", group = "openai-codex", search_extra = "openai-codex/gpt-5.4"},
	}

	picker_open_with({
		mode       = .Single,
		anchor     = {100, 100, 200, 28},
		searchable = true,
	}, opts[:])

	testing.expect(t, picker_open(), "picker opened")
	testing.expect(t, picker_searchable(), "searchable enabled")

	// Empty query: 1 ungrouped + 4 provider headers + 5 models = 10 rows.
	testing.expect_value(t, len(picker.rows), 10)
	headers := 0
	for r in picker.rows do if r.kind == .Group_Header do headers += 1
	testing.expect_value(t, headers, 4)
	testing.expect_value(t, picker.rows[0].kind, Picker_Row_Kind.Option)
	testing.expect_value(t, picker.rows[1].kind, Picker_Row_Kind.Group_Header)

	// Fuzzy search "sonnet" matches anthropic/claude-sonnet-4-5 under anthropic header with highlight bitmask.
	picker_test_type("sonnet")
	testing.expect_value(t, len(picker.rows), 2)
	testing.expect_value(t, picker.rows[0].kind, Picker_Row_Kind.Group_Header)
	testing.expect_value(t, picker.options[picker.rows[0].opt_idx].group, "anthropic")
	testing.expect_value(t, picker.rows[1].kind, Picker_Row_Kind.Option)
	testing.expect_value(t, picker.options[picker.rows[1].opt_idx].id, "anthropic/claude-sonnet-4-5")
	testing.expect(t, picker.rows[1].match_mask != 0, "matched rune bitmask populated")

	// Multi-word search "codex 5.4" matches across group + label.
	tf_set(&picker.search, "")
	picker_rebuild_rows()
	picker_test_type("codex 5.4")
	testing.expect_value(t, len(picker.rows), 2)
	testing.expect_value(t, picker.options[picker.rows[1].opt_idx].id, "openai-codex/gpt-5.4")

	// Multi-group match "claude" keeps provider grouping (anthropic + claude-bridge).
	tf_set(&picker.search, "")
	picker_rebuild_rows()
	picker_test_type("claude")
	grp_count := 0
	opt_count := 0
	for r in picker.rows {
		if r.kind == .Group_Header do grp_count += 1
		else do opt_count += 1
	}
	testing.expect_value(t, grp_count, 2)
	testing.expect_value(t, opt_count, 3)
}

@(test)
ui_picker_virtualization_300_items_and_scroll :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1
	defer picker_destroy()

	provs := [4]string{"anthropic", "antigravity", "claude-bridge", "openai-codex"}
	opts := make([dynamic]Picker_Option, 0, 300, context.temp_allocator)
	for i in 0 ..< 300 {
		p := provs[i / 75]
		id := fmt.tprintf("%s/model-%03d", p, i)
		append(&opts, Picker_Option{
			id           = id,
			label        = fmt.tprintf("model-%03d", i),
			group        = p,
			search_extra = id,
		})
	}

	picker_open_with({
		mode       = .Single,
		anchor     = {120, 80, 240, 28},
		searchable = true,
	}, opts[:])

	cmds := ui_layout(1280, 860)
	testing.expect(t, cmds.length > 0, "layout produced render commands")
	testing.expect(t, clay.GetElementData(clay.ID("picker")).found, "picker laid out")
	testing.expect(t, clay.GetElementData(clay.ID("picker_thumb")).found, "scrollbar thumb drawn for 300 items")

	// Virtualization: only visible slice is emitted, far fewer than 300 rows.
	vis_count := picker.last_vis - picker.first_vis
	testing.expectf(t, vis_count > 0 && vis_count < 25, "expected O(visible) rows, got %d of %d", vis_count, len(picker.rows))
	testing.expect(t, !clay.GetElementData(clay.ID("picker_row", 200)).found, "off-screen row 200 not emitted to Clay")

	// Smooth scroll moves viewport downward and clamps cleanly.
	b := picker.box_rect
	scroll_ev := sapp.Event{
		type     = .MOUSE_SCROLL,
		mouse_x  = b[0] + b[2] * 0.5,
		mouse_y  = b[1] + b[3] * 0.5,
		scroll_y = -6,
	}
	testing.expect(t, picker_event(&scroll_ev), "wheel scroll handled")
	testing.expect(t, picker.scroll > 0, "scroll offset advanced downward")
	_ = ui_layout(1280, 860)
	testing.expect(t, picker.first_vis > 0, "virtualized first_vis advanced after scroll")

	// Keyboard End jumps to last selectable item (model-299) and scrolls viewport to bottom.
	testing.expect(t, picker_test_key(.END), "End handled")
	testing.expect_value(t, picker.options[picker.rows[picker.selected_row].opt_idx].id, "openai-codex/model-299")
	testing.expect(t, picker.scroll > 1000, "scrolled near bottom on End")

	// Keyboard Home jumps back to first selectable item (model-000) and scrolls to top.
	testing.expect(t, picker_test_key(.HOME), "Home handled")
	testing.expect_value(t, picker.options[picker.rows[picker.selected_row].opt_idx].id, "anthropic/model-000")
	testing.expect(t, picker.scroll == 0, "scrolled back to top on Home")

	// PgDn / PgUp move by page and stay on selectable rows (never landing on group header).
	testing.expect(t, picker_test_key(.PAGE_DOWN), "PgDn handled")
	pg_row := picker.selected_row
	testing.expect(t, pg_row > 1, "PgDn moved downward")
	testing.expect_value(t, picker.rows[pg_row].kind, Picker_Row_Kind.Option)
	testing.expect(t, picker_test_key(.PAGE_UP), "PgUp handled")
	testing.expect(t, picker.selected_row < pg_row, "PgUp moved upward")
	testing.expect_value(t, picker.rows[picker.selected_row].kind, Picker_Row_Kind.Option)
}

@(test)
ui_picker_single_select_keyboard_and_allow_custom :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer picker_destroy()

	Pick_Cap :: struct {
		picked_id: string,
		is_custom: bool,
		cancelled: bool,
		picks:     int,
	}
	cap: Pick_Cap
	on_pick := proc(id: string, is_custom: bool, _: [2]f32, ud: rawptr) {
		c := (^Pick_Cap)(ud)
		delete(c.picked_id)
		c.picked_id = strings.clone(id)
		c.is_custom = is_custom
		c.picks += 1
	}
	on_cancel := proc(ud: rawptr) {
		c := (^Pick_Cap)(ud)
		c.cancelled = true
	}
	defer delete(cap.picked_id)

	// 1. Short non-searchable list (< 8 items): auto-search stays off; ↑/↓/Enter commits.
	short_opts := [?]Picker_Option{
		{id = "low", label = "Low"},
		{id = "med", label = "Medium", disabled = true},
		{id = "high", label = "High"},
	}
	picker_open_with({
		mode   = .Single,
		cb     = {user_data = &cap, on_pick = on_pick, on_cancel = on_cancel},
		anchor = {10, 10, 140, 28},
	}, short_opts[:])
	testing.expect(t, !picker_searchable(), "< 8 options without searchable=true hides search bar")
	testing.expect_value(t, picker.selected_row, 0)
	// Down skips disabled row "med" and lands on "high".
	_ = picker_test_key(.DOWN)
	testing.expect_value(t, picker.selected_row, 2)
	// Up skips disabled row back to "low".
	_ = picker_test_key(.UP)
	testing.expect_value(t, picker.selected_row, 0)
	// Down -> Enter commits "high".
	_ = picker_test_key(.DOWN)
	_ = picker_test_key(.ENTER)
	testing.expect(t, !picker_open(), "closed after Enter")
	testing.expect_value(t, cap.picked_id, "high")
	testing.expect(t, !cap.is_custom, "standard option not custom")

	// 2. allow_custom: typing non-matching value shows custom footer and commits on Enter.
	picker_open_with({
		mode         = .Single,
		cb           = {user_data = &cap, on_pick = on_pick, on_cancel = on_cancel},
		anchor       = {10, 10, 200, 28},
		searchable   = true,
		allow_custom = true,
	}, short_opts[:])
	testing.expect(t, !picker_custom_row_shown(), "custom footer hidden when query empty")
	picker_test_type("low")
	testing.expect(t, !picker_custom_row_shown(), "custom footer hidden on exact match")
	tf_set(&picker.search, "")
	picker_rebuild_rows()
	picker_test_type("myprov/custom-model")
	testing.expect(t, picker_custom_row_shown(), "custom footer shown when query does not match exactly")
	testing.expect_value(t, picker.selected_row, -2)
	_ = picker_test_key(.ENTER)
	testing.expect(t, !picker_open(), "closed after custom Enter")
	testing.expect_value(t, cap.picked_id, "myprov/custom-model")
	testing.expect(t, cap.is_custom, "committed with is_custom=true")

	// 3. Esc cancels without calling on_pick.
	prev_picks := cap.picks
	picker_open_with({
		mode       = .Single,
		cb         = {user_data = &cap, on_pick = on_pick, on_cancel = on_cancel},
		anchor     = {10, 10, 200, 28},
		searchable = true,
	}, short_opts[:])
	_ = picker_test_key(.ESCAPE)
	testing.expect(t, !picker_open(), "closed on Esc")
	testing.expect(t, cap.cancelled, "on_cancel invoked")
	testing.expect_value(t, cap.picks, prev_picks)
}

@(test)
ui_picker_multi_select_toggle_presets_apply_and_cancel :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer picker_destroy()

	Multi_Cap :: struct {
		applied:   [dynamic]string,
		applies:   int,
		cancelled: bool,
	}
	cap: Multi_Cap
	defer {
		for s in cap.applied do delete(s)
		delete(cap.applied)
	}
	on_apply := proc(ids: []string, ud: rawptr) {
		c := (^Multi_Cap)(ud)
		for s in c.applied do delete(s)
		clear(&c.applied)
		for s in ids do append(&c.applied, strings.clone(s))
		c.applies += 1
	}
	on_cancel := proc(ud: rawptr) {
		(^Multi_Cap)(ud).cancelled = true
	}

	opts := make([dynamic]Picker_Option, 0, 20, context.temp_allocator)
	for i in 0 ..< 20 {
		append(&opts, Picker_Option{
			id      = fmt.tprintf("item-%02d", i),
			label   = fmt.tprintf("Item %02d", i),
			checked = i == 0,
		})
	}

	picker_open_with({
		mode       = .Multi,
		cb         = {user_data = &cap, on_apply = on_apply, on_cancel = on_cancel},
		anchor     = {40, 40, 260, 28},
		searchable = true,
	}, opts[:])

	testing.expect(t, picker_open(), "multi picker open")
	testing.expect_value(t, picker_checked_count(), 1)
	testing.expect_value(t, len(picker.presets), 2) // default All, Clear

	// Down -> Space toggles item-01 WITHOUT closing popover.
	_ = picker_test_key(.DOWN)
	_ = picker_test_key(.SPACE)
	testing.expect(t, picker_open(), "Space keeps multi-select picker open")
	testing.expect_value(t, picker_checked_count(), 2)

	// Space again unchecks item-01.
	_ = picker_test_key(.SPACE)
	testing.expect_value(t, picker_checked_count(), 1)

	// Preset "All" checks all 20 items.
	picker_run_preset(0)
	testing.expect_value(t, picker_checked_count(), 20)

	// Preset "Clear" unchecks all items.
	picker_run_preset(1)
	testing.expect_value(t, picker_checked_count(), 0)

	// Check item-00 and item-15 (past old 12-item cap!) then Enter commits and closes.
	_ = picker_test_key(.HOME)
	_ = picker_test_key(.SPACE)
	picker_test_type("item-15")
	_ = picker_test_key(.DOWN) // activates nav_active on matched row
	_ = picker_test_key(.SPACE)
	testing.expect_value(t, picker_checked_count(), 2)
	_ = picker_test_key(.ENTER)
	testing.expect(t, !picker_open(), "Enter commits and closes multi-select")
	testing.expect_value(t, cap.applies, 1)
	testing.expect_value(t, len(cap.applied), 2)
	testing.expect_value(t, cap.applied[0], "item-00")
	testing.expect_value(t, cap.applied[1], "item-15")

	// Esc cancels without applying.
	picker_open_with({
		mode       = .Multi,
		cb         = {user_data = &cap, on_apply = on_apply, on_cancel = on_cancel},
		anchor     = {40, 40, 260, 28},
		searchable = true,
	}, opts[:])
	_ = picker_test_key(.SPACE)
	_ = picker_test_key(.ESCAPE)
	testing.expect(t, !picker_open(), "Esc closes multi-select")
	testing.expect(t, cap.cancelled, "on_cancel called on Esc")
	testing.expect_value(t, cap.applies, 1)
}

@(test)
ui_picker_modal_z_order_over_job_sheet_and_uncapped_owners :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1

	dir := fmt.aprintf("%s/dh-pkjs-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	notes := fmt.aprintf("%s/notes", dir)
	os.make_directory_all(notes)
	saved_settings := state.settings
	old_root := core.home_root
	core.home_root = dir
	defer {
		if picker_open() do picker_close()
		picker_destroy()
		if job_sheet_open() do core.run_command(core.Job_Sheet{open = false}, {kind = .UI})
		state.mod_prompt = {}
		mod_prompt_ui = {}
		core.jobs_reset()
		core.jobs_rows_free_all()
		state.projects = {}
		state.settings = saved_settings
		core.home_root = old_root
		os.remove_all(dir)
	}

	ui := core.Caller{kind = .UI}
	state.settings.home_dir = ""
	testing.expect(t, core.run_command(core.Set_Home_Dir{path = notes}, ui).ok)

	// Populate 55 local projects (> old SHEET_OWNER_MAX :: 40 cap!).
	projs := make([dynamic]core.Project, 0, 55, context.temp_allocator)
	for i in 0 ..< 55 {
		append(&projs, core.Project{
			id     = u64(7000 + i),
			group  = .Projects,
			name   = fmt.tprintf("owner-proj-%02d", i),
			cwd    = fmt.tprintf("/tmp/owner-proj-%02d", i),
			newest = time.Time{_nsec = i64(1000 + i)},
		})
	}
	state.projects = projs

	testing.expect(t, core.run_command(core.Job_Sheet{open = true}, ui).ok, "job sheet opened")
	// All 55 projects + Chats + None (at least 57 choices; old cap was 40!).
	testing.expectf(t, len(job_sheet.choices) >= 57, "expected >= 57 uncapped owner choices, got %d", len(job_sheet.choices))

	// Open Job Owner picker over Job Sheet -> Z_MODAL_POPOVER (30) > Z_MODAL (20).
	sheet_click({what = .Owner_Menu})
	testing.expect(t, picker_open() && picker_is(.Job_Owner), "job owner picker opened")
	testing.expect_value(t, z_for_popover(), Z_MODAL_POPOVER)
	testing.expect(t, overlay_active(), "overlay_active true while picker open")

	// focused_field() routes caret to picker_search_box, NOT hidden job_sheet field underneath!
	ff, tid, bid := focused_field()
	testing.expect(t, ff == &picker.search, "focused_field returns picker.search over job_sheet")
	testing.expect_value(t, tid, clay.ID("picker_search_text"))
	testing.expect_value(t, bid, clay.ID("picker_search_box"))

	// Layout renders both Job Sheet and Picker cleanly: picker auto-scrolls to checked "None" row,
	// and Home jumps to top where menurow 0 exists for scene compatibility (tests/scripts/jobs.txt).
	_ = ui_layout(1280, 860)
	testing.expect(t, clay.GetElementData(clay.ID("jobsheet_box")).found, "jobsheet laid out")
	testing.expect(t, clay.GetElementData(clay.ID("picker")).found, "picker laid out above jobsheet")
	testing.expect(t, clay.GetElementData(clay.ID("picker_thumb")).found, "scrollbar thumb shown for 57+ owners")
	home_ev := sapp.Event{type = .KEY_DOWN, key_code = .HOME}
	testing.expect(t, overlay_modal_event(&home_ev), "Home scrolls owner picker to top")
	_ = ui_layout(1280, 860)
	testing.expect(t, clay.GetElementData(clay.ID("menurow", 0)).found, "menurow 0 present for scene compat")

	// Typing through overlay_modal_event goes into picker search, NOT job_sheet.Name!
	for r in string("owner-proj-52") {
		kd := sapp.Event{type = .KEY_DOWN, key_code = .A}
		testing.expect(t, overlay_modal_event(&kd), "overlay_modal_event routes KEY_DOWN to picker")
		ch := sapp.Event{type = .CHAR, char_code = u32(r)}
		testing.expect(t, overlay_modal_event(&ch), "overlay_modal_event routes CHAR to picker")
	}
	testing.expect_value(t, tf_text(&picker.search), "owner-proj-52")
	testing.expect_value(t, tf_text(&job_sheet.fields[.Name]), "")
	testing.expect_value(t, len(picker.rows), 1)
	testing.expect_value(t, picker.options[picker.rows[0].opt_idx].label, "owner-proj-52")

	// Enter picks owner-proj-52 (beyond old 40 cap!) and leaves job sheet open.
	ent := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	testing.expect(t, overlay_modal_event(&ent), "Enter selects owner-proj-52")
	testing.expect(t, !picker_open(), "picker closed after Enter")
	testing.expect(t, job_sheet_open(), "job sheet remains open")
	testing.expect_value(t, job_sheet.owner, "/tmp/owner-proj-52")

	// Mod prompt arriving while picker is open cleanly closes pre-existing picker!
	sheet_click({what = .Model_Menu})
	testing.expect(t, picker_open() && picker_is(.Job_Model), "job model picker opened")
	p_items := make([dynamic]string, 0, 2, context.temp_allocator)
	append(&p_items, "one", "two")
	state.mod_prompt = {request_id = 91, kind = .Pick, mod_id = "test", prompt = "Choose", items = p_items}
	mod_prompt_ui = {}
	mod_prompt_sync()
	testing.expect(t, !picker_open(), "mod_prompt_sync closed pre-existing picker")
}

@(test)
ui_picker_worktree_branch_first_label_and_scrollable_list :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1
	defer picker_destroy()

	// 1. Branch-first switcher label: "<branch> · main" and "<branch> · worktree".
	r: core.Wt_Repo
	r.loaded = true
	r.default_branch = "main"
	checkouts := make([dynamic]core.Wt_Checkout, 0, 2, context.temp_allocator)
	append(&checkouts,
		core.Wt_Checkout{path = "/repo/alpha", branch = "feat/long-branch-name", main = true},
		core.Wt_Checkout{path = "/repo/alpha-wt", branch = "fix/picker-scroll", main = false},
	)
	r.checkouts = checkouts
	testing.expect_value(t, wt_switch_label(&r, "/repo/alpha"), "feat/long-branch-name · main")
	testing.expect_value(t, wt_switch_label(&r, "/repo/alpha-wt"), "fix/picker-scroll · worktree")

	// 2. Long worktree+branch list (2 checkouts + 40 branches) scrolls cleanly via ui_picker (no hard truncation!).
	branches := make([dynamic]core.Wt_Branch, 0, 40, context.temp_allocator)
	for i in 0 ..< 40 {
		append(&branches, core.Wt_Branch{name = fmt.tprintf("topic/branch-%02d", i), subject = "commit message"})
	}
	r.branches = branches
	opts := wt_picker_options(&r, "/repo/alpha")
	testing.expect_value(t, len(opts), 42)
	picker_open_with({
		mode           = .Single,
		anchor         = {12, 110, 220, 28},
		searchable     = true,
		two_line       = true,
		min_w          = WT_MENU_W,
		max_w          = WT_MENU_W_MAX,
		row_id_prefix  = "wtrow",
		more_id_prefix = "wtmore",
	}, opts)
	_ = ui_layout(1280, 640)
	testing.expect(t, clay.GetElementData(clay.ID("picker_thumb")).found, "scrollbar thumb shown for 42 worktree/branch rows")
	testing.expect(t, clay.GetElementData(clay.ID("wtrow", 0)).found, "wtrow 0 laid out")

	// Scroll reaches bottom branches (previously completely unreachable & dead scroll!).
	b := picker.box_rect
	sc_ev := sapp.Event{type = .MOUSE_SCROLL, mouse_x = b[0] + 40, mouse_y = b[1] + 60, scroll_y = -40}
	testing.expect(t, picker_event(&sc_ev), "MOUSE_SCROLL handled in worktrees picker")
	testing.expect(t, picker.scroll > 0, "worktrees picker scrolled")

	// Filtering finds branch-39 immediately.
	picker_test_type("branch-39")
	testing.expect_value(t, len(picker.rows), 2) // 1 group header + 1 matched branch
	testing.expect_value(t, picker.options[picker.rows[1].opt_idx].label, "topic/branch-39")
}

@(test)
ui_picker_atlas_uncapped_skill_scope :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_projs := state.projects
	saved_atlas := atlas_page
	defer {
		if picker_open() do picker_close()
		picker_destroy()
		atlas_page_cleanup()
		atlas_page = saved_atlas
		state.projects = saved_projs
	}

	// 1. Skill Project Scope: 30 projects (> old ATLAS_SKILL_PICKER_MAX_ROWS :: 12 cap!) all present in ui_picker.
	projs := make([dynamic]core.Project, 0, 30, context.temp_allocator)
	for i in 0 ..< 30 {
		append(&projs, core.Project{
			id     = u64(8000 + i),
			group  = .Projects,
			name   = fmt.tprintf("sk-proj-%02d", i),
			cwd    = fmt.tprintf("/tmp/sk-proj-%02d", i),
			newest = time.Time{_nsec = i64(1000 + i)},
		})
	}
	state.projects = projs

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	sa := atlas_res_reset_arena(.Skills)
	atlas_page.skills = make([dynamic]core.Atlas_Wire_Deckhand_Skill, 0, 25, sa)
	for i in 0 ..< 25 {
		append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{
			name        = strings.clone(fmt.tprintf("skill-%02d", i), sa),
			description = strings.clone(fmt.tprintf("Skill number %d", i), sa),
			status      = strings.clone("active", sa),
			version     = 1,
		})
	}

	atlas_skill_picker_open_for_skill(atlas_page.skills[0], {100, 100, 160, 24})
	testing.expect(t, picker_open() && picker_is(.Skill_Scope), "skill scope opened in floating ui_picker")
	testing.expect_value(t, picker.mode, Picker_Mode.Multi)
	testing.expect_value(t, len(picker.options), 30) // all 30 projects, no 12-row cap!
	picker_close(cancelled = true)

	picker_close(cancelled = true)
}

@(test)
ui_mod_prompt_pick_search_and_virtualization :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1
	defer {
		state.mod_prompt = {}
		delete(mod_prompt_ui.field.buf)
		delete(mod_prompt_ui.filter.buf)
		mod_prompt_ui = {}
	}

	items := make([dynamic]string, 0, 60, context.temp_allocator)
	for i in 0 ..< 60 do append(&items, fmt.tprintf("deploy-target-%02d", i))
	state.mod_prompt = {
		request_id = 314,
		kind       = .Pick,
		mod_id     = "deployer",
		prompt     = "Pick deployment target",
		items      = items,
	}
	mod_prompt_ui = {}
	mod_prompt_sync()

	testing.expect(t, mod_prompt_pick_searchable(), "search bar enabled for >= 8 items")
	f, tid, bid := focused_field()
	testing.expect(t, f == &mod_prompt_ui.filter, "focused_field returns mod_prompt filter")
	testing.expect_value(t, tid, clay.ID("mod_prompt_filter_text"))
	testing.expect_value(t, bid, clay.ID("mod_prompt_filter_box"))

	_ = ui_layout(1024, 600)
	testing.expect(t, clay.GetElementData(clay.ID("mod_prompt_filter_box")).found, "filter box laid out")
	testing.expect(t, clay.GetElementData(clay.ID("mod_prompt_thumb")).found, "scroll thumb laid out for 60 items")
	vis := mod_prompt_ui.last_vis - mod_prompt_ui.first_vis
	testing.expectf(t, vis > 0 && vis < 20, "virtualized mod_prompt rendered %d of 60 rows", vis)

	// Scroll down via MOUSE_SCROLL.
	sc_ev := sapp.Event{type = .MOUSE_SCROLL, scroll_y = -5}
	testing.expect(t, mod_prompt_event(&sc_ev), "MOUSE_SCROLL handled")
	testing.expect(t, mod_prompt_ui.scroll > 0, "mod_prompt scrolled")

	// Filter to "target-47" and verify exact match is top result.
	for r in string("target-47") {
		ch := sapp.Event{type = .CHAR, char_code = u32(r)}
		testing.expect(t, mod_prompt_event(&ch), "CHAR routed to filter")
	}
	ms := picker_filter_strings(state.mod_prompt.items[:], tf_text(&mod_prompt_ui.filter), context.temp_allocator)
	testing.expect_value(t, len(ms), 1)
	testing.expect_value(t, state.mod_prompt.items[ms[0].index], "deploy-target-47")
}

@(test)
ui_picker_memory_hygiene_temp_strings_and_reopen_cycles :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer picker_destroy()

	// Verify every picker string survives free_all(context.temp_allocator) across reopen cycles.
	for cycle in 0 ..< 10 {
		opts := make([dynamic]Picker_Option, 0, 12, context.temp_allocator)
		for i in 0 ..< 12 {
			append(&opts, Picker_Option{
				id           = fmt.tprintf("prov-%d/model-%d", cycle, i),
				label        = fmt.tprintf("model-%d", i),
				detail       = fmt.tprintf("detail-%d", i),
				group        = fmt.tprintf("prov-%d", cycle),
				badge        = fmt.tprintf("b%d", i),
				search_extra = fmt.tprintf("extra-%d-%d", cycle, i),
				tip          = fmt.tprintf("tip-%d", i),
				checked      = i % 3 == 0,
			})
		}
		presets := [2]Picker_Preset{
			{id = fmt.tprintf("p0-%d", cycle), label = fmt.tprintf("Preset %d", cycle)},
			{id = "clear", label = "Clear"},
		}
		picker_open_with({
			mode            = cycle % 2 == 0 ? .Single : .Multi,
			kind            = .Subprof_Model,
			anchor          = {10, 10, 200, 28},
			searchable      = true,
			allow_custom    = true,
			placeholder     = fmt.tprintf("Search %d…", cycle),
			empty_text      = fmt.tprintf("Empty %d", cycle),
			apply_label     = fmt.tprintf("Save %d", cycle),
			error_note      = fmt.tprintf("Err %d", cycle),
			row_id_prefix   = fmt.tprintf("r%d", cycle),
			more_id_prefix  = fmt.tprintf("m%d", cycle),
			presets         = presets[:],
		}, opts[:])

		// Wipe temp allocator completely; picker strings must remain valid!
		free_all(context.temp_allocator)
		picker_test_type("model-11")
		testing.expect_value(t, len(picker.rows), 2)
		testing.expect_value(t, picker.options[picker.rows[1].opt_idx].id, fmt.tprintf("prov-%d/model-11", cycle))
		testing.expect_value(t, picker.placeholder, fmt.tprintf("Search %d…", cycle))
		picker_close(cancelled = true)
	}
	picker_destroy()
	testing.expect(t, !picker_open(), "picker closed after destroy")
	testing.expect_value(t, len(picker.options), 0)
	testing.expect_value(t, len(picker.rows), 0)
}

@(test)
ui_picker_allow_custom_prefers_custom_over_scattered_subsequence :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer picker_destroy()

	Cap :: struct {
		id:        string,
		is_custom: bool,
	}
	cap: Cap
	defer delete(cap.id)
	on_pick :: proc(id: string, is_custom: bool, _: [2]f32, ud: rawptr) {
		c := (^Cap)(ud)
		delete(c.id)
		c.id = strings.clone(id)
		c.is_custom = is_custom
	}

	opts := [?]Picker_Option{
		{id = "openai/gpt-4.1-mini-2025-04-19", label = "gpt-4.1-mini-2025-04-19", group = "openai", search_extra = "openai/gpt-4.1-mini-2025-04-19"},
		{id = "anthropic/claude-sonnet-4-5", label = "claude-sonnet-4-5", group = "anthropic", search_extra = "anthropic/claude-sonnet-4-5"},
	}

	// 1. Typing unlisted "openai/gpt-9" loosely fuzzy-matches "openai/gpt-4.1-mini-2025-04-19",
	//    but NOT as a contiguous substring -> pre-selects custom row (-2) so Enter commits "openai/gpt-9"!
	picker_open_with({
		mode         = .Single,
		cb           = {user_data = &cap, on_pick = on_pick},
		anchor       = {10, 10, 240, 28},
		searchable   = true,
		allow_custom = true,
	}, opts[:])
	picker_test_type("openai/gpt-9")
	testing.expect(t, picker_custom_row_shown(), "custom footer shown for openai/gpt-9")
	testing.expect(t, !picker.has_direct_match, "scattered subsequence is not a direct substring match")
	testing.expect(t, len(picker.rows) >= 2, "fuzzy option still visible for arrow selection")
	testing.expect_value(t, picker.selected_row, -2)
	_ = picker_test_key(.ENTER)
	testing.expect(t, !picker_open(), "closed on Enter")
	testing.expect_value(t, cap.id, "openai/gpt-9")
	testing.expect(t, cap.is_custom, "committed custom value instead of scattered subsequence")

	// 2. Arrow Down from custom row (-2) lets user pick the fuzzy option if desired.
	picker_open_with({
		mode         = .Single,
		cb           = {user_data = &cap, on_pick = on_pick},
		anchor       = {10, 10, 240, 28},
		searchable   = true,
		allow_custom = true,
	}, opts[:])
	picker_test_type("openai/gpt-9")
	testing.expect_value(t, picker.selected_row, -2)
	_ = picker_test_key(.DOWN)
	testing.expect(t, picker.selected_row >= 0, "arrow Down moved to fuzzy option")
	_ = picker_test_key(.ENTER)
	testing.expect_value(t, cap.id, "openai/gpt-4.1-mini-2025-04-19")
	testing.expect(t, !cap.is_custom, "arrow-selected fuzzy option is not custom")

	// 3. Contiguous substring "openai/gpt-4" pre-selects the real model over custom.
	picker_open_with({
		mode         = .Single,
		cb           = {user_data = &cap, on_pick = on_pick},
		anchor       = {10, 10, 240, 28},
		searchable   = true,
		allow_custom = true,
	}, opts[:])
	picker_test_type("openai/gpt-4")
	testing.expect(t, picker.has_direct_match, "contiguous substring is a direct match")
	testing.expect(t, picker.selected_row >= 0, "direct substring match pre-selected over custom")
	_ = picker_test_key(.ENTER)
	testing.expect_value(t, cap.id, "openai/gpt-4.1-mini-2025-04-19")
	testing.expect(t, !cap.is_custom, "direct match committed as real option")
}

@(test)
ui_picker_adopt_cancel_reverts_and_all_preset_1200_projects :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_projs := state.projects
	saved_atlas := atlas_page
	defer {
		if picker_open() do picker_close(cancelled = true)
		picker_destroy()
		atlas_drawer_clear()
		atlas_skill_picker_clear()
		atlas_page = saved_atlas
		state.projects = saved_projs
	}

	projs := make([dynamic]core.Project, 0, 1200, context.temp_allocator)
	for i in 0 ..< 1200 {
		append(&projs, core.Project{
			id     = u64(12000 + i),
			group  = .Projects,
			name   = fmt.tprintf("scale-proj-%04d", i),
			cwd    = fmt.tprintf("/tmp/scale-proj-%04d", i),
			newest = time.Time{_nsec = i64(1000 + i)},
		})
	}
	state.projects = projs
	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	atlas_page.drawer = Atlas_Drawer_Skill_Adopt{
		source_path = strings.clone("/tmp/native/skill-x"),
		slug        = strings.clone("skill-x"),
		projects    = strings.clone("/tmp/scale-proj-0001"),
	}

	// Open Adopt picker, check all 1,200 projects, then Cancel -> projects unchanged! (no "All"
	// preset: beside "All projects" it read the same)
	atlas_skill_picker_open_for_adopt({40, 40, 160, 24})
	testing.expect(t, picker_is(.Skill_Scope), "adopt scope picker opened")
	testing.expect_value(t, len(picker.options), 1200)
	for pr in picker.presets do testing.expectf(t, pr.id != "all" && pr.label != "All", "no %q preset", pr.label)
	for &o in picker.options do o.checked = true
	testing.expect_value(t, picker_checked_count(), 1200)
	if sa_d, ok := &atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok {
		testing.expect_value(t, sa_d.projects, "/tmp/scale-proj-0001") // NOT mutated live!
	} else {
		testing.expect(t, false, "skill adopt drawer missing")
	}
	_ = picker_test_key(.ESCAPE)
	testing.expect(t, !picker_open(), "Esc cancelled adopt picker")
	if sa_d, ok := &atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok {
		testing.expect_value(t, sa_d.projects, "/tmp/scale-proj-0001") // genuinely cancelled!
	} else {
		testing.expect(t, false, "skill adopt drawer missing")
	}

	// Open again, clear -> Enter (Done) DOES update skill_adopt.projects!
	atlas_skill_picker_open_for_adopt({40, 40, 160, 24})
	for pr, pi in picker.presets do if pr.id == "global" do picker_run_preset(pi)
	testing.expect_value(t, picker_checked_count(), 0)
	_ = picker_test_key(.ENTER)
	if sa_d, ok := &atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok {
		testing.expect_value(t, sa_d.projects, "")
	} else {
		testing.expect(t, false, "skill adopt drawer missing")
	}
}

@(test)
ui_picker_subprof_quick_controls_cas_and_busy_toast :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_atlas := atlas_page
	saved_toast := toast
	toast = {}
	defer {
		if picker_open() do picker_close(cancelled = true)
		picker_destroy()
		toast_clear()
		toast = saved_toast
		atlas_page_cleanup()
		atlas_page = saved_atlas
	}

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	sa := atlas_res_reset_arena(.Skills)
	atlas_page.skills = make([dynamic]core.Atlas_Wire_Deckhand_Skill, 0, 2, sa)
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{name = strings.clone("sk-a", sa), status = strings.clone("active", sa)})

	spa := atlas_res_reset_arena(.Subagents)
	profs := make([dynamic]core.Atlas_Wire_Subagent_Profile, 0, 1, spa)
	append(&profs, core.Atlas_Wire_Subagent_Profile{
		role       = strings.clone("worker", spa),
		slug       = strings.clone("worker", spa),
		scope_kind = strings.clone("global", spa),
		exists     = true,
		hash       = strings.clone("sha256-stale-hash", spa),
	})
	atlas_page.subagent_profiles.profiles = profs[:]
	append(&atlas_page.ops, Atlas_Async_Op{
		kind = .Subprof_Patch,
		key  = strings.clone("worker"),
	})

	sp_sections_set_str(&sp_sub.sel_key, "worker")
	sp_sub.sel_is_native, sp_sub.sel_is_archived = false, false
	defer sp_sections_set_str(&sp_sub.sel_key, "")
	saved_cur, saved_on, saved_sec := state.current_session, spage.on, spage.section
	state.current_session, spage.on, spage.section = 0, true, .Subagents // Settings › Subagents shows
	defer state.current_session, spage.on, spage.section = saved_cur, saved_on, saved_sec

	// Settings' quick Model control while the profile is still being saved: refused with a toast
	settings_ex_click({kind = .Sub_Model_Pick, idx = 0})
	testing.expect(t, picker_is(.Subprof_Model), "the subagent model picker open")
	picker_test_type("openai/gpt-5")
	_ = picker_test_key(.ENTER)
	testing.expect(t, !picker_open(), "picker closed on pick")
	testing.expect(t, toast.err && strings.contains(toast.text, "still being saved"), fmt.tprintf("expected busy toast, got: %q (err=%v)", toast.text, toast.err))

	// Not mutating, the file changed since (a stale hash): core's CAS refuses it, said in a toast
	toast_clear()
	atlas_ops_clear()
	settings_ex_click({kind = .Sub_Thinking_Pick, idx = 0})
	testing.expect(t, picker_is(.Subprof_Thinking), "the thinking picker open")
	_ = picker_test_key(.DOWN)
	_ = picker_test_key(.ENTER)
	testing.expect(t, toast.err && toast.text != "", fmt.tprintf("expected CAS error toast from core, got: %q", toast.text))
}

@(test)
ui_picker_replace_options_preserves_scroll_and_wt_badge_refresh :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1
	defer picker_destroy()

	opts := make([dynamic]Picker_Option, 0, 50, context.temp_allocator)
	for i in 0 ..< 50 {
		append(&opts, Picker_Option{
			id    = fmt.tprintf("c:/repo/wt-%02d", i),
			label = fmt.tprintf("branch-%02d", i),
			badge = "",
		})
	}
	picker_open_with({
		mode       = .Single,
		anchor     = {10, 80, 260, 28},
		searchable = true,
	}, opts[:])
	_ = ui_layout(1280, 720)
	// Scroll down & select row 25.
	picker.scroll = 420
	picker.selected_row = 25
	picker.pending_scroll_to_selected = false

	// Async badge arrives for wt-25 -> picker_replace_options preserves scroll AND selected option id!
	opts[25].badge = "● 3  ↑2"
	picker_replace_options(opts[:])
	testing.expect(t, picker.scroll > 300, fmt.tprintf("scroll preserved across replace_options, got %.1f", picker.scroll))
	testing.expect_value(t, picker.options[picker.rows[picker.selected_row].opt_idx].id, "c:/repo/wt-25")
	testing.expect_value(t, picker.options[picker.rows[picker.selected_row].opt_idx].badge, "● 3  ↑2")

	// wt_picker_sig detects dirty/ahead/behind/merged changes even when counts stay identical!
	r: core.Wt_Repo
	r.loaded = true
	r.default_branch = "main"
	cs := make([dynamic]core.Wt_Checkout, 0, 1, context.temp_allocator)
	append(&cs, core.Wt_Checkout{path = "/repo/a", branch = "main", main = true})
	r.checkouts = cs
	sig0 := wt_picker_sig(&r, "/repo/a")
	r.checkouts[0].dirty = 4
	sig1 := wt_picker_sig(&r, "/repo/a")
	r.checkouts[0].ahead = 2
	sig2 := wt_picker_sig(&r, "/repo/a")
	r.checkouts[0].merged = true
	sig3 := wt_picker_sig(&r, "/repo/a")
	testing.expect(t, sig0 != sig1 && sig1 != sig2 && sig2 != sig3, "wt_picker_sig changes on dirty/ahead/merged updates")
}

@(test)
ui_picker_initial_scroll_checked_near_bottom_edge :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1
	defer picker_destroy()

	opts := make([dynamic]Picker_Option, 0, 30, context.temp_allocator)
	for i in 0 ..< 30 {
		append(&opts, Picker_Option{
			id      = fmt.tprintf("opt-%02d", i),
			label   = fmt.tprintf("Option %02d", i),
			checked = i == 8, // row 8: visible at default 260 view_h, but off-screen when real view_h is ~120!
		})
	}
	// Short window + tight max_h forces real list_view_h < 140pt (< 260pt).
	picker_open_with({
		mode       = .Single,
		anchor     = {40, 200, 220, 28},
		searchable = true,
		max_h      = 160,
	}, opts[:])
	testing.expect(t, picker.pending_scroll_to_selected, "pending_scroll_to_selected armed on open")
	_ = ui_layout(1024, 420)
	testing.expect(t, !picker.pending_scroll_to_selected, "pending_scroll_to_selected consumed on first layout")
	testing.expectf(t, picker.view_h < 200, "real view_h constrained below 200pt, got %.1f", picker.view_h)
	testing.expectf(t, picker.selected_row >= picker.first_vis && picker.selected_row < picker.last_vis,
		"checked row %d must be visible in [%d, %d) on first layout", picker.selected_row, picker.first_vis, picker.last_vis)
}

@(test)
ui_picker_model_builder_consistent_other_group_and_no_duplicate_headers :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer picker_destroy()

	models := [?]core.Pi_Model_Entry{
		{id = "anthropic/claude-haiku-4-5"},
		{id = "openai/gpt-5"},
		{id = "local-unprefixed"},
	}

	// 1. Unlisted current model under existing provider "anthropic" sorts into "anthropic" with NO duplicate header!
	opts := picker_build_pi_model_options(nil, "anthropic/claude-custom-preview", snap_override = models[:])
	picker_open_with({mode = .Single, anchor = {10, 10, 260, 28}, searchable = true}, opts)
	seen_groups := make(map[string]int, 8, context.temp_allocator)
	for r in picker.rows {
		if r.kind == .Group_Header {
			g := picker.options[r.opt_idx].group
			seen_groups[g] += 1
		}
	}
	testing.expect_value(t, seen_groups["anthropic"], 1)
	testing.expect_value(t, seen_groups["openai"], 1)
	testing.expect_value(t, seen_groups["Other"], 1)
	testing.expect_value(t, seen_groups["other"], 0)
	testing.expect_value(t, seen_groups["custom"], 0)

	// 2. Unlisted unprefixed current model + bottom "Other" option merge under a single "Other" header!
	bottom := [1]Picker_Option{{id = "__custom__", label = "Custom model…", group = "Other"}}
	opts2 := picker_build_pi_model_options(nil, "my-unprefixed-model", bottom = bottom[:], snap_override = models[:])
	picker_open_with({mode = .Single, anchor = {10, 10, 260, 28}, searchable = true}, opts2)
	other_headers := 0
	for r in picker.rows {
		if r.kind == .Group_Header && picker.options[r.opt_idx].group == "Other" do other_headers += 1
	}
	testing.expect_value(t, other_headers, 1)
}

@(test)
ui_picker_exact_match_outranks_earlier_group_prefix_and_selects_exact :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer picker_destroy()

	Capture :: struct {
		id:        string,
		is_custom: bool,
	}
	cap := Capture{}
	on_pick :: proc(id: string, is_custom: bool, _: [2]f32, ud: rawptr) {
		c := cast(^Capture)ud
		c.id = strings.clone(id, context.temp_allocator)
		c.is_custom = is_custom
	}

	models := [?]core.Pi_Model_Entry{
		{id = "azure/gpt-4-turbo"},
		{id = "openai/gpt-4"},
	}
	opts := picker_build_pi_model_options(nil, "", snap_override = models[:])
	picker_open_with({
		mode         = .Single,
		cb           = {user_data = &cap, on_pick = on_pick},
		anchor       = {10, 10, 260, 28},
		searchable   = true,
		allow_custom = true,
	}, opts)

	// Typing "gpt-4" matches both azure/gpt-4-turbo and openai/gpt-4; exact label match
	// must sort openai/gpt-4 ahead of azure/gpt-4-turbo and commit openai/gpt-4 on Enter.
	picker_test_type("gpt-4")
	testing.expect(t, picker.exact_match, "exact label match detected")
	testing.expect(t, !picker_custom_row_shown(), "custom row hidden on exact match")
	testing.expect(t, picker.selected_row >= 0, "exact match selected")
	testing.expect_value(t, picker.options[picker.rows[picker.selected_row].opt_idx].id, "openai/gpt-4")
	_ = picker_test_key(.ENTER)
	testing.expect_value(t, cap.id, "openai/gpt-4")
	testing.expect(t, !cap.is_custom, "committed exact match option")
}

@(test)
ui_picker_skill_scope_reply_does_not_clobber_open_adopt_picker :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc)
	saved_projs, saved_atlas, saved_toast, saved_redraw := state.projects, atlas_page, toast, app.redraw
	toast = {}
	defer {
		if picker_open() do picker_close(cancelled = true)
		picker_destroy()
		atlas_page_cleanup()
		toast_clear()
		state.projects, atlas_page, toast, app.redraw = saved_projs, saved_atlas, saved_toast, saved_redraw
	}

	projs := make([dynamic]core.Project, 0, 2, context.temp_allocator)
	append(&projs, core.Project{id = 1, group = .Projects, name = "alpha", cwd = "/tmp/alpha"})
	append(&projs, core.Project{id = 2, group = .Projects, name = "beta", cwd = "/tmp/beta"})
	state.projects = projs
	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	atlas_page.drawer = Atlas_Drawer_Skill_Adopt{
		source_path = strings.clone("/tmp/native/skill-y"),
		slug        = strings.clone("skill-y"),
		projects    = strings.clone(""),
	}

	// The old inventory needs a follow-up on either result, but only a successful
	// scope mutation makes it stale. Neither result owns the newer Adopt picker.
	for ok in ([]bool{false, true}) {
		atlas_skills_refresh(force = true)
		atlas_skill_toggle_harness({name = "other-skill"}, 1)
		if !testing.expect_value(t, len(atlas_page.ops), 1) do return
		atlas_skill_picker_open_for_adopt({40, 40, 160, 24})
		testing.expect(t, picker_is(.Skill_Scope), "adopt scope picker opened")
		client.results[strings.clone(atlas_page.ops[0].async.req_id)] = {ok = ok}
		_ = atlas_page_tick()
		testing.expect(t, atlas_page.res[.Skills].load.dirty, "skills refresh queued")
		testing.expect_value(t, atlas_page.res[.Skills].load.mutated, ok)
		testing.expect(t, picker_is(.Skill_Scope), "adopt picker stays open after unrelated scope reply")
		testing.expect(t, atlas_page.skill_picker.mode == .Adopt_Single, "adopt mode preserved after scope reply")
		atlas_skill_picker_clear()
	}
}

// The picker's search field around the shared editing keys (tf_edit_key): the rows follow the
// text when a key changes its length, ⌫ and ⌦ always rebuild them, ⌘⌫ too even with nothing
// before the caret, the other keys leave them be, and → with no submenu moves the caret. Each case
// starts with rows built from `stale`, then the field set to `text` with the caret at `at`
// (`sel`: all selected).
@(test)
ui_picker_search_keys_rebuild_rows :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer picker_destroy()
	opts := [?]Picker_Option{{id = "alpha", label = "alpha"}, {id = "beta", label = "beta"}, {id = "gamma", label = "gamma"}}
	CMD :: sapp.MODIFIER_SUPER
	cases := []struct {
		stale, text: string,
		at:          int,
		sel:         bool,
		key:         sapp.Keycode,
		mods:        u32,
		want:        string,
		cursor:      int,
		rows:        int,
	} {
		{"", "zzz", 3, false, .BACKSPACE, 0, "zz", 2, 0},
		{"", "zzz", 0, false, .DELETE, 0, "zz", 0, 0},
		{"", "zzz", 0, false, .BACKSPACE, CMD, "zzz", 0, 0}, // nothing to delete: rebuilt all the same
		{"zzz", "zzz", 3, false, .BACKSPACE, CMD, "", 0, 3},
		{"zzz", "zzz", 3, true, .X, CMD, "", 0, 3},
		{"", "zzz", 3, false, .A, CMD, "zzz", 3, 3}, // not rebuilt
		{"", "zzz", 3, false, .LEFT, 0, "zzz", 2, 3},
		{"", "zzz", 1, false, .RIGHT, 0, "zzz", 2, 3}, // no submenu: the caret
	}
	for c in cases {
		picker_open_with({mode = .Single, anchor = {100, 100, 200, 28}, searchable = true}, opts[:])
		tf_set(&picker.search, c.stale)
		picker_rebuild_rows()
		tf_set(&picker.search, c.text)
		picker.search.cursor, picker.search.anchor = c.at, c.sel ? 0 : c.at
		picker_test_key(c.key, c.mods)
		testing.expectf(t, tf_text(&picker.search) == c.want && picker.search.cursor == c.cursor && len(picker.rows) == c.rows,
			"%v %v on %q: %q at %d, %d rows", c.key, c.mods, c.text, tf_text(&picker.search), picker.search.cursor, len(picker.rows))
		picker_close(cancelled = true)
	}
}

// A mod's prompt around the shared editing keys: in a searchable pick list a key that deletes
// (⌫ ⌦, ⌘⌫ even with nothing to delete, ⌘X) puts the selection back on the first match, the others
// keep it; Home and End belong to the list, never the filter's caret (with no match too); an input
// prompt's Home moves its caret.
@(test)
ui_mod_prompt_field_keys :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer {
		state.mod_prompt = {}
		delete(mod_prompt_ui.field.buf)
		delete(mod_prompt_ui.filter.buf)
		mod_prompt_ui = {}
	}
	items := make([dynamic]string, 0, 10, context.temp_allocator)
	for i in 0 ..< 10 do append(&items, fmt.tprintf("deploy-%02d", i))
	CMD :: sapp.MODIFIER_SUPER
	cases := []struct {
		kind:     core.Mod_UI_Prompt_Kind,
		text:     string,
		at:       int,
		sel:      bool,
		key:      sapp.Keycode,
		mods:     u32,
		want:     string,
		cursor:   int,
		selected: int,
	} {
		{.Pick, "dep", 3, false, .BACKSPACE, 0, "de", 2, 0},
		{.Pick, "dep", 0, false, .DELETE, 0, "ep", 0, 0},
		{.Pick, "dep", 0, false, .BACKSPACE, CMD, "dep", 0, 0},
		{.Pick, "dep", 3, true, .X, CMD, "", 0, 0},
		{.Pick, "dep", 3, false, .A, CMD, "dep", 3, 5},
		{.Pick, "dep", 3, false, .LEFT, 0, "dep", 2, 5},
		{.Pick, "zzz", 3, false, .HOME, 0, "zzz", 3, 5}, // no match: still not the caret's
		{.Pick, "zzz", 0, false, .END, 0, "zzz", 0, 5},
		{.Input, "abc", 3, false, .HOME, 0, "abc", 0, 5},
	}
	for c, i in cases {
		state.mod_prompt = {request_id = u64(500 + i), kind = c.kind, mod_id = "test", prompt = "Choose", items = items}
		mod_prompt_sync()
		f := c.kind == .Pick ? &mod_prompt_ui.filter : &mod_prompt_ui.field
		tf_set(f, c.text)
		f.cursor, f.anchor = c.at, c.sel ? 0 : c.at
		mod_prompt_ui.selected, mod_prompt_ui.scroll = 5, 40
		e := sapp.Event{type = .KEY_DOWN, key_code = c.key, modifiers = c.mods}
		_ = mod_prompt_event(&e)
		testing.expectf(t, tf_text(f) == c.want && f.cursor == c.cursor && mod_prompt_ui.selected == c.selected,
			"%v %v %v on %q: %q at %d, selected %d", c.kind, c.key, c.mods, c.text, tf_text(f), f.cursor, mod_prompt_ui.selected)
		if c.selected == 0 do testing.expectf(t, mod_prompt_ui.scroll == 0, "%v %v: scrolled back", c.key, c.mods)
	}
}
