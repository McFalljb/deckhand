package main

// Unified, virtualized, fuzzy-searchable floating picker (window-only).
//
// Built on ui_overlay.odin (place_popover, z_for_popover, scroll_thumb, overlay_active)
// and ui_kit.odin (ui_text_input, ui_button, txt_single).
//
// Modes:
//   - Single: fuzzy search (auto-shown when len(options) >= 8 or searchable = true),
//     optional group headers, optional "Use custom: <query>" sticky footer,
//     virtualized via core.files_visible, smooth wheel/trackpad scrolling with scroll_thumb,
//     and full keyboard navigation (↑/↓/PgUp/PgDn/Home/End/Enter/Esc).
//   - Multi: click or Space toggles checkboxes without closing, sticky search input,
//     quick preset strip (All / Clear / custom presets), and sticky footer with count + Apply/Done.

import "base:runtime"
import "core:fmt"
import "core:slice"
import "core:strings"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

PICKER_SEARCH_THRESHOLD :: 8
PICKER_ROW_H            :: MENU_ROW_H
PICKER_ROW_H_TWO_LINE   :: 38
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

Picker_Kind :: enum u8 {
	Custom,
	Review_Model,
	Subprof_Model,
	Subprof_Thinking,
	Job_Model,
	Job_Owner,
	Worktrees,
	Skill_Scope,
	Subprof_Skills,
}

Picker_Option :: struct {
	id:           string,
	label:        string,
	detail:       string,
	group:        string,
	badge:        string,
	badge_col:    core.Rgba,
	search_extra: string,
	tip:          string,
	icon:         core.Icon,
	checked:      bool,
	disabled:     bool,
	has_more:     bool,
	two_line:     bool,
}

Picker_Preset :: struct {
	id:     string,
	label:  string,
	active: bool,
}

Picker_Callbacks :: struct {
	user_data: rawptr,
	on_pick:   proc(opt_id: string, is_custom: bool, row_pos: [2]f32, user_data: rawptr),
	on_apply:  proc(selected_ids: []string, user_data: rawptr),
	on_toggle: proc(opt_id: string, checked: bool, user_data: rawptr),
	on_preset: proc(preset_id: string, user_data: rawptr),
	on_more:   proc(opt_id: string, at: [2]f32, user_data: rawptr),
	on_cancel: proc(user_data: rawptr),
	on_close:  proc(user_data: rawptr),
	on_sync:   proc(user_data: rawptr) -> bool,
}

Picker_Config :: struct {
	mode:            Picker_Mode,
	kind:            Picker_Kind,
	cb:              Picker_Callbacks,
	anchor:          [4]f32,
	searchable:      bool,
	allow_custom:    bool,
	two_line:        bool,
	empty_means_all: bool,
	empty_all_label: string,
	placeholder:     string,
	empty_text:      string,
	apply_label:     string,
	error_note:      string,
	min_w:           f32,
	max_w:           f32,
	max_h:           f32,
	row_id_prefix:   string,
	more_id_prefix:  string,
	presets:         []Picker_Preset,
}

Picker_Row_Kind :: enum u8 {
	Group_Header,
	Option,
}

Picker_Row :: struct {
	kind:       Picker_Row_Kind,
	opt_idx:    int,
	sel_idx:    int,
	match_mask: u64,
	score:      int,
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
	index: int,
}

Picker_State :: struct {
	open:                       bool,
	mode:                       Picker_Mode,
	kind:                       Picker_Kind,
	cb:                         Picker_Callbacks,
	anchor:                     [4]f32,
	searchable:                 bool,
	allow_custom:               bool,
	two_line:                   bool,
	empty_means_all:            bool,
	empty_all_label:            string,
	placeholder:                string,
	empty_text:                 string,
	apply_label:                string,
	error_note:                 string,
	min_w:                      f32,
	max_w:                      f32,
	max_h:                      f32,
	row_id_prefix:              string,
	more_id_prefix:             string,

	options:                    [dynamic]Picker_Option,
	presets:                    [dynamic]Picker_Preset,
	rows:                       [dynamic]Picker_Row,
	search:                     Text_Field,
	last_query:                 string,

	selected_row:               int,
	exact_match:                bool,
	has_direct_match:           bool,
	nav_active:                 bool,
	pending_scroll_to_selected: bool,

	scroll:                     f32,
	view_h:                     f32,
	first_vis:                  int,
	last_vis:                   int,
	box_rect:                   [4]f32,
}

picker: Picker_State

// ---- predicates & queries ----

picker_open :: proc() -> bool { return picker.open }

picker_is :: proc(kind: Picker_Kind) -> bool { return picker.open && picker.kind == kind }

picker_searchable :: proc() -> bool {
	return picker.open && (picker.searchable || len(picker.options) >= PICKER_SEARCH_THRESHOLD)
}

picker_row_h :: proc() -> f32 {
	return picker.two_line ? PICKER_ROW_H_TWO_LINE : PICKER_ROW_H
}

picker_custom_row_shown :: proc() -> bool {
	if !picker.open || picker.mode != .Single || !picker.allow_custom do return false
	return strings.trim_space(tf_text(&picker.search)) != "" && !picker.exact_match
}

picker_checked_count :: proc() -> int {
	n := 0
	for opt in picker.options do if opt.checked do n += 1
	return n
}

picker_selected_ids :: proc(allocator := context.temp_allocator) -> []string {
	out := make([dynamic]string, 0, 8, allocator)
	for opt in picker.options do if opt.checked do append(&out, opt.id)
	return out[:]
}

// ---- memory management ----

@(private = "file")
picker_clone :: proc(s: string) -> string {
	return s != "" ? strings.clone(s, runtime.heap_allocator()) : ""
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
picker_load_options :: proc(options: []Picker_Option) {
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
}

@(private = "file")
picker_free_contents :: proc() {
	heap := runtime.heap_allocator()
	clear(&picker.rows)
	picker_free_options()
	for pr in picker.presets {
		delete(pr.id, heap)
		delete(pr.label, heap)
	}
	clear(&picker.presets)
	picker.cb = {}
	delete(picker.empty_all_label, heap); picker.empty_all_label = ""
	delete(picker.placeholder, heap);     picker.placeholder = ""
	delete(picker.empty_text, heap);      picker.empty_text = ""
	delete(picker.apply_label, heap);     picker.apply_label = ""
	delete(picker.error_note, heap);      picker.error_note = ""
	delete(picker.row_id_prefix, heap);   picker.row_id_prefix = ""
	delete(picker.more_id_prefix, heap);  picker.more_id_prefix = ""
	delete(picker.last_query, heap);      picker.last_query = ""
	if picker.search.buf.allocator.procedure != nil do clear(&picker.search.buf)
	picker.search.cursor, picker.search.anchor = 0, 0
	picker.search.scroll_x = 0
}

// Releases all heap allocations held by picker state (useful in tracking-allocator tests).
picker_destroy :: proc() {
	if picker.open do picker_close(cancelled = true)
	picker_free_contents()
	delete(picker.options);    picker.options = nil
	delete(picker.presets);    picker.presets = nil
	delete(picker.rows);       picker.rows = nil
	delete(picker.search.buf); picker.search.buf = nil
	picker = {}
}

// ---- open / close / replace options ----

picker_open_with :: proc(cfg: Picker_Config, options: []Picker_Option) {
	heap := runtime.heap_allocator()
	if menu.open do menu_close()
	if picker.open do picker_close(cancelled = true)
	picker_free_contents()

	if picker.options.allocator.procedure == nil do picker.options = make([dynamic]Picker_Option, 0, max(len(options), 16), heap)
	if picker.presets.allocator.procedure == nil do picker.presets = make([dynamic]Picker_Preset, 0, max(len(cfg.presets), 4), heap)
	if picker.rows.allocator.procedure == nil do picker.rows = make([dynamic]Picker_Row, 0, max(len(options), 16), heap)
	if picker.search.buf.allocator.procedure == nil do picker.search.buf = make([dynamic]u8, 0, 64, heap)

	picker.mode = cfg.mode
	picker.kind = cfg.kind
	picker.cb = cfg.cb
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

	picker_load_options(options)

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
	picker.pending_scroll_to_selected = true
	picker.box_rect = {}
	picker.open = true

	picker_rebuild_rows(select_checked = true)
	app.redraw = true
}

// Replaces options in-place while preserving search query, scroll offset, and selected option.
picker_replace_options :: proc(options: []Picker_Option, error_note := "") {
	if !picker.open do return
	heap := runtime.heap_allocator()
	prev_scroll := picker.scroll
	prev_sel_custom := picker.selected_row == -2
	prev_opt_id := ""
	if picker.selected_row >= 0 && picker.selected_row < len(picker.rows) {
		r := picker.rows[picker.selected_row]
		if r.kind == .Option && r.opt_idx >= 0 && r.opt_idx < len(picker.options) {
			prev_opt_id = strings.clone(picker.options[r.opt_idx].id, context.temp_allocator)
		}
	}
	clear(&picker.rows)
	picker_load_options(options)
	delete(picker.error_note, heap)
	picker.error_note = picker_clone(error_note)
	picker_rebuild_rows(
		select_checked  = false,
		preserve_scroll = true,
		prev_scroll     = prev_scroll,
		keep_opt_id     = prev_opt_id,
		keep_custom     = prev_sel_custom,
	)
	app.redraw = true
}

@(private = "file")
picker_close_internal :: proc() -> Picker_Callbacks {
	cb := picker.cb
	picker.open = false
	picker_free_contents()
	picker.selected_row = -1
	picker.scroll = 0
	picker.first_vis = 0
	picker.last_vis = 0
	picker.pending_scroll_to_selected = false
	picker.box_rect = {}
	app.redraw = true
	return cb
}

picker_close :: proc(cancelled := false) {
	if !picker.open do return
	cb := picker_close_internal()
	if cancelled && cb.on_cancel != nil do cb.on_cancel(cb.user_data)
	if cb.on_close != nil do cb.on_close(cb.user_data)
}

// ---- fuzzy filtering, ranking & provider grouping ----

picker_split_provider :: proc(model_id: string) -> (provider, name: string) {
	if slash := strings.index_byte(model_id, '/'); slash > 0 && slash + 1 < len(model_id) {
		return model_id[:slash], model_id[slash + 1:]
	}
	return "", model_id
}

// Scores an option against a (possibly multi-word) query using core.fuzzy_score.
// `direct` is true when every word appears as a case-insensitive contiguous substring of at least one field.
picker_score_option :: proc(query: string, opt: Picker_Option) -> (score: int, label_mask: u64, direct: bool, ok: bool) {
	q := strings.trim_space(query)
	if q == "" do return 0, 0, true, true
	words := strings.fields(q, context.temp_allocator)
	if len(words) == 0 do return 0, 0, true, true

	Field :: struct {
		text:     string,
		is_label: bool,
	}
	fields := [5]Field{
		{opt.label, true},
		{opt.group, false},
		{opt.detail, false},
		{opt.id != opt.label ? opt.id : "", false},
		{opt.search_extra, false},
	}

	total := 0
	mask: u64 = 0
	all_direct := true
	for w in words {
		lw := strings.to_lower(w, context.temp_allocator)
		best_s := -1
		best_m: u64 = 0
		matched := false
		word_direct := false
		for fld in fields {
			if fld.text == "" do continue
			if s, m, hit := core.fuzzy_score(w, fld.text); hit {
				sc := fld.is_label ? s + 20 : s
				if !matched || sc > best_s {
					best_s = sc
					best_m = fld.is_label ? m : 0
					matched = true
				}
				if !word_direct && strings.contains(strings.to_lower(fld.text, context.temp_allocator), lw) {
					word_direct = true
				}
			}
		}
		if !matched do return 0, 0, false, false
		total += best_s
		mask |= best_m
		if !word_direct do all_direct = false
	}
	// Exact case-insensitive id/label matches outrank prefix/substring ties across groups.
	lq := strings.to_lower(q, context.temp_allocator)
	if opt.id != "" && strings.to_lower(opt.id, context.temp_allocator) == lq {
		total += 1000
	} else if opt.label != "" && strings.to_lower(opt.label, context.temp_allocator) == lq {
		total += 500
	}
	return total, mask, all_direct, true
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
		for _, i in items do append(&out, Picker_String_Match{index = i})
		return out[:]
	}
	words := strings.fields(q, context.temp_allocator)
	for item, i in items {
		total := 0
		mask: u64 = 0
		ok := true
		for w in words {
			s, m, hit := core.fuzzy_score(w, item)
			if !hit { ok = false; break }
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

picker_scroll_delta :: proc(e: ^sapp.Event) -> f32 {
	if info := scroll_info_current(); info.valid && info.precise do return -info.delta_y
	return -e.scroll_y * SCROLL_STEP
}

// Builds a provider-grouped option slice from core.pi_models_snapshot, inserting any unlisted
// cur_model BEFORE sorting so duplicate provider headers never appear, and normalizing the
// fallback provider group to "Other".
picker_build_pi_model_options :: proc(
	top: []Picker_Option,
	cur_model: string,
	bottom: []Picker_Option = nil,
	skip_a := "",
	skip_b := "",
	cur_in_top := false,
	snap_override: []core.Pi_Model_Entry = nil,
	allocator := context.temp_allocator,
) -> []Picker_Option {
	snap := snap_override != nil ? snap_override : core.pi_models_snapshot(context.temp_allocator)
	n := min(len(snap), core.PI_MODELS_WIRE_MAX)
	entries := make([dynamic]core.Pi_Model_Entry, 0, n + 1, context.temp_allocator)
	cur_seen := cur_in_top || cur_model == ""
	for i in 0 ..< n {
		m := snap[i]
		if (skip_a != "" && m.id == skip_a) || (skip_b != "" && m.id == skip_b) do continue
		if cur_model != "" && m.id == cur_model do cur_seen = true
		append(&entries, m)
	}
	if !cur_seen && cur_model != "" {
		append(&entries, core.Pi_Model_Entry{id = cur_model})
	}
	slice.sort_by(entries[:], proc(a, b: core.Pi_Model_Entry) -> bool {
		pa, na := picker_split_provider(a.id)
		pb, nb := picker_split_provider(b.id)
		if pa != pb {
			if pa == "" do return false
			if pb == "" do return true
			return pa < pb
		}
		return na < nb
	})

	out := make([dynamic]Picker_Option, 0, len(top) + len(entries) + len(bottom), allocator)
	for o in top do append(&out, o)
	for m in entries {
		prov, name := picker_split_provider(m.id)
		append(&out, Picker_Option{
			id           = m.id,
			label        = name != "" ? name : m.id,
			group        = prov != "" ? prov : "Other",
			detail       = m.thinking ? "thinking" : "",
			search_extra = m.id,
			checked      = cur_model != "" && m.id == cur_model,
		})
	}
	for o in bottom do append(&out, o)
	return out[:]
}

picker_rebuild_rows :: proc(
	select_checked := false,
	preserve_scroll := false,
	prev_scroll: f32 = 0,
	keep_opt_id := "",
	keep_custom := false,
) {
	heap := runtime.heap_allocator()
	clear(&picker.rows)
	q := strings.trim_space(tf_text(&picker.search))
	delete(picker.last_query, heap)
	picker.last_query = picker_clone(q)
	picker.exact_match = false
	picker.has_direct_match = (q == "")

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

	if q == "" {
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
		Match_Item :: struct {
			opt_idx: int,
			score:   int,
			mask:    u64,
			group:   string,
		}
		Group_Bucket :: struct {
			name:        string,
			best_score:  int,
			first_order: int,
			items:       [dynamic]Match_Item,
		}
		buckets := make([dynamic]Group_Bucket, 0, 16, context.temp_allocator)
		for opt, i in picker.options {
			sc, mask, direct, hit := picker_score_option(q, opt)
			if !hit do continue
			if direct do picker.has_direct_match = true
			m := Match_Item{opt_idx = i, score = sc, mask = mask, group = opt.group}
			found := -1
			for &b, bi in buckets {
				if b.name == m.group { found = bi; break }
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

	picker.selected_row = -1
	if keep_custom && picker_custom_row_shown() {
		picker.selected_row = -2
	} else if keep_opt_id != "" {
		for r, ri in picker.rows {
			if r.kind == .Option && !picker.options[r.opt_idx].disabled && picker.options[r.opt_idx].id == keep_opt_id {
				picker.selected_row = ri
				break
			}
		}
	} else if select_checked && picker.mode == .Single && q == "" {
		for r, ri in picker.rows {
			if r.kind == .Option && !picker.options[r.opt_idx].disabled && picker.options[r.opt_idx].checked {
				picker.selected_row = ri
				break
			}
		}
	}

	// When allow_custom is active and no option matched as a contiguous substring,
	// pre-select the "Use custom: <query>" footer so Enter commits what the user typed.
	// When an exact match exists, select that exact row first so ties never pick a longer prefix.
	if picker.selected_row < 0 {
		if picker.exact_match && q != "" {
			lq := strings.to_lower(q, context.temp_allocator)
			label_hit := -1
			for r, ri in picker.rows {
				if r.kind != .Option || picker.options[r.opt_idx].disabled do continue
				opt := picker.options[r.opt_idx]
				if strings.to_lower(opt.id, context.temp_allocator) == lq {
					picker.selected_row = ri
					break
				}
				if label_hit < 0 && strings.to_lower(opt.label, context.temp_allocator) == lq {
					label_hit = ri
				}
			}
			if picker.selected_row < 0 && label_hit >= 0 {
				picker.selected_row = label_hit
			}
		}
		if picker.selected_row < 0 {
			if picker_custom_row_shown() && !picker.has_direct_match {
				picker.selected_row = -2
			} else {
				picker.selected_row = picker_first_selectable()
				if picker.selected_row < 0 && picker_custom_row_shown() {
					picker.selected_row = -2
				}
			}
		}
	}

	if preserve_scroll {
		vh := picker.view_h > 0 ? picker.view_h : 260
		_, _, clamped := core.files_visible(len(picker.rows), prev_scroll, vh, picker_row_h())
		picker.scroll = clamped
	} else {
		picker.scroll = 0
		picker_keep_selected_visible()
	}
}

// ---- navigation ----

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
	for i := len(picker.rows) - 1; i >= 0; i -= 1 do if picker_row_selectable(i) do return i
	return -1
}

@(private = "file")
picker_keep_selected_visible :: proc() {
	if picker.selected_row < 0 || picker.selected_row >= len(picker.rows) do return
	rh := picker_row_h()
	vh := picker.view_h > 0 ? picker.view_h : 260
	row_top := f32(picker.selected_row) * rh
	row_bot := row_top + rh
	if picker.selected_row > 0 && picker.rows[picker.selected_row - 1].kind == .Group_Header {
		hdr_top := f32(picker.selected_row - 1) * rh
		if hdr_top < picker.scroll do row_top = hdr_top
	}
	if row_top < picker.scroll do picker.scroll = row_top
	else if row_bot > picker.scroll + vh do picker.scroll = row_bot - vh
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
			found := -1
			for i := (picker.selected_row < 0 ? 0 : picker.selected_row + 1); i < n; i += 1 {
				if picker_row_selectable(i) { found = i; break }
			}
			picker.selected_row = found >= 0 ? found : (has_custom ? -2 : picker_first_selectable())
		}
	} else if delta < 0 {
		if picker.selected_row == -2 {
			picker.selected_row = picker_last_selectable()
		} else {
			found := -1
			for i := (picker.selected_row < 0 ? n - 1 : picker.selected_row - 1); i >= 0; i -= 1 {
				if picker_row_selectable(i) { found = i; break }
			}
			picker.selected_row = found >= 0 ? found : (has_custom ? -2 : picker_last_selectable())
		}
	}
	picker.nav_active = true
	picker.pending_scroll_to_selected = false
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
	found := -1
	for pass in 0 ..< 2 {
		forward := (dir > 0) == (pass == 0)
		if forward {
			for i := target; i < len(picker.rows); i += 1 do if picker_row_selectable(i) { found = i; break }
		} else {
			for i := target; i >= 0; i -= 1 do if picker_row_selectable(i) { found = i; break }
		}
		if found >= 0 do break
	}
	if found >= 0 {
		picker.selected_row = found
		picker.nav_active = true
		picker.pending_scroll_to_selected = false
		picker_keep_selected_visible()
	}
}

// ---- commit / toggle / preset / more ----

@(private = "file")
picker_toggle_row :: proc(ri: int) {
	if !picker_row_selectable(ri) do return
	opt := &picker.options[picker.rows[ri].opt_idx]
	opt.checked = !opt.checked
	if picker.cb.on_toggle != nil do picker.cb.on_toggle(opt.id, opt.checked, picker.cb.user_data)
	app.redraw = true
}

picker_run_preset :: proc(pi: int) {
	if pi < 0 || pi >= len(picker.presets) do return
	pid := strings.clone(picker.presets[pi].id, context.temp_allocator)
	if pid == "all" {
		for &opt in picker.options do if !opt.disabled do opt.checked = true
	} else if pid == "clear" {
		for &opt in picker.options do opt.checked = false
	}
	if picker.cb.on_preset != nil do picker.cb.on_preset(pid, picker.cb.user_data)
	app.redraw = true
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
picker_commit_single :: proc(opt_id: string, is_custom: bool, row_idx := -1) {
	val := strings.clone(opt_id, context.temp_allocator)
	pos := picker_row_action_pos(row_idx)
	cb := picker_close_internal()
	if cb.on_pick != nil do cb.on_pick(val, is_custom, pos, cb.user_data)
	if cb.on_close != nil do cb.on_close(cb.user_data)
}

@(private = "file")
picker_commit_multi :: proc() {
	ids := picker_selected_ids(context.temp_allocator)
	cloned := make([]string, len(ids), context.temp_allocator)
	for s, i in ids do cloned[i] = strings.clone(s, context.temp_allocator)
	cb := picker_close_internal()
	if cb.on_apply != nil do cb.on_apply(cloned, cb.user_data)
	if cb.on_close != nil do cb.on_close(cb.user_data)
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
	cb := picker_close_internal()
	if cb.on_more != nil do cb.on_more(val, pos, cb.user_data)
	if cb.on_close != nil do cb.on_close(cb.user_data)
}

// ---- hit testing & tooltips ----

picker_hit :: proc() -> Hit {
	if !picker.open do return nil
	if picker_searchable() {
		if tf_text(&picker.search) != "" && clay.PointerOver(clay.ID("picker_search_clear")) {
			return Hit_Picker{what = .Search_Clear}
		}
		if clay.PointerOver(clay.ID("picker_search_box")) do return Hit_Picker{what = .Search}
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
		if picker.options[r.opt_idx].has_more && clay.PointerOver(clay.ID(picker.more_id_prefix, u32(r.sel_idx))) {
			return Hit_Picker{what = .Row_More, index = ri}
		}
		if clay.PointerOver(clay.ID(picker.row_id_prefix, u32(r.sel_idx))) {
			return Hit_Picker{what = .Row, index = ri}
		}
	}
	if picker_is(.Worktrees) && clay.PointerOver(clay.ID("wt_switch")) {
		return Hit_Files{what = .Switcher}
	}
	if clay.PointerOver(clay.ID("picker")) do return Hit_Picker{what = .Box}
	return nil
}

picker_tip :: proc(h: Hit_Picker) -> (label, keys: string) {
	if !picker.open do return "", ""
	#partial switch h.what {
	case .Row:
		if h.index >= 0 && h.index < len(picker.rows) && picker.rows[h.index].kind == .Option {
			return picker.options[picker.rows[h.index].opt_idx].tip, ""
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
				case .A: tf_select_all(f)
				case .C: if s := tf_selected_text(f); s != "" do clipboard_set(s)
				case .X:
					if s := tf_selected_text(f); s != "" {
						clipboard_set(s)
						tf_backspace(f)
						picker_rebuild_rows()
					}
				case .V: // Sokol delivers .CLIPBOARD_PASTED right after ⌘V.
				case .LEFT:  tf_home(f, shift)
				case .RIGHT: tf_end(f, shift)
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
		case .UP:        app.key_taken = true; picker_step(-1); return true
		case .DOWN:      app.key_taken = true; picker_step(1); return true
		case .TAB:       app.key_taken = true; picker_step(shift ? -1 : 1); return true
		case .PAGE_UP:   app.key_taken = true; picker_page(-1); return true
		case .PAGE_DOWN: app.key_taken = true; picker_page(1); return true
		case .HOME:
			app.key_taken = true
			if first := picker_first_selectable(); first >= 0 {
				picker.selected_row = first
				picker.nav_active = true
				picker.pending_scroll_to_selected = false
				picker_keep_selected_visible()
			}
			return true
		case .END:
			app.key_taken = true
			if last := picker_last_selectable(); last >= 0 {
				picker.selected_row = last
				picker.nav_active = true
				picker.pending_scroll_to_selected = false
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
				if !searchable || picker.nav_active || tf_text(f) == "" {
					app.key_taken = true
					if picker_row_selectable(picker.selected_row) do picker_toggle_row(picker.selected_row)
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
			if picker_row_selectable(picker.selected_row) &&
			   picker.options[picker.rows[picker.selected_row].opt_idx].has_more &&
			   (!searchable || tf_text(f) == "") {
				app.key_taken = true
				picker_trigger_more(picker.selected_row, {})
				return true
			}
			app.key_taken = true
			if searchable {
				if alt do tf_word_right(f, shift)
				else do tf_move(f, 1, shift)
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
		if !searchable do app.key_taken = true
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
		ph, ok := h.(Hit_Picker)
		if !ok {
			picker_close(cancelled = true)
			return true
		}
		switch ph.what {
		case .Box, .Search:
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
			vh := picker.view_h > 0 ? picker.view_h : 260
			_, _, clamped := core.files_visible(len(picker.rows), picker.scroll + delta, vh, picker_row_h())
			if clamped != picker.scroll {
				picker.scroll = clamped
				picker.pending_scroll_to_selected = false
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
	for i in 0 ..< min(len(picker.options), 120) {
		opt := picker.options[i]
		w := text_w(opt.label) + px(ICON_SIZE_SM + GAP_INLINE)
		if !picker.two_line && opt.detail != "" do w += min(text_w(opt.detail, FONT_UI_SMALL), px(180)) + px(SP_3)
		if opt.badge != "" do w += min(text_w(opt.badge, FONT_UI_SMALL), px(120)) + px(SP_2)
		if opt.has_more do w += px(ROW_BUTTON)
		need = max(need, w)
	}
	box_w := need + px(2 * PAD_OVERLAY + 2 * PAD_ROW + FILES_SCROLL_THUMB + 6)
	if picker.anchor[2] > 0 do box_w = max(box_w, picker.anchor[2])
	return clamp(box_w, px(picker.min_w), px(picker.max_w))
}

picker_layout :: proc(w, h: f32) {
	if !picker.open do return
	if picker.cb.on_sync != nil && !picker.cb.on_sync(picker.cb.user_data) do return

	q := strings.trim_space(tf_text(&picker.search))
	if q != picker.last_query do picker_rebuild_rows()

	th := theme()
	searchable := picker_searchable()
	has_presets := picker.mode == .Multi && len(picker.presets) > 0
	has_custom := picker_custom_row_shown()
	has_footer := picker.mode == .Multi
	has_err := picker.error_note != ""
	rh := picker_row_h()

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
	if picker.pending_scroll_to_selected {
		picker.pending_scroll_to_selected = false
		picker_keep_selected_visible()
	}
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
					btn_max := min(rem, max(inner_w * 0.55, px(72)))
					ui_button(
						id       = clay.ID("picker_preset", u32(pi)),
						label    = pr.label,
						variant  = .Chip,
						hovered  = ui_hover == Hit(Hit_Picker{what = .Preset, index = pi}),
						selected = pr.active,
						small    = true,
						max_w    = btn_max,
					)
					rem -= min(ui_button_w(pr.label, .Chip, small = true), btn_max) + px(SP_1)
				}
			}
		}

		list_h_px := max(px(list_view_h), px(rh))
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(list_h_px)}, childGap = pu(overflow ? 2 : 0)}}) {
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
					for ri in first ..< last do picker_draw_row(ri, row_area_w, rh)
				}
			}
			if overflow do scroll_thumb(list_h_px, px(list_content_h), px(sc), clay.ID("picker_thumb"))
		}

		if has_custom {
			cid := clay.ID("picker_custom")
			bg, em := overlay(cid, picker.selected_row == -2, ui_hover == Hit(Hit_Picker{what = .Custom_Row}))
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
		decl := clay.ElementDeclaration{
			layout = {
				sizing         = {clay.SizingGrow(), clay.SizingFixed(px(rh))},
				padding        = {pu(PAD_ROW), pu(PAD_ROW), pu(ri > 0 ? SP_1 : 0), 0},
				childAlignment = {y = .Center},
			},
		}
		if ri > 0 do decl.border = {color = cc(th.border), width = {top = pu(core.BORDER_W)}}
		if clay.UI(clay.ID("picker_head", u32(ri)))(decl) {
			clay.TextDynamic(clip(opt.group, inner, FONT_UI_SMALL | WEIGHT_HEADER), txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
		}
		return
	}

	rid := clay.ID(picker.row_id_prefix, u32(r.sel_idx))
	sel := ri == picker.selected_row
	hov := ui_hover == Hit(Hit_Picker{what = .Row, index = ri}) || ui_hover == Hit(Hit_Picker{what = .Row_More, index = ri})
	bg, em := overlay(rid, sel, hov && !opt.disabled)
	if picker.mode == .Multi && opt.checked && !sel && !hov do bg = cc(with_alpha(th.accent, 0.08))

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
		lead_w: f32 = 0
		if picker.mode == .Multi {
			box_lbl := opt.checked ? "☑" : "☐"
			clay.TextDynamic(box_lbl, txt_single(opt.checked ? th.accent : th.text_muted, FONT_UI_SMALL))
			lead_w = text_w(box_lbl, FONT_UI_SMALL) + px(GAP_INLINE)
		} else if opt.checked {
			icon(.Check, th.accent, ICON_SIZE_SM)
			lead_w = px(ICON_SIZE_SM + GAP_INLINE)
		} else if opt.icon != .None {
			icon(opt.icon, th.text_muted, ICON_SIZE_SM)
			lead_w = px(ICON_SIZE_SM + GAP_INLINE)
		} else {
			icon(.None, {}, ICON_SIZE_SM)
			lead_w = px(ICON_SIZE_SM + GAP_INLINE)
		}

		more_w := opt.has_more ? px(ROW_BUTTON - SP_1 + GAP_INLINE) : f32(0)
		text_room := max(inner - lead_w - more_w, px(24))
		lfont: u16 = opt.checked ? WEIGHT_BOLD : WEIGHT_REGULAR
		lcol := opt.disabled ? th.text_muted : mix(th.text_secondary, th.text, em)

		if picker.two_line {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(2)}}) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					badge_w: f32 = 0
					badge_shown := ""
					if opt.badge != "" {
						badge_shown = clip(opt.badge, text_room * 0.48, FONT_UI_SMALL)
						badge_w = text_w(badge_shown, FONT_UI_SMALL) + px(SP_2)
					}
					shown := clip(opt.label, max(text_room - badge_w, px(24)), lfont)
					picker_draw_matched_label(shown, r.match_mask, lcol, th.text, lfont, WEIGHT_BOLD)
					spacer()
					if badge_shown != "" {
						clay.TextDynamic(badge_shown, txt_single(opt.badge_col != {} ? opt.badge_col : th.text_muted, FONT_UI_SMALL))
					}
				}
				if opt.detail != "" {
					clay.TextDynamic(clip(opt.detail, text_room, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
		} else {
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
			shown := clip(opt.label, max(text_room - badge_w - detail_w, px(24)), lfont)
			picker_draw_matched_label(shown, r.match_mask, lcol, th.text, lfont, WEIGHT_BOLD)
			if badge_shown != "" do ui_badge(badge_shown, opt.badge_col != {} ? opt.badge_col : th.accent)
			if detail_shown != "" {
				spacer()
				clay.TextDynamic(detail_shown, txt_single(th.text_muted, FONT_UI_SMALL))
			}
		}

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
