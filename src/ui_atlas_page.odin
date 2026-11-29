package main

// Dedicated full-centre Atlas Page (#191 #8/#12, #192 Step 5).
//
// Replaces the narrow slide-out/pinned right drawer with a full-centre workspace when
// state.home_open is true:
//   - Top header bar: Atlas icon + name + live status badge + Model picker + quick Safety Dial
//     segmented pill (Strict | Balanced | Free) + Pause Learning / Pause Mods quick pills +
//     Start/Restart + Inspector toggle + Close (×).
//   - Main left/centre pane (~60%, or 100% when inspector hidden): full-height Atlas terminal
//     ("atlas_term" Clay ID for agent_view() rendering & input), or a clean Start Atlas card.
//   - Right companion inspector (~40%, 4 tabs):
//       1. Memory — live search via Memory_Search + inline expand via Memory_Open + Rebuild Index
//       2. Changes & Safety — master switches, Safety Dial, emergency pauses, live Change Log from
//          Ledger_List with one-click Undo (Ledger_Undo) and Check Integrity (Ledger_Check)
//       3. Jobs — Atlas's scheduled jobs with Run Now (Job_Run_Now) and New job… (Job_Sheet)
//       4. Skills & Mods — tracked skills & mods from Ledger_List (ready for Wave 4)

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:strings"
import "core:time"
import "core"
import jg "jsonguard"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

Atlas_Tab :: enum u8 {
	Memory,
	Changes,
	Jobs,
	Skills_Mods,
}

ATLAS_TAB_LABELS := [Atlas_Tab]string {
	.Memory      = "Memory",
	.Changes     = "Changes",
	.Jobs        = "Jobs",
	.Skills_Mods = "Skills & Mods",
}

Atlas_Hit_Kind :: enum u8 {
	Close,
	Model,
	Restart,
	Start,
	Toggle_Inspector,
	Notes,
	Term,
	Tab,
	Dial_All,
	Dial_Area,
	Atlas_Learns,
	Mods_Enabled,
	Mod_Allow_Hide_Rows,
	Pause_Learning,
	Pause_Mods,
	Mem_Search_Box,
	Mem_Search_Go,
	Mem_Rebuild,
	Mem_Hit,
	Ledger_Refresh,
	Ledger_Check,
	Ledger_Undo,
	Job_New,
	Job_Run,
	Job_Open,
	Mod_Reload_All,
	Mod_Approve,
	Mod_Disable,
	Mod_Revert,
	Mod_Reload,
}

Hit_Atlas :: struct {
	what: Atlas_Hit_Kind,
	idx:  int,
	uval: u64,
}

Atlas_Mem_Hit :: struct {
	id:      string,
	kind:    string,
	harness: string,
	date:    string,
	title:   string,
	excerpt: string,
}

Atlas_Ledger_Entry :: struct {
	id:     string,
	kind:   string,
	status: string,
	who:    string,
	why:    string,
	ts:     i64,
}

Atlas_Ledger_Change :: struct {
	change_id:    u64,
	entry_id:     string,
	kind:         string,
	action:       string,
	who:          string,
	why:          string,
	diff_summary: string,
	ts:           i64,
	undoable:     bool,
}

Atlas_Mod_Row :: struct {
	id:           string,
	name:         string,
	version:      string,
	status:       string,
	hold:         string,
	hash:         string,
	caps:         string,
	pending_caps: string,
	host_mode:    string,
	last_error:   string,
	errors:       int,
}

Atlas_Page_State :: struct {
	tab:             Atlas_Tab,
	inspector_open:  bool,
	mouse:           bool, // mouse drag active in Atlas terminal
	laid_out:        bool,
	// Memory search
	mem_field:           Text_Field,
	mem_arena:           virtual.Arena,
	mem_arena_init:      bool,
	mem_open_arena:      virtual.Arena,
	mem_open_arena_init: bool,
	mem_hits:            [dynamic]Atlas_Mem_Hit,
	mem_note:            string,
	mem_error:           string,
	mem_open_id:         string,
	mem_open_body:       string,
	mem_searched:        bool,
	// Ledger cache
	led_arena:           virtual.Arena,
	led_arena_init:      bool,
	led_loaded:          bool,
	led_entries:         [dynamic]Atlas_Ledger_Entry,
	led_changes:         [dynamic]Atlas_Ledger_Change,
	led_status_msg:      string,
	led_error:           string,
	led_oob_count:       int,
	led_checked:         bool,
	// Jobs drawn ids
	jobs_arena:          virtual.Arena,
	jobs_arena_init:     bool,
	job_ids:             [dynamic]string,
	// Mods cache
	mods_arena:          virtual.Arena,
	mods_arena_init:     bool,
	mods:                [dynamic]Atlas_Mod_Row,
}

atlas_page: Atlas_Page_State = {
	tab            = .Changes,
	inspector_open = true,
}

atlas_page_shown :: proc() -> bool {
	return state.home_open
}

atlas_page_open :: proc() {
	settings_page_off()
	usage_page_off()
	deck.on = false
	if !state.home_open {
		ui_do(core.Set_Home{open = true})
	}
	atlas_ledger_refresh()
	atlas_mods_refresh()
	app.redraw = true
}

atlas_page_close :: proc() {
	if state.home_open {
		ui_do(core.Set_Home{open = false})
	}
	app.redraw = true
}

atlas_term_rect :: proc() -> (x, y, w, h: f32, ok: bool) {
	if !atlas_page.laid_out || !state.home_open do return
	d := clay.GetElementData(clay.ID("atlas_term"))
	if !d.found || d.boundingBox.width < 1 || d.boundingBox.height < 1 do return
	b := d.boundingBox
	return b.x, b.y, b.width, b.height, true
}

// ---- data loading (Memory & Ledger via client_run + jsonguard) ----

@(private = "file")
atlas_mem_open_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.mem_open_arena_init do virtual.arena_destroy(&atlas_page.mem_open_arena)
	_ = virtual.arena_init_growing(&atlas_page.mem_open_arena)
	atlas_page.mem_open_arena_init = true
	atlas_page.mem_open_id = ""
	atlas_page.mem_open_body = ""
	return virtual.arena_allocator(&atlas_page.mem_open_arena)
}

@(private = "file")
atlas_mem_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.mem_arena_init do virtual.arena_destroy(&atlas_page.mem_arena)
	_ = virtual.arena_init_growing(&atlas_page.mem_arena)
	atlas_page.mem_arena_init = true
	a := virtual.arena_allocator(&atlas_page.mem_arena)
	atlas_page.mem_hits = make([dynamic]Atlas_Mem_Hit, a)
	atlas_page.mem_note = ""
	atlas_page.mem_error = ""
	_ = atlas_mem_open_reset_arena()
	return a
}

@(private = "file")
atlas_jobs_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.jobs_arena_init do virtual.arena_destroy(&atlas_page.jobs_arena)
	_ = virtual.arena_init_growing(&atlas_page.jobs_arena)
	atlas_page.jobs_arena_init = true
	a := virtual.arena_allocator(&atlas_page.jobs_arena)
	atlas_page.job_ids = make([dynamic]string, a)
	return a
}

@(private = "file")
atlas_clear_atlas_focus :: proc() {
	if strings.has_prefix(state.focus_widget, "atlas_") {
		ui_do(core.Set_Focus{""})
	}
}

@(private = "file")
atlas_led_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.led_arena_init do virtual.arena_destroy(&atlas_page.led_arena)
	_ = virtual.arena_init_growing(&atlas_page.led_arena)
	atlas_page.led_arena_init = true
	a := virtual.arena_allocator(&atlas_page.led_arena)
	atlas_page.led_entries = make([dynamic]Atlas_Ledger_Entry, a)
	atlas_page.led_changes = make([dynamic]Atlas_Ledger_Change, a)
	atlas_page.led_error = ""
	return a
}

atlas_memory_do_search :: proc() {
	q := strings.trim_space(tf_text(&atlas_page.mem_field))
	a := atlas_mem_reset_arena()
	atlas_page.mem_searched = true
	if q == "" {
		app.redraw = true
		return
	}
	r := client_run(core.Memory_Search{query = q, limit = 20})
	if !r.ok {
		atlas_page.mem_error = strings.clone(r.error != "" ? r.error : "search failed", a)
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 12)
	if jerr != nil {
		atlas_page.mem_error = strings.clone("could not parse search results", a)
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_page.mem_error = strings.clone("unexpected search response format", a)
		app.redraw = true
		return
	}
	if note, nok := root["note"].(json.String); nok {
		atlas_page.mem_note = strings.clone(string(note), a)
	}
	if hits, hok := root["hits"].(json.Array); hok {
		for item in hits {
			o, ook := item.(json.Object)
			if !ook do continue
			get_s :: proc(o: json.Object, k: string, a: runtime.Allocator) -> string {
				if sv, ok := o[k].(json.String); ok do return strings.clone(string(sv), a)
				return ""
			}
			append(&atlas_page.mem_hits, Atlas_Mem_Hit {
				id      = get_s(o, "id", a),
				kind    = get_s(o, "kind", a),
				harness = get_s(o, "harness", a),
				date    = get_s(o, "date", a),
				title   = get_s(o, "title", a),
				excerpt = get_s(o, "excerpt", a),
			})
		}
	}
	app.redraw = true
}

atlas_memory_open_hit :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.mem_hits) do return
	hit := atlas_page.mem_hits[idx]
	if atlas_page.mem_open_id == hit.id {
		_ = atlas_mem_open_reset_arena()
		app.redraw = true
		return
	}
	r := client_run(core.Memory_Open{id = hit.id, before = 3, after = 3})
	oa := atlas_mem_open_reset_arena()
	if !r.ok {
		atlas_page.mem_open_id = strings.clone(hit.id, oa)
		atlas_page.mem_open_body = strings.clone(r.error != "" ? r.error : "could not open hit", oa)
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 12)
	if jerr != nil {
		atlas_page.mem_open_id = strings.clone(hit.id, oa)
		atlas_page.mem_open_body = strings.clone("could not parse result", oa)
		app.redraw = true
		return
	}
	if root, rok := v.(json.Object); rok {
		if body, bok := root["content"].(json.String); bok {
			atlas_page.mem_open_id = strings.clone(hit.id, oa)
			atlas_page.mem_open_body = strings.clone(string(body), oa)
			app.redraw = true
			return
		}
	}
	atlas_page.mem_open_id = strings.clone(hit.id, oa)
	atlas_page.mem_open_body = strings.clone("unexpected memory response format", oa)
	app.redraw = true
}

atlas_memory_rebuild :: proc() {
	r := client_run(core.Memory_Rebuild{full = false})
	if r.ok {
		toast_show("Memory index rebuilt")
		if tf_text(&atlas_page.mem_field) != "" do atlas_memory_do_search()
	} else {
		toast_show(r.error != "" ? r.error : "Memory rebuild failed")
	}
	app.redraw = true
}

atlas_ledger_refresh :: proc() {
	a := atlas_led_reset_arena()
	atlas_page.led_loaded = true
	r := client_run(core.Ledger_List{limit = 50})
	if !r.ok {
		atlas_page.led_error = strings.clone(r.error != "" ? r.error : "failed to load ledger", a)
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 12)
	if jerr != nil {
		atlas_page.led_error = strings.clone("could not parse ledger", a)
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_page.led_error = strings.clone("unexpected ledger response format", a)
		app.redraw = true
		return
	}
	get_s :: proc(o: json.Object, k: string, a: runtime.Allocator) -> string {
		if sv, ok := o[k].(json.String); ok do return strings.clone(string(sv), a)
		return ""
	}
	if entries, eok := root["entries"].(json.Array); eok {
		for item in entries {
			o, ook := item.(json.Object)
			if !ook do continue
			ts: i64 = 0
			if tv, tok := o["ts"].(json.Integer); tok do ts = i64(tv)
			append(&atlas_page.led_entries, Atlas_Ledger_Entry {
				id     = get_s(o, "id", a),
				kind   = get_s(o, "kind", a),
				status = get_s(o, "status", a),
				who    = get_s(o, "who", a),
				why    = get_s(o, "why", a),
				ts     = ts,
			})
		}
	}
	if changes, cok := root["changes"].(json.Array); cok {
		for item in changes {
			o, ook := item.(json.Object)
			if !ook do continue
			cid: u64 = 0
			if cv, ok := o["change_id"].(json.Integer); ok && cv > 0 do cid = u64(cv)
			ts: i64 = 0
			if tv, ok := o["ts"].(json.Integer); ok do ts = i64(tv)
			undoable := false
			if uv, ok := o["undoable"].(json.Boolean); ok do undoable = bool(uv)
			append(&atlas_page.led_changes, Atlas_Ledger_Change {
				change_id    = cid,
				entry_id     = get_s(o, "entry_id", a),
				kind         = get_s(o, "kind", a),
				action       = get_s(o, "action", a),
				who          = get_s(o, "who", a),
				why          = get_s(o, "why", a),
				diff_summary = get_s(o, "diff_summary", a),
				ts           = ts,
				undoable     = undoable,
			})
		}
	}
	app.redraw = true
}

atlas_ledger_check :: proc() {
	r := client_run(core.Ledger_Check{})
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Integrity check failed")
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 10)
	if jerr == nil {
		if root, rok := v.(json.Object); rok {
			checked := 0
			clean := 0
			if cv, ok := root["checked"].(json.Integer); ok do checked = int(cv)
			if cl, ok := root["clean"].(json.Integer); ok do clean = int(cl)
			oob := max(0, checked - clean)
			atlas_page.led_oob_count = oob
			atlas_page.led_checked = true
			if oob == 0 {
				toast_show(fmt.tprintf("Integrity OK (%d checked)", checked))
			} else {
				toast_show(fmt.tprintf("%d out-of-band edit(s) found", oob))
			}
		}
	}
	atlas_ledger_refresh()
}

atlas_ledger_undo :: proc(change_id: u64) {
	r := client_run(core.Ledger_Undo{change_id = change_id})
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Undo failed")
		return
	}
	toast_show(fmt.tprintf("Reverted change #%d", change_id))
	atlas_ledger_refresh()
}

@(private = "file")
atlas_mods_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.mods_arena_init do virtual.arena_destroy(&atlas_page.mods_arena)
	_ = virtual.arena_init_growing(&atlas_page.mods_arena)
	atlas_page.mods_arena_init = true
	a := virtual.arena_allocator(&atlas_page.mods_arena)
	atlas_page.mods = make([dynamic]Atlas_Mod_Row, 0, 0, a)
	return a
}

atlas_mods_refresh :: proc() {
	a := atlas_mods_reset_arena()
	r := client_run(core.Mod_List{})
	if !r.ok || r.data == "" do return
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if jerr != nil do return
	root, rok := v.(json.Object)
	if !rok do return
	arr, aok := root["mods"].(json.Array)
	if !aok do return
	join_caps :: proc(val: json.Value, alloc: runtime.Allocator) -> string {
		ca, ok := val.(json.Array)
		if !ok || len(ca) == 0 do return ""
		b := strings.builder_make(context.temp_allocator)
		for item, i in ca {
			s, sok := item.(json.String)
			if !sok do continue
			if i > 0 do strings.write_string(&b, ", ")
			strings.write_string(&b, string(s))
		}
		return strings.clone(strings.to_string(b), alloc)
	}
	for item in arr {
		o, ook := item.(json.Object)
		if !ook do continue
		row: Atlas_Mod_Row
		if s, ok := o["id"].(json.String); ok do row.id = strings.clone(string(s), a)
		if s, ok := o["name"].(json.String); ok do row.name = strings.clone(string(s), a)
		if s, ok := o["version"].(json.String); ok do row.version = strings.clone(string(s), a)
		if s, ok := o["status"].(json.String); ok do row.status = strings.clone(string(s), a)
		if s, ok := o["hold"].(json.String); ok do row.hold = strings.clone(string(s), a)
		if s, ok := o["hash"].(json.String); ok do row.hash = strings.clone(string(s), a)
		if s, ok := o["host_mode"].(json.String); ok do row.host_mode = strings.clone(string(s), a)
		if s, ok := o["last_error"].(json.String); ok do row.last_error = strings.clone(string(s), a)
		if n, ok := o["errors"].(json.Integer); ok do row.errors = int(n)
		row.caps = join_caps(o["caps"], a)
		row.pending_caps = join_caps(o["pending_caps"], a)
		append(&atlas_page.mods, row)
	}
}

// ---- helpers ----

@(private = "file")
atlas_hovered :: proc(h: Hit_Atlas) -> bool {
	return ui_hover == Hit(h)
}

@(private = "file")
atlas_rel_ts :: proc(ts: i64) -> string {
	if ts <= 0 do return ""
	now := time.now()._nsec / 1_000_000_000
	diff := now - ts
	if diff < 60 do return "now"
	if diff < 3600 do return fmt.tprintf("%dm ago", diff / 60)
	if diff < 86400 do return fmt.tprintf("%dh ago", diff / 3600)
	return fmt.tprintf("%dd ago", diff / 86400)
}

@(private = "file")
atlas_status_text :: proc() -> (string, core.Rgba) {
	th := theme()
	ht := core.home_tab()
	switch {
	case ht == nil || ht.status == .Exited: return "stopped", th.text_muted
	case ht.waiting:                        return "needs you", th.waiting
	case ht.agent == .Unknown:              return "starting…", th.text_muted
	case ht.agent == .Working:              return "working…", th.running
	case ht.agent == .Error:                return "error", th.error
	}
	return "ready", th.text_muted
}

@(private = "file")
atlas_effective_dial :: proc() -> core.Safety_Dial {
	// Show the shared dial level when all three match, or Atlas_Memory as primary.
	return state.settings.dial_atlas_memory
}

@(private = "file")
atlas_pill_btn :: proc(id: clay.ElementId, label: string, hit: Hit_Atlas, active := false, warn := false) {
	th := theme()
	hov := atlas_hovered(hit)
	bg: clay.Color
	fg: core.Rgba
	if warn {
		bg = cc(active ? th.waiting : with_alpha(th.waiting, hov ? 0.28 : 0.16))
		fg = active ? th.text_on_accent : th.waiting
	} else if active {
		bg = cc(th.accent)
		fg = th.text_on_accent
	} else {
		bg, _ = overlay(id, false, hov)
		if !hov do bg = cc(mix(th.bg_panel, th.text, TINT_BUTTON))
		fg = hov ? th.text : th.text_secondary
	}
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - 4))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {x = .Center, y = .Center}},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
	}) {
		clay.TextDynamic(label, txt(fg, FONT_UI_SMALL))
	}
}

// ---- layout ----

atlas_page_layout :: proc() {
	atlas_page.laid_out = true
	if !atlas_page.led_loaded {
		atlas_ledger_refresh()
	}
	th := theme()
	centre_w := centre_width()
	show_inspector := atlas_page.inspector_open && centre_w >= px(640)
	if !show_inspector {
		atlas_clear_atlas_focus()
	}

	if clay.UI(clay.ID("atlas_page"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_app),
	}) {
		atlas_header_layout(centre_w)
		atlas_notes_warning(centre_w)
		if clay.UI(clay.ID("atlas_body"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .LeftToRight},
		}) {
			// Main left/centre pane: Atlas terminal (~60% when inspector open, 100% otherwise)
			term_sizing := show_inspector ? clay.SizingPercent(0.60) : clay.SizingGrow()
			if clay.UI(clay.ID("atlas_term_wrap"))({
				layout = {sizing = {term_sizing, clay.SizingGrow()}, layoutDirection = .TopToBottom},
				backgroundColor = cc(th.bg_app),
			}) {
				if clay.UI(clay.ID("atlas_term"))({
					layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom, childGap = pu(SP_2), childAlignment = {x = .Center, y = .Center}},
				}) {
					if !agent_running() {
						ht := core.home_tab()
						if ht != nil && ht.status == .Running {
							clay.TextDynamic(fmt.tprintf("Starting %s…", core.agent_name()), txt(th.text_secondary))
							clay.Text("Atlas is starting in the background", txt(th.text_muted, FONT_UI_SMALL))
						} else {
							icon(.File_Agent, th.accent, 28)
							clay.TextDynamic(fmt.tprintf("%s is not running", core.agent_name()), txt(th.text, WEIGHT_BOLD))
							clay.Text("Start Atlas to chat, search memory, and manage your workspace", txt(th.text_muted, FONT_UI_SMALL))
							start_id := clay.ID("atlas_start_btn")
							shov := atlas_hovered({what = .Start})
							if clay.UI(start_id)({
								layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(ROW_H + 2))}, padding = {pu(SP_4), pu(SP_4), 0, 0}, childAlignment = {x = .Center, y = .Center}},
								backgroundColor = cc(shov ? mix(th.accent, th.text_on_accent, 0.12) : th.accent),
								cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
							}) {
								clay.TextDynamic(fmt.tprintf("Start %s", core.agent_name()), txt(th.text_on_accent, WEIGHT_BOLD))
							}
						}
					}
				}
			}

			// Right companion inspector (~40%)
			if show_inspector {
				insp_w := centre_w * 0.40
				atlas_inspector_layout(insp_w)
			}
		}
	}
}

@(private = "file")
atlas_header_layout :: proc(avail_w: f32) {
	th := theme()
	ht := core.home_tab()
	status, scol := atlas_status_text()
	wide := avail_w >= px(820)
	medium := avail_w >= px(600)

	if clay.UI(clay.ID("atlas_head"))({
		clip = {horizontal = true},
		layout = {
			sizing = {clay.SizingGrow(), clay.SizingFixed(px(HEADER_H + SP_3))},
			padding = {pu(SP_3), pu(SP_3), 0, 0},
			childGap = pu(SP_2),
			childAlignment = {y = .Center},
		},
		backgroundColor = cc(th.bg_panel),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		avatar(AVATAR)
		clay.TextDynamic(core.agent_name(), txt(th.text, WEIGHT_BOLD))
		if ht != nil && ht.agent == .Working do status_mark_el({dot = .Running, progress = -1})
		if status != "" {
			if clay.UI()({
				layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(20))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
				backgroundColor = cc(with_alpha(scol, 0.14)),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				clay.TextDynamic(status, txt(scol, FONT_UI_SMALL))
			}
		}

		spacer()

		// Quick Safety Dial segmented pill (Strict | Balanced | Free)
		if medium {
			cur_dial := atlas_effective_dial()
			if clay.UI(clay.ID("atlas_dial_seg"))({
				layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - 2))}, padding = clay.PaddingAll(pu(2)), childGap = pu(2), childAlignment = {y = .Center}},
				backgroundColor = cc(th.bg_field),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			}) {
				dials := [3]struct{ level: core.Safety_Dial, label: string }{
					{.Strict, "Strict"},
					{.Balanced, "Balanced"},
					{.Free, "Free"},
				}
				for d, i in dials {
					did := clay.ID("atlas_dial", u32(i))
					on := cur_dial == d.level
					hov := atlas_hovered({what = .Dial_All, idx = int(d.level)})
					bg := on ? cc(th.accent) : (hov ? cc(mix(th.bg_field, th.text, TINT_BUTTON)) : clay.Color{})
					fg := on ? th.text_on_accent : (hov ? th.text : th.text_muted)
					if clay.UI(did)({
						layout = {sizing = {clay.SizingFit(), clay.SizingGrow()}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {x = .Center, y = .Center}},
						backgroundColor = bg,
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						clay.TextDynamic(d.label, txt(fg, FONT_UI_SMALL))
					}
				}
			}
		}

		// Quick Pause Learning / Pause Mods pills
		if wide {
			lp := state.settings.learning_paused
			mp := state.settings.mods_paused
			atlas_pill_btn(clay.ID("atlas_pause_learn"), lp ? "Learning Paused" : "Pause Learning", {what = .Pause_Learning}, active = lp, warn = lp)
			atlas_pill_btn(clay.ID("atlas_pause_mods"), mp ? "Mods Paused" : "Pause Mods", {what = .Pause_Mods}, active = mp, warn = mp)
		}

		// Model picker & Start/Restart
		atlas_pill_btn(clay.ID("atlas_model"), "Model", {what = .Model})
		atlas_pill_btn(clay.ID("atlas_restart"), agent_running() ? "Restart" : "Start", {what = agent_running() ? .Restart : .Start})

		// Inspector panel toggle
		atlas_pill_btn(clay.ID("atlas_insp_toggle"), atlas_page.inspector_open ? "Hide Panel" : "Panel", {what = .Toggle_Inspector}, active = atlas_page.inspector_open)

		// Close button
		cid := clay.ID("atlas_close")
		cbg, cem := overlay(cid, false, atlas_hovered({what = .Close}))
		if clay.UI(cid)({
			layout = {sizing = {clay.SizingFixed(px(TAB_H)), clay.SizingFixed(px(TAB_H))}, childAlignment = {x = .Center, y = .Center}},
			backgroundColor = cbg,
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		}) {
			clay.Text("×", txt(mix(th.text_muted, th.text, cem)))
		}
	}
}

@(private = "file")
atlas_notes_warning :: proc(avail_w: f32) {
	msg := core.agent_prompt_warning()
	if msg == "" do return
	th := theme()
	label := "Set up Deckhand…"
	bw := text_w(label, FONT_UI_SMALL) + px(2 * SP_2)
	if clay.UI(clay.ID("atlas_notes_line"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(ROW_H))}, padding = {pu(SP_3), pu(SP_2), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
		backgroundColor = cc(with_alpha(th.waiting, 0.12)),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		clay.TextDynamic(clip(msg, max(f32(40), avail_w - px(2 * SP_3 + SP_2) - bw), FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
		spacer()
		atlas_pill_btn(clay.ID("atlas_notes"), label, {what = .Notes})
	}
}

@(private = "file")
atlas_inspector_layout :: proc(insp_w: f32) {
	th := theme()
	content_w := max(f32(160), insp_w - px(2 * SP_3))
	if clay.UI(clay.ID("atlas_inspector"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_panel),
		border = {color = cc(th.border), width = {left = pu(core.BORDER_W)}},
	}) {
		// 4 companion tabs
		if clay.UI(clay.ID("atlas_insp_tabs"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(TAB_STRIP_H - 2))}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(SP_1), childAlignment = {y = .Center}},
			border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
		}) {
			for tab in Atlas_Tab {
				tid := clay.ID("atlas_tab", u32(tab))
				on := atlas_page.tab == tab
				hov := atlas_hovered({what = .Tab, idx = int(tab)})
				bg := on ? cc(mix(th.bg_elevated, th.text, TINT_SEGMENT)) : (hov ? cc(mix(th.bg_panel, th.text, TINT_BUTTON)) : clay.Color{})
				fg := on ? th.text : (hov ? th.text_secondary : th.text_muted)
				if clay.UI(tid)({
					layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, padding = {pu(SP_1), pu(SP_1), 0, 0}, childAlignment = {x = .Center, y = .Center}},
					backgroundColor = bg,
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					clay.TextDynamic(clip(ATLAS_TAB_LABELS[tab], max(f32(36), content_w / 4 - px(SP_1)), FONT_UI_SMALL), txt(fg, FONT_UI_SMALL))
				}
			}
		}

		// Scrollable tab content
		if clay.UI(clay.ID("atlas_insp_scroll"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_3), layoutDirection = .TopToBottom},
			clip = {vertical = true, childOffset = clay.GetScrollOffset()},
		}) {
			switch atlas_page.tab {
			case .Memory:      atlas_tab_memory(content_w)
			case .Changes:     atlas_tab_changes(content_w)
			case .Jobs:        atlas_tab_jobs(content_w)
			case .Skills_Mods: atlas_tab_skills_mods(content_w)
			}
		}
	}
}

@(private = "file")
atlas_tab_memory :: proc(w: f32) {
	th := theme()
	// Search bar + Search & Rebuild buttons
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
		focused := state.focus_widget == "atlas_memory_search"
		if clay.UI(clay.ID("atlas_mem_box"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(ROW_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
			backgroundColor = cc(th.bg_field),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(focused ? th.accent : th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			q := tf_text(&atlas_page.mem_field)
			if q == "" && !focused {
				clay.Text("Search transcripts, memory, skills…", txt(th.text_muted, FONT_UI_SMALL))
			} else {
				if clay.UI(clay.ID("atlas_mem_text"))({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
					clay.TextDynamic(q, txt(th.text, FONT_UI_SMALL))
				}
			}
		}
		atlas_pill_btn(clay.ID("atlas_mem_go"), "Search", {what = .Mem_Search_Go}, active = true)
	}
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		if atlas_page.mem_note != "" {
			clay.TextDynamic(clip(atlas_page.mem_note, max(f32(60), w - px(100)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		}
		spacer()
		atlas_pill_btn(clay.ID("atlas_mem_rebuild"), "Rebuild Index", {what = .Mem_Rebuild})
	}

	if atlas_page.mem_error != "" {
		clay.TextDynamic(clip(atlas_page.mem_error, w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
		return
	}
	if !atlas_page.mem_searched {
		clay.Text("Type a query and press Enter or Search to query Atlas's FTS5 memory index.", txt(th.text_muted, FONT_UI_SMALL))
		return
	}
	if len(atlas_page.mem_hits) == 0 {
		clay.Text("No matching memory hits.", txt(th.text_muted, FONT_UI_SMALL))
		return
	}

	for hit, i in atlas_page.mem_hits {
		hid := clay.ID("atlas_mem_hit", u32(i))
		open := atlas_page.mem_open_id == hit.id
		hov := atlas_hovered({what = .Mem_Hit, idx = i})
		if clay.UI(hid)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(open || hov ? mix(th.bg_elevated, th.text, TINT_BUTTON_HOVER) : th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(open ? th.accent : th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				tag := hit.harness != "" ? hit.harness : hit.kind
				if tag != "" {
					if clay.UI()({
						layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(18))}, padding = {pu(SP_1 + 2), pu(SP_1 + 2), 0, 0}, childAlignment = {y = .Center}},
						backgroundColor = cc(with_alpha(th.accent, 0.16)),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						clay.TextDynamic(tag, txt(th.accent, FONT_UI_SMALL))
					}
				}
				if hit.date != "" do clay.TextDynamic(hit.date, txt(th.text_muted, FONT_UI_SMALL))
				spacer()
				clay.TextDynamic(open ? "▾" : "▸", txt(th.text_muted, FONT_UI_SMALL))
			}
			if hit.title != "" {
				clay.TextDynamic(clip(hit.title, max(f32(60), w - px(2 * SP_2)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			}
			if hit.excerpt != "" {
				ex, _ := wrap_clip(hit.excerpt, max(f32(60), w - px(2 * SP_2)), 3, FONT_UI_SMALL)
				clay.TextDynamic(ex, {textColor = cc(th.text_secondary), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
			}
			if open && atlas_page.mem_open_body != "" {
				body, _ := wrap_clip(atlas_page.mem_open_body, max(f32(60), w - px(2 * SP_2)), 14, FONT_UI_SMALL)
				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
					backgroundColor = cc(th.bg_app),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					clay.TextDynamic(body, {textColor = cc(th.text), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
				}
			}
		}
	}
}

@(private = "file")
atlas_tab_changes :: proc(w: f32) {
	th := theme()
	// Safety Controls Card
	if clay.UI(clay.ID("atlas_safety_card"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		clay.Text("Safety & Learning Controls", txt(th.text, WEIGHT_BOLD))

		// Master switches row
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			atlas_pill_btn(clay.ID("atlas_sw_learns"), state.settings.atlas_learns ? "Atlas learns: ON" : "Atlas learns: OFF", {what = .Atlas_Learns}, active = state.settings.atlas_learns)
			atlas_pill_btn(clay.ID("atlas_sw_mods"), state.settings.mods_enabled ? "Mods: ON" : "Mods: OFF", {what = .Mods_Enabled}, active = state.settings.mods_enabled)
			atlas_pill_btn(clay.ID("atlas_sw_hide_rows"), state.settings.mod_allow_hide_rows ? "Mod hide rows: ON" : "Mod hide rows: OFF", {what = .Mod_Allow_Hide_Rows}, active = state.settings.mod_allow_hide_rows)
		}

		// Per-area Safety Dial rows
		areas := [3]struct{ area: core.Safety_Area, label: string }{
			{.Atlas_Memory, "Memory"},
			{.Atlas_Skills, "Skills"},
			{.Mods, "Mods"},
		}
		for ar in areas {
			cur := core.safety_dial_of(ar.area)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.TextDynamic(ar.label, txt(th.text_secondary, FONT_UI_SMALL))
				spacer()
				levels := [3]struct{ level: core.Safety_Dial, label: string }{
					{.Strict, "Strict"},
					{.Balanced, "Balanced"},
					{.Free, "Free"},
				}
				for lv in levels {
					code := int(ar.area) * 4 + int(lv.level)
					atlas_pill_btn(clay.ID("atlas_adial", u32(code)), lv.label, {what = .Dial_Area, idx = code}, active = cur == lv.level)
				}
			}
		}

		// Emergency pause toggles
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			lp := state.settings.learning_paused
			mp := state.settings.mods_paused
			atlas_pill_btn(clay.ID("atlas_card_pl"), lp ? "Resume Learning" : "Pause Learning", {what = .Pause_Learning}, active = lp, warn = lp)
			atlas_pill_btn(clay.ID("atlas_card_pm"), mp ? "Resume Mods" : "Pause Mods", {what = .Pause_Mods}, active = mp, warn = mp)
		}
	}

	// Change Log header + Check Integrity / Refresh
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Change Log", txt(th.text, WEIGHT_BOLD))
		if atlas_page.led_checked {
			badge_col := atlas_page.led_oob_count == 0 ? th.running : th.waiting
			badge_txt := atlas_page.led_oob_count == 0 ? "Clean" : fmt.tprintf("%d OOB", atlas_page.led_oob_count)
			clay.TextDynamic(badge_txt, txt(badge_col, FONT_UI_SMALL))
		}
		spacer()
		atlas_pill_btn(clay.ID("atlas_led_check"), "Check Integrity", {what = .Ledger_Check})
		atlas_pill_btn(clay.ID("atlas_led_refresh"), "Refresh", {what = .Ledger_Refresh})
	}

	if atlas_page.led_error != "" {
		clay.TextDynamic(clip(atlas_page.led_error, w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
		return
	}
	if len(atlas_page.led_changes) == 0 {
		clay.Text("No recorded changes yet. Edits to memory, skills, prompts, and mods will appear here with one-click Undo.", txt(th.text_muted, FONT_UI_SMALL))
		return
	}

	for ch, i in atlas_page.led_changes {
		oob := ch.action == "out_of_band"
		reverted := ch.action == "reverted"
		if clay.UI(clay.ID("atlas_chg", u32(i)))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(oob ? th.waiting : th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			// Row 1: kind badge, entry_id, timestamp, Undo button
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				tag_col := oob ? th.waiting : (reverted ? th.text_muted : th.accent)
				if clay.UI()({
					layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(18))}, padding = {pu(SP_1 + 2), pu(SP_1 + 2), 0, 0}, childAlignment = {y = .Center}},
					backgroundColor = cc(with_alpha(tag_col, 0.16)),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					clay.TextDynamic(oob ? "out of band" : ch.kind, txt(tag_col, FONT_UI_SMALL))
				}
				id_room := max(f32(40), w - px(150))
				clay.TextDynamic(clip(ch.entry_id, id_room, WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
				spacer()
				clay.TextDynamic(atlas_rel_ts(ch.ts), txt(th.text_muted, FONT_UI_SMALL))
				if ch.undoable {
					atlas_pill_btn(clay.ID("atlas_undo", u32(i)), "Undo", {what = .Ledger_Undo, uval = ch.change_id}, active = true)
				}
			}
			// Row 2: who + action + why
			meta := fmt.tprintf("#%d · %s · %s", ch.change_id, ch.action, ch.who)
			clay.TextDynamic(clip(meta, max(f32(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			if ch.why != "" {
				clay.TextDynamic(clip(ch.why, max(f32(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
			}
			if ch.diff_summary != "" {
				clay.TextDynamic(clip(ch.diff_summary, max(f32(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			}
		}
	}
}

@(private = "file")
atlas_tab_jobs :: proc(w: f32) {
	th := theme()
	ja := atlas_jobs_reset_arena()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Scheduled Jobs", txt(th.text, WEIGHT_BOLD))
		spacer()
		atlas_pill_btn(clay.ID("atlas_job_new"), "New job…", {what = .Job_New}, active = true)
	}
	if len(state.jobs) == 0 {
		clay.Text("No scheduled jobs yet. Create a job to run Atlas or coding agents on a schedule.", txt(th.text_muted, FONT_UI_SMALL))
		return
	}
	for j, i in state.jobs {
		append(&atlas_page.job_ids, strings.clone(j.id, ja))
		if clay.UI(clay.ID("atlas_job", u32(i)))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				name := j.name != "" ? j.name : j.id
				clay.TextDynamic(clip(name, max(f32(60), w - px(110)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
				spacer()
				atlas_pill_btn(clay.ID("atlas_job_run", u32(i)), "Run now", {what = .Job_Run, idx = i})
			}
			sub := j.paused ? "paused" : (j.schedule != "" ? j.schedule : "manual")
			if j.last_headline != "" do sub = fmt.tprintf("%s · %s", sub, j.last_headline)
			clay.TextDynamic(clip(sub, max(f32(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		}
	}
}

@(private = "file")
atlas_tab_skills_mods :: proc(w: f32) {
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Lua Mods", txt(th.text, WEIGHT_BOLD))
		spacer()
		atlas_pill_btn(clay.ID("atlas_mod_reload_all"), "Reload", {what = .Mod_Reload_All})
		atlas_pill_btn(clay.ID("atlas_sm_refresh"), "Refresh", {what = .Ledger_Refresh})
	}
	if len(atlas_page.mods) == 0 {
		clay.Text("No Lua mods installed yet.", txt(th.text_muted, FONT_UI_SMALL))
	} else {
		for m, i in atlas_page.mods {
			has_pending := m.status == "pending_approval" || m.pending_caps != ""
			blamed := m.status == "disabled_blame" || m.status == "error" || m.status == "out_of_band"
			bcol := blamed ? th.error : (has_pending ? th.waiting : th.border)
			if clay.UI(clay.ID("atlas_mod_row", u32(i)))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
				backgroundColor = cc(th.bg_elevated),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
				border = {color = cc(bcol), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
			}) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					title := m.name != "" ? m.name : m.id
					clay.TextDynamic(clip(title, max(f32(60), w - px(120)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
					spacer()
					status_label := has_pending && m.status != "pending_approval" ? fmt.tprintf("%s (update pending)", m.status) : m.status
					clay.TextDynamic(status_label, txt(blamed ? th.error : (has_pending ? th.waiting : th.text_muted), FONT_UI_SMALL))
				}
				caps_s := has_pending && m.pending_caps != "" ? m.pending_caps : m.caps
				meta := fmt.tprintf("v%s · %s · %d err", m.version != "" ? m.version : "0", caps_s != "" ? caps_s : "none", m.errors)
				clay.TextDynamic(clip(meta, max(f32(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
				if m.last_error != "" {
					clay.TextDynamic(clip(m.last_error, max(f32(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
				}
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					if has_pending {
						atlas_pill_btn(clay.ID("atlas_mod_approve", u32(i)), "Approve", {what = .Mod_Approve, idx = i}, active = true)
					} else if (m.status == "disabled" || m.status == "disabled_blame") && m.hash != "" {
						atlas_pill_btn(clay.ID("atlas_mod_approve", u32(i)), "Enable", {what = .Mod_Approve, idx = i}, active = true)
					}
					if m.status != "disabled" && m.status != "disabled_blame" {
						atlas_pill_btn(clay.ID("atlas_mod_disable", u32(i)), "Disable", {what = .Mod_Disable, idx = i})
					}
					atlas_pill_btn(clay.ID("atlas_mod_revert", u32(i)), "Revert", {what = .Mod_Revert, idx = i})
					if m.status == "loaded" {
						atlas_pill_btn(clay.ID("atlas_mod_reload", u32(i)), "Reload", {what = .Mod_Reload, idx = i})
					}
				}
			}
		}
	}

	clay.Text("Tracked Skills & Ledger", txt(th.text, WEIGHT_BOLD))
	count := 0
	for e, i in atlas_page.led_entries {
		if e.kind != "skill" && e.kind != "mod" do continue
		count += 1
		oob := e.status == "out_of_band"
		if clay.UI(clay.ID("atlas_sm", u32(i)))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(oob ? th.waiting : th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.TextDynamic(e.kind, txt(th.accent, FONT_UI_SMALL))
				clay.TextDynamic(clip(e.id, max(f32(60), w - px(120)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
				spacer()
				clay.TextDynamic(e.status, txt(oob ? th.waiting : th.text_muted, FONT_UI_SMALL))
			}
			meta := fmt.tprintf("by %s · %s", e.who, atlas_rel_ts(e.ts))
			clay.TextDynamic(clip(meta, max(f32(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		}
	}
	if count == 0 {
		clay.Text("No tracked skills in the provenance ledger yet.", txt(th.text_muted, FONT_UI_SMALL))
	}
}

// ---- hit testing, click, tips, events ----

atlas_page_hit :: proc() -> Hit {
	if !atlas_page_shown() do return nil
	if clay.PointerOver(clay.ID("atlas_close")) do return Hit_Atlas{what = .Close}
	if clay.PointerOver(clay.ID("atlas_model")) do return Hit_Atlas{what = .Model}
	if clay.PointerOver(clay.ID("atlas_restart")) do return Hit_Atlas{what = agent_running() ? .Restart : .Start}
	if clay.PointerOver(clay.ID("atlas_start_btn")) do return Hit_Atlas{what = .Start}
	if clay.PointerOver(clay.ID("atlas_insp_toggle")) do return Hit_Atlas{what = .Toggle_Inspector}
	if clay.PointerOver(clay.ID("atlas_notes")) do return Hit_Atlas{what = .Notes}
	if clay.PointerOver(clay.ID("atlas_pause_learn")) || clay.PointerOver(clay.ID("atlas_card_pl")) do return Hit_Atlas{what = .Pause_Learning}
	if clay.PointerOver(clay.ID("atlas_pause_mods")) || clay.PointerOver(clay.ID("atlas_card_pm")) do return Hit_Atlas{what = .Pause_Mods}
	if clay.PointerOver(clay.ID("atlas_sw_learns")) do return Hit_Atlas{what = .Atlas_Learns}
	if clay.PointerOver(clay.ID("atlas_sw_mods")) do return Hit_Atlas{what = .Mods_Enabled}
	if clay.PointerOver(clay.ID("atlas_sw_hide_rows")) do return Hit_Atlas{what = .Mod_Allow_Hide_Rows}
	for i in 0 ..< 3 {
		levels := [3]core.Safety_Dial{.Strict, .Balanced, .Free}
		if clay.PointerOver(clay.ID("atlas_dial", u32(i))) do return Hit_Atlas{what = .Dial_All, idx = int(levels[i])}
	}
	for ar in core.Safety_Area {
		for lv in core.Safety_Dial {
			code := int(ar) * 4 + int(lv)
			if clay.PointerOver(clay.ID("atlas_adial", u32(code))) do return Hit_Atlas{what = .Dial_Area, idx = code}
		}
	}
	for tab in Atlas_Tab {
		if clay.PointerOver(clay.ID("atlas_tab", u32(tab))) do return Hit_Atlas{what = .Tab, idx = int(tab)}
	}
	if clay.PointerOver(clay.ID("atlas_mem_box")) do return Hit_Atlas{what = .Mem_Search_Box}
	if clay.PointerOver(clay.ID("atlas_mem_go")) do return Hit_Atlas{what = .Mem_Search_Go}
	if clay.PointerOver(clay.ID("atlas_mem_rebuild")) do return Hit_Atlas{what = .Mem_Rebuild}
	for i in 0 ..< len(atlas_page.mem_hits) {
		if clay.PointerOver(clay.ID("atlas_mem_hit", u32(i))) do return Hit_Atlas{what = .Mem_Hit, idx = i}
	}
	if clay.PointerOver(clay.ID("atlas_led_check")) do return Hit_Atlas{what = .Ledger_Check}
	if clay.PointerOver(clay.ID("atlas_led_refresh")) || clay.PointerOver(clay.ID("atlas_sm_refresh")) do return Hit_Atlas{what = .Ledger_Refresh}
	if clay.PointerOver(clay.ID("atlas_mod_reload_all")) do return Hit_Atlas{what = .Mod_Reload_All}
	for i in 0 ..< len(atlas_page.mods) {
		if clay.PointerOver(clay.ID("atlas_mod_approve", u32(i))) do return Hit_Atlas{what = .Mod_Approve, idx = i}
		if clay.PointerOver(clay.ID("atlas_mod_disable", u32(i))) do return Hit_Atlas{what = .Mod_Disable, idx = i}
		if clay.PointerOver(clay.ID("atlas_mod_revert", u32(i))) do return Hit_Atlas{what = .Mod_Revert, idx = i}
		if clay.PointerOver(clay.ID("atlas_mod_reload", u32(i))) do return Hit_Atlas{what = .Mod_Reload, idx = i}
	}
	for ch, i in atlas_page.led_changes {
		if ch.undoable && clay.PointerOver(clay.ID("atlas_undo", u32(i))) do return Hit_Atlas{what = .Ledger_Undo, uval = ch.change_id}
	}
	if clay.PointerOver(clay.ID("atlas_job_new")) do return Hit_Atlas{what = .Job_New}
	for i in 0 ..< len(atlas_page.job_ids) {
		if clay.PointerOver(clay.ID("atlas_job_run", u32(i))) do return Hit_Atlas{what = .Job_Run, idx = i}
	}
	if clay.PointerOver(clay.ID("atlas_term")) do return Hit_Atlas{what = .Term}
	return nil
}

atlas_page_click :: proc(h: Hit_Atlas) {
	switch h.what {
	case .Close:
		atlas_page_close()
	case .Model:
		action_run("agent_model")
	case .Start:
		ui_do(core.Start_Home{})
	case .Restart:
		if ht := core.home_tab(); ht != nil do ui_do(core.Send_Text{tab_id = ht.id, text = "/reload\r"})
		else do ui_do(core.Start_Home{})
	case .Toggle_Inspector:
		atlas_page.inspector_open = !atlas_page.inspector_open
		if !atlas_page.inspector_open {
			atlas_clear_atlas_focus()
		}
	case .Notes:
		action_run("setup")
	case .Term:
		if state.focus_widget != "agent_input" do ui_do(core.Set_Focus{"agent_input"})
	case .Tab:
		atlas_page.tab = Atlas_Tab(h.idx)
		if atlas_page.tab != .Memory {
			atlas_clear_atlas_focus()
		}
		if atlas_page.tab == .Changes || atlas_page.tab == .Skills_Mods {
			atlas_ledger_refresh()
			atlas_mods_refresh()
		}
	case .Dial_All:
		lvl := core.Safety_Dial(h.idx)
		ui_do(core.Set_Safety_Dial{area = .Atlas_Memory, level = lvl})
		ui_do(core.Set_Safety_Dial{area = .Atlas_Skills, level = lvl})
		ui_do(core.Set_Safety_Dial{area = .Mods, level = lvl})
	case .Dial_Area:
		area := core.Safety_Area(h.idx / 4)
		lvl := core.Safety_Dial(h.idx % 4)
		ui_do(core.Set_Safety_Dial{area = area, level = lvl})
	case .Atlas_Learns:
		ui_do(core.Set_Atlas_Learns{on = !state.settings.atlas_learns})
	case .Mods_Enabled:
		ui_do(core.Set_Mods_Enabled{on = !state.settings.mods_enabled})
	case .Mod_Allow_Hide_Rows:
		ui_do(core.Set_Mod_Allow_Hide_Rows{on = !state.settings.mod_allow_hide_rows})
	case .Pause_Learning:
		ui_do(core.Set_Learning_Paused{paused = !state.settings.learning_paused})
	case .Pause_Mods:
		ui_do(core.Set_Mods_Paused{paused = !state.settings.mods_paused})
	case .Mem_Search_Box:
		ui_do(core.Set_Focus{"atlas_memory_search"})
	case .Mem_Search_Go:
		atlas_memory_do_search()
	case .Mem_Rebuild:
		atlas_memory_rebuild()
	case .Mem_Hit:
		atlas_memory_open_hit(h.idx)
	case .Ledger_Refresh:
		atlas_ledger_refresh()
		atlas_mods_refresh()
	case .Ledger_Check:
		atlas_ledger_check()
	case .Ledger_Undo:
		atlas_ledger_undo(h.uval)
	case .Job_New:
		ui_do(core.Job_Sheet{open = true})
	case .Job_Run:
		if h.idx >= 0 && h.idx < len(atlas_page.job_ids) {
			ui_do(core.Job_Run_Now{job = atlas_page.job_ids[h.idx]})
		}
	case .Job_Open:
	case .Mod_Reload_All:
		ui_do(core.Mod_Reload{})
		atlas_mods_refresh()
	case .Mod_Approve:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			ui_do(core.Mod_Approve{id = atlas_page.mods[h.idx].id, hash = atlas_page.mods[h.idx].hash})
			atlas_mods_refresh()
			atlas_ledger_refresh()
		}
	case .Mod_Disable:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			ui_do(core.Mod_Disable{id = atlas_page.mods[h.idx].id})
			atlas_mods_refresh()
		}
	case .Mod_Revert:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			ui_do(core.Mod_Revert{id = atlas_page.mods[h.idx].id})
			atlas_mods_refresh()
			atlas_ledger_refresh()
		}
	case .Mod_Reload:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			ui_do(core.Mod_Reload{id = atlas_page.mods[h.idx].id})
			atlas_mods_refresh()
		}
	}
	app.redraw = true
}

atlas_page_tip :: proc(h: Hit_Atlas) -> (label, keys: string) {
	#partial switch h.what {
	case .Model:            return "Change the model: pi's model selector", "⌃L"
	case .Close:            return "Close Atlas Page", "⌘J"
	case .Toggle_Inspector: return atlas_page.inspector_open ? "Hide companion panel" : "Show companion panel", ""
	case .Pause_Learning:   return state.settings.learning_paused ? "Resume Atlas learning" : "Emergency pause all Atlas learning", ""
	case .Pause_Mods:       return state.settings.mods_paused ? "Resume Lua mods" : "Emergency pause all Lua mods", ""
	case .Notes:            return "Set up Deckhand's main folder", ""
	}
	return "", ""
}

atlas_page_event :: proc(e: ^sapp.Event) -> bool {
	if !atlas_page_shown() do return false

	// Memory search field Enter / Escape handling
	if state.focus_widget == "atlas_memory_search" && e.type == .KEY_DOWN {
		if e.key_code == .ENTER || e.key_code == .KP_ENTER {
			atlas_memory_do_search()
			return true
		}
		if e.key_code == .ESCAPE {
			ui_do(core.Set_Focus{""})
			return true
		}
	}

	// Escape when not typing in Atlas's terminal or a field closes the Atlas Page
	if e.type == .KEY_DOWN && e.key_code == .ESCAPE && state.focus_widget == "" && !over_overlay() {
		atlas_page_close()
		return true
	}

	t := agent_view()
	in_term := t != nil && inside(clay.ID("atlas_term"), e.mouse_x, e.mouse_y) && !over_overlay()
	#partial switch e.type {
	case .MOUSE_DOWN:
		if !in_term do return false
		app.pointer = {e.mouse_x, e.mouse_y}
		if term_link_mouse_down(t, e) do return true
		if e.mouse_button != .LEFT do return false
		if state.focus_widget != "agent_input" do ui_do(core.Set_Focus{"agent_input"})
		term_mouse_down(t, e, app.clicks)
		atlas_page.mouse = true
		app.redraw = true
		return true
	case .MOUSE_MOVE:
		if atlas_page.mouse || in_term {
			app.pointer = {e.mouse_x, e.mouse_y}
			if t != nil do term_mouse_move(t, e)
			set_hover(nil, true)
			term_links_frame()
			return true
		}
	case .MOUSE_UP:
		if atlas_page.mouse {
			atlas_page.mouse = false
			if t != nil do term_mouse_up(t, e)
			return true
		}
	case .MOUSE_SCROLL:
		if in_term {
			term_scroll(t, e)
			app.redraw = true
			return true
		}
		if inside(clay.ID("atlas_insp_scroll"), e.mouse_x, e.mouse_y) && !over_overlay() {
			chrome_scroll_event(e)
			app.redraw = true
			return true
		}
	}
	return false
}
