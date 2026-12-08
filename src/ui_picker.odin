package main

// Unified, virtualized, fuzzy-searchable floating picker (window-only).
//
// Built directly on ui_overlay.odin (place_popover, z_for_popover, scroll_thumb, overlay_active)
// and ui_kit.odin (ui_text_input, ui_button, ui_hit_reg, txt_single).
//
// Supports two modes:
//   - Single-Select Combobox: fuzzy search (auto-shown when len(options) >= 8 or searchable = true),
//     optional provider/category group headers, optional "Use custom: <query>" sticky footer,
//     virtualized via core.files_visible, smooth wheel/trackpad scrolling with scroll_thumb,
//     and full keyboard navigation (↑/↓/PgUp/PgDn/Home/End/Enter/Esc).
//   - Multi-Select Checklist: click or Space toggles checkboxes without closing, sticky search input,
//     quick preset strip (All / Clear / custom presets), and sticky footer with count + Apply/Done.

import "base:runtime"
import "core:fmt"
import "core:slice"
import "core:strings"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

PICKER_SEARCH_THRESHOLD :: 8
PICKER_ROW_H            :: MENU_ROW_H // 28pt single-line option / group header
PICKER_ROW_H_TWO_LINE   :: 38         // 38pt two-line option / group header (e.g. worktrees)
PICKER_MIN_W            :: 240
PICKER_MAX_W            :: 460
PICKER_SEARCH_H         :: 30
PICKER_PRESET_H         :: 26
PICKER_FOOTER_H         :: 34
PICKER_CUSTOM_H         :: 30
PICKER_ERR_H            :: 24

Picker_Mode :: enum u8 {
	Single,
	Multi,
}

Picker_Option :: struct {
	id:           string,    // unique value/key (heap-cloned on open)
	label:        string,    // display label (heap-cloned)
	detail:       string,    // optional subtitle (two-line) or right-side detail (single-line)
	group:        string,    // optional group header (e.g. model provider name)
	badge:        string,    // optional compact badge (e.g. "focused", "↑1", "✓ merged")
	badge_col:    core.Rgba, // badge color (zero = muted)
	search_extra: string,    // extra text matched by fuzzy search (e.g. full path / full provider/id)
	tip:          string,    // optional hover tooltip
	icon:         core.Icon, // optional leading icon
	checked:      bool,      // selected state (Single: checkmark; Multi: checkbox)
	disabled:     bool,      // dimmed & unselectable
	has_more:     bool,      // trailing `…` action button (e.g. worktrees context menu)
	two_line:     bool,      // render detail on line 2 instead of inline right
}

Picker_Preset :: struct {
	id:     string,
	label:  string,
	active: bool,
}

// Generic callback target for tests and reusable callers.
Picker_Custom :: struct {
	user_data: rawptr,
	on_pick:   proc(opt_id: string, is_custom: bool, user_data: rawptr),
	on_apply:  proc(selected_ids: []string, user_data: rawptr),
	on_preset: proc(preset_id: string, user_data: rawptr),
	on_more:   proc(opt_id: string, at: [2]f32, user_data: rawptr),
	on_cancel: proc(user_data: rawptr),
}

Picker_Review_Model :: struct {}

Picker_Subprof_Model :: struct {
	role:        string,
	scope:       string,
	project_cwd: string,
	current:     string,
}

Picker_Subprof_Thinking :: struct {
	role:        string,
	scope:       string,
	project_cwd: string,
	current:     string,
}

Picker_Job_Model :: struct {}
Picker_Job_Owner :: struct {}

Picker_Worktrees :: struct {
	loaded:         bool,
	checkout_count: int,
	branch_count:   int,
	root:           string, // heap-cloned files root when opened
}

Picker_Atlas_Skill_Scope :: struct {
	for_adopt: bool,
}

Picker_Atlas_Subprof_Skills :: struct {
	role:        string,
	scope:       string,
	project_cwd: string,
}

Picker_Target :: union {
	Picker_Custom,
	Picker_Review_Model,
	Picker_Subprof_Model,
	Picker_Subprof_Thinking,
	Picker_Job_Model,
	Picker_Job_Owner,
	Picker_Worktrees,
	Picker_Atlas_Skill_Scope,
	Picker_Atlas_Subprof_Skills,
}

Picker_Config :: struct {
	mode:            Picker_Mode,
	target:          Picker_Target,
	anchor:          [4]f32,
	searchable:      bool,   // always show search input (even if < 8 options)
	allow_custom:    bool,   // Single mode: show "Use custom: <query>" footer when no exact match
	two_line:        bool,   // use two-line row height (PICKER_ROW_H_TWO_LINE)
	empty_means_all: bool,   // Multi mode: 0 checked displays "All projects (Global)" style summary
	empty_all_label: string, // Multi mode summary when 0 selected and empty_means_all is true
	placeholder:     string,
	empty_text:      string,
	apply_label:     string, // Multi mode primary button label (default "Apply")
	error_note:      string, // optional sticky error line
	min_w:           f32,    // logical px (default PICKER_MIN_W)
	max_w:           f32,    // logical px (default PICKER_MAX_W)
	max_h:           f32,    // logical px (0 = POPOVER_MAX_H_LOGICAL)
	row_id_prefix:   string, // default "picker_row" (can be "menurow" or "wtrow" for scene compat)
	more_id_prefix:  string, // default "picker_more" (can be "wtmore")
	presets:         []Picker_Preset,
}

Picker_Row_Kind :: enum u8 {
	Group_Header,
	Option,
}

Picker_Row :: struct {
	kind:       Picker_Row_Kind,
	opt_idx:    int,    // index into picker.options (for .Option; for .Group_Header, first opt in group)
	sel_idx:    int,    // 0-based index among .Option rows in picker.rows (-1 for .Group_Header)
	match_mask: u64,    // matched rune bitmask on option.label
	score:      int,    // fuzzy score
}

Picker_Hit_Kind :: enum u8 {
	Box,
	Search,
	Search_Clear,
	Preset,
	Row,
	Row_More,
	Custom_Row,
	Cancel,
	Apply,
}

Hit_Picker :: struct {
	what:  Picker_Hit_Kind,
	index: int, // row index in picker.rows (for .Row/.Row_More) or preset index (for .Preset)
}

Picker_State :: struct {
	open:            bool,
	mode:            Picker_Mode,
	target:          Picker_Target,
	anchor:          [4]f32,
	searchable:      bool,
	allow_custom:    bool,
	two_line:        bool,
	empty_means_all: bool,
	empty_all_label: string, // heap
	placeholder:     string, // heap
	empty_text:      string, // heap
	apply_label:     string, // heap
	error_note:      string, // heap
	min_w:           f32,
	max_w:           f32,
	max_h:           f32,
	row_id_prefix:   string, // heap
	more_id_prefix:  string, // heap

	options:         [dynamic]Picker_Option, // heap strings
	presets:         [dynamic]Picker_Preset, // heap strings
	rows:            [dynamic]Picker_Row,    // filtered + grouped display rows
	search:          Text_Field,
	last_query:      string, // heap; tracks changes to search buffer

	selected_row:    int,    // index into picker.rows (-1 = none, -2 = custom footer)
	exact_match:     bool,   // whether current trimmed query exactly matches an option id or label
	nav_active:      bool,   // true after arrow/page nav until a non-space char is typed (for Multi Space)

	scroll:          f32,    // logical px vertical scroll offset
	view_h:          f32,    // logical px list viewport height from last layout
	first_vis:       int,    // [first_vis, last_vis) drawn in last layout
	last_vis:        int,
	box_rect:        [4]f32, // framebuffer px rect from last layout
}

picker: Picker_State

// ---- predicates & queries ----

picker_open :: proc() -> bool {
	return picker.open
}

picker_searchable :: proc() -> bool {
	return picker.open && (picker.searchable || len(picker.options) >= PICKER_SEARCH_THRESHOLD)
}

picker_row_h :: proc() -> f32 {
	return picker.two_line ? PICKER_ROW_H_TWO_LINE : PICKER_ROW_H
}

picker_custom_row_shown :: proc() -> bool {
	if !picker.open || picker.mode != .Single || !picker.allow_custom do return false
	q := strings.trim_space(tf_text(&picker.search))
	return q != "" && !picker.exact_match
}

picker_checked_count :: proc() -> int {
	n := 0
	for opt in picker.options do if opt.checked do n += 1
	return n
}

picker_selected_ids :: proc(allocator := context.temp_allocator) -> []string {
	out := make([dynamic]string, 0, 8, allocator)
	for opt in picker.options {
		if opt.checked do append(&out, opt.id)
	}
	return out[:]
}

picker_is_review_model :: proc() -> bool {
	if !picker.open do return false
	_, ok := picker.target.(Picker_Review_Model)
	return ok
}

picker_is_job_model :: proc() -> bool {
	if !picker.open do return false
	_, ok := picker.target.(Picker_Job_Model)
	return ok
}

picker_is_job_owner :: proc() -> bool {
	if !picker.open do return false
	_, ok := picker.target.(Picker_Job_Owner)
	return ok
}

picker_is_worktrees :: proc() -> bool {
	if !picker.open do return false
	_, ok := picker.target.(Picker_Worktrees)
	return ok
}

picker_is_skill_scope :: proc() -> bool {
	if !picker.open do return false
	_, ok := picker.target.(Picker_Atlas_Skill_Scope)
	return ok
}

picker_is_subprof_skills :: proc() -> bool {
	if !picker.open do return false
	_, ok := picker.target.(Picker_Atlas_Subprof_Skills)
	return ok
}

// ---- memory management ----

@(private = "file")
picker_clone :: proc(s: string) -> string {
	if s == "" do return ""
	return strings.clone(s, runtime.heap_allocator())
}

@(private = "file")
picker_free_target :: proc(t: Picker_Target) {
	heap := runtime.heap_allocator()
	#partial switch x in t {
	case Picker_Subprof_Model:
		delete(x.role, heap)
		delete(x.scope, heap)
		delete(x.project_cwd, heap)
		delete(x.current, heap)
	case Picker_Subprof_Thinking:
		delete(x.role, heap)
		delete(x.scope, heap)
		delete(x.project_cwd, heap)
		delete(x.current, heap)
	case Picker_Worktrees:
		delete(x.root, heap)
	case Picker_Atlas_Subprof_Skills:
		delete(x.role, heap)
		delete(x.scope, heap)
		delete(x.project_cwd, heap)
	}
}

@(private = "file")
picker_clone_target :: proc(t: Picker_Target) -> Picker_Target {
	#partial switch x in t {
	case Picker_Subprof_Model:
		return Picker_Subprof_Model{
			role        = picker_clone(x.role),
			scope       = picker_clone(x.scope),
			project_cwd = picker_clone(x.project_cwd),
			current     = picker_clone(x.current),
		}
	case Picker_Subprof_Thinking:
		return Picker_Subprof_Thinking{
			role        = picker_clone(x.role),
			scope       = picker_clone(x.scope),
			project_cwd = picker_clone(x.project_cwd),
			current     = picker_clone(x.current),
		}
	case Picker_Worktrees:
		return Picker_Worktrees{
			loaded         = x.loaded,
			checkout_count = x.checkout_count,
			branch_count   = x.branch_count,
			root           = picker_clone(x.root),
		}
	case Picker_Atlas_Subprof_Skills:
		return Picker_Atlas_Subprof_Skills{
			role        = picker_clone(x.role),
			scope       = picker_clone(x.scope),
			project_cwd = picker_clone(x.project_cwd),
		}
	}
	return t
}

@(private = "file")
picker_free_options :: proc() {
	heap := runtime.heap_allocator()
	for opt in picker.options {
		delete(opt.id, heap)
		delete(opt.label, heap)
		delete(opt.detail, heap)
		delete(opt.group, heap)
		delete(opt.badge, heap)
		delete(opt.search_extra, heap)
		delete(opt.tip, heap)
	}
	clear(&picker.options)
}

@(private = "file")
picker_free_presets :: proc() {
	heap := runtime.heap_allocator()
	for pr in picker.presets {
		delete(pr.id, heap)
		delete(pr.label, heap)
	}
	clear(&picker.presets)
}

@(private = "file")
picker_free_contents :: proc() {
	heap := runtime.heap_allocator()
	clear(&picker.rows)
	picker_free_options()
	picker_free_presets()
	picker_free_target(picker.target)
	picker.target = nil
	delete(picker.empty_all_label, heap); picker.empty_all_label = ""
	delete(picker.placeholder, heap);     picker.placeholder = ""
	delete(picker.empty_text, heap);      picker.empty_text = ""
	delete(picker.apply_label, heap);     picker.apply_label = ""
	delete(picker.error_note, heap);      picker.error_note = ""
	delete(picker.row_id_prefix, heap);   picker.row_id_prefix = ""
	delete(picker.more_id_prefix, heap);  picker.more_id_prefix = ""
	delete(picker.last_query, heap);      picker.last_query = ""
	if picker.search.buf.allocator.procedure != nil {
		clear(&picker.search.buf)
	}
	picker.search.cursor, picker.search.anchor = 0, 0
	picker.search.scroll_x = 0
}

// Releases all heap allocations held by picker state (useful in tracking-allocator tests).
picker_destroy :: proc() {
	heap := runtime.heap_allocator()
	picker_free_contents()
	delete(picker.options); picker.options = nil
	delete(picker.presets); picker.presets = nil
	delete(picker.rows);    picker.rows = nil
	delete(picker.search.buf); picker.search.buf = nil
	picker = {}
}

// ---- open / close / replace options ----

picker_open_with :: proc(cfg: Picker_Config, options: []Picker_Option) {
	heap := runtime.heap_allocator()
	if menu.open do menu_close()
	picker_free_contents()

	if picker.options.allocator.procedure == nil do picker.options = make([dynamic]Picker_Option, 0, max(len(options), 16), heap)
	if picker.presets.allocator.procedure == nil do picker.presets = make([dynamic]Picker_Preset, 0, max(len(cfg.presets), 4), heap)
	if picker.rows.allocator.procedure == nil do picker.rows = make([dynamic]Picker_Row, 0, max(len(options), 16), heap)
	if picker.search.buf.allocator.procedure == nil do picker.search.buf = make([dynamic]u8, 0, 64, heap)

	picker.mode = cfg.mode
	picker.target = picker_clone_target(cfg.target)
	picker.anchor = cfg.anchor
	picker.searchable = cfg.searchable
	picker.allow_custom = cfg.allow_custom
	picker.two_line = cfg.two_line
	picker.empty_means_all = cfg.empty_means_all
	picker.empty_all_label = picker_clone(cfg.empty_all_label)
	picker.placeholder = picker_clone(cfg.placeholder != "" ? cfg.placeholder : "Search…")
	picker.empty_text = picker_clone(cfg.empty_text != "" ? cfg.empty_text : "No matches")
	picker.apply_label = picker_clone(cfg.apply_label != "" ? cfg.apply_label : "Apply")
	picker.error_note = picker_clone(cfg.error_note)
	picker.min_w = cfg.min_w > 0 ? cfg.min_w : PICKER_MIN_W
	picker.max_w = cfg.max_w > 0 ? cfg.max_w : PICKER_MAX_W
	picker.max_h = cfg.max_h
	picker.row_id_prefix = picker_clone(cfg.row_id_prefix != "" ? cfg.row_id_prefix : "picker_row")
	picker.more_id_prefix = picker_clone(cfg.more_id_prefix != "" ? cfg.more_id_prefix : "picker_more")

	for opt in options {
		append(&picker.options, Picker_Option{
			id           = picker_clone(opt.id),
			label        = picker_clone(opt.label),
			detail       = picker_clone(opt.detail),
			group        = picker_clone(opt.group),
			badge        = picker_clone(opt.badge),
			badge_col    = opt.badge_col,
			search_extra = picker_clone(opt.search_extra),
			tip          = picker_clone(opt.tip),
			icon         = opt.icon,
			checked      = opt.checked,
			disabled     = opt.disabled,
			has_more     = opt.has_more,
			two_line     = opt.two_line,
		})
	}

	if len(cfg.presets) > 0 {
		for pr in cfg.presets {
			append(&picker.presets, Picker_Preset{
				id     = picker_clone(pr.id),
				label  = picker_clone(pr.label),
				active = pr.active,
			})
		}
	} else if cfg.mode == .Multi {
		append(&picker.presets,
			Picker_Preset{id = picker_clone("all"), label = picker_clone("All")},
			Picker_Preset{id = picker_clone("clear"), label = picker_clone("Clear")},
		)
	}

	picker.scroll = 0
	picker.view_h = 260
	picker.first_vis = 0
	picker.last_vis = 0
	picker.selected_row = -1
	picker.nav_active = false
	picker.box_rect = {}
	picker.open = true

	picker_rebuild_rows(select_checked = true)
	app.redraw = true
}

// Replaces options in-place while keeping the picker open and preserving search query & scroll.
picker_replace_options :: proc(options: []Picker_Option, error_note := "") {
	if !picker.open do return
	heap := runtime.heap_allocator()
	clear(&picker.rows)
	picker_free_options()
	for opt in options {
		append(&picker.options, Picker_Option{
			id           = picker_clone(opt.id),
			label        = picker_clone(opt.label),
			detail       = picker_clone(opt.detail),
			group        = picker_clone(opt.group),
			badge        = picker_clone(opt.badge),
			badge_col    = opt.badge_col,
			search_extra = picker_clone(opt.search_extra),
			tip          = picker_clone(opt.tip),
			icon         = opt.icon,
			checked      = opt.checked,
			disabled     = opt.disabled,
			has_more     = opt.has_more,
			two_line     = opt.two_line,
		})
	}
	delete(picker.error_note, heap)
	picker.error_note = picker_clone(error_note)
	picker_rebuild_rows(select_checked = false)
	app.redraw = true
}

picker_close :: proc(cancelled := false) {
	if !picker.open do return
	// Capture cancel callback before freeing state.
	custom_cancel: proc(rawptr)
	custom_ud: rawptr
	was_skill_scope := false
	if c, ok := picker.target.(Picker_Custom); ok && cancelled {
		custom_cancel = c.on_cancel
		custom_ud = c.user_data
	}
	if _, ok := picker.target.(Picker_Atlas_Skill_Scope); ok && cancelled {
		was_skill_scope = true
	}
	picker.open = false
	picker_free_contents()
	picker.selected_row = -1
	picker.scroll = 0
	picker.first_vis = 0
	picker.last_vis = 0
	picker.box_rect = {}
	if custom_cancel != nil do custom_cancel(custom_ud)
	if was_skill_scope do atlas_skill_picker_clear()
	app.redraw = true
}

// ---- fuzzy filtering, ranking & provider grouping ----

// Splits a model id like "anthropic/claude-sonnet-4" into ("anthropic", "claude-sonnet-4").
picker_split_provider :: proc(model_id: string) -> (provider, name: string) {
	if slash := strings.index_byte(model_id, '/'); slash > 0 && slash + 1 < len(model_id) {
		return model_id[:slash], model_id[slash + 1:]
	}
	return "", model_id
}

// Scores an option against a (possibly multi-word) query using core.fuzzy_score.
// Every whitespace-separated word must match at least one of label, group, detail, id, search_extra.
picker_score_option :: proc(query: string, opt: Picker_Option) -> (score: int, label_mask: u64, ok: bool) {
	q := strings.trim_space(query)
	if q == "" do return 0, 0, true
	words := strings.fields(q, context.temp_allocator)
	if len(words) == 0 do return 0, 0, true

	total := 0
	mask: u64 = 0
	for w in words {
		best_s := -1
		best_m: u64 = 0
		matched := false

		if s, m, hit := core.fuzzy_score(w, opt.label); hit {
			// Prefer label matches over secondary fields.
			bonus := s + 20
			if !matched || bonus > best_s {
				best_s = bonus
				best_m = m
				matched = true
			}
		}
		if opt.group != "" {
			if s, _, hit := core.fuzzy_score(w, opt.group); hit {
				if !matched || s > best_s {
					best_s = s
					best_m = 0
					matched = true
				}
			}
		}
		if opt.detail != "" {
			if s, _, hit := core.fuzzy_score(w, opt.detail); hit {
				if !matched || s > best_s {
					best_s = s
					best_m = 0
					matched = true
				}
			}
		}
		if opt.id != "" && opt.id != opt.label {
			if s, _, hit := core.fuzzy_score(w, opt.id); hit {
				if !matched || s > best_s {
					best_s = s
					best_m = 0
					matched = true
				}
			}
		}
		if opt.search_extra != "" {
			if s, _, hit := core.fuzzy_score(w, opt.search_extra); hit {
				if !matched || s > best_s {
					best_s = s
					best_m = 0
					matched = true
				}
			}
		}
		if !matched do return 0, 0, false
		total += best_s
		mask |= best_m
	}
	return total, mask, true
}

// Reusable string-list fuzzy filter helper (also used by ui_mod_prompt.odin .Pick).
Picker_String_Match :: struct {
	index:      int,
	score:      int,
	match_mask: u64,
}

picker_filter_strings :: proc(items: []string, query: string, allocator := context.temp_allocator) -> []Picker_String_Match {
	out := make([dynamic]Picker_String_Match, 0, len(items), allocator)
	q := strings.trim_space(query)
	if q == "" {
		for _, i in items {
			append(&out, Picker_String_Match{index = i})
		}
		return out[:]
	}
	words := strings.fields(q, context.temp_allocator)
	for item, i in items {
		total := 0
		mask: u64 = 0
		ok := true
		for w in words {
			s, m, hit := core.fuzzy_score(w, item)
			if !hit {
				ok = false
				break
			}
			total += s
			mask |= m
		}
		if ok do append(&out, Picker_String_Match{index = i, score = total, match_mask = mask})
	}
	slice.sort_by(out[:], proc(a, b: Picker_String_Match) -> bool {
		if a.score != b.score do return a.score > b.score
		return a.index < b.index
	})
	return out[:]
}

// Computes smooth vertical scroll delta (in logical px, positive = scroll down) from a sokol event.
picker_scroll_delta :: proc(e: ^sapp.Event) -> f32 {
	if info := scroll_info_current(); info.valid && info.precise {
		return -info.delta_y
	}
	return -e.scroll_y * SCROLL_STEP
}

// Rebuilds picker.rows from picker.options and current search query.
picker_rebuild_rows :: proc(select_checked := false) {
	heap := runtime.heap_allocator()
	clear(&picker.rows)
	q := strings.trim_space(tf_text(&picker.search))
	delete(picker.last_query, heap)
	picker.last_query = picker_clone(q)
	picker.exact_match = false

	// Check exact match for allow_custom.
	if q != "" {
		lq := strings.to_lower(q, context.temp_allocator)
		for opt in picker.options {
			if strings.to_lower(opt.id, context.temp_allocator) == lq ||
			   strings.to_lower(opt.label, context.temp_allocator) == lq {
				picker.exact_match = true
				break
			}
		}
	}

	Match_Item :: struct {
		opt_idx: int,
		score:   int,
		mask:    u64,
		group:   string,
	}

	if q == "" {
		// Unfiltered: preserve option order, emitting group headers whenever group changes.
		prev_group := ""
		sel_idx := 0
		for opt, i in picker.options {
			if opt.group != "" && opt.group != prev_group {
				append(&picker.rows, Picker_Row{kind = .Group_Header, opt_idx = i, sel_idx = -1})
				prev_group = opt.group
			} else if opt.group == "" {
				prev_group = ""
			}
			append(&picker.rows, Picker_Row{kind = .Option, opt_idx = i, sel_idx = sel_idx})
			sel_idx += 1
		}
	} else {
		// Filtered: fuzzy score all options, then group cleanly by provider/group ordered by best match score.
		matches := make([dynamic]Match_Item, 0, min(len(picker.options), 64), context.temp_allocator)
		for opt, i in picker.options {
			if sc, mask, hit := picker_score_option(q, opt); hit {
				append(&matches, Match_Item{opt_idx = i, score = sc, mask = mask, group = opt.group})
			}
		}
		// Group bucket info: best score & earliest option index per distinct group name.
		Group_Bucket :: struct {
			name:        string,
			best_score:  int,
			first_order: int,
			items:       [dynamic]Match_Item,
		}
		buckets := make([dynamic]Group_Bucket, 0, 16, context.temp_allocator)
		for m in matches {
			found := -1
			for &b, bi in buckets {
				if b.name == m.group {
					found = bi
					break
				}
			}
			if found < 0 {
				b := Group_Bucket{
					name        = m.group,
					best_score  = m.score,
					first_order = m.opt_idx,
					items       = make([dynamic]Match_Item, 0, 8, context.temp_allocator),
				}
				append(&b.items, m)
				append(&buckets, b)
			} else {
				b := &buckets[found]
				if m.score > b.best_score do b.best_score = m.score
				append(&b.items, m)
			}
		}
		// Sort buckets by (best_score desc, first_order asc), and items within each bucket by (score desc, opt_idx asc).
		slice.sort_by(buckets[:], proc(a, b: Group_Bucket) -> bool {
			if a.best_score != b.best_score do return a.best_score > b.best_score
			return a.first_order < b.first_order
		})
		sel_idx := 0
		for &b in buckets {
			slice.sort_by(b.items[:], proc(a, b: Match_Item) -> bool {
				if a.score != b.score do return a.score > b.score
				return a.opt_idx < b.opt_idx
			})
			if b.name != "" {
				append(&picker.rows, Picker_Row{kind = .Group_Header, opt_idx = b.items[0].opt_idx, sel_idx = -1})
			}
			for m in b.items {
				append(&picker.rows, Picker_Row{kind = .Option, opt_idx = m.opt_idx, sel_idx = sel_idx, match_mask = m.mask, score = m.score})
				sel_idx += 1
			}
		}
	}

	// Pick initial keyboard highlight.
	picker.selected_row = -1
	if select_checked && picker.mode == .Single && q == "" {
		for r, ri in picker.rows {
			if r.kind == .Option && !picker.options[r.opt_idx].disabled && picker.options[r.opt_idx].checked {
				picker.selected_row = ri
				break
			}
		}
	}
	if picker.selected_row < 0 {
		picker.selected_row = picker_first_selectable()
	}
	if picker.selected_row < 0 && picker_custom_row_shown() {
		picker.selected_row = -2
	}
	picker.scroll = 0
	picker_keep_selected_visible()
}

@(private = "file")
picker_row_selectable :: proc(ri: int) -> bool {
	if ri < 0 || ri >= len(picker.rows) do return false
	r := picker.rows[ri]
	return r.kind == .Option && !picker.options[r.opt_idx].disabled
}

@(private = "file")
picker_first_selectable :: proc() -> int {
	for _, i in picker.rows do if picker_row_selectable(i) do return i
	return -1
}

@(private = "file")
picker_last_selectable :: proc() -> int {
	for i := len(picker.rows) - 1; i >= 0; i -= 1 {
		if picker_row_selectable(i) do return i
	}
	return -1
}

@(private = "file")
picker_keep_selected_visible :: proc() {
	if picker.selected_row < 0 || picker.selected_row >= len(picker.rows) do return
	rh := picker_row_h()
	vh := picker.view_h > 0 ? picker.view_h : 260
	row_top := f32(picker.selected_row) * rh
	row_bot := row_top + rh
	// If the row immediately follows a group header, include the header when scrolling upward.
	if picker.selected_row > 0 && picker.rows[picker.selected_row - 1].kind == .Group_Header {
		hdr_top := f32(picker.selected_row - 1) * rh
		if hdr_top < picker.scroll do row_top = hdr_top
	}
	if row_top < picker.scroll {
		picker.scroll = row_top
	} else if row_bot > picker.scroll + vh {
		picker.scroll = row_bot - vh
	}
	_, _, clamped := core.files_visible(len(picker.rows), picker.scroll, vh, rh)
	picker.scroll = clamped
}

@(private = "file")
picker_step :: proc(delta: int) {
	has_custom := picker_custom_row_shown()
	n := len(picker.rows)
	if n == 0 {
		picker.selected_row = has_custom ? -2 : -1
		return
	}
	if delta > 0 {
		if picker.selected_row == -2 {
			picker.selected_row = picker_first_selectable()
		} else {
			start := picker.selected_row < 0 ? 0 : picker.selected_row + 1
			found := -1
			for i := start; i < n; i += 1 {
				if picker_row_selectable(i) {
					found = i
					break
				}
			}
			if found >= 0 {
				picker.selected_row = found
			} else if has_custom {
				picker.selected_row = -2
			} else {
				picker.selected_row = picker_first_selectable()
			}
		}
	} else if delta < 0 {
		if picker.selected_row == -2 {
			picker.selected_row = picker_last_selectable()
		} else {
			start := picker.selected_row < 0 ? n - 1 : picker.selected_row - 1
			found := -1
			for i := start; i >= 0; i -= 1 {
				if picker_row_selectable(i) {
					found = i
					break
				}
			}
			if found >= 0 {
				picker.selected_row = found
			} else if has_custom {
				picker.selected_row = -2
			} else {
				picker.selected_row = picker_last_selectable()
			}
		}
	}
	picker.nav_active = true
	picker_keep_selected_visible()
}

@(private = "file")
picker_page :: proc(dir: int) {
	if len(picker.rows) == 0 do return
	rh := picker_row_h()
	vh := picker.view_h > 0 ? picker.view_h : 260
	page_rows := max(int(vh / rh) - 1, 1)
	cur := picker.selected_row
	if cur < 0 do cur = dir > 0 ? 0 : len(picker.rows) - 1
	target := clamp(cur + dir * page_rows, 0, len(picker.rows) - 1)
	// Snap to nearest selectable row in movement direction, else opposite.
	found := -1
	if dir > 0 {
		for i := target; i < len(picker.rows); i += 1 {
			if picker_row_selectable(i) { found = i; break }
		}
		if found < 0 {
			for i := target; i >= 0; i -= 1 {
				if picker_row_selectable(i) { found = i; break }
			}
		}
	} else {
		for i := target; i >= 0; i -= 1 {
			if picker_row_selectable(i) { found = i; break }
		}
		if found < 0 {
			for i := target; i < len(picker.rows); i += 1 {
				if picker_row_selectable(i) { found = i; break }
			}
		}
	}
	if found >= 0 {
		picker.selected_row = found
		picker.nav_active = true
		picker_keep_selected_visible()
	}
}

// ---- commit / toggle / preset / more actions ----

@(private = "file")
picker_toggle_row :: proc(ri: int) {
	if !picker_row_selectable(ri) do return
	opt := &picker.options[picker.rows[ri].opt_idx]
	opt.checked = !opt.checked
	// Sync live for Atlas Skill Scope picker (keeps adopt preview & tests in sync).
	if _, ok := picker.target.(Picker_Atlas_Skill_Scope); ok {
		atlas_skill_picker_toggle_path(opt.id)
		picker_sync_skill_scope_presets()
	}
	app.redraw = true
}

picker_run_preset :: proc(pi: int) {
	if pi < 0 || pi >= len(picker.presets) do return
	pid := strings.clone(picker.presets[pi].id, context.temp_allocator)
	switch t in picker.target {
	case Picker_Custom:
		if pid == "all" {
			for &opt in picker.options do if !opt.disabled do opt.checked = true
		} else if pid == "clear" {
			for &opt in picker.options do opt.checked = false
		}
		if t.on_preset != nil do t.on_preset(pid, t.user_data)
	case Picker_Atlas_Skill_Scope:
		switch pid {
		case "global", "clear":
			atlas_skill_picker_set_global()
			for &opt in picker.options do opt.checked = false
		case "only_focused":
			atlas_skill_picker_set_only_focused()
			focused := atlas_skill_canonical_project(atlas_focused_project_root(context.temp_allocator), context.temp_allocator)
			for &opt in picker.options do opt.checked = (focused != "" && opt.id == focused)
		case "all":
			for &opt in picker.options {
				if !opt.checked && !opt.disabled {
					opt.checked = true
					atlas_skill_picker_toggle_path(opt.id)
				}
			}
		}
		picker_sync_skill_scope_presets()
	case Picker_Atlas_Subprof_Skills:
		if pid == "all" {
			for &opt in picker.options do if !opt.disabled do opt.checked = true
		} else if pid == "clear" {
			for &opt in picker.options do opt.checked = false
		}
	case Picker_Review_Model, Picker_Subprof_Model, Picker_Subprof_Thinking, Picker_Job_Model, Picker_Job_Owner, Picker_Worktrees:
	}
	app.redraw = true
}

@(private = "file")
picker_sync_skill_scope_presets :: proc() {
	is_global := picker_checked_count() == 0
	focused := atlas_skill_canonical_project(atlas_focused_project_root(context.temp_allocator), context.temp_allocator)
	is_only_f := false
	if picker_checked_count() == 1 && focused != "" {
		for opt in picker.options do if opt.checked && opt.id == focused do is_only_f = true
	}
	for &pr in picker.presets {
		if pr.id == "global" do pr.active = is_global
		else if pr.id == "only_focused" do pr.active = is_only_f
	}
}

@(private = "file")
picker_commit_single :: proc(opt_id: string, is_custom: bool, row_idx := -1) {
	val := strings.clone(opt_id, context.temp_allocator)
	switch t in picker.target {
	case Picker_Custom:
		cb := t.on_pick
		ud := t.user_data
		picker_close()
		if cb != nil do cb(val, is_custom, ud)
	case Picker_Review_Model:
		picker_close()
		if val == "__settings_review_model__" {
			action_run("review_model", "Custom model in Settings…")
		} else {
			ui_do(core.Set_Review_Model{model = val})
		}
	case Picker_Subprof_Model:
		role := strings.clone(t.role, context.temp_allocator)
		scope := strings.clone(t.scope, context.temp_allocator)
		pcwd := strings.clone(t.project_cwd, context.temp_allocator)
		picker_close()
		atlas_subprof_patch_from_menu(core.Subagent_Profile_Set{
			role        = role,
			scope       = scope,
			project_cwd = pcwd,
			model       = val,
		})
	case Picker_Subprof_Thinking:
		role := strings.clone(t.role, context.temp_allocator)
		scope := strings.clone(t.scope, context.temp_allocator)
		pcwd := strings.clone(t.project_cwd, context.temp_allocator)
		picker_close()
		atlas_subprof_patch_from_menu(core.Subagent_Profile_Set{
			role        = role,
			scope       = scope,
			project_cwd = pcwd,
			thinking    = val,
		})
	case Picker_Job_Model:
		picker_close()
		if val == "__custom_inline__" {
			base, _ := job_sheet_model_parts()
			job_sheet_pick_model(base, true)
		} else {
			job_sheet_pick_model(val, false)
		}
	case Picker_Job_Owner:
		owner_idx := -1
		for c, ci in job_sheet.choices {
			if c.value == val {
				owner_idx = ci
				break
			}
		}
		picker_close()
		if owner_idx >= 0 do job_sheet_pick_owner(owner_idx)
	case Picker_Worktrees:
		at := picker_row_action_pos(row_idx)
		picker_close()
		wt_picker_pick(val, at)
	case Picker_Atlas_Skill_Scope, Picker_Atlas_Subprof_Skills:
		picker_close()
	}
}

@(private = "file")
picker_commit_multi :: proc() {
	ids := picker_selected_ids(context.temp_allocator)
	// Clone ids into temp_allocator because picker_close() frees picker.options!
	cloned := make([]string, len(ids), context.temp_allocator)
	for s, i in ids do cloned[i] = strings.clone(s, context.temp_allocator)

	#partial switch t in picker.target {
	case Picker_Custom:
		cb := t.on_apply
		ud := t.user_data
		picker_close()
		if cb != nil do cb(cloned, ud)
	case Picker_Atlas_Skill_Scope:
		for_adopt := t.for_adopt
		picker_close()
		if for_adopt {
			atlas_skill_picker_clear()
		} else {
			atlas_skill_picker_apply_deckhand()
		}
	case Picker_Atlas_Subprof_Skills:
		role := strings.clone(t.role, context.temp_allocator)
		scope := strings.clone(t.scope, context.temp_allocator)
		pcwd := strings.clone(t.project_cwd, context.temp_allocator)
		picker_close()
		atlas_subprof_apply_skills_picker(role, scope, pcwd, cloned)
	case:
		picker_close()
	}
}

@(private = "file")
picker_row_action_pos :: proc(ri: int) -> [2]f32 {
	if ri < 0 || ri >= len(picker.rows) || clay.GetCurrentContext() == nil do return {}
	r := picker.rows[ri]
	if r.kind != .Option do return {}
	if d := clay.GetElementData(clay.ID(picker.more_id_prefix, u32(r.sel_idx))); d.found && d.boundingBox.width > 0 {
		return {d.boundingBox.x, d.boundingBox.y + d.boundingBox.height}
	}
	if d := clay.GetElementData(clay.ID(picker.row_id_prefix, u32(r.sel_idx))); d.found && d.boundingBox.width > 0 {
		return {d.boundingBox.x + d.boundingBox.width - px(MENU_W), d.boundingBox.y + d.boundingBox.height}
	}
	return {}
}

@(private = "file")
picker_trigger_more :: proc(ri: int, at: [2]f32) {
	if ri < 0 || ri >= len(picker.rows) do return
	r := picker.rows[ri]
	if r.kind != .Option do return
	opt := picker.options[r.opt_idx]
	if !opt.has_more do return
	pos := at != {} ? at : picker_row_action_pos(ri)
	val := strings.clone(opt.id, context.temp_allocator)
	#partial switch t in picker.target {
	case Picker_Custom:
		cb := t.on_more
		ud := t.user_data
		picker_close()
		if cb != nil do cb(val, pos, ud)
	case Picker_Worktrees:
		picker_close()
		wt_picker_actions(val, pos)
	}
}

// ---- hit testing & tooltips ----

picker_hit :: proc() -> Hit {
	if !picker.open do return nil
	if picker_searchable() {
		if tf_text(&picker.search) != "" && clay.PointerOver(clay.ID("picker_search_clear")) {
			return Hit_Picker{what = .Search_Clear}
		}
		if clay.PointerOver(clay.ID("picker_search_box")) {
			return Hit_Picker{what = .Search}
		}
	}
	if picker.mode == .Multi {
		for _, pi in picker.presets {
			if clay.PointerOver(clay.ID("picker_preset", u32(pi))) {
				return Hit_Picker{what = .Preset, index = pi}
			}
		}
		if clay.PointerOver(clay.ID("picker_apply")) do return Hit_Picker{what = .Apply}
		if clay.PointerOver(clay.ID("picker_cancel")) do return Hit_Picker{what = .Cancel}
	}
	if picker_custom_row_shown() && clay.PointerOver(clay.ID("picker_custom")) {
		return Hit_Picker{what = .Custom_Row}
	}
	lo := clamp(picker.first_vis, 0, len(picker.rows))
	hi := clamp(picker.last_vis, lo, len(picker.rows))
	for ri in lo ..< hi {
		r := picker.rows[ri]
		if r.kind != .Option do continue
		opt := picker.options[r.opt_idx]
		if opt.has_more && clay.PointerOver(clay.ID(picker.more_id_prefix, u32(r.sel_idx))) {
			return Hit_Picker{what = .Row_More, index = ri}
		}
		if clay.PointerOver(clay.ID(picker.row_id_prefix, u32(r.sel_idx))) {
			return Hit_Picker{what = .Row, index = ri}
		}
	}
	if picker_is_worktrees() && clay.PointerOver(clay.ID("wt_switch")) {
		return Hit_Files{what = .Switcher}
	}
	if clay.PointerOver(clay.ID("picker")) do return Hit_Picker{what = .Box}
	return nil
}

picker_tip :: proc(h: Hit_Picker) -> (label, keys: string) {
	if !picker.open do return "", ""
	#partial switch h.what {
	case .Row:
		if h.index >= 0 && h.index < len(picker.rows) {
			r := picker.rows[h.index]
			if r.kind == .Option {
				return picker.options[r.opt_idx].tip, ""
			}
		}
	case .Row_More:
		return "More actions", ""
	case .Search_Clear:
		return "Clear search", ""
	}
	return "", ""
}

@(private = "file")
picker_pointer_over :: proc(pt: [2]f32) -> bool {
	b := picker.box_rect
	if b[2] > 0 && b[3] > 0 {
		return pt.x >= b[0] && pt.x <= b[0] + b[2] && pt.y >= b[1] && pt.y <= b[1] + b[3]
	}
	if clay.GetCurrentContext() == nil do return false
	if d := clay.GetElementData(clay.ID("picker")); d.found {
		bb := d.boundingBox
		return pt.x >= bb.x && pt.x <= bb.x + bb.width && pt.y >= bb.y && pt.y <= bb.y + bb.height
	}
	return false
}

// ---- event handling ----

picker_event :: proc(e: ^sapp.Event) -> bool {
	if !picker.open do return false
	searchable := picker_searchable()
	f := &picker.search
	cmd := e.modifiers & sapp.MODIFIER_SUPER != 0
	alt := e.modifiers & sapp.MODIFIER_ALT != 0
	shift := e.modifiers & sapp.MODIFIER_SHIFT != 0

	#partial switch e.type {
	case .KEY_DOWN:
		app.redraw = true
		if cmd {
			if e.key_code == .Q do return false
			app.key_taken = true
			if searchable {
				#partial switch e.key_code {
				case .A:
					tf_select_all(f)
				case .C:
					if s := tf_selected_text(f); s != "" do clipboard_set(s)
				case .X:
					if s := tf_selected_text(f); s != "" {
						clipboard_set(s)
						tf_backspace(f)
						picker_rebuild_rows()
					}
				case .V:
					// Sokol delivers .CLIPBOARD_PASTED immediately after ⌘V.
				case .LEFT:
					tf_home(f, shift)
				case .RIGHT:
					tf_end(f, shift)
				case .BACKSPACE:
					tf_delete_to_start(f)
					picker_rebuild_rows()
				}
			}
			return true
		}

		#partial switch e.key_code {
		case .ESCAPE:
			app.key_taken = true
			picker_close(cancelled = true)
			return true
		case .UP:
			app.key_taken = true
			picker_step(-1)
			return true
		case .DOWN:
			app.key_taken = true
			picker_step(1)
			return true
		case .TAB:
			app.key_taken = true
			picker_step(shift ? -1 : 1)
			return true
		case .PAGE_UP:
			app.key_taken = true
			picker_page(-1)
			return true
		case .PAGE_DOWN:
			app.key_taken = true
			picker_page(1)
			return true
		case .HOME:
			app.key_taken = true
			if first := picker_first_selectable(); first >= 0 {
				picker.selected_row = first
				picker.nav_active = true
				picker_keep_selected_visible()
			}
			return true
		case .END:
			app.key_taken = true
			if last := picker_last_selectable(); last >= 0 {
				picker.selected_row = last
				picker.nav_active = true
				picker_keep_selected_visible()
			} else if picker_custom_row_shown() {
				picker.selected_row = -2
			}
			return true
		case .ENTER, .KP_ENTER:
			app.key_taken = true
			if picker.mode == .Multi {
				picker_commit_multi()
			} else if picker.selected_row == -2 && picker_custom_row_shown() {
				picker_commit_single(strings.trim_space(tf_text(f)), true)
			} else if picker_row_selectable(picker.selected_row) {
				opt := picker.options[picker.rows[picker.selected_row].opt_idx]
				picker_commit_single(opt.id, false, picker.selected_row)
			} else if picker_custom_row_shown() {
				picker_commit_single(strings.trim_space(tf_text(f)), true)
			}
			return true
		case .SPACE:
			if picker.mode == .Multi {
				// Toggle checkbox without closing when not actively typing a multi-word query.
				if !searchable || picker.nav_active || tf_text(f) == "" {
					app.key_taken = true
					if picker_row_selectable(picker.selected_row) {
						picker_toggle_row(picker.selected_row)
					}
					return true
				}
			} else if !searchable {
				app.key_taken = true
				if picker_row_selectable(picker.selected_row) {
					opt := picker.options[picker.rows[picker.selected_row].opt_idx]
					if opt.has_more do picker_trigger_more(picker.selected_row, {})
					else do picker_commit_single(opt.id, false, picker.selected_row)
				}
				return true
			}
		case .RIGHT:
			// In pickers with row actions (e.g. worktrees), → opens row actions when search is empty or cursor at end.
			if picker_row_selectable(picker.selected_row) &&
			   picker.options[picker.rows[picker.selected_row].opt_idx].has_more &&
			   (!searchable || tf_text(f) == "") {
				app.key_taken = true
				picker_trigger_more(picker.selected_row, {})
				return true
			}
			if searchable {
				app.key_taken = true
				if alt do tf_word_right(f, shift)
				else do tf_move(f, 1, shift)
			} else {
				app.key_taken = true
			}
			return true
		case .LEFT:
			app.key_taken = true
			if searchable {
				if alt do tf_word_left(f, shift)
				else do tf_move(f, -1, shift)
			}
			return true
		case .BACKSPACE:
			app.key_taken = true
			if searchable {
				if alt do tf_delete_word_left(f)
				else do tf_backspace(f)
				picker.nav_active = false
				picker_rebuild_rows()
			}
			return true
		case .DELETE:
			app.key_taken = true
			if searchable {
				tf_delete(f)
				picker.nav_active = false
				picker_rebuild_rows()
			}
			return true
		}
		if !searchable {
			app.key_taken = true
		}
		return true

	case .CHAR:
		if searchable && !cmd && e.char_code >= 0x20 && e.char_code != 0x7f {
			if r, ok := utf16_unit(&app_surrogate, e.char_code); ok {
				tf_insert(f, utf8_string(r))
				picker.nav_active = false
				picker_rebuild_rows()
				app.redraw = true
			}
		}
		return true

	case .CLIPBOARD_PASTED:
		if searchable {
			tf_insert(f, clipboard_text())
			picker.nav_active = false
			picker_rebuild_rows()
			app.redraw = true
		}
		return true

	case .MOUSE_MOVE:
		app.pointer = {e.mouse_x, e.mouse_y}
		clay.SetPointerState({e.mouse_x, e.mouse_y}, false)
		h := picker_hit()
		set_hover(h, false)
		if ph, ok := h.(Hit_Picker); ok {
			if (ph.what == .Row || ph.what == .Row_More) && picker_row_selectable(ph.index) && ph.index != picker.selected_row {
				picker.selected_row = ph.index
				app.redraw = true
			} else if ph.what == .Custom_Row && picker.selected_row != -2 {
				picker.selected_row = -2
				app.redraw = true
			}
		}
		return true

	case .MOUSE_DOWN:
		app.pointer = {e.mouse_x, e.mouse_y}
		clay.SetPointerState({e.mouse_x, e.mouse_y}, false)
		h := picker_hit()
		if h == nil {
			picker_close(cancelled = true)
			return true
		}
		if fh, ok := h.(Hit_Files); ok && fh.what == .Switcher {
			picker_close(cancelled = true)
			return true
		}
		ph, ok := h.(Hit_Picker)
		if !ok {
			picker_close(cancelled = true)
			return true
		}
		switch ph.what {
		case .Box, .Search:
			// Keep open; click inside search box keeps caret focused.
			if ph.what == .Search && searchable {
				f.cursor = len(f.buf)
				f.anchor = f.cursor
				app.redraw = true
			}
		case .Search_Clear:
			if searchable {
				tf_set(f, "")
				f.scroll_x = 0
				picker.nav_active = false
				picker_rebuild_rows()
				app.redraw = true
			}
		case .Preset:
			if e.mouse_button == .LEFT do picker_run_preset(ph.index)
		case .Row_More:
			picker_trigger_more(ph.index, {e.mouse_x, e.mouse_y})
		case .Row:
			if !picker_row_selectable(ph.index) do return true
			opt := picker.options[picker.rows[ph.index].opt_idx]
			if e.mouse_button == .RIGHT && opt.has_more {
				picker_trigger_more(ph.index, {e.mouse_x, e.mouse_y})
			} else if e.mouse_button == .LEFT {
				if picker.mode == .Multi {
					picker.selected_row = ph.index
					picker_toggle_row(ph.index)
				} else {
					picker_commit_single(opt.id, false, ph.index)
				}
			}
		case .Custom_Row:
			if e.mouse_button == .LEFT && picker_custom_row_shown() {
				picker_commit_single(strings.trim_space(tf_text(f)), true)
			}
		case .Cancel:
			if e.mouse_button == .LEFT do picker_close(cancelled = true)
		case .Apply:
			if e.mouse_button == .LEFT do picker_commit_multi()
		}
		return true

	case .MOUSE_SCROLL:
		if picker_pointer_over({e.mouse_x, e.mouse_y}) && len(picker.rows) > 0 {
			delta := picker_scroll_delta(e)
			rh := picker_row_h()
			vh := picker.view_h > 0 ? picker.view_h : 260
			_, _, clamped := core.files_visible(len(picker.rows), picker.scroll + delta, vh, rh)
			if clamped != picker.scroll {
				picker.scroll = clamped
				app.redraw = true
			}
		}
		return true

	case .KEY_UP, .MOUSE_UP:
		return true
	}
	return false
}

// ---- layout ----

@(private = "file")
picker_draw_matched_label :: proc(shown: string, mask: u64, base_col, match_col: core.Rgba, base_font, match_font: u16) {
	if mask == 0 {
		clay.TextDynamic(shown, txt_single(base_col, base_font))
		return
	}
	if clay.UI()({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
		start, ri := 0, 0
		cur_on := false
		for _, off in shown {
			on := ri < 64 && mask & (1 << u64(ri)) != 0
			if off > start && on != cur_on {
				clay.TextDynamic(shown[start:off], txt_single(cur_on ? match_col : base_col, cur_on ? match_font : base_font))
				start = off
			}
			cur_on = on
			ri += 1
		}
		if start < len(shown) {
			clay.TextDynamic(shown[start:], txt_single(cur_on ? match_col : base_col, cur_on ? match_font : base_font))
		}
	}
}

@(private = "file")
picker_pref_width :: proc() -> f32 {
	need: f32 = 0
	n_sample := min(len(picker.options), 120)
	for i in 0 ..< n_sample {
		opt := picker.options[i]
		w := text_w(opt.label) + px(ICON_SIZE_SM + GAP_INLINE)
		if !picker.two_line && opt.detail != "" {
			w += min(text_w(opt.detail, FONT_UI_SMALL), px(180)) + px(SP_3)
		}
		if opt.badge != "" {
			w += min(text_w(opt.badge, FONT_UI_SMALL), px(120)) + px(SP_2)
		}
		if opt.has_more do w += px(ROW_BUTTON)
		need = max(need, w)
	}
	box_w := need + px(2 * PAD_OVERLAY + 2 * PAD_ROW + FILES_SCROLL_THUMB + 6)
	if picker.anchor[2] > 0 do box_w = max(box_w, picker.anchor[2])
	return clamp(box_w, px(picker.min_w), px(picker.max_w))
}

picker_layout :: proc(w, h: f32) {
	if !picker.open do return
	if picker_is_worktrees() {
		if !wt_picker_sync() do return
	}

	// Keep filtered rows fresh if search buffer changed externally.
	q := strings.trim_space(tf_text(&picker.search))
	if q != picker.last_query {
		picker_rebuild_rows()
	}

	th := theme()
	searchable := picker_searchable()
	has_presets := picker.mode == .Multi && len(picker.presets) > 0
	has_custom := picker_custom_row_shown()
	has_footer := picker.mode == .Multi
	has_err := picker.error_note != ""
	rh := picker_row_h()

	// Sticky chrome height (logical px).
	chrome_h := f32(2 * PAD_OVERLAY)
	if searchable do chrome_h += PICKER_SEARCH_H + SP_1
	if has_presets do chrome_h += PICKER_PRESET_H + SP_1
	if has_custom do chrome_h += PICKER_CUSTOM_H + SP_1
	if has_err do chrome_h += PICKER_ERR_H + SP_1
	if has_footer do chrome_h += PICKER_FOOTER_H + SP_1

	list_content_h := len(picker.rows) > 0 ? f32(len(picker.rows)) * rh : f32(PICKER_ROW_H + SP_2)
	pref_h := px(chrome_h + list_content_h)
	pref_w := picker_pref_width()
	max_h_px := picker.max_h > 0 ? px(picker.max_h) : px(POPOVER_MAX_H_LOGICAL)
	place := place_popover(picker.anchor, pref_w, pref_h, w, h, max_h_px)

	dpi := max(app.dpi, f32(1))
	list_view_h := max(place.h / dpi - chrome_h, rh)
	picker.view_h = list_view_h
	first, last, sc := core.files_visible(len(picker.rows), picker.scroll, list_view_h, rh)
	picker.scroll = sc
	picker.first_vis = first
	picker.last_vis = last
	offset_pt := sc - f32(first) * rh
	overflow := len(picker.rows) > 0 && list_content_h > list_view_h + 0.5

	z := z_for_popover()
	inner_w := max(place.w - px(2 * PAD_OVERLAY), px(64))
	row_area_w := overflow ? max(inner_w - px(FILES_SCROLL_THUMB + 2), px(48)) : inner_w
	picker.box_rect = {place.x, place.y, place.w, place.h}

	if clay.UI(clay.ID("picker"))({
		layout = {
			sizing          = {clay.SizingFixed(place.w), clay.SizingFixed(place.h)},
			layoutDirection = .TopToBottom,
			padding         = clay.PaddingAll(pu(PAD_OVERLAY)),
			childGap        = pu(SP_1),
		},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius    = clay.CornerRadiusAll(px(RADIUS_MD + SP_1)),
		border          = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
		floating        = {attachTo = .Root, offset = {place.x, place.y}, zIndex = z},
	}) {
		overlay_shadow("picker_shadow", z)

		// 1. Sticky search bar
		if searchable {
			ui_text_input({
				box_id      = clay.ID("picker_search_box"),
				text_id     = clay.ID("picker_search_text"),
				field       = &picker.search,
				placeholder = picker.placeholder,
				focused     = true,
				width       = inner_w,
				height      = PICKER_SEARCH_H,
				radius      = RADIUS_SM,
				bg          = th.bg_field,
				weight      = FONT_UI_SMALL,
				lead_icon   = .Search,
				show_clear  = tf_text(&picker.search) != "",
				clear_id    = clay.ID("picker_search_clear"),
				clear_hit   = Hit_Picker{what = .Search_Clear},
			})
		}

		// 2. Sticky quick-preset strip (Multi-select)
		if has_presets {
			if clay.UI(clay.ID("picker_presets"))({
				layout = {
					sizing         = {clay.SizingGrow(), clay.SizingFixed(px(PICKER_PRESET_H))},
					childGap       = pu(SP_1),
					childAlignment = {y = .Center},
				},
				clip = {horizontal = true},
			}) {
				rem := inner_w
				for pr, pi in picker.presets {
					if rem < px(36) do break
					pid := clay.ID("picker_preset", u32(pi))
					phov := ui_hover == Hit(Hit_Picker{what = .Preset, index = pi})
					btn_max := min(rem, max(inner_w * 0.55, px(72)))
					ui_button(
						id       = pid,
						label    = pr.label,
						variant  = .Chip,
						hovered  = phov,
						selected = pr.active,
						small    = true,
						max_w    = btn_max,
					)
					rem -= min(ui_button_w(pr.label, .Chip, small = true), btn_max) + px(SP_1)
				}
			}
		}

		// 3. Virtualized scrollable list + scrollbar thumb
		list_h_px := max(px(list_view_h), px(rh))
		if clay.UI()({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(list_h_px)}, childGap = pu(overflow ? 2 : 0)},
		}) {
			if clay.UI(clay.ID("picker_list"))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(list_h_px)}, layoutDirection = .TopToBottom},
				clip   = {vertical = true, childOffset = {0, -px(offset_pt)}},
			}) {
				if len(picker.rows) == 0 {
					if clay.UI()({
						layout = {
							sizing         = {clay.SizingGrow(), clay.SizingFixed(px(PICKER_ROW_H))},
							padding        = {pu(PAD_ROW), pu(PAD_ROW), 0, 0},
							childAlignment = {y = .Center},
						},
					}) {
						clay.TextDynamic(clip(picker.empty_text, max(row_area_w - px(2 * PAD_ROW), px(32)), FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
					}
				} else {
					for ri in first ..< last {
						picker_draw_row(ri, row_area_w, rh)
					}
				}
			}
			if overflow {
				scroll_thumb(list_h_px, px(list_content_h), px(sc), clay.ID("picker_thumb"))
			}
		}

		// 4. Optional sticky "Use custom: <query>" row (Single-select with allow_custom)
		if has_custom {
			cid := clay.ID("picker_custom")
			sel := picker.selected_row == -2
			hov := ui_hover == Hit(Hit_Picker{what = .Custom_Row})
			bg, em := overlay(cid, sel, hov)
			if clay.UI(cid)({
				layout = {
					sizing         = {clay.SizingGrow(), clay.SizingFixed(px(PICKER_CUSTOM_H))},
					padding        = {pu(PAD_ROW), pu(PAD_ROW), 0, 0},
					childGap       = pu(GAP_INLINE),
					childAlignment = {y = .Center},
				},
				backgroundColor = bg,
				cornerRadius    = clay.CornerRadiusAll(px(RADIUS_SM)),
				border          = {color = cc(th.border), width = {top = pu(core.BORDER_W)}},
			}) {
				icon(.Plus, th.accent, ICON_SIZE_SM)
				lbl := fmt.tprintf("Use custom: %s", q)
				room := max(inner_w - px(2 * PAD_ROW + ICON_SIZE_SM + GAP_INLINE), px(32))
				clay.TextDynamic(clip(lbl, room, FONT_UI_SMALL), txt_single(mix(th.text_secondary, th.text, em), FONT_UI_SMALL))
			}
		}

		// 5. Optional sticky error line
		if has_err {
			if clay.UI(clay.ID("picker_err"))({
				layout = {
					sizing         = {clay.SizingGrow(), clay.SizingFixed(px(PICKER_ERR_H))},
					padding        = {pu(PAD_ROW), pu(PAD_ROW), 0, 0},
					childAlignment = {y = .Center},
				},
			}) {
				clay.TextDynamic(clip(picker.error_note, max(inner_w - px(2 * PAD_ROW), px(32)), FONT_UI_SMALL), txt_single(th.error, FONT_UI_SMALL))
			}
		}

		// 6. Sticky footer (Multi-select: count + Cancel + Apply/Done)
		if has_footer {
			cnt := picker_checked_count()
			sum_lbl: string
			if cnt == 0 && picker.empty_means_all {
				sum_lbl = picker.empty_all_label != "" ? picker.empty_all_label : "All"
			} else if cnt == 1 {
				sum_lbl = "1 selected"
			} else {
				sum_lbl = fmt.tprintf("%d selected", cnt)
			}
			cancel_w := ui_button_w("Cancel", .Secondary, small = true)
			apply_w := ui_button_w(picker.apply_label, .Primary, small = true)
			sum_room := max(inner_w - cancel_w - apply_w - px(2 * SP_1 + 2 * PAD_ROW), px(32))
			if clay.UI(clay.ID("picker_foot"))({
				layout = {
					sizing         = {clay.SizingGrow(), clay.SizingFixed(px(PICKER_FOOTER_H))},
					padding        = {pu(PAD_ROW), pu(SP_1), pu(SP_1), 0},
					childGap       = pu(SP_1),
					childAlignment = {y = .Center},
				},
				border = {color = cc(th.border), width = {top = pu(core.BORDER_W)}},
			}) {
				clay.TextDynamic(clip(sum_lbl, sum_room, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				spacer()
				ui_button(
					id      = clay.ID("picker_cancel"),
					label   = "Cancel",
					variant = .Secondary,
					hovered = ui_hover == Hit(Hit_Picker{what = .Cancel}),
					small   = true,
					fixed_w = cancel_w,
				)
				ui_button(
					id      = clay.ID("picker_apply"),
					label   = picker.apply_label,
					variant = .Primary,
					hovered = ui_hover == Hit(Hit_Picker{what = .Apply}),
					small   = true,
					fixed_w = apply_w,
				)
			}
		}
	}
}

@(private = "file")
picker_draw_row :: proc(ri: int, row_w, rh: f32) {
	th := theme()
	r := picker.rows[ri]
	opt := picker.options[r.opt_idx]
	inner := max(row_w - px(2 * PAD_ROW), px(32))

	if r.kind == .Group_Header {
		hid := clay.ID("picker_head", u32(ri))
		decl := clay.ElementDeclaration{
			layout = {
				sizing         = {clay.SizingGrow(), clay.SizingFixed(px(rh))},
				padding        = {pu(PAD_ROW), pu(PAD_ROW), pu(ri > 0 ? SP_1 : 0), 0},
				childAlignment = {y = .Center},
			},
		}
		if ri > 0 {
			decl.border = {color = cc(th.border), width = {top = pu(core.BORDER_W)}}
		}
		if clay.UI(hid)(decl) {
			clay.TextDynamic(clip(opt.group, inner, FONT_UI_SMALL | WEIGHT_HEADER), txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
		}
		return
	}

	rid := clay.ID(picker.row_id_prefix, u32(r.sel_idx))
	sel := ri == picker.selected_row
	hov := ui_hover == Hit(Hit_Picker{what = .Row, index = ri}) || ui_hover == Hit(Hit_Picker{what = .Row_More, index = ri})
	bg, em := overlay(rid, sel, hov && !opt.disabled)
	if picker.mode == .Multi && opt.checked && !sel && !hov {
		bg = cc(with_alpha(th.accent, 0.08))
	}

	if clay.UI(rid)({
		layout = {
			sizing         = {clay.SizingGrow(), clay.SizingFixed(px(rh))},
			padding        = {pu(PAD_ROW), pu(PAD_ROW), 0, 0},
			childGap       = pu(GAP_INLINE),
			childAlignment = {y = .Center},
		},
		backgroundColor = bg,
		cornerRadius    = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		// Leading checkbox / checkmark / icon
		lead_w: f32 = 0
		if picker.mode == .Multi {
			box_lbl := opt.checked ? "☑" : "☐"
			box_col := opt.checked ? th.accent : th.text_muted
			clay.TextDynamic(box_lbl, txt_single(box_col, FONT_UI_SMALL))
			lead_w = text_w(box_lbl, FONT_UI_SMALL) + px(GAP_INLINE)
		} else if opt.checked {
			icon(.Check, th.accent, ICON_SIZE_SM)
			lead_w = px(ICON_SIZE_SM + GAP_INLINE)
		} else if opt.icon != .None {
			icon(opt.icon, th.text_muted, ICON_SIZE_SM)
			lead_w = px(ICON_SIZE_SM + GAP_INLINE)
		} else {
			// Reserve consistent left gutter when any single-select option is checked or has an icon.
			icon(.None, {}, ICON_SIZE_SM)
			lead_w = px(ICON_SIZE_SM + GAP_INLINE)
		}

		more_w := opt.has_more ? px(ROW_BUTTON - SP_1 + GAP_INLINE) : f32(0)
		text_room := max(inner - lead_w - more_w, px(24))

		if picker.two_line {
			if clay.UI()({
				layout = {
					sizing          = {clay.SizingGrow(), clay.SizingFit()},
					layoutDirection = .TopToBottom,
					childGap        = pu(2),
				},
			}) {
				// Line 1: label + badge
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					badge_w: f32 = 0
					badge_shown := ""
					if opt.badge != "" {
						badge_shown = clip(opt.badge, text_room * 0.48, FONT_UI_SMALL)
						badge_w = text_w(badge_shown, FONT_UI_SMALL) + px(SP_2)
					}
					lfont: u16 = opt.checked ? WEIGHT_BOLD : WEIGHT_REGULAR
					lcol := opt.disabled ? th.text_muted : mix(th.text_secondary, th.text, em)
					shown := clip(opt.label, max(text_room - badge_w, px(24)), lfont)
					picker_draw_matched_label(shown, r.match_mask, lcol, th.text, lfont, WEIGHT_BOLD)
					spacer()
					if badge_shown != "" {
						bcol := opt.badge_col != {} ? opt.badge_col : th.text_muted
						clay.TextDynamic(badge_shown, txt_single(bcol, FONT_UI_SMALL))
					}
				}
				// Line 2: detail
				if opt.detail != "" {
					clay.TextDynamic(clip(opt.detail, text_room, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
		} else {
			// Single-line row: label + optional badge + spacer + optional detail
			badge_w: f32 = 0
			badge_shown := ""
			if opt.badge != "" {
				badge_shown = clip(opt.badge, min(px(88), text_room * 0.35), FONT_UI_SMALL)
				badge_w = ui_badge_w(badge_shown) + px(SP_1)
			}
			detail_w: f32 = 0
			detail_shown := ""
			if opt.detail != "" {
				det_room := max(min(text_room * 0.42, text_w(opt.detail, FONT_UI_SMALL)), f32(0))
				if det_room >= px(28) {
					detail_shown = clip_path_left(opt.detail, det_room, FONT_UI_SMALL)
					detail_w = text_w(detail_shown, FONT_UI_SMALL) + px(SP_2)
				}
			}
			lfont: u16 = opt.checked ? WEIGHT_BOLD : WEIGHT_REGULAR
			lcol := opt.disabled ? th.text_muted : mix(th.text_secondary, th.text, em)
			lbl_room := max(text_room - badge_w - detail_w, px(24))
			shown := clip(opt.label, lbl_room, lfont)
			picker_draw_matched_label(shown, r.match_mask, lcol, th.text, lfont, WEIGHT_BOLD)
			if badge_shown != "" {
				bcol := opt.badge_col != {} ? opt.badge_col : th.accent
				ui_badge(badge_shown, bcol)
			}
			if detail_shown != "" {
				spacer()
				clay.TextDynamic(detail_shown, txt_single(th.text_muted, FONT_UI_SMALL))
			}
		}

		// Trailing `…` button when opt.has_more is set (e.g. worktrees row actions)
		if opt.has_more {
			mid := clay.ID(picker.more_id_prefix, u32(r.sel_idx))
			mhov := ui_hover == Hit(Hit_Picker{what = .Row_More, index = ri})
			mshown := hov || sel
			mbg, _ := overlay(mid, false, mhov)
			if clay.UI(mid)({
				layout = {
					sizing         = {clay.SizingFixed(px(ROW_BUTTON - SP_1)), clay.SizingFixed(px(ROW_BUTTON - SP_1))},
					childAlignment = {x = .Center, y = .Center},
				},
				backgroundColor = mshown ? mbg : {},
				cornerRadius    = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				icon(.More, mshown ? (mhov ? th.text : th.text_muted) : {}, ICON_SIZE_SM)
			}
		}
	}
}

// ---- shared 250-model list builder (provider-grouped, fuzzy-searchable) ----

@(private = "file")
picker_append_pi_models :: proc(opts: ^[dynamic]Picker_Option, cur_model: string, skip_a := "", skip_b := "") -> (cur_seen: bool) {
	snap := core.pi_models_snapshot(context.temp_allocator)
	n := min(len(snap), core.PI_MODELS_WIRE_MAX)
	// Sort a copy by (provider asc, id asc) so provider groups are contiguous & alphabetical.
	sorted := make([]core.Pi_Model_Entry, n, context.temp_allocator)
	for i in 0 ..< n do sorted[i] = snap[i]
	slice.sort_by(sorted, proc(a, b: core.Pi_Model_Entry) -> bool {
		pa, na := picker_split_provider(a.id)
		pb, nb := picker_split_provider(b.id)
		if pa != pb do return pa < pb
		return na < nb
	})
	for m in sorted {
		if (skip_a != "" && m.id == skip_a) || (skip_b != "" && m.id == skip_b) do continue
		if cur_model != "" && m.id == cur_model do cur_seen = true
		prov, name := picker_split_provider(m.id)
		append(opts, Picker_Option{
			id           = m.id,
			label        = name,
			group        = prov != "" ? prov : "other",
			detail       = m.thinking ? "thinking" : "",
			search_extra = m.id,
			checked      = cur_model != "" && cur_model == m.id,
		})
	}
	return cur_seen
}

// ---- concrete dropdown openers ----

picker_open_review_model :: proc(anchor: [4]f32) {
	core.pi_models_refresh()
	cur := state.settings.review_model
	opts := make([dynamic]Picker_Option, 0, 64, context.temp_allocator)
	append(&opts, Picker_Option{
		id      = "",
		label   = "Not set (reviews paused)",
		checked = cur == "",
	})
	am := core.agent_model()
	if am != "" {
		append(&opts, Picker_Option{
			id           = am,
			label        = fmt.tprintf("Atlas's model (%s)", am),
			search_extra = am,
			checked      = cur == am,
		})
	}
	am_base, _ := core.agent_model_split(am)
	cur_seen := cur == "" || cur == am
	if picker_append_pi_models(&opts, cur, am, am_base) do cur_seen = true
	if !cur_seen && cur != "" {
		prov, name := picker_split_provider(cur)
		append(&opts, Picker_Option{
			id           = cur,
			label        = name != "" ? name : cur,
			group        = prov != "" ? prov : "custom",
			search_extra = cur,
			checked      = true,
		})
	}
	append(&opts, Picker_Option{
		id    = "__settings_review_model__",
		label = "Custom model in Settings…",
		group = "Other",
	})
	picker_open_with({
		mode         = .Single,
		target       = Picker_Review_Model{},
		anchor       = anchor,
		searchable   = true,
		allow_custom = true,
		placeholder  = "Search models (provider/id)…",
		empty_text   = "No matching models",
		min_w        = 300,
		max_w        = 460,
	}, opts[:])
}

picker_open_subprof_model :: proc(role, scope, project_cwd, current: string, anchor: [4]f32) {
	core.pi_models_refresh()
	opts := make([dynamic]Picker_Option, 0, 64, context.temp_allocator)
	is_inherit := current == "" || current == "inherit"
	append(&opts, Picker_Option{
		id      = "",
		label   = "Inherit (parent default)",
		checked = is_inherit,
	})
	cur_seen := is_inherit
	if picker_append_pi_models(&opts, is_inherit ? "" : current) do cur_seen = true
	if !cur_seen && current != "" {
		prov, name := picker_split_provider(current)
		append(&opts, Picker_Option{
			id           = current,
			label        = name != "" ? name : current,
			group        = prov != "" ? prov : "custom",
			search_extra = current,
			checked      = true,
		})
	}
	picker_open_with({
		mode         = .Single,
		target       = Picker_Subprof_Model{role = role, scope = scope, project_cwd = project_cwd, current = current},
		anchor       = anchor,
		searchable   = true,
		allow_custom = true,
		placeholder  = "Search models (provider/id)…",
		empty_text   = "No matching models",
		min_w        = 300,
		max_w        = 460,
	}, opts[:])
}

picker_open_subprof_thinking :: proc(role, scope, project_cwd, current: string, anchor: [4]f32) {
	opts := make([dynamic]Picker_Option, 0, 8, context.temp_allocator)
	append(&opts, Picker_Option{
		id      = "",
		label   = "Default",
		checked = current == "",
	})
	for lvl in ([7]string{"off", "minimal", "low", "medium", "high", "xhigh", "max"}) {
		append(&opts, Picker_Option{
			id      = lvl,
			label   = lvl,
			checked = current == lvl,
		})
	}
	picker_open_with({
		mode        = .Single,
		target      = Picker_Subprof_Thinking{role = role, scope = scope, project_cwd = project_cwd, current = current},
		anchor      = anchor,
		searchable  = false, // auto-shows search because len(opts) == 8 >= PICKER_SEARCH_THRESHOLD
		placeholder = "Filter thinking levels…",
		min_w       = 200,
		max_w       = 280,
	}, opts[:])
}

picker_open_job_model :: proc(anchor: [4]f32) {
	core.pi_models_refresh()
	base, _ := job_sheet_model_parts()
	def_model := core.pi_default_model(context.temp_allocator)
	def_label := def_model != "" ? fmt.tprintf("pi's default (%s)", def_model) : "pi's default"

	opts := make([dynamic]Picker_Option, 0, 64, context.temp_allocator)
	append(&opts, Picker_Option{
		id      = "",
		label   = def_label,
		checked = base == "" && !job_sheet.custom_model,
	})
	cur_seen := base == ""
	if picker_append_pi_models(&opts, job_sheet.custom_model ? "" : base) do cur_seen = true
	if !cur_seen && !job_sheet.custom_model && base != "" {
		prov, name := picker_split_provider(base)
		append(&opts, Picker_Option{
			id           = base,
			label        = name != "" ? name : base,
			group        = prov != "" ? prov : "custom",
			search_extra = base,
			checked      = true,
		})
	}
	append(&opts, Picker_Option{
		id      = "__custom_inline__",
		label   = "Custom model…",
		group   = "Other",
		checked = job_sheet.custom_model,
	})
	picker_open_with({
		mode         = .Single,
		target       = Picker_Job_Model{},
		anchor       = anchor,
		searchable   = true,
		allow_custom = true,
		placeholder  = "Search models (provider/id)…",
		empty_text   = "No matching models",
		min_w        = 300,
		max_w        = 460,
	}, opts[:])
}

picker_open_job_owner :: proc(anchor: [4]f32) {
	opts := make([dynamic]Picker_Option, 0, len(job_sheet.choices), context.temp_allocator)
	for c in job_sheet.choices {
		append(&opts, Picker_Option{
			id           = c.value,
			label        = c.label,
			detail       = c.folder,
			search_extra = c.folder,
			checked      = c.value == job_sheet.owner,
		})
	}
	picker_open_with({
		mode          = .Single,
		target        = Picker_Job_Owner{},
		anchor        = anchor,
		searchable    = true,
		placeholder   = "Search projects…",
		empty_text    = "No matching projects",
		min_w         = 280,
		max_w         = 440,
		row_id_prefix = "menurow", // preserves scene clickid menurow 0 (tests/scripts/jobs.txt)
	}, opts[:])
}
