package core

// Mod UI surfaces & safety levers (#191 item 10):
// - Session-scoped (or global, session_id = 0) mod panels: table, markdown, buttons
// - Session-scoped (or global) mod hint bars (bar.set / bar.remove)
// - Sidebar & file-tree styling (mod_style_set / mod_style_clear) + safe row hiding lever
//
// Security boundaries:
// - Ownership is strictly bound to caller.mod_id (non-.Mod callers are refused).
// - All text is bounded and sanitized against ASCII control chars and Unicode bidi overrides.
// - Prompt-injection isolation: mod panels, bars, and styles are streamed ONLY to UI clients
//   (native window replica & web client via STATE_SECTIONS["mods"]), NEVER included in
//   get_state (state_json / session_state_json).
// - Hard core invariant: when state.settings.mod_allow_hide_rows == false (default), no row
//   can ever be hidden by a mod. Even when true, any session that is waiting, asking a
//   question, in error, or in Needing-you can NEVER be hidden (mod_style_effective_hidden).
// - Lifecycle cleanup: disabling, blaming, reverting, deleting, or restarting without mods
//   purges all panels, bars, and styles owned by the affected mod(s).

import "base:runtime"
import "core:fmt"
import "core:strconv"
import "core:strings"
import "core:time"

MOD_PANELS_PER_MOD_MAX :: 8
MOD_PANEL_ROWS_MAX     :: 64
MOD_PANEL_COLS_MAX     :: 8
MOD_PANEL_BUTTONS_MAX  :: 16
MOD_PANEL_TEXT_MAX     :: 240
MOD_PANEL_MARKDOWN_MAX :: 4096

MOD_BARS_PER_MOD_MAX :: 4
MOD_BAR_TEXT_MAX     :: 160

MOD_STYLES_PER_MOD_MAX :: 128
MOD_STYLE_ICON_MAX     :: 8
MOD_STYLE_TARGET_MAX   :: 240
MOD_STYLE_ORDER_MIN    :: -1000
MOD_STYLE_ORDER_MAX    :: 1000

MOD_NOTIFY_MIN_INTERVAL :: 5 * time.Second

Mod_Panel_Button :: struct {
	action_id: string,
	label:     string,
	tone:      string, // "normal" | "accent" | "waiting" | "error"
}

Mod_Panel :: struct {
	mod_id:     string,
	session_id: u64, // 0 = global (shown on any session)
	panel_id:   string,
	kind:       string, // "table" | "markdown" | "buttons"
	title:      string,
	columns:    [dynamic]string,
	rows:       [dynamic][dynamic]string,
	markdown:   string,
	buttons:    [dynamic]Mod_Panel_Button,
}

Mod_Bar :: struct {
	mod_id:     string,
	session_id: u64, // 0 = global
	bar_id:     string,
	text:       string,
	tone:       string, // "normal" | "accent" | "waiting" | "error"
	action_id:  string, // optional: click emits mod.action
}

Mod_Style :: struct {
	mod_id:      string,
	target_kind: string, // "session" | "file"
	target_id:   string,
	color:       string, // "#RRGGBB" | "accent" | "waiting" | "error" | "muted" | ""
	icon:        string, // sanitized short glyph/label (<= 8 bytes)
	order:       int,    // clamped -1000..1000
	has_order:   bool,
	hidden:      bool,
}

// ---- commands ----

Mod_Panel_Set :: struct {
	session_id: u64                `cmd:"omit"`,
	panel_id:   string,
	kind:       string             `cmd:"red=bytes"`,
	title:      string             `cmd:"omit,red=bytes"`,
	columns:    []string           `cmd:"omit,red=items:columns,codec=mod_panel_columns"`,
	rows:       [][]string         `cmd:"omit,red=items:rows,codec=mod_panel_rows"`,
	markdown:   string             `cmd:"omit,red=bytes"`,
	buttons:    []Mod_Panel_Button `cmd:"omit,red=items:buttons,codec=mod_panel_buttons"`,
}

Mod_Panel_Remove :: struct {
	session_id: u64 `cmd:"omit"`,
	panel_id:   string,
}

Mod_Panel_Action :: struct {
	mod_id:     string,
	panel_id:   string,
	action_id:  string,
	session_id: u64 `cmd:"omit"`,
}

Bar_Set :: struct {
	session_id: u64    `cmd:"omit"`,
	bar_id:     string,
	text:       string `cmd:"red=bytes"`,
	tone:       string `cmd:"omit,red=bytes"`,
	action_id:  string `cmd:"omit"`,
}

Bar_Remove :: struct {
	session_id: u64 `cmd:"omit"`,
	bar_id:     string,
}

Mod_Style_Set :: struct {
	target_kind: string,
	target_id:   string `cmd:"red=bytes"`,
	color:       string `cmd:"omit"`,
	icon:        string `cmd:"omit,red=bytes"`,
	order:       int    `cmd:"omit,signed,codec=signed_int"`,
	has_order:   bool   `cmd:"omit"`,
	hidden:      bool   `cmd:"omit"`,
}

Mod_Style_Clear :: struct {
	target_kind: string `cmd:"omit"`,
	target_id:   string `cmd:"omit"`,
}

Set_Mod_Allow_Hide_Rows :: struct {
	on: bool,
}

// ---- rate-limiting state for mod notify_post ----

@(private = "file")
mod_notify_last: map[string]time.Tick

// ---- sanitization & validation ----

@(private = "file")
is_bidi_override :: proc(r: rune) -> bool {
	return (r >= 0x202A && r <= 0x202E) ||
		(r >= 0x2066 && r <= 0x2069) ||
		r == 0x200E || r == 0x200F ||
		r == 0x061C ||
		(r >= 0x200B && r <= 0x200D) ||
		r == 0xFEFF
}

// Strips ASCII control chars, newlines (\r, \n, U+2028, U+2029), and Unicode bidi overrides.
mod_sanitize_single_line :: proc(s: string, max_bytes: int, allocator := context.temp_allocator) -> string {
	if s == "" do return ""
	b := strings.builder_make(context.temp_allocator)
	for r in s {
		if is_bidi_override(r) do continue
		if r == '\r' || r == '\n' || r == 0x2028 || r == 0x2029 {
			strings.write_byte(&b, ' ')
			continue
		}
		if r < 0x20 || r == 0x7f do continue
		strings.write_rune(&b, r)
	}
	trimmed := strings.trim_space(strings.to_string(b))
	cut := cut_utf8(trimmed, max_bytes)
	return allocator == context.temp_allocator ? cut : strings.clone(cut, allocator)
}

// Strips ASCII control chars (except \n and \t) and Unicode bidi overrides; normalizes \r\n and \r to \n.
mod_sanitize_markdown :: proc(s: string, max_bytes: int, allocator := context.temp_allocator) -> string {
	if s == "" do return ""
	b := strings.builder_make(context.temp_allocator)
	prev_cr := false
	for r in s {
		if is_bidi_override(r) {
			prev_cr = false
			continue
		}
		if r == '\r' {
			strings.write_byte(&b, '\n')
			prev_cr = true
			continue
		}
		if r == '\n' {
			if !prev_cr do strings.write_byte(&b, '\n')
			prev_cr = false
			continue
		}
		prev_cr = false
		if r == 0x2028 || r == 0x2029 {
			strings.write_byte(&b, '\n')
			continue
		}
		if (r < 0x20 && r != '\t') || r == 0x7f do continue
		strings.write_rune(&b, r)
	}
	cut := cut_utf8(strings.to_string(b), max_bytes)
	return allocator == context.temp_allocator ? cut : strings.clone(cut, allocator)
}

mod_validate_tone :: proc(tone: string) -> (norm: string, ok: bool) {
	switch tone {
	case "", "normal": return "normal", true
	case "accent":     return "accent", true
	case "waiting":    return "waiting", true
	case "error":      return "error", true
	}
	return "", false
}

mod_validate_color :: proc(color: string) -> (norm: string, ok: bool) {
	switch color {
	case "":                                   return "", true
	case "accent", "waiting", "error", "muted": return color, true
	}
	if len(color) == 7 && color[0] == '#' {
		for i in 1 ..< 7 {
			c := color[i]
			is_hex := (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F')
			if !is_hex do return "", false
		}
		return color, true
	}
	return "", false
}

// ---- memory management & lifecycle cleanup ----

@(private = "file")
mod_panel_free :: proc(p: ^Mod_Panel, a: runtime.Allocator) {
	delete(p.mod_id, a)
	delete(p.panel_id, a)
	delete(p.kind, a)
	delete(p.title, a)
	for col in p.columns do delete(col, a)
	delete(p.columns)
	for &row in p.rows {
		for cell in row do delete(cell, a)
		delete(row)
	}
	delete(p.rows)
	delete(p.markdown, a)
	for btn in p.buttons {
		delete(btn.action_id, a)
		delete(btn.label, a)
		delete(btn.tone, a)
	}
	delete(p.buttons)
	p^ = {}
}

@(private = "file")
mod_bar_free :: proc(b: ^Mod_Bar, a: runtime.Allocator) {
	delete(b.mod_id, a)
	delete(b.bar_id, a)
	delete(b.text, a)
	delete(b.tone, a)
	delete(b.action_id, a)
	b^ = {}
}

@(private = "file")
mod_style_free :: proc(s: ^Mod_Style, a: runtime.Allocator) {
	delete(s.mod_id, a)
	delete(s.target_kind, a)
	delete(s.target_id, a)
	delete(s.color, a)
	delete(s.icon, a)
	s^ = {}
}

// Removes all panels, hint bars, and styles owned by `mod_id`.
mod_surfaces_clear_for_mod :: proc(mod_id: string) -> bool {
	if mod_id == "" do return false
	a := runtime.heap_allocator()
	changed := false

	i := 0
	for i < len(state.mod_panels) {
		if state.mod_panels[i].mod_id == mod_id {
			mod_panel_free(&state.mod_panels[i], a)
			ordered_remove(&state.mod_panels, i)
			changed = true
		} else {
			i += 1
		}
	}

	i = 0
	for i < len(state.mod_bars) {
		if state.mod_bars[i].mod_id == mod_id {
			mod_bar_free(&state.mod_bars[i], a)
			ordered_remove(&state.mod_bars, i)
			changed = true
		} else {
			i += 1
		}
	}

	i = 0
	for i < len(state.mod_styles) {
		if state.mod_styles[i].mod_id == mod_id {
			mod_style_free(&state.mod_styles[i], a)
			ordered_remove(&state.mod_styles, i)
			changed = true
		} else {
			i += 1
		}
	}

	if mod_notify_last != nil {
		if k, _, found := map_entry_key(&mod_notify_last, mod_id); found {
			delete_key(&mod_notify_last, k)
			delete(k, a)
		}
	}
	if changed do files_state_gen += 1
	return changed
}

@(private = "file")
map_entry_key :: proc(m: ^map[string]time.Tick, key: string) -> (k: string, v: time.Tick, ok: bool) {
	for mk, mv in m^ {
		if mk == key do return mk, mv, true
	}
	return "", {}, false
}

// Removes all mod panels, hint bars, and styles across every mod.
mod_surfaces_clear_all :: proc() -> bool {
	a := runtime.heap_allocator()
	changed := len(state.mod_panels) > 0 || len(state.mod_bars) > 0 || len(state.mod_styles) > 0

	for &p in state.mod_panels do mod_panel_free(&p, a)
	clear(&state.mod_panels)

	for &b in state.mod_bars do mod_bar_free(&b, a)
	clear(&state.mod_bars)

	for &s in state.mod_styles do mod_style_free(&s, a)
	clear(&state.mod_styles)

	if mod_notify_last != nil {
		for k, _ in mod_notify_last do delete(k, a)
		clear(&mod_notify_last)
	}
	if changed do files_state_gen += 1
	return changed
}

// Rate limit for .Mod notify_post calls (1 per MOD_NOTIFY_MIN_INTERVAL per mod_id).
mod_notify_rate_allow :: proc(mod_id: string) -> bool {
	a := runtime.heap_allocator()
	if mod_notify_last == nil {
		mod_notify_last = make(map[string]time.Tick, 8, a)
	}
	now := time.tick_now()
	if prev, ok := mod_notify_last[mod_id]; ok {
		if time.tick_diff(prev, now) < MOD_NOTIFY_MIN_INTERVAL do return false
		mod_notify_last[mod_id] = now
		return true
	}
	mod_notify_last[strings.clone(mod_id, a)] = now
	return true
}

// ---- hard core hiding invariant & style lookup ----

// Resolves a session target_id (either numeric Open_Session.id or pi_session_id).
@(private = "file")
mod_find_open_session :: proc(target_id: string) -> ^Open_Session {
	if target_id == "" do return nil
	if id, ok := strconv.parse_u64(target_id, 10); ok && id != 0 {
		if s := find_session(id); s != nil do return s
	}
	for &s in state.open_sessions {
		if s.pi_session_id != "" && s.pi_session_id == target_id do return &s
	}
	return nil
}

// Returns true when an open session is waiting, asking a question, in error, or in Needing-you.
// Such sessions can NEVER be hidden by any mod even when mod_allow_hide_rows == true.
mod_session_protected_from_hiding :: proc(s: ^Open_Session) -> bool {
	if s == nil do return false
	tier := session_need(s)
	if tier == NEED_WAITING || tier == NEED_ERROR do return true
	for t in s.tabs {
		if t.waiting || t.question || t.agent == .Error do return true
		if t.prog.state == .Blocked || t.prog.state == .Error do return true
		if ct, is_c := t.kind.(Claude_Tab); is_c {
			if ct.turn == .Waiting || ct.ended == .Error do return true
		}
	}
	return false
}

// Hard Core Invariant:
// - When state.settings.mod_allow_hide_rows == false (default), ALWAYS returns false.
// - Even when true, a session row whose status is waiting / question / error OR that is in
//   Needing-you can NEVER be hidden (ALWAYS returns false).
mod_style_effective_hidden :: proc(target_kind, target_id: string, session: ^Open_Session = nil) -> bool {
	if !state.settings.mod_allow_hide_rows do return false
	if target_kind == "session" {
		s := session != nil ? session : mod_find_open_session(target_id)
		if s != nil && mod_session_protected_from_hiding(s) do return false
	}
	for st in state.mod_styles {
		if st.target_kind == target_kind && st.target_id == target_id && st.hidden do return true
	}
	return false
}

// Resolves effective style for a sidebar session row (matching either numeric session.id or pi_session_id)
// or a file-tree row (target_kind == "file"). Last matching style wins for color/icon/order;
// hidden is always gated by mod_style_effective_hidden.
mod_style_for_target :: proc(target_kind, target_id: string, alt_id := "", session: ^Open_Session = nil) -> (out: Mod_Style, found: bool) {
	if len(state.mod_styles) == 0 do return {}, false
	for st in state.mod_styles {
		if st.target_kind != target_kind do continue
		if st.target_id != target_id && (alt_id == "" || st.target_id != alt_id) do continue
		found = true
		out.mod_id = st.mod_id
		out.target_kind = st.target_kind
		out.target_id = st.target_id
		if st.color != "" do out.color = st.color
		if st.icon != "" do out.icon = st.icon
		if st.has_order {
			out.order = st.order
			out.has_order = true
		}
	}
	if !found do return {}, false
	out.hidden = mod_style_effective_hidden(target_kind, target_id, session) ||
		(alt_id != "" && mod_style_effective_hidden(target_kind, alt_id, session))
	return out, true
}

// ---- command handlers ----

mod_panel_set_apply :: proc(c: Mod_Panel_Set, caller: Caller) -> (Result, bool) {
	if caller.kind != .Mod || !mod_id_ok(caller.mod_id) {
		return fail("mod_panel_set is only allowed for .Mod callers"), false
	}
	if !mod_id_ok(c.panel_id) {
		return fail("invalid panel_id"), false
	}
	if c.kind != "table" && c.kind != "markdown" && c.kind != "buttons" {
		return fail("kind must be table, markdown, or buttons"), false
	}
	if len(c.columns) > MOD_PANEL_COLS_MAX {
		return fail("too many columns (max 8)"), false
	}
	if len(c.rows) > MOD_PANEL_ROWS_MAX {
		return fail("too many rows (max 64)"), false
	}
	if len(c.buttons) > MOD_PANEL_BUTTONS_MAX {
		return fail("too many buttons (max 16)"), false
	}

	a := runtime.heap_allocator()
	if state.mod_panels.allocator.procedure == nil {
		state.mod_panels = make([dynamic]Mod_Panel, 0, 4, a)
	}

	// Validate buttons upfront before mutating state
	for btn in c.buttons {
		if !mod_id_ok(btn.action_id) {
			return fail("invalid button action_id"), false
		}
		if _, tok := mod_validate_tone(btn.tone); !tok {
			return fail("invalid button tone"), false
		}
		if mod_sanitize_single_line(btn.label, MOD_PANEL_TEXT_MAX) == "" {
			return fail("button label cannot be empty"), false
		}
	}

	// Find existing or check per-mod panel cap
	existing := -1
	count_for_mod := 0
	for p, i in state.mod_panels {
		if p.mod_id == caller.mod_id {
			count_for_mod += 1
			if p.session_id == c.session_id && p.panel_id == c.panel_id {
				existing = i
			}
		}
	}
	if existing < 0 && count_for_mod >= MOD_PANELS_PER_MOD_MAX {
		return fail("panel limit reached (max 8 per mod)"), false
	}

	np := Mod_Panel{
		mod_id     = strings.clone(caller.mod_id, a),
		session_id = c.session_id,
		panel_id   = strings.clone(c.panel_id, a),
		kind       = strings.clone(c.kind, a),
		title      = mod_sanitize_single_line(c.title, MOD_PANEL_TEXT_MAX, a),
		columns    = make([dynamic]string, 0, len(c.columns), a),
		rows       = make([dynamic][dynamic]string, 0, len(c.rows), a),
		markdown   = mod_sanitize_markdown(c.markdown, MOD_PANEL_MARKDOWN_MAX, a),
		buttons    = make([dynamic]Mod_Panel_Button, 0, len(c.buttons), a),
	}
	for col in c.columns {
		append(&np.columns, mod_sanitize_single_line(col, MOD_PANEL_TEXT_MAX, a))
	}
	for row in c.rows {
		cells := make([dynamic]string, 0, min(len(row), MOD_PANEL_COLS_MAX), a)
		for cell, ci in row {
			if ci >= MOD_PANEL_COLS_MAX do break
			append(&cells, mod_sanitize_single_line(cell, MOD_PANEL_TEXT_MAX, a))
		}
		append(&np.rows, cells)
	}
	for btn in c.buttons {
		tone, _ := mod_validate_tone(btn.tone)
		append(&np.buttons, Mod_Panel_Button{
			action_id = strings.clone(btn.action_id, a),
			label     = mod_sanitize_single_line(btn.label, MOD_PANEL_TEXT_MAX, a),
			tone      = strings.clone(tone, a),
		})
	}

	if existing >= 0 {
		mod_panel_free(&state.mod_panels[existing], a)
		state.mod_panels[existing] = np
	} else {
		append(&state.mod_panels, np)
	}
	return {
		ok   = true,
		data = fmt.tprintf(`{{"mod_id":"%s","panel_id":"%s","session_id":%d}}`, caller.mod_id, c.panel_id, c.session_id),
	}, true
}

mod_panel_remove_apply :: proc(c: Mod_Panel_Remove, caller: Caller) -> (Result, bool) {
	if caller.kind != .Mod || !mod_id_ok(caller.mod_id) {
		return fail("mod_panel_remove is only allowed for .Mod callers"), false
	}
	if !mod_id_ok(c.panel_id) {
		return fail("invalid panel_id"), false
	}
	a := runtime.heap_allocator()
	for &p, i in state.mod_panels {
		if p.mod_id == caller.mod_id && p.session_id == c.session_id && p.panel_id == c.panel_id {
			mod_panel_free(&p, a)
			ordered_remove(&state.mod_panels, i)
			return {ok = true}, true
		}
	}
	return {ok = true}, false
}

mod_panel_action_apply :: proc(c: Mod_Panel_Action, caller: Caller) -> (Result, bool) {
	if !mod_id_ok(c.mod_id) do return fail("invalid mod_id"), false
	if !mod_id_ok(c.panel_id) do return fail("invalid panel_id"), false
	if !mod_id_ok(c.action_id) do return fail("invalid action_id"), false
	mod_host_note_user_action(c.mod_id)
	emit_event(Mod_Action_Event{
		mod_id     = c.mod_id,
		action_id  = c.action_id,
		panel_id   = c.panel_id,
		session_id = c.session_id,
		caller     = caller.kind,
		ts         = time.now(),
	})
	return {
		ok   = true,
		data = fmt.tprintf(`{{"mod_id":"%s","panel_id":"%s","action_id":"%s","session_id":%d}}`, c.mod_id, c.panel_id, c.action_id, c.session_id),
	}, false
}

bar_set_apply :: proc(c: Bar_Set, caller: Caller) -> (Result, bool) {
	if caller.kind != .Mod || !mod_id_ok(caller.mod_id) {
		return fail("bar.set is only allowed for .Mod callers"), false
	}
	if !mod_id_ok(c.bar_id) {
		return fail("invalid bar_id"), false
	}
	tone, tok := mod_validate_tone(c.tone)
	if !tok {
		return fail("tone must be normal, accent, waiting, or error"), false
	}
	if c.action_id != "" && !mod_id_ok(c.action_id) {
		return fail("invalid action_id"), false
	}
	text := mod_sanitize_single_line(c.text, MOD_BAR_TEXT_MAX)
	if text == "" {
		return fail("bar text cannot be empty"), false
	}

	a := runtime.heap_allocator()
	if state.mod_bars.allocator.procedure == nil {
		state.mod_bars = make([dynamic]Mod_Bar, 0, 4, a)
	}

	existing := -1
	count_for_mod := 0
	for b, i in state.mod_bars {
		if b.mod_id == caller.mod_id {
			count_for_mod += 1
			if b.session_id == c.session_id && b.bar_id == c.bar_id {
				existing = i
			}
		}
	}
	if existing < 0 && count_for_mod >= MOD_BARS_PER_MOD_MAX {
		return fail("hint bar limit reached (max 4 per mod)"), false
	}

	nb := Mod_Bar{
		mod_id     = strings.clone(caller.mod_id, a),
		session_id = c.session_id,
		bar_id     = strings.clone(c.bar_id, a),
		text       = strings.clone(text, a),
		tone       = strings.clone(tone, a),
		action_id  = strings.clone(c.action_id, a),
	}
	if existing >= 0 {
		mod_bar_free(&state.mod_bars[existing], a)
		state.mod_bars[existing] = nb
	} else {
		append(&state.mod_bars, nb)
	}
	return {
		ok   = true,
		data = fmt.tprintf(`{{"mod_id":"%s","bar_id":"%s","session_id":%d}}`, caller.mod_id, c.bar_id, c.session_id),
	}, true
}

bar_remove_apply :: proc(c: Bar_Remove, caller: Caller) -> (Result, bool) {
	if caller.kind != .Mod || !mod_id_ok(caller.mod_id) {
		return fail("bar.remove is only allowed for .Mod callers"), false
	}
	if !mod_id_ok(c.bar_id) {
		return fail("invalid bar_id"), false
	}
	a := runtime.heap_allocator()
	for &b, i in state.mod_bars {
		if b.mod_id == caller.mod_id && b.session_id == c.session_id && b.bar_id == c.bar_id {
			mod_bar_free(&b, a)
			ordered_remove(&state.mod_bars, i)
			return {ok = true}, true
		}
	}
	return {ok = true}, false
}

mod_style_set_apply :: proc(c: Mod_Style_Set, caller: Caller) -> (Result, bool) {
	if caller.kind != .Mod || !mod_id_ok(caller.mod_id) {
		return fail("mod_style_set is only allowed for .Mod callers"), false
	}
	if c.target_kind != "session" && c.target_kind != "file" {
		return fail("target_kind must be session or file"), false
	}
	target_id := mod_sanitize_single_line(c.target_id, MOD_STYLE_TARGET_MAX)
	if target_id == "" {
		return fail("target_id cannot be empty"), false
	}
	color, cok := mod_validate_color(c.color)
	if !cok {
		return fail("color must be #RRGGBB or accent, waiting, error, muted"), false
	}
	icon := mod_sanitize_single_line(c.icon, MOD_STYLE_ICON_MAX)
	order := clamp(c.order, MOD_STYLE_ORDER_MIN, MOD_STYLE_ORDER_MAX)
	has_order := c.has_order || c.order != 0

	a := runtime.heap_allocator()
	if state.mod_styles.allocator.procedure == nil {
		state.mod_styles = make([dynamic]Mod_Style, 0, 8, a)
	}

	existing := -1
	count_for_mod := 0
	for s, i in state.mod_styles {
		if s.mod_id == caller.mod_id {
			count_for_mod += 1
			if s.target_kind == c.target_kind && s.target_id == target_id {
				existing = i
			}
		}
	}
	if existing < 0 && count_for_mod >= MOD_STYLES_PER_MOD_MAX {
		return fail("style limit reached (max 128 per mod)"), false
	}

	ns := Mod_Style{
		mod_id      = strings.clone(caller.mod_id, a),
		target_kind = strings.clone(c.target_kind, a),
		target_id   = strings.clone(target_id, a),
		color       = strings.clone(color, a),
		icon        = strings.clone(icon, a),
		order       = order,
		has_order   = has_order,
		hidden      = c.hidden,
	}
	if existing >= 0 {
		mod_style_free(&state.mod_styles[existing], a)
		state.mod_styles[existing] = ns
	} else {
		append(&state.mod_styles, ns)
	}
	files_state_gen += 1
	return {
		ok   = true,
		data = fmt.tprintf(`{{"mod_id":"%s","target_kind":"%s"}}`, caller.mod_id, c.target_kind),
	}, true
}

mod_style_clear_apply :: proc(c: Mod_Style_Clear, caller: Caller) -> (Result, bool) {
	if caller.kind != .Mod || !mod_id_ok(caller.mod_id) {
		return fail("mod_style_clear is only allowed for .Mod callers"), false
	}
	if c.target_kind != "" && c.target_kind != "session" && c.target_kind != "file" {
		return fail("target_kind must be session or file"), false
	}
	target_id := mod_sanitize_single_line(c.target_id, MOD_STYLE_TARGET_MAX)
	a := runtime.heap_allocator()
	removed := 0
	i := 0
	for i < len(state.mod_styles) {
		s := &state.mod_styles[i]
		match := s.mod_id == caller.mod_id &&
			(c.target_kind == "" || s.target_kind == c.target_kind) &&
			(target_id == "" || s.target_id == target_id)
		if match {
			mod_style_free(s, a)
			ordered_remove(&state.mod_styles, i)
			removed += 1
		} else {
			i += 1
		}
	}
	if removed > 0 do files_state_gen += 1
	return {ok = true}, removed > 0
}

set_mod_allow_hide_rows_apply :: proc(c: Set_Mod_Allow_Hide_Rows) -> (Result, bool) {
	if state.settings.mod_allow_hide_rows == c.on do return {ok = true}, false
	state.settings.mod_allow_hide_rows = c.on
	files_state_gen += 1
	return {ok = true}, true
}
