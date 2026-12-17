package main

// The native UI tree walker (docs/programmable-ide/W01-ARCHITECTURE.md §3.3, §5; DR-02, DR-03):
// a uiir.Tree laid out as Clay elements, its layers, hit regions, focus order and native surfaces
// given to the Surface & Layer Registry, and the hand's input routed back to the tree's actions.
// The same semantics as the web renderer (web/src/uitree/Renderer.tsx, tokens.ts): one element
// per node keyed by Node_Id; everything a hand does stays here (a field's draft, caret and IME
// composition, scroll offsets, split ratios, hover, focus); only an activation leaves, as a
// UI_Tree_Event to the state's on_event.
//
// A frame: surface_registry_begin, clay.BeginLayout, ui_tree_build (inside the caller's Clay
// layout), clay.EndLayout, ui_tree_commit (the hit regions and focus order from the laid-out
// boxes, surface_registry_commit, a focus that went restored). The tree is borrowed: it must
// outlive the frame and the input routed until the next ui_tree_build.
//
// Protected natives (approval, origin_label, attention, recovery) are drawn by the host only,
// in the host's palette and words, never from a node's text, style or the tree's theme. One that a
// node of a provider that is not bundled could move or cover (one above it, one in a subtree
// before it in the flow of any node above it, one beside it in a stack) is not laid out in place
// at all: the host draws it in a strip of its own over the tree (the Popover layer's top: over
// another provider's dialogs and tooltips, under the host's sheets and prompts; its clicks its
// own), so no such node can hide, clip, scroll, size, pad, align, push or overlay it away. A native
// its own bundled host hid (or a bundled node above it hid) is drawn nowhere. Only a bundled
// provider's dialog is modal (a scrim that blocks what is below); another's floats in the Popover
// layer, capped and kept below the host's tab strip, quit notice and confirmation bar, and (like
// another's tooltip, on the Popover layer's floor) is not shown at all while a host prompt or a
// bundled modal is open; another's tooltip neither while a host popover or menu is.
//
// A node's .Clip clips its children's hit regions and focus as it clips their pixels. Clay element
// ids are the node's index in the tree and a part, under a salt per state: no two elements of a
// frame's trees share one (ui_tree_elem; a destroyed state's salt is reused). A frame's trees
// together emit at most UIT_MAX_CLAY_ELEMENTS elements (ui_tree_frame_begin); past that their
// nodes are left out, with a diagnostic, before Clay's own limit blanks the window.
//
// Nothing in the live app calls this yet (W05/W06 connect it).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:reflect"
import "core:strconv"
import "core:strings"
import "core:time"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"
import "uiir"
import "uilua"

UIT_ROW_H :: 30 // a control's least height (--uit-row)
UIT_SPLIT_HANDLE :: 4
UIT_SPLIT_MIN :: 48 // a split pane's least side, logical px (beyond its child's own min)
UIT_VLIST_ROW_H :: 28 // a virtual list's row when its first row has no fixed height
UIT_VLIST_OVERSCAN :: 6
UIT_GRID_MIN :: 160 // a grid cell's least width (minmax(160px, 1fr))
UIT_MAX_LINES :: 2000 // lines one text node shows at most (the last cut with an ellipsis)
UIT_SCROLL_STEP :: SCROLL_STEP
UIT_TIP_MAX_H :: 160 // a tooltip's greatest height (logical px)
UIT_TIP_MAX_LINES :: 6
UIT_MOD_DIALOG_TOP :: 112 // kept clear above a dialog that is not bundled: the tab strip and the confirmation bar
UIT_MOD_DIALOG_BOTTOM :: 16 // and below it (together 128: uitree.css's 100dvh - 128px)
UIT_MAX_CLAY_ELEMENTS :: 48_000 // a tree's Clay elements at most (Clay holds 65,536, the host's included)
UIT_NODE_ELEMS :: 10 // the Clay elements one node can emit (its own, and its parent's wrapper for it)
UIT_FIT_WINDOW :: 256 // bytes of a line's rest text_fit shapes at least (else 4 per px of width)

// ---- theme ----

UI_Tree_Palette :: struct {
	bg, rail, pop, line, fg, muted, accent, on_accent, running, hover, sel, warn, danger, ok, scrim: core.Rgba,
	field, overlay, strong, focus, disabled, tertiary, pressed, shadow: core.Rgba,
	motion: [3]time.Duration,
}

// ui: the tree's palette (its theme over Study 06); host: Study 06 alone, what protected natives use.
UI_Tree_Theme :: struct {
	ui, host: UI_Tree_Palette,
	light:    bool,
}

// uitree.css's --uit-* (Study 06), dark and light.
UIT_STUDY06_DARK :: UI_Tree_Palette {
	bg = {0x11, 0x14, 0x19, 0xff}, rail = {0x18, 0x1c, 0x22, 0xff}, pop = {0x1c, 0x21, 0x2a, 0xff},
	line = {0x2b, 0x30, 0x3a, 0xff}, fg = {0xe6, 0xeb, 0xf3, 0xff}, muted = {0xa0, 0xac, 0xbd, 0xff},
	accent = {0x98, 0xc3, 0xff, 0xff}, on_accent = {0x0b, 0x10, 0x20, 0xff}, running = {0x6f, 0xc8, 0xd8, 0xff},
	hover = {0xff, 0xff, 0xff, 0x0c}, sel = {0x24, 0x36, 0x4f, 0xff}, scrim = {0x02, 0x04, 0x0a, 0x9c},
	warn = {0xef, 0xbf, 0x7c, 0xff}, danger = {0xf2, 0x87, 0x7f, 0xff}, ok = {0x7b, 0xdc, 0xc0, 0xff},
	field = {0x13, 0x17, 0x1e, 0xff}, overlay = {0x1c, 0x21, 0x2a, 0xff},
	strong = {0x86, 0x94, 0xa9, 0xff}, focus = {0x98, 0xc3, 0xff, 0xff},
	disabled = {0x78, 0x82, 0x92, 0xff}, tertiary = {0x92, 0x9e, 0xb1, 0xff},
	pressed = {0xff, 0xff, 0xff, 0x20}, shadow = {0x00, 0x00, 0x00, 0x46},
	motion = {DUR_HOVER, DUR_SWITCH, 200 * time.Millisecond},
}
UIT_STUDY06_LIGHT :: UI_Tree_Palette {
	bg = {0xff, 0xff, 0xff, 0xff}, rail = {0xf6, 0xf7, 0xf9, 0xff}, pop = {0xff, 0xff, 0xff, 0xff},
	line = {0xe2, 0xe6, 0xee, 0xff}, fg = {0x11, 0x18, 0x27, 0xff}, muted = {0x4a, 0x53, 0x63, 0xff},
	accent = {0x25, 0x63, 0xeb, 0xff}, on_accent = {0xff, 0xff, 0xff, 0xff}, running = {0x0b, 0x6a, 0x80, 0xff},
	hover = {0x00, 0x00, 0x00, 0x0a}, sel = {0xd5, 0xe2, 0xf7, 0xff}, scrim = {0x00, 0x00, 0x00, 0x3c},
	warn = {0x8a, 0x56, 0x00, 0xff}, danger = {0xb8, 0x35, 0x2a, 0xff}, ok = {0x0d, 0x73, 0x56, 0xff},
	field = {0xff, 0xff, 0xff, 0xff}, overlay = {0xff, 0xff, 0xff, 0xff},
	strong = {0x78, 0x84, 0x95, 0xff}, focus = {0x25, 0x63, 0xeb, 0xff},
	disabled = {0x82, 0x90, 0xa1, 0xff}, tertiary = {0x65, 0x70, 0x80, 0xff},
	pressed = {0x00, 0x00, 0x00, 0x20}, shadow = {0x00, 0x00, 0x00, 0x1a},
	motion = {DUR_HOVER, DUR_SWITCH, 200 * time.Millisecond},
}

// The palette slot a theme token names (uitree.css's --ui-<name>, and the long names), or nil.
// "--" and "ui-" prefixes are dropped, and "." or "_" read as "-".
@(private = "file")
uit_slot :: proc(p: ^UI_Tree_Palette, name: string) -> ^core.Rgba {
	s := strings.trim_prefix(name, "--")
	if len(s) > 64 do return nil
	buf: [64]u8
	for i in 0 ..< len(s) do buf[i] = (s[i] == '.' || s[i] == '_') ? '-' : s[i]
	switch strings.trim_prefix(string(buf[:len(s)]), "ui-") {
	case "bg", "bg-app":                      return &p.bg
	case "rail", "bg-sidebar":                return &p.rail
	case "pop", "bg-surface", "bg-elevated":  return &p.pop
	case "line", "border":                    return &p.line
	case "fg", "text":                        return &p.fg
	case "muted", "text-secondary":           return &p.muted
	case "text-muted":                        return &p.tertiary
	case "text-disabled":                     return &p.disabled
	case "line-strong":                       return &p.strong
	case "focus":                             return &p.focus
	case "bg-field":                          return &p.field
	case "bg-overlay":                        return &p.overlay
	case "pressed":                           return &p.pressed
	case "shadow":                            return &p.shadow
	case "accent", "hi":                      return &p.accent
	case "text-on-accent":                    return &p.on_accent
	case "running":                           return &p.running
	case "hover", "bg-hover":                 return &p.hover
	case "sel", "bg-active":                  return &p.sel
	case "warn", "warning", "warm", "waiting":           return &p.warn
	case "danger", "error", "red":            return &p.danger
	case "ok", "success", "green", "done":            return &p.ok
	case "scrim":                             return &p.scrim
	}
	return nil
}

// A theme value as a colour: #rgb, #rgba, #rrggbb, #rrggbbaa, rgb(r, g, b) or rgba(r, g, b, a)
// (a 0..1 or a percentage). Anything else (a length, a function, junk): false.
ui_tree_parse_color :: proc(value: string) -> (c: core.Rgba, ok: bool) {
	v := strings.trim_space(value)
	if len(v) == 0 || len(v) > 160 do return {}, false
	hexv :: proc(b: u8) -> (u8, bool) {
		switch b {
		case '0' ..= '9': return b - '0', true
		case 'a' ..= 'f': return b - 'a' + 10, true
		case 'A' ..= 'F': return b - 'A' + 10, true
		}
		return 0, false
	}
	if v[0] == '#' {
		h := v[1:]
		out := [4]u8{0, 0, 0, 255}
		switch len(h) {
		case 3, 4:
			for i in 0 ..< len(h) {
				d := hexv(h[i]) or_return
				out[i] = d * 17
			}
		case 6, 8:
			for i in 0 ..< len(h) / 2 {
				hi := hexv(h[2 * i]) or_return
				lo := hexv(h[2 * i + 1]) or_return
				out[i] = hi << 4 | lo
			}
		case:
			return {}, false
		}
		return core.Rgba(out), true
	}
	open := strings.index_byte(v, '(')
	if open < 0 || v[len(v) - 1] != ')' do return {}, false
	fn := v[:open]
	if fn != "rgb" && fn != "rgba" do return {}, false
	args := v[open + 1:len(v) - 1]
	parts: [4]string
	n := 0
	for k := 0; k < len(args); {
		for k < len(args) && (args[k] == ',' || args[k] == ' ' || args[k] == '/') do k += 1
		start := k
		for k < len(args) && args[k] != ',' && args[k] != ' ' && args[k] != '/' do k += 1
		if k == start do continue
		if n == 4 do return {}, false
		parts[n] = args[start:k]
		n += 1
	}
	if n < 3 do return {}, false
	out := [4]u8{0, 0, 0, 255}
	for i in 0 ..< n {
		p := parts[i]
		pct := strings.has_suffix(p, "%")
		if pct do p = p[:len(p) - 1]
		f, fok := strconv.parse_f64(p)
		if !fok || f != f || f < 0 do return {}, false
		if i < 3 do out[i] = u8(clamp(pct ? f * 2.55 : f, 0, 255) + 0.5)
		else do out[i] = u8(clamp(pct ? f / 100 : f, 0, 1) * 255 + 0.5)
	}
	return core.Rgba(out), true
}

// A length token (a radius): "6", "6px" (0..64), else false.
@(private = "file")
uit_parse_len :: proc(value: string) -> (f32, bool) {
	v := strings.trim_suffix(strings.trim_space(value), "px")
	f, ok := strconv.parse_f32(v)
	if !ok || f != f || f < 0 do return 0, false
	return min(f, 64), true
}

// The tree's theme over Study 06 (light or dark): each token naming a palette slot with a value
// that is a colour sets it; a malformed or missing one leaves Study 06's.
ui_tree_theme_resolve :: proc(t: ^uiir.Tree, light := false) -> UI_Tree_Theme {
	base := light ? UIT_STUDY06_LIGHT : UIT_STUDY06_DARK
	th := UI_Tree_Theme{ui = base, host = base, light = light}
	if t == nil do return th
	// Short Study aliases and semantic tokens occupy the same slot when equivalent.
	#reverse for tok in t.theme.tokens {
		name := uiir.str_get(t, tok.name)
		if strings.has_prefix(name, "motion.") {
			for key, i in ([3]string{"motion.fast", "motion.base", "motion.sheet"}) {
				if name != key do continue
				if ms, ok := strconv.parse_int(uiir.str_get(t, tok.value)); ok && ms >= 0 && ms <= 1000 do th.ui.motion[i] = time.Duration(ms) * time.Millisecond
			}
			continue
		}
		slot := uit_slot(&th.ui, name)
		if slot == nil do continue
		if c, ok := ui_tree_parse_color(uiir.str_get(t, tok.value)); ok do slot^ = c
	}
	return th
}

// A style token's colour (false: unset, out of range or not a colour: the default shows); a
// tint (pct 1..99, "accent/12") keeps that percent of the colour's alpha, composited over what is
// beneath, as the browser's color-mix(in srgb, c pct%, transparent).
ui_tree_token_color :: proc(t: ^uiir.Tree, tok: uiir.Token, pct: u8 = 0) -> (core.Rgba, bool) {
	if tok == 0 || int(tok) > len(t.theme.tokens) do return {}, false
	c, ok := ui_tree_parse_color(uiir.str_get(t, t.theme.tokens[tok - 1].value))
	if ok && pct != 0 do c.a = u8((u32(c.a) * u32(min(pct, 100)) + 50) / 100)
	return c, ok
}

// ---- text ----

// Text and the measured result belong to the state, never to a retired tree.
UIT_Elision :: struct {
	text, shown: string,
	width, size: f32,
	face: Face_Id,
	weight: u16,
	middle: bool,
}

uit_elide :: proc(s: ^UI_Tree_State, id: uiir.Node_Id, text: string, room: f32, weight: u16, middle: bool) -> string {
	kind, _ := font_id_split(weight)
	size, face := font.sets[kind].px, font.sets[kind].faces[0]
	if prev, ok := s.elisions[id]; ok {
		if prev.width == room && prev.size == size && prev.face == face && prev.weight == weight && prev.middle == middle && prev.text == text do return prev.shown
		delete(prev.text, s.allocator)
		delete(prev.shown, s.allocator)
	}
	shown := text
	if text_w(text, weight) > room {
		shown = ""
		if text_w("…", weight) <= room {
			ends := make([]i32, len(text)+1, context.temp_allocator)
			count := 0
			when ODIN_OS == .Darwin {
				count = int(dh_grapheme_ends(raw_data(text), i32(len(text)), &ends[1]))
			} else {
				for _, i in text {ends[count] = i32(i); count += 1}
				ends[count] = i32(len(text))
			}
			lo, hi := 0, count
			for lo < hi {
				n := (lo+hi)/2
				tail := middle ? (n+1)/2 : 0
				trial := strings.concatenate({text[:ends[n-tail]], "…", text[ends[count-tail]:]}, context.temp_allocator)
				if text_w(trial, weight) <= room {shown = trial; lo = n+1}
				else do hi = n
			}
		}
	}
	s.elisions[id] = {strings.clone(text, s.allocator), strings.clone(shown, s.allocator), room, size, face, weight, middle}
	return s.elisions[id].shown
}

// s laid out for a text node max_w wide (temp allocator), lines joined with "\n" (draw with
// wrapMode .Newlines). wrap: each paragraph broken as wrap_clip breaks it (at spaces, a word too
// wide cut between characters, never inside a UTF-8 sequence: #577); clip: each line cut with an
// ellipsis; neither: s. At most max_lines lines, the last cut with an ellipsis when more is left.
ui_tree_text_lines :: proc(s: string, max_w: f32, weight: u16 = WEIGHT_REGULAR, wrap := false, clip_lines := false, max_lines := UIT_MAX_LINES) -> string {
	if !wrap && !clip_lines do return s
	if max_w <= 0 || s == "" do return ""
	b := strings.builder_make(context.temp_allocator)
	rest := s
	n := 0
	for para in strings.split_lines_iterator(&rest) {
		if n >= max_lines do break
		if n > 0 do strings.write_byte(&b, '\n')
		p := strings.trim_right(para, "\r")
		if wrap {
			text, k := uit_wrap(p, max_w, max_lines - n, weight)
			strings.write_string(&b, text)
			n += max(k, 1)
		} else {
			strings.write_string(&b, uit_clip(p, max_w, weight))
			n += 1
		}
	}
	return strings.to_string(b)
}

// The part of s text_fit needs to shape for a line max_w wide: UIT_FIT_WINDOW bytes or 4 per px,
// whichever is more, cut on a rune boundary. A line is never longer than its window, so a
// paragraph costs shaping in proportion to its length, not its length squared.
@(private = "file")
uit_fit_window :: proc(s: string, max_w: f32) -> string {
	n := max(UIT_FIT_WINDOW, int(clamp(max_w, 0, 1e6)) * 4)
	if n >= len(s) do return s
	for n > 0 && s[n] & 0xc0 == 0x80 do n -= 1
	return s[:n]
}

uit_fit_bytes: int // bytes given to text_fit and clip by ui_tree_text_lines (a resource counter for tests)

// wrap_clip's breaking (ui.odin), each line's fit found in its window only.
@(private = "file")
uit_wrap :: proc(s: string, max_w: f32, max_lines: int, weight: u16) -> (text: string, n: int) {
	kind, bold := font_id_split(weight)
	rest := strings.trim_space(s)
	if rest == "" || max_w <= 0 || max_lines <= 0 do return "", 0
	b := strings.builder_make(context.temp_allocator)
	for rest != "" {
		if n > 0 do strings.write_byte(&b, '\n')
		n += 1
		win := uit_fit_window(rest, max_w)
		uit_fit_bytes += len(win)
		fit := text_fit(win, max_w, kind, bold, font_id_italic(weight), font_id_semibold(weight), font_id_medium(weight))
		if n == max_lines || fit == len(rest) {
			strings.write_string(&b, uit_clip(rest, max_w, weight))
			break
		}
		cut := strings.last_index_byte(rest[:fit + 1], ' ') // a space right after the fit breaks there too
		if cut <= 0 {
			cut = fit
			if cut == 0 do _, cut = utf8.decode_rune_in_string(rest) // not even one character fits: one per line
		}
		strings.write_string(&b, strings.trim_right_space(rest[:cut]))
		rest = strings.trim_left_space(rest[cut:])
	}
	return strings.to_string(b), n
}

// clip (ui.odin) of s's window: more left after it shows as an ellipsis.
@(private = "file")
uit_clip :: proc(s: string, max_w: f32, weight: u16) -> string {
	win := uit_fit_window(s, max_w)
	uit_fit_bytes += len(win)
	if len(win) == len(s) do return clip(s, max_w, weight)
	return clip(strings.concatenate({win, "…"}, context.temp_allocator), max_w, weight)
}

// ---- state ----

UI_Tree_Field :: struct {
	field: Text_Field,
	dirty: bool, // typed since the node's text was last taken (a draft)
	live:  bool, // typed since the last frame: its Change goes with the next one (uit_field_edited)
	sent:  bool, // the draft as it is went as a Change (leaving the field does not send it again)
	reveal: bool, // follow the caret after editing, not while the user scrolls back to read
	// Enter came before that Change went: the Change now, the Submit with the next frame's tree
	// (built after the Change: an action that names the typed value names it then)
	submit: bool,
}

UI_Tree_Role :: enum u8 {Node, Split_Handle, Scroll, Recover, Close}

// A node laid out this frame (rebuilt by each ui_tree_build).
UI_Tree_Item :: struct {
	index:  u32,
	elem:   clay.ElementId,
	text:   clay.ElementId, // a field's text: where a click puts the caret
	clip:   i32, // index into UI_Tree_State.clips (-1: the window)
	culled: bool, // laid out as a shell against the last viewport
	owner:  uiir.Node_Id, // its layer's owner (0: the chrome)
	group:  uiir.Node_Id, // its nearest focus group (0: none)
	nav:    u8,
	dialog: uiir.Node_Id, // the dialog it is in
	modal:  uiir.Node_Id, // the blocking dialog it is in
	role:   UI_Tree_Role,
	event:  uiir.Action_Ref,
	hit:    bool,
	focus:  bool,
}

UI_Tree_Clip :: struct {
	elem:   clay.ElementId,
	parent: i32,
	window_size: [2]f32, // prior size used to cull a windowed scroll
}

UI_Tree_Pointer :: enum u8 {Move, Down, Up, Wheel}

// Who handles an activation: Command, a bundled provider's .Core action, run as the user's
// command with its provenance; Event, every other (a ui.event the core runs as that provider:
// mod policy, the Safety Dial; never elevated); Host, the host's own (a recovery's reload).
UI_Tree_Route :: enum u8 {Command, Event, Host}
UI_Tree_Action_Kind :: enum u8 {Core = 0, Native = 1, Intent = 2, Mod = 3}

// An activation. Strings are borrowed (the tree's, a field's draft): valid during on_event only.
// preset_args_json is the action's own args, verbatim; value is what the hand gave (a field's
// text, a toggle's "true"/"false", a context's "x,y"): never merged into the preset.
UI_Tree_Event :: struct {
	gen:              u64,
	node_id:          uiir.Node_Id,
	event:            uiir.Event_Kind,
	action:           uiir.Action_Ref,
	action_id:        string,
	action_kind:      UI_Tree_Action_Kind,
	preset_args_json: string,
	value:            string,
	provider:         string,
	provider_trust:   uiir.Trust,
	component:        u16,
	route:            UI_Tree_Route,
}

// A document belongs to Atlas (resolve it again after every command). A
// field owns only a window-local buffer, never a path or a document id.
Embedded_Editor :: struct {
	draft: ^Editor,
	doc:   u64,
	clip:  [4]f32,
	seen:  bool,
}

UI_Tree_State :: struct {
	allocator:   runtime.Allocator,
	// client-local, by Node_Id (pruned when the node leaves the tree)
	fields:      map[uiir.Node_Id]UI_Tree_Field,
	embedded:    map[uiir.Node_Id]Embedded_Editor,
	editor_gen:  u64, // Lua generation that owns these field bindings
	scroll:      map[uiir.Node_Id][2]f32,
	laid_out_y:  map[uiir.Node_Id]f32, // scroll positions of the last committed row boxes
	last_bounds: [4]f32,
	last_scale:  f32,
	culled:      int, // row shells laid out without their offscreen content
	reflow:      bool, // wrapping or culling needs one more frame
	splits:      map[u64]f32, // ratio by split key (layout.split_ratio_key, else the node id)
	split_base:  map[u64]f32, // the children's grow share when the hand set that ratio (uit_split_ratio)
	split_sent:  map[u64]u64, // the view revision a hand's ratio was committed at (uit_split_commit)
	collapsed:   map[uiir.Node_Id]bool, // tree items folded
	fades:       map[uiir.Node_Id]Fade, // hover transitions
	animating, reduce_motion: bool,
	hover:       uiir.Node_Id,
	tip_since:   time.Tick, // pointer entered a new control; keyboard focus needs no delay
	active:      uiir.Node_Id, // pressed, until released
	last_click:  uiir.Node_Id, // double-click must land on the same control
	paste_taken: bool, // the tree handled ⌘V; consume Sokol's following paste
	row_args:    string, // owned source preset; never borrow across tree swaps
	row_gen:     u64,
	row_start:   [2]f32,
	row_point:   [2]f32,
	row_drag:    bool, // passed the click threshold
	row_typed:   bool, // on_drag at press; legacy rows use on_drop
	row_tree:    bool, // a tree row may follow an unchanged preset into a new generation
	row_block_x, row_block_y: bool, // the current pane target's projected split refusals
	row_target:  u32, // accepted target in row_gen, 0 outside
	row_rect:    [4]f32,
	focused:     uiir.Node_Id,
	focus_view:  u64, // focus went to this view's surface (focus_restore's last fallback)
	pane:        u64, // the focused pane (focus_restore)
	focus_chain: [dynamic]uiir.Node_Id, // the focused node's ancestors and itself, in the tree it was last seen in
	drag:        uiir.Node_Id, // the split whose handle is dragged
	drag_grab:   f32, // where on its handle the press was (from the handle's leading edge, framebuffer px)
	drag_moved:  bool, // the drag moved its handle (a release then commits the ratio; a click alone does not)
	bar_hover:   uiir.Node_Id, // the scroll area whose bar the pointer is over
	bar_drag:    uiir.Node_Id, // the scroll area whose thumb is dragged
	bar_axis:    int, // the dragged bar's axis (0: vertical, 1: horizontal)
	bar_grab:    f32, // where on the thumb the press was (from its start, framebuffer px)
	pointer:     [2]f32, // where the pointer last was (framebuffer px), once pointer_in
	pointer_in:  bool,
	reveal_new:  bool, // reveal_hot changed since the last commit: what the pointer is over may be a node just shown
	reveal_hot:  [dynamic]uiir.Node_Id, // reveal scopes the pointer is over (uit_reveal_hover)
	marked:      [dynamic]u8, // IME composition in the focused field
	ime_caret:   int,
	theme:       UI_Tree_Theme,
	theme_gen:   u64,
	theme_hash:  u64,
	theme_tree:  ^uiir.Tree,
	theme_ok:    bool,
	// this frame's
	tree:        ^uiir.Tree,
	key_tree:    ^uiir.Tree, // newer local intent bindings, only during keyboard input
	items:       map[uiir.Node_Id]UI_Tree_Item,
	order:       [dynamic]uiir.Node_Id, // items with a hit region or focus, in pre-order
	reveal_scopes: [dynamic]uiir.Node_Id, // the parents of nodes with reveal = "hover" (uit_revealed)
	clips:       [dynamic]UI_Tree_Clip,
	wrap_widths: [dynamic]UIT_Wrap_Width,
	elisions:    map[uiir.Node_Id]UIT_Elision,
	top_modal:   uiir.Node_Id,
	inline_modal: uiir.Node_Id, // a modal drawn in place of a region (no scrim): an outside press asks it to close
	popup:       uiir.Node_Id, // front floating dialog or dismissible menu
	outside:     uiir.Node_Id, // layer that took the outside press; never release into a newly exposed control
	anchor_node, popup_trigger, menu_focus, menu_return: uiir.Node_Id,
	keyboard_focus: bool, // only explicit keyboard navigation shows a ring and an immediate tip
	sheet_focus, sheet_return: uiir.Node_Id,
	sheet_started: map[uiir.Node_Id]time.Tick,
	anchor:      [4]f32, // the triggering control's box before the intent changes the tree
	host_modal:  bool, // set by the host: one of its modals or prompts is open (mod_prompt_open is read too)
	dropped:     int, // nodes left out of this frame's layout past UIT_MAX_CLAY_ELEMENTS
	salt:        u32, // this state's Clay ids (ui_tree_elem)
	on_event:    proc(ev: UI_Tree_Event, user: rawptr),
	user:        rawptr,
}

@(private = "file")
uit_salt_next: u32 // salts never given yet start here
@(private = "file")
uit_salt_free: [1 << UIT_SALT_BITS]u16 // salts of destroyed states, taken first
@(private = "file")
uit_salt_nfree: int

uit_frame_budget: int // Clay elements this frame's trees may still emit (all ui_tree_builds of a frame together)
@(private = "file")
uit_frame_begun: bool // ui_tree_frame_begin was called and no tree built since
@(private = "file")
uit_frame_of: u64 // the registry frame uit_frame_budget counts

// A new frame's Clay budget for its trees (Clay's limit is the frame's, the host's included).
// Optional: the first ui_tree_build of a registry frame not begun begins it.
ui_tree_frame_begin :: proc() {
	uit_frame_budget = min(UIT_MAX_CLAY_ELEMENTS, int(clay.GetMaxElementCount()) * 3 / 4)
	uit_frame_begun = true
}

ui_tree_state_init :: proc(s: ^UI_Tree_State, allocator := context.allocator) {
	s^ = {allocator = allocator}
	if uit_salt_nfree > 0 {
		uit_salt_nfree -= 1
		s.salt = u32(uit_salt_free[uit_salt_nfree])
	} else {
		// past 8192 live states (none freed) a salt is shared: their trees' ids may collide
		s.salt = uit_salt_next & (1 << UIT_SALT_BITS - 1)
		uit_salt_next += 1
	}
	s.fields = make(map[uiir.Node_Id]UI_Tree_Field, allocator)
	s.embedded = make(map[uiir.Node_Id]Embedded_Editor, allocator)
	s.scroll = make(map[uiir.Node_Id][2]f32, allocator)
	s.laid_out_y = make(map[uiir.Node_Id]f32, allocator)
	s.splits = make(map[u64]f32, allocator)
	s.split_base = make(map[u64]f32, allocator)
	s.split_sent = make(map[u64]u64, allocator)
	s.collapsed = make(map[uiir.Node_Id]bool, allocator)
	s.fades = make(map[uiir.Node_Id]Fade, allocator)
	s.focus_chain = make([dynamic]uiir.Node_Id, allocator)
	s.marked = make([dynamic]u8, allocator)
	s.items = make(map[uiir.Node_Id]UI_Tree_Item, allocator)
	s.order = make([dynamic]uiir.Node_Id, allocator)
	s.reveal_scopes = make([dynamic]uiir.Node_Id, allocator)
	s.reveal_hot = make([dynamic]uiir.Node_Id, allocator)
	s.clips = make([dynamic]UI_Tree_Clip, allocator)
	s.sheet_started = make(map[uiir.Node_Id]time.Tick, allocator)
	s.elisions = make(map[uiir.Node_Id]UIT_Elision, allocator)
	s.wrap_widths = make([dynamic]UIT_Wrap_Width, allocator)
}

ui_tree_state_destroy :: proc(s: ^UI_Tree_State) {
	uit_editors_clear(s)
	delete(s.embedded)
	for _, &f in s.fields do delete(f.field.buf)
	delete(s.fields)
	delete(s.scroll)
	delete(s.laid_out_y)
	delete(s.splits)
	delete(s.split_base)
	delete(s.split_sent)
	delete(s.collapsed)
	delete(s.fades)
	delete(s.row_args, s.allocator)
	delete(s.focus_chain)
	delete(s.marked)
	delete(s.items)
	delete(s.order)
	delete(s.reveal_scopes)
	delete(s.reveal_hot)
	delete(s.clips)
	delete(s.wrap_widths)
	for _, e in s.elisions {delete(e.text, s.allocator); delete(e.shown, s.allocator)}
	delete(s.elisions)
	delete(s.sheet_started)
	// its salt is free again (once: a state destroyed twice, or never made, has no allocator)
	if s.allocator.procedure != nil && uit_salt_next <= 1 << UIT_SALT_BITS && uit_salt_nfree < len(uit_salt_free) {
		uit_salt_free[uit_salt_nfree] = u16(s.salt)
		uit_salt_nfree += 1
	}
	s^ = {}
}

// "" when the state agrees with itself (AGENTS.md rule 1): every draft's caret and anchor in its
// buffer on a rune boundary, every kept entry's node in the tree last built, ratios in [0.1, 0.9].
ui_tree_state_check :: proc(s: ^UI_Tree_State) -> string {
	for id, &f in s.fields {
		b := string(f.field.buf[:])
		for off in ([2]int{f.field.cursor, f.field.anchor}) {
			if off < 0 || off > len(b) || (off < len(b) && b[off] & 0xc0 == 0x80) do return fmt.tprintf("field %x: caret %d off a rune boundary", u64(id), off)
		}
		if !utf8.valid_string(b) do return fmt.tprintf("field %x: draft not UTF-8", u64(id))
	}
	for _, r in s.splits do if r < 0.1 || r > 0.9 do return fmt.tprintf("split ratio %v out of [0.1, 0.9]", r)
	if s.tree == nil do return ""
	// A modal layer with no scrim (a page drawn in place of a region) looks like the live window
	// around it, yet blocks it: an outside press must reach an enabled on_toggle (ui_tree_pointer),
	// or the window reads as frozen.
	for e in surface_registry.layers do if e.modal && e.blocks_below && !e.scrim {
		it, ok := s.items[e.owner]
		if !ok do continue // the host's (a sheet of its own)
		n := &s.tree.nodes[it.index]
		if e.owner != s.inline_modal || n.events[.Toggle] == 0 || .Disabled in n.flags do return "a modal with no scrim that an outside press cannot close"
	}
	if s.inline_modal != 0 && s.inline_modal != s.top_modal do return "an in-place modal that is not the front one"
	if s.row_drag && (s.row_args == "" || s.active == 0 || s.row_typed && s.row_gen != s.tree.generation) do return "drag without a current source"
	if s.row_target != 0 && (!s.row_drag || int(s.row_target) >= len(s.tree.nodes)) do return "stale drag target"
	live := make(map[uiir.Node_Id]bool, len(s.tree.nodes), context.temp_allocator)
	for n, i in s.tree.nodes do if i > 0 do live[n.id] = true
	for id, m in s.embedded {
		if id not_in live do return "editor without a live owner"
		if e := m.draft; e != nil && (e.path != "" || e.tab_id != 0 || e.doc != 0 || e.modal_node != u64(id)) do return "a draft must be local to its field"
	}
	for id in s.fields do if id not_in live do return fmt.tprintf("field %x kept for a node not in the tree", u64(id))
	for id in s.scroll do if id not_in live do return fmt.tprintf("scroll %x kept for a node not in the tree", u64(id))
	for id in s.laid_out_y do if id not_in live do return fmt.tprintf("layout kept for a node not in the tree: %x", u64(id))
	for id in s.collapsed do if id not_in live do return fmt.tprintf("fold %x kept for a node not in the tree", u64(id))
	for id in s.fades do if id not_in live do return fmt.tprintf("fade %x kept for a node not in the tree", u64(id))
	if s.bar_drag != 0 && s.bar_drag not_in live do return "a scroll bar dragged for a node not in the tree"
	for id in s.reveal_hot do if id not_in live do return "a reveal scope hovered for a node not in the tree"
	if s.bar_axis < 0 || s.bar_axis > 1 do return "a scroll bar axis that is neither 0 nor 1"
	return ""
}

// Drops what is kept for nodes no longer in t.
@(private = "file")
uit_prune :: proc(s: ^UI_Tree_State, t: ^uiir.Tree) {
	live := make(map[uiir.Node_Id]bool, len(t.nodes), context.temp_allocator)
	keys := make(map[u64]bool, 8, context.temp_allocator)
	for &n, i in t.nodes do if i > 0 {
		live[n.id] = true
		if n.kind == .Split do keys[uit_split_key(n)] = true
		if n.kind == .Dialog && uit_dismissible(&n) do live[ui_tree_close_id(n.id)] = true
	}
	dead := make([dynamic]uiir.Node_Id, context.temp_allocator)
	for id in s.fields do if id not_in live do append(&dead, id)
	for id in dead {
		delete(s.fields[id].field.buf)
		delete_key(&s.fields, id)
	}
	prune_map :: proc(m: ^map[uiir.Node_Id]$V, live: map[uiir.Node_Id]bool) {
		dead := make([dynamic]uiir.Node_Id, context.temp_allocator)
		for id in m do if id not_in live do append(&dead, id)
		for id in dead do delete_key(m, id)
	}
	prune_map(&s.scroll, live)
	prune_map(&s.laid_out_y, live)
	prune_map(&s.collapsed, live)
	prune_map(&s.fades, live)
	for id, e in s.elisions do if id not_in live {delete(e.text, s.allocator); delete(e.shown, s.allocator)}
	prune_map(&s.elisions, live)
	prune_map(&s.sheet_started, live)
	dead_keys := make([dynamic]u64, context.temp_allocator)
	for k in s.splits do if k not_in keys do append(&dead_keys, k)
	for k in dead_keys do delete_key(&s.splits, k)
	clear(&dead_keys)
	for k in s.split_base do if k not_in keys do append(&dead_keys, k)
	for k in dead_keys do delete_key(&s.split_base, k)
	clear(&dead_keys)
	for k in s.split_sent do if k not_in keys do append(&dead_keys, k)
	for k in dead_keys do delete_key(&s.split_sent, k)
	if s.hover not_in live do s.hover = 0
	if s.bar_hover not_in live do s.bar_hover = 0
	if s.bar_drag not_in live do s.bar_drag = 0
	for k := len(s.reveal_hot) - 1; k >= 0; k -= 1 do if s.reveal_hot[k] not_in live do ordered_remove(&s.reveal_hot, k)
	if s.row_args != "" && s.row_typed && s.row_gen != t.generation {
		// Never carry a target index into a different tree. A tab drag is
		// generation-bound; only the identical bundled row can be rebound.
		i := uit_index(t, s.active)
		n := &t.nodes[i]
		ref := n.events[.Drag]
		if s.row_tree && i != 0 && n.kind == .Tree_Item && uit_trusted(t, n) && ref != 0 &&
		   t.actions[ref].kind == u8(UI_Tree_Action_Kind.Intent) && uiir.str_get(t, t.actions[ref].args_json) == s.row_args &&
		   n.flags & {.Disabled, .Hidden, .Mirror} == {} {
			s.row_gen, s.row_target, s.hover = t.generation, 0, 0
		} else if s.row_drag || s.row_tree do ui_tree_cancel_row(s)
	}
	if s.active not_in live {
		s.active = 0
		ui_tree_cancel_row(s)
	}
	if s.drag not_in live do s.drag = 0
}

@(private = "file")
uit_split_key :: proc(n: uiir.Node) -> u64 {
	return n.layout.split_ratio_key != 0 ? 1 << 63 | u64(n.layout.split_ratio_key) : u64(n.id)
}

// ---- the walk ----

@(private = "file")
INTERACTIVE_KINDS :: bit_set[uiir.Node_Kind]{.Button, .Toggle, .Field, .Menu_Item, .Tree_Item, .Tab}

@(private = "file")
UIT_Tip :: struct {
	anchor, elem: clay.ElementId,
	id: uiir.Node_Id,
	text: string,
	trusted: bool,
}

@(private = "file")
Walker :: struct {
	hover_tip, focus_tip: UIT_Tip,
	s:       ^UI_Tree_State,
	t:       ^uiir.Tree,
	reg:     ^Surface_Registry,
	pal:     ^UI_Tree_Palette,
	host:    ^UI_Tree_Palette,
	hoisted: map[u32]bool, // the natives drawn in the host's strip (uit_hoisted), not in place
	popups:  bool, // a provider that is not bundled may show a dialog or tooltip (no host modal open)
	elems:   int, // Clay elements this tree may have emitted so far (UIT_NODE_ELEMS a node)
	budget:  int,
	stable:  bool, // prior boxes belong to this tree at this scale and size
	bounds:  [4]f32,
	veil:    ^uiir.Node, // the node uit_decl gives UIT_VEIL (a reveal node at rest), while its kind lays it out
	focus_at, trigger_at: u32, // the focused node's and the open popup's trigger's index (0: none)
	win:     [4]f32,
}

@(private = "file")
Ctx :: struct {
	popup_w: f32, // upper bound on content width in this popup, before Clay shares a row
	window: [2]f32, // list viewport in last frame’s coordinates, with overscan
	dir:    Maybe(uiir.Dir), // the parent's child direction (nil: none)
	clip:   i32,
	owner:  uiir.Node_Id,
	layer:  Layer,
	group:  uiir.Node_Id, // the focus group its children are in
	nav:    u8,
	igroup: uiir.Node_Id, // the focus group the node itself is in (its parent's)
	inav:   u8,
	dialog: uiir.Node_Id,
	modal:  uiir.Node_Id,
	fg:     core.Rgba,
	cell:   bool, // a table row's children are cells
	row:    bool, // a table's children are rows
	veiled: bool, // in a reveal node at rest: laid out, not drawn, no hit regions (uit_revealed)
}

// An element a node lays out (Node: its own; the rest: around or in it).
UIT_Part :: enum u32 {Node, Cell, Row, Stack, Label, Kids, Split, Pane, Rest, Text, Caret, Scrim, Native, Reload, Root, Guard}

UIT_SALT_BITS :: 32 - 15 - 4 // what is left of a Clay id's seed after the node's index and the part
#assert(uiir.MAX_NODES < 1 << 15)
#assert(len(UIT_Part) <= 1 << 4)

// The Clay id of node i's part. clay.ID(label, seed) is a bijection of the seed for one label
// (each step of Clay__HashString is invertible on u32), and the seed (salt, index, part) is one
// per element: no two elements of a tree collide, nor two live states' trees until 8192 states.
uit_elem :: proc(s: ^UI_Tree_State, i: u32, part := UIT_Part.Node) -> clay.ElementId {
	return clay.ID("uit", s.salt << 19 | (i & 0x7fff) << 4 | u32(part))
}

// The Clay id of a node's part in the tree last built (a recovery's reload: its .Reload part).
ui_tree_elem :: proc(s: ^UI_Tree_State, id: uiir.Node_Id, part := UIT_Part.Node) -> clay.ElementId {
	if it, ok := s.items[id]; ok do return uit_elem(s, it.index, part)
	return uit_elem(s, s.tree != nil ? uit_index(s.tree, id) : 0, part)
}

uit_trusted :: proc(t: ^uiir.Tree, n: ^uiir.Node) -> bool {
	return int(n.provider) < len(t.providers) && t.providers[n.provider].trust == .Bundled
}

// A native its own bundled host hid: drawn nowhere.
@(private = "file")
uit_host_hidden :: proc(t: ^uiir.Tree, n: ^uiir.Node) -> bool {return .Hidden in n.flags && uit_trusted(t, n)}

// The protected natives the host draws in its own strip, in tree order: each that a node of a
// provider that is not bundled could move or cover (one above it; one in a subtree before it, or
// on either side of it in a stack, under any node above it), neither hidden itself nor under a
// bundled node that is hidden (the host's own choices).
@(private = "file")
uit_hoisted :: proc(t: ^uiir.Tree) -> (list: [dynamic]u32, set: map[u32]bool) {
	list = make([dynamic]u32, context.temp_allocator)
	set = make(map[u32]bool, 8, context.temp_allocator)
	// the nodes with one not bundled in their subtree (themselves included)
	alien_sub: map[u32]bool
	for &n, i in t.nodes {
		if i == 0 || n.kind != .Native || uit_host_hidden(t, &n) do continue
		if alien_sub == nil {
			alien_sub = make(map[u32]bool, 64, context.temp_allocator)
			for &m, k in t.nodes {
				if k == 0 || uit_trusted(t, &m) do continue
				for q, d := u32(k), 0; q != 0 && int(q) < len(t.nodes) && d <= uiir.MAX_DEPTH && !alien_sub[q]; d += 1 {
					alien_sub[q] = true
					q = t.nodes[q].parent
				}
			}
		}
		alien, hidden := false, false
		c := u32(i)
		p := n.parent
		for d := 0; p != 0 && int(p) < len(t.nodes) && d <= uiir.MAX_DEPTH; d += 1 {
			pn := &t.nodes[p]
			if !uit_trusted(t, pn) do alien = true
			else if .Hidden in pn.flags do hidden = true
			// its siblings before it in the flow; in a stack, every one
			for sib := pn.first_child; sib != 0 && !alien; sib = t.nodes[sib].next_sibling {
				if sib == c {
					if pn.kind != .Stack do break
					continue
				}
				if alien_sub[sib] do alien = true
			}
			c = p
			p = pn.parent
		}
		if alien && !hidden {
			append(&list, u32(i))
			set[u32(i)] = true
		}
	}
	return
}

// A bundled modal dialog is shown (none of it or above it hidden).
@(private = "file")
uit_bundled_modal :: proc(t: ^uiir.Tree) -> bool {
	outer: for &n, i in t.nodes {
		if i == 0 || n.kind != .Dialog || .Modal not_in n.flags || .Hidden in n.flags || !uit_trusted(t, &n) do continue
		p := n.parent
		for d := 0; p != 0 && int(p) < len(t.nodes) && d <= uiir.MAX_DEPTH; d += 1 {
			if .Hidden in t.nodes[p].flags do continue outer
			p = t.nodes[p].parent
		}
		return true
	}
	return false
}

// Room for one more node's elements (false: it is left out, counted in dropped).
@(private = "file")
uit_room_for :: proc(w: ^Walker, n := UIT_NODE_ELEMS) -> bool {
	if w.elems + n > w.budget {
		w.s.dropped += 1
		return false
	}
	w.elems += n
	return true
}

// Builds t into the open Clay layout within bounds (x, y, w, h) and into the registry (it must be
// &surface_registry, begun this frame): layers for dialogs and tooltips, native surfaces placed.
// Hit regions and focus order follow in ui_tree_commit, once the layout is done. false (and why)
// when nothing was built: no tree, a tree uiir_check refuses, or a registry not begun.
ui_tree_build :: proc(state: ^UI_Tree_State, t: ^uiir.Tree, reg: ^Surface_Registry, bounds: [4]f32) -> (ok: bool, err: string) {
	if state == nil || t == nil do return false, "no state or tree"
	if reg != &surface_registry do return false, "not the window's registry"
	if reg.elements.allocator.procedure == nil do return false, "the registry is not begun"
	if msg := uiir.uiir_check(t); msg != "" do return false, msg
	stable := state.theme_tree == t && state.theme_gen == t.generation && state.last_bounds == bounds && state.last_scale == px(1)
	state.last_bounds, state.last_scale = bounds, px(1)
	state.tree = t
	state.reduce_motion = platform_reduce_motion() || reduce_motion_on()
	uit_prune(state, t)
	light := core.theme_is_light()
	if !state.theme_ok || state.theme_tree != t || state.theme_gen != t.generation || state.theme_hash != t.theme.hash || state.theme.light != light {
		state.theme = ui_tree_theme_resolve(t, light)
		state.theme_tree, state.theme_gen, state.theme_hash, state.theme_ok = t, t.generation, t.theme.hash, true
	}
	// a field the core's text caught up with is no draft; one not typed in shows the core's text
	// (both as the field keeps it: tf_insert drops control characters, a single line's tabs...)
	for id, &f in state.fields {
		idx := uit_index(t, id)
		if idx == 0 || t.nodes[idx].kind != .Field || .Hidden in t.nodes[idx].flags {
			f.submit = false
			continue
		}
		text := uit_field_text(uiir.str_get(t, t.nodes[idx].text), f.field.multiline)
		if f.dirty && tf_text(&f.field) == text do f.dirty = false
		else if !f.dirty && tf_text(&f.field) != text {
			cur := f.field.cursor
			clear(&f.field.buf)
			f.field.cursor, f.field.anchor = 0, 0
			tf_insert(&f.field, text)
			f.field.cursor = uit_snap(tf_text(&f.field), min(cur, len(f.field.buf)))
			f.field.anchor = f.field.cursor
		}
		// typed since the last frame and still not the tree's text: its Change, once per frame
		// (against this tree's generation: the keys of one frame never make the next stale)
		if f.live {
			f.live = false
			if f.dirty && t.nodes[idx].events[.Change] != 0 do f.sent = uit_dispatch(state, idx, .Change, tf_text(&f.field))
		}
		if f.submit {
			f.submit = false
			if .Disabled not_in t.nodes[idx].flags && t.nodes[idx].events[.Submit] != 0 do uit_dispatch(state, idx, .Submit, tf_text(&f.field))
		}
	}
	ui_tree_layout(state, stable)
	return true, ""
}

// Repeat only the layout on a retry. Validation, pruning and field events
// above run once per frame, and only the final pass is committed.
ui_tree_layout :: proc(state: ^UI_Tree_State, stable: bool) {
	t, reg, bounds := state.tree, &surface_registry, state.last_bounds
	for _, &m in state.embedded do m.seen = false
	clear(&state.items)
	clear(&state.order)
	clear(&state.clips)
	clear(&state.wrap_widths)
	clear(&state.reveal_scopes)
	state.animating = false
	old_popup := state.popup
	state.top_modal, state.popup, state.inline_modal = 0, 0, 0
	state.dropped, state.culled, state.reflow = 0, 0, false
	win := reg.win
	if win.z <= 0 || win.w <= 0 do win = bounds
	hoist, hoisted := uit_hoisted(t)
	// what the frame's trees built before this one left (a registry frame not begun: begun here)
	if !uit_frame_begun && uit_frame_of != reg.frame do ui_tree_frame_begin()
	uit_frame_begun, uit_frame_of = false, reg.frame
	budget := max(0, uit_frame_budget)
	w := Walker{s = state, t = t, reg = reg, stable = stable, pal = &state.theme.ui, host = &state.theme.host, hoisted = hoisted, bounds = bounds, win = win}
	defer uit_frame_budget = max(0, budget - w.elems)
	w.popups = !state.host_modal && !mod_prompt_open() && !uit_bundled_modal(t)
	if state.focused != 0 do w.focus_at = uit_index(t, state.focused)
	if old_popup != 0 && state.popup_trigger != 0 do w.trigger_at = uit_index(t, state.popup_trigger)
	// the host's strip is laid out last: its natives' room is kept from the start
	w.budget = max(0, budget - (len(hoist) + 1) * UIT_NODE_ELEMS)
	if t.root == 0 do return
	root := ctx_root(&w)
	root_elem := uit_elem(state, t.root, .Root)
	if uit_room_for(&w, 1) do if clay.UI(root_elem)({
		layout = {sizing = {clay.SizingFixed(bounds.z), clay.SizingFixed(bounds.w)}, layoutDirection = .TopToBottom},
		backgroundColor = cc(w.pal.bg),
		floating = {attachTo = .Root, offset = {bounds.x, bounds.y}, zIndex = 0},
		clip = {horizontal = true, vertical = true},
	}) {
		root.clip = uit_clip_push(state, root_elem, -1)
		uit_node(&w, t.root, root)
	}
	// The trigger can precede its popup. Pick one tip only after both have been walked.
	if state.popup != old_popup {
		state.popup_trigger = state.popup != 0 ? state.anchor_node : 0
		// a reveal node shown for the old popup's trigger (or now for the new one's): once more
		if len(state.reveal_scopes) > 0 do app.redraw = true
	}
	if w.hover_tip.id != 0 && state.hover != state.popup_trigger do uit_show_tip(&w, w.hover_tip)
	else if w.focus_tip.id != 0 && state.focused != state.popup_trigger do uit_show_tip(&w, w.focus_tip)
	w.budget = budget
	if len(hoist) > 0 do uit_strip(&w, hoist[:])
	if state.row_drag && w.popups && state.popup == 0 && uit_room_for(&w, 3) do uit_drag_feedback(&w)
	if state.dropped > 0 do append(&reg.diags, fmt.aprintf("ui tree: %d node(s) past %d Clay elements left out", state.dropped, budget, allocator = reg.diags.allocator))
	// where the focused node is now (its chain, for focus_restore when it goes)
	if state.focused != 0 {
		if idx := uit_index(t, state.focused); idx != 0 {
			clear(&state.focus_chain)
			for p, d := idx, 0; p != 0 && d <= uiir.MAX_DEPTH; d += 1 {
				inject_at(&state.focus_chain, 0, t.nodes[p].id)
				p = t.nodes[p].parent
			}
		}
	}
}

@(private = "file")
ctx_root :: proc(w: ^Walker) -> Ctx {return {clip = -1, layer = .Chrome, fg = w.pal.fg}}

// The host's strip of protected natives (uit_hoisted's) over the top of the tree: the Popover
// layer's last zIndex, over a provider's dialogs and tooltips (its floor) and under every host
// sheet and prompt (Z_MODAL and up); clipped to the tree's bounds, no node of the tree around it.
// It takes the clicks on it (a hit region of its own): none passes to the tree's controls below.
@(private = "file")
uit_strip :: proc(w: ^Walker, natives: []u32) {
	t, s := w.t, w.s
	gid := uiir.node_id_make("deckhand.uit.guard", t.nodes[t.root].id, "")
	gelem := uit_elem(s, 0, .Guard)
	w.reg.elements[gid] = gelem
	if !uit_room_for(w, 1) do return
	layer_open(.Popover, gid, false, false)
	defer layer_close()
	if clay.UI(gelem)({
		layout = {sizing = {clay.SizingFixed(w.bounds.z), clay.SizingFit({max = max(w.bounds.w, 0)})}, layoutDirection = .TopToBottom},
		floating = {attachTo = .Root, offset = {w.bounds.x, w.bounds.y}, zIndex = layer_z_top(.Popover)},
		clip = {horizontal = true, vertical = true},
	}) {
		ctx := ctx_root(w)
		ctx.owner, ctx.layer = gid, .Popover
		// the strip's own region first: its natives' (a recovery's button) are above it
		uit_item(w, 0, ctx, gelem, hit = true, id = gid)
		ctx.clip = uit_clip_push(s, gelem, -1)
		for i in natives do uit_native(w, i, ctx)
	}
}

uit_index :: proc(t: ^uiir.Tree, id: uiir.Node_Id) -> u32 {
	for n, i in t.nodes do if i > 0 && n.id == id do return u32(i)
	return 0
}

// text as a field keeps it (tf_insert's cleaning; temp allocator).
@(private = "file")
uit_field_text :: proc(text: string, multiline: bool) -> string {
	f := Text_Field{multiline = multiline}
	f.buf = make([dynamic]u8, 0, len(text), context.temp_allocator)
	tf_insert(&f, text)
	return tf_text(&f)
}

@(private = "file")
uit_snap :: proc(s: string, off: int) -> int {
	o := clamp(off, 0, len(s))
	for o > 0 && o < len(s) && s[o] & 0xc0 == 0x80 do o -= 1
	return o
}

@(private = "file")
uit_clip_push :: proc(s: ^UI_Tree_State, elem: clay.ElementId, parent: i32) -> i32 {
	append(&s.clips, UI_Tree_Clip{elem = elem, parent = parent})
	return i32(len(s.clips) - 1)
}

@(private = "file")
uit_item :: proc(w: ^Walker, i: u32, ctx: Ctx, elem: clay.ElementId, role := UI_Tree_Role.Node, event: uiir.Action_Ref = 0, hit := false, focus := false, id: uiir.Node_Id = 0) -> ^UI_Tree_Item {
	nid := id != 0 ? id : w.t.nodes[i].id
	hit := hit && !ctx.veiled // nothing in a reveal node at rest takes the pointer: it passes to what is around
	w.s.items[nid] = UI_Tree_Item{index = i, elem = elem, clip = ctx.clip, owner = ctx.owner, group = ctx.igroup, nav = ctx.inav, dialog = ctx.dialog, modal = ctx.modal, role = role, event = event, hit = hit, focus = focus}
	if hit || focus do append(&w.s.order, nid)
	return &w.s.items[nid]
}

// Clay ids are tree slots. On a changed tree or resize their previous widths
// may belong to unrelated controls. Check just the inputs to line breaking
// after Clay sizes the current tree, before committing a visible frame.
@(private = "file")
UIT_Wrap_Width :: struct {
	id:       u32,
	width:    f32,
	vertical: bool,
}

@(private = "file")
uit_width :: proc(w: ^Walker, elem: clay.ElementId, wrap: bool, vertical := false) -> f32 {
	d := clay.GetElementData(elem)
	width := !d.found ? 0 : vertical ? d.boundingBox.height : d.boundingBox.width
	if wrap && !w.stable do append(&w.s.wrap_widths, UIT_Wrap_Width{elem.id, width, vertical})
	return width
}

ui_tree_wrap_changed :: proc(s: ^UI_Tree_State) -> bool {
	for input in s.wrap_widths {
		d := clay.GetElementData({id = input.id})
		if (!d.found ? 0 : input.vertical ? d.boundingBox.height : d.boundingBox.width) != input.width do return true
	}
	return false
}

// Wrapped and elided labels fill their line, except for inline metadata after
// a flexible leading item. Line packing and the actual Clay box must agree.
@(private = "file")
uit_flex_text :: proc(t: ^uiir.Tree, n: ^uiir.Node) -> bool {
	if n.kind != .Text || n.layout.w.kind != .Fit do return false
	if .Clip in n.flags || .Elide_End in n.flags || .Elide_Middle in n.flags do return true
	if .Wrap not_in n.flags do return false
	if n.parent != 0 {
		p := &t.nodes[n.parent]
		if p.kind == .Row && t.nodes[p.first_child].layout.w.kind == .Grow do return false
	}
	return true
}

// A row that wraps (flex-wrap): its children in lines of as many as fit, by the widths they got
// last frame, in the room its nearest ancestor of a set or grown width leaves (less the padding
// between): a row of buttons never runs past its column (into the panes, where its hit regions
// would take their presses).
@(private = "file")
uit_wrap_row :: proc(w: ^Walker, i: u32, ctx: Ctx, elem: clay.ElementId, row: clay.ElementDeclaration) {
	t, s := w.t, w.s
	n := &t.nodes[i]
	// (never the row's own last width: a row once wrapped is narrower, and would wrap ever more)
	inset := f32(row.layout.padding.left) + f32(row.layout.padding.right)
	room := w.bounds.z - inset
	for p, d := n.parent, 0; p != 0 && d <= uiir.MAX_DEPTH; p, d = t.nodes[p].parent, d + 1 {
		pl := t.nodes[p].layout
		// Match uit_decl's scaled, pixel-rounded insets, including nested cards.
		scale := pl.h.kind == .Fit ? max(1, font_config.ui_pt / 13) : f32(1)
		inset += f32(pu(f32(pl.pad[1]) * scale) + pu(f32(pl.pad[3]) * scale))
		if pl.w.kind != .Fit {
			if width := uit_width(w, uit_elem(s, p), wrap = true); width > 0 do room = width - inset
			break
		}
	}
	gap := f32(row.layout.childGap)
	col := row
	col.layout.layoutDirection = .TopToBottom
	col.layout.childAlignment = {y = row.layout.childAlignment.y}
	if clay.UI(elem)(col) {
		c := n.first_child
		for c != 0 {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = row.layout.childGap, childAlignment = row.layout.childAlignment}}) {
				used, k := f32(0), 0
				for c != 0 {
					cw := f32(0)
					child := &t.nodes[c]
					if child.layout.w.kind == .Grow || uit_flex_text(t, child) {
						// A flexible title can yield space to the trailing actions. Its
						// previous expanded width would strand them on a second line.
						scale := child.layout.h.kind == .Fit ? max(1, font_config.ui_pt / 13) : f32(1)
						cw = px(child.layout.w.min * scale)
					} else if child.kind != .Spacer do cw = uit_width(w, uit_elem(s, c), wrap = true)
					if k > 0 && used + gap + cw > room + 0.5 do break
					uit_node(w, c, ctx)
					used += (k > 0 ? gap : 0) + cw
					k += 1
					c = t.nodes[c].next_sibling
				}
			}
		}
	}
}

// The direction a node lays its children out in (tokens.ts childDir; nil: they stack or flow).
@(private = "file")
uit_child_dir :: proc(n: ^uiir.Node) -> Maybe(uiir.Dir) {
	#partial switch n.kind {
	case .Row, .Tabs: return .Row
	case .Column, .Menu, .Tree, .Tree_Item, .Scroll, .Virtual_List, .Dialog: return .Column
	case .Focus_Group, .Slot, .Split: return n.layout.dir
	}
	return nil
}

@(private = "file")
uit_axis :: proc(s: uiir.Size) -> clay.SizingAxis {
	lo, hi := max(s.min, 0), max(s.max, 0)
	mm := clay.SizingConstraintsMinMax{px(lo), hi > 0 ? px(max(hi, lo)) : 0}
	switch s.kind {
	case .Fit:  return clay.SizingFit(mm)
	case .Grow: return clay.SizingGrow(mm)
	case .Fixed:
		v := max(s.v, lo)
		if hi > 0 do v = min(v, max(hi, lo))
		// (Clay reads a max of 0 as none: a fixed 0 would take its content's size)
		return clay.SizingFixed(max(px(v), 1e-3))
	case .Percent:
		return clay.SizingPercent(clamp(s.v / 100, 0, 1))
	}
	return clay.SizingFit()
}

// A node's element: its layout in its parent's direction and its tokens (tokens.ts nodeStyle).
@(private = "file")
uit_decl :: proc(w: ^Walker, n: ^uiir.Node, dir: Maybe(uiir.Dir) = nil) -> clay.ElementDeclaration {
	l := n.layout
	// The kit uses intrinsic heights. Scale their minimums and insets with the UI font,
	// leaving fixed geometry (surfaces and windowed rows) alone.
	scale := f32(1)
	if l.h.kind == .Fit {
		scale = max(1, font_config.ui_pt / 13)
		l.h.min *= scale
		l.w.min *= scale
	}
	// CSS columns stretch blocks on the cross axis. Keep the min/max constraints and
	// the intrinsic width of inline content, including un-sized buttons.
	if l.w.kind == .Fit && n.parent != 0 {
		p := &w.t.nodes[n.parent]
		if dir_, ok := uit_child_dir(p).?; ok && dir_ == .Column && (p.layout.align == 0 || p.layout.align == 4) {
			#partial switch n.kind {
			case .Column, .Row, .Slot, .Scroll, .Virtual_List, .Tabs, .Tree, .Tree_Item, .Menu, .Menu_Item,
			     .Field, .Focus_Group, .Separator, .Table, .Markdown, .Diff, .Split:
				l.w.kind = .Grow
			}
		}
	}
	if l.h.kind == .Fit && n.parent != 0 {
		p := &w.t.nodes[n.parent]
		if dir_, ok := uit_child_dir(p).?; ok && dir_ == .Row && p.layout.align == 4 do l.h.kind = .Grow
	}
	d: clay.ElementDeclaration
	d.layout.sizing = {uit_axis(l.w), uit_axis(l.h)}
	// Each side of a two-way split already has a sized, clipped wrapper.
	// Clay treats Grow inside a clip as scrollable: a wide descendant can
	// keep the entire rail at its previous width after the divider moves.
	// Fill the wrapper instead. The split itself enforces the two minima.
	if n.parent != 0 && w.t.nodes[n.parent].kind == .Split {
		first := w.t.nodes[n.parent].first_child
		second := w.t.nodes[first].next_sibling
		if second != 0 && w.t.nodes[second].next_sibling == 0 {
			if l.w.kind == .Grow do d.layout.sizing.width = clay.SizingPercent(1)
			if l.h.kind == .Grow do d.layout.sizing.height = clay.SizingPercent(1)
		}
	}
	d.layout.padding = {pu(f32(l.pad[3]) * scale), pu(f32(l.pad[1]) * scale), pu(f32(l.pad[0]) * scale), pu(f32(l.pad[2]) * scale)}
	d.layout.childGap = pu(f32(l.gap) * scale)
	row := false
	if dd, has := dir.?; has do row = dd == .Row
	d.layout.layoutDirection = row ? .LeftToRight : .TopToBottom
	#partial switch n.kind {
	case .Row, .Column, .Focus_Group, .Slot, .None, .Tabs:
		// ALIGN (cross axis) and JUSTIFY (main axis) as the Lua VM writes them (UI_ALIGN_NAMES:
		// 0 unset, start, center, end, stretch, between; Clay has no stretch or between: start).
		// A row centres its children by default (uitree.css).
		cross := l.align
		if cross == 0 && row do cross = 2
		main := l.justify
		ax := [6]clay.LayoutAlignmentX{.Left, .Left, .Center, .Right, .Left, .Left}
		ay := [6]clay.LayoutAlignmentY{.Top, .Top, .Center, .Bottom, .Top, .Top}
		mx := ax
		my := ay
		c, m := int(min(cross, 5)), int(min(main, 5))
		if row do d.layout.childAlignment = {mx[m], ay[c]}
		else do d.layout.childAlignment = {ax[c], my[m]}
	}
	if c, ok := ui_tree_token_color(w.t, n.style.bg, n.style.bg_alpha); ok do d.backgroundColor = cc(c)
	else if .Selected in n.flags && n.kind != .Toggle do d.backgroundColor = cc(w.pal.sel)
	if c, ok := ui_tree_token_color(w.t, n.style.border, n.style.border_alpha); ok {
		d.border = {color = cc(c), width = clay.BorderOutside(pu(1))}
		if c == w.pal.warn {
			if n.kind == .Column do d.border.width = {left = pu(2)}
			else do d.border.color = cc(with_alpha(c, 0.45))
		}
		// A tinted button keeps its own border (kit.button derives a tinted one from fg).
		if n.kind == .Button && n.style.fg != 0 {
			if tint, ok := ui_tree_token_color(w.t, n.style.fg, n.style.fg_alpha); ok && tint != w.pal.warn {
				d.backgroundColor = cc(uit_over(to_rgba(d.backgroundColor), with_alpha(tint, 0.06)))
			}
		}
	}
	if .Disabled in n.flags && n.kind in INTERACTIVE_KINDS {
		d.backgroundColor = cc(w.pal.rail)
		d.border = {}
	}
	if n.style.radius != 0 && int(n.style.radius) <= len(w.t.theme.tokens) {
		if r, ok := uit_parse_len(uiir.str_get(w.t, w.t.theme.tokens[n.style.radius - 1].value)); ok do d.cornerRadius = clay.CornerRadiusAll(px(r))
	}
	// Clay keeps only 100 persistent scrollContainerDatas slots for clipped elements.
	// Leaf text/button/tab/menu_item/badge controls already ellipsize their own labels
	// to their box width; only containers or nodes with children need a Clay clip scissor.
	if .Clip in n.flags && (n.first_child != 0 || (n.kind != .Toggle && n.kind != .Text && n.kind != .Button && n.kind != .Menu_Item && n.kind != .Tab && n.kind != .Badge)) {
		d.clip = {horizontal = true, vertical = true}
	}
	if n == w.veil do d.overlayColor = UIT_VEIL
	return d
}

// A node that clips its children (d.clip): their hit regions and focus clipped by it too.
@(private = "file")
uit_clip_kids :: proc(w: ^Walker, d: ^clay.ElementDeclaration, elem: clay.ElementId, ctx: ^Ctx) {
	if d.clip.horizontal || d.clip.vertical do ctx.clip = uit_clip_push(w.s, elem, ctx.clip)
}

// A node's text colour and weight: its tone, its fg token and the disabled override.
@(private = "file")
uit_fg :: proc(w: ^Walker, n: ^uiir.Node, inherit: core.Rgba) -> core.Rgba {
	c := inherit
	// UI_TONE_NAMES in lua_sandbox/ui_vm.odin: default inherits.
	switch n.style.tone {
	case 2:    c = w.pal.tertiary
	case 3:    c = w.pal.muted
	case 4:    c = w.pal.accent
	case 5:    c = w.pal.running
	case 6:    c = w.pal.warn
	case 7:    c = w.pal.ok
	case 8:    c = w.pal.danger
	case 9:    c = w.pal.on_accent
	}
	if fc, ok := ui_tree_token_color(w.t, n.style.fg, n.style.fg_alpha); ok do c = fc
	if .Disabled in n.flags do c = w.pal.disabled
	return c
}

@(private) // package: text_size_test checks the size and weight mapping
uit_weight :: proc(n: ^uiir.Node) -> u16 {
	font := u16(WEIGHT_REGULAR)
	// An explicit size (UI_SIZE_NAMES) wins. Unset: heading semantics (not weight alone) make a
	// surface title, and quiet text and short fixed rows keep the caption size.
	switch n.style.size {
	case 1: font = FONT_UI_SMALL
	case 2: font = FONT_UI
	case 3: font = FONT_UI_TITLE
	case 4: font = FONT_UI_HEADING
	case 5: font = FONT_UI_DISPLAY
	case:
		if n.kind == .Text && n.sem.role == 3 && n.style.weight >= 3 do return FONT_UI_HEADING | WEIGHT_HEADER
		if (n.kind == .Text || n.kind == .Tree_Item && n.first_child != 0) && (n.style.tone == 2 || n.style.tone == 3) ||
		   n.layout.h.kind == .Fixed && n.layout.h.v <= 25 {
			font = FONT_UI_SMALL
		}
	}
	if n.kind == .Text {
		if .Code in n.flags do font = FONT_MONO
		else if .Tabular in n.flags do font |= FONT_TABULAR
	}
	switch n.style.weight {
	case 2: return font | FONT_MEDIUM
	case 3: return font | WEIGHT_HEADER
	case 4: return font | WEIGHT_BOLD
	}
	return font
}

// A popup's content width before Clay distributes space between siblings.
// Keep a bound for hard breaks in long words; Clay can still wrap at spaces.
@(private = "file")
uit_popup_room :: proc(parent: f32, d: clay.ElementDeclaration) -> f32 {
	width := d.layout.sizing.width
	room := parent
	if width.type == .Percent do room *= width.constraints.sizePercent
	else if limit := width.constraints.sizeMinMax.max; limit > 0 do room = min(room, limit)
	return max(0, room - f32(d.layout.padding.left + d.layout.padding.right))
}

// The width a node had last frame (what its text wraps or clips to), else the tree's.
@(private = "file")
uit_room :: proc(w: ^Walker, elem: clay.ElementId, wrap := false) -> f32 {
	width := uit_width(w, elem, wrap)
	return width > 0 ? width : w.bounds.z
}

@(private = "file")
uit_wash :: proc(w: ^Walker, n: ^uiir.Node) -> core.Rgba {
	if .Disabled in n.flags do return {}
	id := n.id
	if w.s.active == id && w.s.hover == id do return w.pal.pressed
	target := f32(w.s.hover == id ? 1 : 0)
	f, seen := w.s.fades[id]
	if !seen && target == 0 do return {}
	dur := w.pal.motion[clamp(int(n.style.motion), 1, 3) - 1]
	if w.s.reduce_motion || dur == 0 {
		if seen do delete_key(&w.s.fades, id)
		return with_alpha(w.pal.hover, target)
	}
	if f.to != target do f.from, f.to, f.t0 = f.value, target, time.tick_now()
	k := f32(time.duration_seconds(time.tick_since(f.t0)) / time.duration_seconds(dur))
	if k >= 1 {
		f.value = f.to
		if target == 0 {
			delete_key(&w.s.fades, id)
			return {}
		}
	} else {
		f.value = f.from + (f.to - f.from) * (1 - (1 - k) * (1 - k) * (1 - k))
		w.s.animating = true
	}
	w.s.fades[id] = f
	return with_alpha(w.pal.hover, f.value)
}

@(private = "package")
uit_icon :: proc(name: string, dimmed := false) -> core.Icon {
	if name == "" do return .None
	names := reflect.enum_field_names(core.Icon)
	vals := reflect.enum_field_values(core.Icon)
	outer: for nm, i in names {
		if len(nm) != len(name) do continue
		for j in 0 ..< len(nm) {
			a, b := nm[j], name[j]
			if b == '-' || b == ' ' do b = '_'
			if a >= 'A' && a <= 'Z' do a += 32
			if b >= 'A' && b <= 'Z' do b += 32
			if a != b do continue outer
		}
		ic := core.Icon(vals[i])
		// A Lua harness name identifies the agent, not a request for the
		// fallback glyph. Respect the same logo policy as native rows.
		if ic != .None do for m, h in core.HARNESSES do if ic == m.glyph || ic == m.logo do return core.harness_row_icon(h, dimmed)
		return ic
	}
	return .None
}

@(private = "file")
uit_label :: proc(w: ^Walker, n: ^uiir.Node) -> string {
	if s := uiir.str_get(w.t, n.text); s != "" || n.kind == .Button do return s
	return uiir.str_get(w.t, n.sem.label)
}

@(private = "file")
uit_kids :: proc(w: ^Walker, n: ^uiir.Node, ctx: Ctx) {
	// A bundled modal page in the leading slot (a dialog with replace_parent) replaces a region's
	// contents in flow (All jobs' editor): the same input isolation as a sheet, not its floating box.
	t := w.t
	if n.kind == .Column && n.sem.role == 12 && ctx.modal == 0 && uit_trusted(t, n) { // region
		slot := &t.nodes[n.first_child]
		root := &t.nodes[slot.first_child]
		page := &t.nodes[root.first_child]
		if slot.kind == .Slot && root.kind == .Column && page.kind == .Dialog &&
		   slot.provider == n.provider && root.provider == n.provider && page.provider == n.provider &&
		   .Hidden not_in (slot.flags | root.flags | page.flags) && .Replace_Parent in page.flags && .Modal in page.flags {
			i := root.first_child
			elem := uit_elem(w.s, i)
			// no scrim: an outside press asks it to close; with no enabled on_toggle to ask, a sheet,
			// its scrim showing what is blocked
			if page.events[.Toggle] != 0 && .Disabled not_in page.flags {
				uit_dialog(w, i, ctx, elem, true, inline_page = true)
				return
			}
		}
	}
	for c := n.first_child; c != 0; c = w.t.nodes[c].next_sibling do uit_node(w, c, ctx)
}

@(private = "file")
uit_activation :: proc(n: ^uiir.Node) -> uiir.Event_Kind {
	#partial switch n.kind {
	case .Toggle:           return .Toggle
	// each its kind's own event, else the other one it has (a tab with on_press only: press)
	case .Tab, .Tree_Item:
		// A tree row can opt into three distinct gestures: open, extend, toggle.
		multi := n.kind == .Tree_Item && n.events[.Toggle] != 0
		return n.events[.Press] != 0 && (multi || n.events[.Select] == 0) ? .Press : .Select
	case .Field:            return .Submit
	case .Button, .Menu_Item: return n.events[.Select] != 0 && n.events[.Press] == 0 ? .Select : .Press
	}
	return .Press
}

@(private = "file")
uit_node :: proc(w: ^Walker, i: u32, parent: Ctx) {
	t := w.t
	n := &t.nodes[i]
	if .Hidden in n.flags && n.kind != .Native do return
	if n.kind == .Native {
		if !w.hoisted[i] do uit_native(w, i, parent)
		return
	}
	if n.kind == .Slot && n.first_child == 0 do return
	// a provider that is not bundled: no dialog or tooltip while a host modal is open, no tooltip
	// while a host popover or menu is
	if (n.kind == .Dialog || n.kind == .Tooltip) && !w.popups && !uit_trusted(t, n) do return
	if n.kind == .Tooltip && !uit_trusted(t, n) && overlay_active() do return
	if !uit_room_for(w) do return
	id := n.id
	elem := uit_elem(w.s, i)
	ctx := parent
	ctx.igroup, ctx.inav = parent.group, parent.nav
	ctx.dir = uit_child_dir(n)
	ctx.fg = uit_fg(w, n, parent.fg)
	ctx.row, ctx.cell = false, false
	w.veil = nil
	// (uiir.REVEAL_REFUSED: nothing that floats, scrolls or holds a surface is in a reveal node)
	if n.style.reveal != 0 && !ctx.veiled && n.parent != 0 {
		scope := t.nodes[n.parent].id
		if k := len(w.s.reveal_scopes); k == 0 || w.s.reveal_scopes[k - 1] != scope do append(&w.s.reveal_scopes, scope)
		if !uit_revealed(w, i) do ctx.veiled, w.veil = true, n
	}
	disabled := .Disabled in n.flags
	focusable := !disabled && (n.focus.focusable || n.kind in INTERACTIVE_KINDS)
	hit := !disabled && (n.kind in INTERACTIVE_KINDS || uit_has_event(n) || n.focus.focusable)
	pal := w.pal
	weight := uit_weight(n)

	// a focus group: its arrows (the node's, else the kind's own)
	if n.kind == .Focus_Group || n.kind == .Menu || n.kind == .Tree || n.kind == .Tabs || n.focus.group_nav != 0 {
		ctx.group = id
		ctx.nav = n.focus.group_nav
		if ctx.nav == 0 do ctx.nav = n.kind == .Tabs ? 2 : 1
	}
	if parent.cell {
		// a table cell: padded, a line under it
		d := uit_decl(w, n, ctx.dir)
		d.layout.sizing.width = clay.SizingGrow()
		d.layout.padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}
		d.border = {color = cc(pal.line), width = {bottom = pu(1)}}
		if clay.UI(uit_elem(w.s, i, .Cell))(d) {
			uit_kind(w, i, ctx, parent, elem, focusable, hit, weight)
		}
		return
	}
	uit_kind(w, i, ctx, parent, elem, focusable, hit, weight)
}

@(private = "file")
uit_has_event :: proc(n: ^uiir.Node) -> bool {
	for r in n.events do if r != 0 do return true
	return false
}

// A reveal node at rest: Clay brackets its subtree with OverlayColorStart/End, which ui_draw
// paints nothing between (the layout and focus order stay; uit_item gives it no hit regions).
UIT_VEIL :: clay.Color{0, 0, 0, 1}

// reveal = "hover" (UI-API.md): node i is drawn when its scope, its parent, is hovered (the
// pointer over the parent's box with nothing else on top: uit_reveal_hover), holds the focus
// (the parent or a node under it is focused), is selected or has a selected child (a toggle's
// on does not count), or holds the trigger of the open popup (its ⋯ menu, a row's context menu).
@(private = "file")
uit_revealed :: proc(w: ^Walker, i: u32) -> bool {
	t, s := w.t, w.s
	scope := t.nodes[i].parent
	if scope == 0 do return true
	for id in s.reveal_hot do if id == t.nodes[scope].id do return true
	under :: proc(t: ^uiir.Tree, at, scope: u32) -> bool {
		for k, d := at, 0; k != 0 && d <= uiir.MAX_DEPTH; k, d = t.nodes[k].parent, d + 1 do if k == scope do return true
		return false
	}
	if under(t, w.focus_at, scope) || under(t, w.trigger_at, scope) do return true
	sel :: proc(n: ^uiir.Node) -> bool {return .Selected in n.flags && n.kind != .Toggle}
	if sel(&t.nodes[scope]) do return true
	for c := t.nodes[scope].first_child; c != 0; c = t.nodes[c].next_sibling do if sel(&t.nodes[c]) do return true
	return false
}

// a is b, or one is under the other.
@(private = "file")
uit_related :: proc(t: ^uiir.Tree, a, b: u32) -> bool {
	for k, d := a, 0; k != 0 && d <= uiir.MAX_DEPTH; k, d = t.nodes[k].parent, d + 1 do if k == b do return true
	for k, d := b, 0; k != 0 && d <= uiir.MAX_DEPTH; k, d = t.nodes[k].parent, d + 1 do if k == a do return true
	return false
}

// The reveal scopes (this frame's, uit_node's) the pointer is over: inside the scope's visible
// box, and what takes the pointer there (if anything) is the scope, in it or around it, not a
// popup, another tree or a blocking layer above it. true when that set changed (redraw).
@(private = "file")
uit_reveal_hover :: proc(s: ^UI_Tree_State) -> bool {
	if len(s.reveal_scopes) == 0 && len(s.reveal_hot) == 0 do return false
	hot := make([dynamic]uiir.Node_Id, context.temp_allocator)
	if s.pointer_in && s.tree != nil {
		x, y := s.pointer.x, s.pointer.y
		h, layer := surface_hit_at(x, y, false)
		top, mine := s.items[h != nil ? h.node : 0]
		for id in s.reveal_scopes {
			it, ok := s.items[id]
			if !ok do continue
			r, laid_out := uit_box(it.elem)
			if !laid_out || !uit_contains(uit_meet(r, uit_clip_rect(s, it.clip, surface_registry.win)), x, y) do continue
			if h == nil && layer >= 0 do continue // a blocking layer above
			if h != nil && (!mine || !uit_related(s.tree, top.index, it.index)) do continue
			append(&hot, id)
		}
	}
	same := len(hot) == len(s.reveal_hot)
	if same do for id, k in hot do if s.reveal_hot[k] != id {same = false; break}
	if same do return false
	clear(&s.reveal_hot)
	append(&s.reveal_hot, ..hot[:])
	s.reveal_new = true
	return true
}

// The pointer left the window (or the app stopped being active): nothing of the tree is under it,
// no row is hovered, no tip starts. A later relayout under its last place reveals nothing.
ui_tree_pointer_leave :: proc(s: ^UI_Tree_State) {
	if !s.pointer_in && s.hover == 0 do return
	s.pointer_in, s.hover, s.tip_since = false, 0, {}
	if uit_reveal_hover(s) do app.redraw = true
	app.redraw = true // its wash and tip go
}

// Keep every focus/hit target and its size, even when End, a range selection or
// the wheel jumps many viewports. Only stock fixed-height rows and single-line
// explorer leaves can omit their copy and icons; measure everything on changes.
@(private = "file")
uit_row_offscreen :: proc(w: ^Walker, ctx: Ctx, elem: clay.ElementId, n: ^uiir.Node) -> bool {
	if ctx.window == {} || w.s.focused == n.id || !uit_trusted(w.t, n) do return false
	box, found := uit_box(elem)
	if !found || box.w <= 0 || (box.y + box.w >= ctx.window.x && box.y <= ctx.window.y) do return false
	key := uiir.str_get(w.t, n.key)
	if n.kind == .Tree_Item {
		if n.first_child != 0 || n.sem.desc.len != 0 || box.w != px(UIT_ROW_H) || !strings.has_prefix(key, "path:") do return false
	} else {
		if n.layout.h.kind != .Fixed || n.layout.w.kind == .Fit || n.first_child == 0 do return false
		if n.kind != .Menu_Item && !strings.has_prefix(key, "session:") && !strings.has_prefix(key, "resume:") && !strings.has_prefix(key, "open:") do return false
	}
	item := &w.s.items[n.id]
	item.culled = true
	w.s.culled += 1
	return true
}

@(private = "file")
uit_kind :: proc(w: ^Walker, i: u32, ctx_in: Ctx, parent: Ctx, elem: clay.ElementId, focusable, hit: bool, weight: u16) {
	t := w.t
	s := w.s
	n := &t.nodes[i]
	id := n.id
	pal := w.pal
	ctx := ctx_in
	trusted := uit_trusted(t, n)
	ev := n.events[uit_activation(n)]
	focused := s.keyboard_focus && s.focused == id && .Disabled not_in n.flags
	ring :: proc(d: ^clay.ElementDeclaration, on: bool, pal: ^UI_Tree_Palette) {
		if on {
			ink := to_rgba(d.backgroundColor) == pal.accent ? pal.on_accent : pal.focus
			width := clay.BorderOutside(pu(2))
			// Keep the active edge distinguishable inside the focus outline.
			if d.border.width.top == 0 {
				width.bottom += d.border.width.bottom
				width.left += d.border.width.left
			}
			d.border = {color = cc(ink), width = width}
		}
	}
	switch n.kind {
	case .None, .Row, .Column, .Slot, .Focus_Group, .Menu, .Tree, .Tabs, .Table:
		d := uit_decl(w, n, ctx.dir)
		#partial switch n.kind {
		case .Menu:
			d.layout.padding = {pu(SP_1), pu(SP_1), pu(SP_1), pu(SP_1)}
			if d.backgroundColor == {} do d.backgroundColor = cc(pal.overlay)
			if d.border.width == {} do d.border = {color = cc(pal.strong), width = clay.BorderOutside(pu(1))}
			if d.cornerRadius == {} do d.cornerRadius = clay.CornerRadiusAll(px(10))
		case .Tabs:
			if d.layout.childGap == 0 do d.layout.childGap = pu(2)
		case .Table:
			ctx.row = true
		}
		// on_toggle opts a menu into dismissal. Copies in a user or mod component
		// stay in the column's flow: only bundled chrome may float over a surface.
		menu := n.kind == .Menu && n.events[.Toggle] != 0
		popup := trusted && (menu || n.kind == .Menu && parent.dir == uiir.Dir.Row)
		if menu && ctx.modal == s.top_modal && (trusted || w.popups && s.popup == 0) do s.popup = id
		role := UI_Tree_Role.Node
		if !popup && ctx.popup_w > 0 do ctx.popup_w = uit_popup_room(ctx.popup_w, d)
		if popup {
			ctx.owner, ctx.layer, ctx.clip, ctx.window = id, .Popover, -1, {}
			if ctx.modal != 0 do ctx.layer = .Modal_Popover
			w.reg.elements[id] = elem
			layer_open(ctx.layer, id, false, false)
			h := px(8)
			scale := max(1, font_config.ui_pt / 13)
			for c := n.first_child; c != 0; c = t.nodes[c].next_sibling {
				if .Hidden not_in t.nodes[c].flags do h += px(t.nodes[c].kind == .Separator ? 1 : 28 * scale)
			}
			anchor := s.anchor
			if !menu do anchor, _ = uit_box(uit_elem(s, n.parent)) // a legacy menu in a trigger row
			width := px(max(180, n.layout.w.v) * scale)
			trigger := anchor
			if anchor.x > w.win.z / 2 do anchor.x += anchor.z - width
			p := place_popover(anchor, width, h, w.win.z, w.win.w, max_h = w.win.w)
			// When neither vertical side fits, use the space beside the row
			// before putting the last actions behind a scroll boundary.
			margin, gap := px(SP_2), px(SP_1)
			if p.scrolling && h <= w.win.w - 2*margin {
				right, left := trigger.x + trigger.z + gap, trigger.x - gap - width
				if right + width <= w.win.z - margin || left >= margin {
					p.x = right + width <= w.win.z - margin ? right : left
					p.y, p.h, p.scrolling = clamp(trigger.y, margin, w.win.w - margin - h), h, false
				}
			}
			d.layout.sizing = {clay.SizingFixed(p.w), clay.SizingFixed(p.h)}
			ctx.popup_w = uit_popup_room(p.w, d)
			d.floating = {attachTo = .Root, offset = {p.x, p.y}, zIndex = i16(ctx.layer)}
			shadow := d
			shadow.layout.sizing = {clay.SizingFixed(p.w + px(4)), clay.SizingFixed(p.h + px(4))}
			shadow.floating.offset = {p.x - px(2), p.y + px(2)}
			shadow.backgroundColor, shadow.border = cc(pal.shadow), {}
			sid := uiir.node_id_make("deckhand.uit.shadow", id, "")
			w.reg.elements[sid] = uit_elem(s, i, .Scrim)
			layer_claim(sid)
			if clay.UI(w.reg.elements[sid])(shadow) {}
			if p.scrolling {
				role = .Scroll
				d.clip = {horizontal = true, vertical = true, childOffset = {0, -s.scroll[id].y}}
			}
		}
		uit_item(w, i, ctx, elem, role = role, event = ev, hit = hit || popup, focus = focusable)
		uit_clip_kids(w, &d, elem, &ctx)
		if n.kind == .Row && .Wrap in n.flags {
			uit_wrap_row(w, i, ctx, elem, d)
		} else if clay.UI(elem)(d) {
			uit_kids_table(w, n, ctx)
			if role == .Scroll do uit_bars(w, id, elem, ctx.clip, i16(ctx.layer))
		}
		if popup do layer_close()
	case .Stack:
		// children over each other (grid-area 1/1): the first in the flow, the rest floating on it
		d := uit_decl(w, n, nil)
		uit_item(w, i, ctx, elem, event = ev, hit = hit, focus = focusable)
		uit_clip_kids(w, &d, elem, &ctx)
		if clay.UI(elem)(d) {
			k := 0
			for c := n.first_child; c != 0; c = t.nodes[c].next_sibling {
				if k == 0 {
					uit_node(w, c, ctx)
				} else if clay.UI(uit_elem(s, c, .Stack))({
					layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}},
					floating = {attachTo = .Parent, zIndex = i16(ctx.layer), clipTo = .AttachedParent},
				}) {
					uit_node(w, c, ctx)
				}
				k += 1
			}
		}
	case .Grid:
		// repeat(auto-fill, minmax(160px, 1fr)), gap 8: rows of as many cells as fit last frame
		d := uit_decl(w, n, .Column)
		if d.layout.childGap == 0 do d.layout.childGap = pu(SP_2)
		gap := f32(d.layout.childGap)
		cols := max(1, int((uit_room(w, elem) + gap) / (px(UIT_GRID_MIN) + gap)))
		uit_item(w, i, ctx, elem, event = ev, hit = hit, focus = focusable)
		uit_clip_kids(w, &d, elem, &ctx)
		if clay.UI(elem)(d) {
			c := n.first_child
			for c != 0 {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = d.layout.childGap}}) {
					for k := 0; k < cols && c != 0; k += 1 {
						if clay.UI()({layout = {sizing = {clay.SizingGrow({min = px(UIT_GRID_MIN)}), clay.SizingFit()}}}) do uit_node(w, c, ctx)
						c = t.nodes[c].next_sibling
					}
				}
			}
		}
	case .Split:
		uit_split(w, i, ctx, elem)
	case .Scroll, .Virtual_List:
		d := uit_decl(w, n, .Column)
		off := s.scroll[id]
		ctx.window = {}
		if ctx.popup_w > 0 do ctx.popup_w = uit_popup_room(ctx.popup_w, d)
		window_size: [2]f32
		if trusted && n.kind == .Scroll {
			switch uiir.str_get(t, n.key) {
			case "session_scroll", "results", "project_scroll", "history_rows", "detail", "list":
				prev, seen := s.laid_out_y[id]
				s.laid_out_y[id] = off.y
				if w.stable && seen {
					if view, ok := uit_box(elem); ok && view.w > 0 {
						window_size = {view.z, view.w}
						top := view.y + off.y - prev
						ctx.window = {top - px(80), top + view.w + px(80)}
					}
				}
			}
		}
		// A horizontal Clay clip expands grown children to the longest line.
		// Only an x-axis scroll wants that; the native scissor clips both axes.
		d.clip = {horizontal = n.layout.dir == .Row, vertical = true, childOffset = {-off.x, -off.y}}
		if n.layout.dir == .Column && d.border.width == {} {
			content := clay.GetScrollContainerData(elem)
			if content.found && content.contentDimensions.height > content.scrollContainerDimensions.height + off.y + 0.5 {
				d.border = {color = cc(pal.strong), width = {bottom = pu(1)}}
			}
		}
		uit_item(w, i, ctx, elem, role = .Scroll, event = ev, hit = true, focus = focusable)
		if clay.UI(elem)(d) {
			ctx.clip = uit_clip_push(s, elem, ctx.clip)
			s.clips[ctx.clip].window_size = window_size
			defer uit_bars(w, id, elem, ctx.clip, i16(ctx.layer))
			if n.kind == .Scroll {
				uit_kids(w, n, ctx)
			} else {
				// only the rows in view (a fixed row height: the first row's, else 28)
				count := 0
				for c := n.first_child; c != 0; c = t.nodes[c].next_sibling do count += 1
				row_h := f32(UIT_VLIST_ROW_H)
				if f := n.first_child; f != 0 && t.nodes[f].layout.h.kind == .Fixed && t.nodes[f].layout.h.v > 0 do row_h = t.nodes[f].layout.h.v
				row_h = px(row_h)
				view_h := px(600)
				if dd := clay.GetElementData(elem); dd.found && dd.boundingBox.height > 0 do view_h = dd.boundingBox.height
				from := max(0, int(off.y / row_h) - UIT_VLIST_OVERSCAN)
				to := min(count, int((off.y + view_h) / row_h + 0.999) + UIT_VLIST_OVERSCAN)
				if from > 0 do if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(f32(from) * row_h)}}}) {}
				k := 0
				for c := n.first_child; c != 0; c = t.nodes[c].next_sibling {
					if k >= from && k < to do uit_node(w, c, ctx)
					k += 1
				}
				if to < count do if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(f32(count - to) * row_h)}}}) {}
			}
		}
	case .Spacer:
		d := uit_decl(w, n, nil)
		row := false
		if pd, has := parent.dir.?; has do row = pd == .Row
		if n.layout.w.kind == .Fit && n.layout.h.kind == .Fit {
			if row do d.layout.sizing.width = clay.SizingGrow()
			else do d.layout.sizing.height = clay.SizingGrow()
		}
		if clay.UI(elem)(d) {}
	case .Separator:
		d := uit_decl(w, n, nil)
		row := false
		if pd, has := parent.dir.?; has do row = pd == .Row
		d.backgroundColor = cc(pal.line)
		d.layout.sizing = row ? {clay.SizingFixed(px(1)), clay.SizingGrow()} : {clay.SizingGrow(), clay.SizingFixed(px(1))}
		if clay.UI(elem)(d) {}
	case .Text:
		d := uit_decl(w, n, .Row)
		elide := .Elide_End in n.flags || .Elide_Middle in n.flags
		wrap, clipped := !elide && .Wrap in n.flags, elide || .Clip in n.flags
		if uit_flex_text(t, n) do d.layout.sizing.width = clay.SizingGrow()
		if dir, ok := parent.dir.?; ok && dir == .Row do d.layout.childAlignment.y = .Center
		text := uiir.str_get(t, n.text)
		width := d.layout.sizing.width
		// Clay ids contain a tree index. The prior box can be an unrelated
		// button. Bound long words at the popup edge, then let Clay break at
		// spaces after it distributes this frame's widths, before sizing heights.
		flow := wrap && ctx.owner != 0 && width.type != .Fixed
		room := f32(0)
		if flow {
			room = uit_popup_room(ctx.popup_w, d)
		} else {
			room = width.type == .Fixed ? width.constraints.sizeMinMax.min : uit_room(w, elem, wrap || clipped)
			room -= f32(d.layout.padding.left + d.layout.padding.right)
		}
		shown := elide ? uit_elide(s, id, text, room, weight, .Elide_Middle in n.flags) : ui_tree_text_lines(text, room, weight, wrap, clipped)
		text_hit, text_focus := hit, focusable
		if elide && shown != text && .Disabled not_in n.flags {
			owner := id
			for j := n.parent; j != 0; j = t.nodes[j].parent {
				if t.nodes[j].kind in INTERACTIVE_KINDS || uit_has_event(&t.nodes[j]) {owner = t.nodes[j].id; break}
			}
			if owner == id do text_hit, text_focus = true, true
			if uit_tipped(s, owner) && (trusted || w.popups && !overlay_active()) && uit_room_for(w, 2) {
				uit_offer_tip(w, owner, {elem, uit_elem(s, i, .Text), uiir.node_id_make("deckhand.uit.elide", id, ""), text, trusted})
			}
		}
		uit_item(w, i, ctx, elem, event = ev, hit = text_hit, focus = text_focus)
		ring(&d, focused && text_focus, pal)
		uit_clip_kids(w, &d, elem, &ctx)
		if n.layout.justify == 2 do d.layout.childAlignment.x = .Center
		if clay.UI(elem)(d) {
			if shown != "" {
				cfg := txt_wrap(ctx.fg, weight, flow ? .Words : .Newlines, n.layout.justify == 2 ? .Center : .Left)
				// A stretched label takes its column's width. Let only its height feed
				// back into sizing, or Clay widens clipped panes to the last pass's
				// longest word. Rows still need intrinsic widths to divide the space.
				if !flow && (wrap || clipped) && width.type == .Grow && parent.dir == uiir.Dir.Column {
					if clay.UI()({layout = {sizing = {clay.SizingFixed(1), clay.SizingFit()}, layoutDirection = .TopToBottom, childAlignment = d.layout.childAlignment}}) do clay.TextDynamic(shown, cfg)
				} else do clay.TextDynamic(shown, cfg)
			}
			uit_kids(w, n, ctx)
		}
	case .Icon:
		d := uit_decl(w, n, nil)
		name := uiir.str_get(t, n.icon)
		if name == "" do name = uiir.str_get(t, n.text)
		size := f32(ICON_SIZE)
		ic := uit_icon(name, .Disabled in n.flags)
		if ic == .Skipper || ic == .Deckhand {
			if n.layout.w.kind == .Fixed do size = clamp(n.layout.w.v, 16, 128)
			ctx.fg = {255, 255, 255, 255}
		}
		d.layout.sizing = {clay.SizingFixed(px(size)), clay.SizingFixed(px(size))}
		d.layout.childAlignment = {.Center, .Center}
		uit_item(w, i, ctx, elem, event = ev, hit = hit, focus = focusable)
		if clay.UI(elem)(d) {
			if ic != .None do icon(ic, ctx.fg, size)
		}
	case .Badge:
		d := uit_decl(w, n, .Row)
		d.layout.childGap = pu(SP_1)
		d.layout.childAlignment = {y = .Center}
		col := n.style.tone != 0 || n.style.fg != 0 ? ctx.fg : pal.accent
		if d.layout.padding == {} do d.layout.padding = {pu(SP_1 + 2), pu(SP_1 + 2), 0, 0}
		if n.layout.h.kind == .Fit && n.layout.h.min == 0 do d.layout.sizing.height = clay.SizingFit({min = px(18)})
		if d.backgroundColor == {} do d.backgroundColor = cc(with_alpha(col, 0.06))
		if d.cornerRadius == {} do d.cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM))
		if clay.UI(elem)(d) {
			if ic := uit_icon(uiir.str_get(t, n.icon), .Disabled in n.flags); ic != .None do icon(ic, col, ICON_SIZE_SM)
			if label := uiir.str_get(t, n.text); label != "" do clay.TextDynamic(label, txt_single(col, FONT_UI_SMALL))
		}
	case .Markdown, .Diff:
		d := uit_decl(w, n, .Column)
		room := ctx.popup_w > 0 && n.kind == .Markdown ? uit_popup_room(ctx.popup_w, d) : uit_room(w, elem, n.kind == .Markdown)
		uit_item(w, i, ctx, elem, event = ev, hit = hit, focus = focusable)
		if clay.UI(elem)(d) do uit_doc(w, n, ctx, room)
	case .Button, .Menu_Item, .Tab:
		d := uit_decl(w, n, .Row)
		if d.layout.childGap == 0 do d.layout.childGap = pu(6)
		d.layout.childAlignment = {y = .Center}
		if d.layout.padding == {} do d.layout.padding = {pu(10), pu(10), 0, 0}
		if n.layout.h.kind == .Fit && n.layout.h.min == 0 do d.layout.sizing.height = clay.SizingFit({min = px(UIT_ROW_H)})
		if n.kind == .Menu_Item && (parent.layer == .Popover || parent.layer == .Modal_Popover) do d.layout.sizing.height = clay.SizingFixed(px(28 * max(1, font_config.ui_pt / 13)))
		if n.layout.justify == 2 do d.layout.childAlignment.x = .Center
		if d.cornerRadius == {} do d.cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD))
		fg := ctx.fg
		if edge, ok := uit_sel_edge(t, n, pal.accent); ok {
			d.border = {color = cc(edge), width = {left = pu(2)}}
		} else if n.kind == .Tab && .Selected in n.flags && .Disabled not_in n.flags && !uit_vertical_tab(t, n) {
			// a horizontal tab: an underline, not a row
			d.backgroundColor = {}
			d.border = {color = cc(n.style.fg != 0 ? fg : pal.accent), width = {bottom = pu(2)}}
			d.cornerRadius = {}
		}
		ring(&d, focused, pal)
		d.backgroundColor = cc(uit_over(to_rgba(d.backgroundColor), uit_wash(w, n)))
		uit_item(w, i, ctx, elem, event = ev, hit = hit, focus = focusable)
		uit_clip_kids(w, &d, elem, &ctx)
		if clay.UI(elem)(d) {
			if uit_row_offscreen(w, ctx, elem, n) do return
			ic := uit_icon(uiir.str_get(t, n.icon), .Disabled in n.flags)
			if ic != .None do icon(ic, fg, ICON_SIZE_SM)
			label := uit_label(w, n)
			if .Clip in n.flags || n.kind == .Menu_Item && ctx.popup_w > 0 {
				// A fit tab measures its own text, never the last (already clipped) label.
				room := uit_room(w, elem)
				if n.layout.w.kind == .Fit && n.layout.w.max > 0 do room = px(n.layout.w.max)
				room -= f32(d.layout.padding.left + d.layout.padding.right)
				if ic != .None do room -= px(ICON_SIZE_SM + 6)
				if n.kind == .Menu_Item && ctx.popup_w > 0 {
					room = ctx.popup_w - f32(d.layout.padding.left + d.layout.padding.right)
					if ic != .None do room -= px(ICON_SIZE_SM + 6)
					if desc := uiir.str_get(t, n.sem.desc); desc != "" do room -= min(text_w(desc, FONT_UI_SMALL), ctx.popup_w * 0.5) + px(12)
				}
				label = clip(label, room, weight)
			}
			uit_text(label, txt_single(fg, weight))
			if desc := uiir.str_get(t, n.sem.desc); n.kind != .Tab && desc != "" {
				if n.kind == .Menu_Item || n.layout.w.kind != .Fit do if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {}
				uit_text(clip(desc, n.layout.w.kind == .Fit ? px(180) : min(px(180), uit_room(w, elem) * 0.5), FONT_UI_SMALL), txt_single(pal.muted, FONT_UI_SMALL))
			}
			uit_kids(w, n, ctx)
		}
	case .Toggle:
		d := uit_decl(w, n, .Row)
		d.layout.childGap = pu(6)
		d.layout.childAlignment = {y = .Center}
		if n.layout.h.kind == .Fit && n.layout.h.min == 0 do d.layout.sizing.height = clay.SizingFit({min = px(UIT_ROW_H)})
		ring(&d, focused, pal)
		d.backgroundColor = cc(uit_over(to_rgba(d.backgroundColor), uit_wash(w, n)))
		on := .Selected in n.flags
		uit_item(w, i, ctx, elem, event = ev, hit = hit, focus = focusable)
		if clay.UI(elem)(d) {
			track := on ? pal.accent : uit_over(pal.line, with_alpha(pal.muted, 0.25))
			if clay.UI()({
				layout = {sizing = {clay.SizingFixed(px(26)), clay.SizingFixed(px(14))}, padding = {on ? pu(14) : pu(2), 0, pu(2), 0}},
				backgroundColor = cc(.Disabled in n.flags ? with_alpha(track, 0.5) : track),
				cornerRadius = clay.CornerRadiusAll(px(8)),
			}) {
				if clay.UI()({layout = {sizing = {clay.SizingFixed(px(10)), clay.SizingFixed(px(10))}}, backgroundColor = cc(on ? pal.on_accent : pal.fg), cornerRadius = clay.CornerRadiusAll(px(6))}) {}
			}
			if label := uit_label(w, n); label != "" && .Clip not_in n.flags do clay.TextDynamic(label, txt_single(ctx.fg, weight))
		}
	case .Field:
		if trusted && ctx.layer == .Modal && .Code in n.flags && .Wrap in n.flags {
			d := uit_decl(w, n, .Column)
			d.layout.padding = {}
			uit_item(w, i, ctx, elem, event = ev, hit = hit, focus = focusable)
			if clay.UI(elem)(d) do uit_editor(w, n, elem, nil)
		} else do uit_field(w, i, ctx, elem, focusable, hit)
	case .Tree_Item:
		d := uit_decl(w, n, .Column)
		bg, pad := to_rgba(d.backgroundColor), d.layout.padding
		d.backgroundColor, d.layout.padding = {}, {}
		uit_item(w, i, ctx, elem, event = ev, hit = hit, focus = focusable)
		uit_clip_kids(w, &d, elem, &ctx)
		if clay.UI(elem)(d) {
			if pad == {} do pad = {pu(SP_2), pu(SP_2), 0, 0}
			ld := clay.ElementDeclaration {
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit({min = px(UIT_ROW_H)})}, padding = pad, childGap = pu(8), childAlignment = {y = .Center}},
				backgroundColor = cc(uit_over(bg, uit_wash(w, n))),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			}
			if d.cornerRadius != {} do ld.cornerRadius = d.cornerRadius
			if edge, ok := uit_sel_edge(t, n, pal.accent); ok do ld.border = {color = cc(edge), width = {left = pu(2)}}
			ring(&ld, focused, pal)
			if clay.UI(uit_elem(s, i, .Label))(ld) {
				if uit_row_offscreen(w, ctx, elem, n) do return
				if n.first_child != 0 do icon(s.collapsed[id] ? .Chevron_Right : .Chevron_Down, pal.muted, ICON_SIZE_SM)
				ic := uit_icon(uiir.str_get(t, n.icon), .Disabled in n.flags)
				if ic != .None do icon(ic, pal.accent, ICON_SIZE_SM)
				room := uit_room(w, elem) - f32(pad.left + pad.right)
				if ic != .None do room -= px(ICON_SIZE_SM + 8)
				label, desc := uit_label(w, n), uiir.str_get(t, n.sem.desc)
				if n.first_child != 0 && desc == "" && n.layout.align == 4 {
					count := 0
					for c := n.first_child; c != 0; c = t.nodes[c].next_sibling do count += 1
					desc = fmt.tprintf("%d", count)
				}
				if n.first_child == 0 && desc != "" {
					if ic != .None do room -= px(ICON_SIZE_SM + 8)
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(3)}}) {
						uit_text(clip(label, room, weight), txt_single(pal.fg, weight))
						col := n.style.tone != 0 ? ctx.fg : pal.muted
						if split := strings.index(desc, " · "); split >= 0 && col != pal.muted {
							status := clip(desc[split + len(" · "):], room, FONT_UI_SMALL)
							if clay.UI()({layout = {layoutDirection = .LeftToRight}}) {
								uit_text(clip(desc[:split + len(" · ")], max(0, room - text_w(status, FONT_UI_SMALL)), FONT_UI_SMALL), txt_single(pal.muted, FONT_UI_SMALL))
								uit_text(status, txt_single(col, FONT_UI_SMALL))
							}
						} else do uit_text(clip(desc, room, FONT_UI_SMALL), txt_single(col, FONT_UI_SMALL))
					}
					if ic != .None do icon(.Mark_Idle, ctx.fg, ICON_SIZE_SM)
				} else {
					if n.first_child != 0 do room -= px(ICON_SIZE_SM + 8)
					uit_text(clip(label, room - text_w(desc, FONT_UI_SMALL) - px(16), weight), txt_single(ctx.fg, weight))
					if desc != "" {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {}
						uit_text(desc, txt_single(pal.muted, FONT_UI_SMALL))
					}
				}
			}
			if n.first_child != 0 && !s.collapsed[id] {
				if clay.UI(uit_elem(s, i, .Kids))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {n.layout.align == 4 ? 0 : pu(SP_4), 0, 0, 0}, layoutDirection = .TopToBottom}}) do uit_kids(w, n, ctx)
			}
		}
	case .Dialog:
		uit_dialog(w, i, ctx, elem, trusted)
	case .Tooltip:
		uit_tooltip(w, i, ctx, parent)
	case .Surface:
		d := uit_decl(w, n, nil)
		if n.layout.w.kind == .Fit do d.layout.sizing.width = clay.SizingGrow()
		if n.layout.h.kind == .Fit do d.layout.sizing.height = clay.SizingGrow()
		mirror := .Mirror in n.flags
		if mirror {
			d.layout.childAlignment = {.Center, .Center}
			if d.backgroundColor == {} do d.backgroundColor = cc(pal.rail)
		} else do d.layout.layoutDirection = .TopToBottom // its tab's bars, then its content (pane_chrome.odin)
		w.reg.elements[id] = elem
		layer := ctx.layer == .Chrome ? Layer.Surfaces : ctx.layer
		view := n.surface.view
		instructions := trusted && layer == .Modal && n.surface.kind == .Editor && n.surface.view_kind == 2 && .Mirror not_in n.flags
		if instructions {
			// Settings edits in Atlas's background tab, never the front workspace's pane.
			e := instructions_editor(view)
			view = e != nil ? e.tab_id : 0
		} else if n.surface.view_kind == 2 do view = surface_doc_tab(core.cur_view(), view)
		if view != 0 do surface_place(view, n.surface.kind, id, 0, layer, !mirror)
		uit_item(w, i, ctx, elem, event = ev, hit = hit && !mirror, focus = focusable && !mirror)
		if clay.UI(elem)(d) {
			if mirror {
				if !trusted || n.surface.kind != .Terminal do clay.TextDynamic("Shown in another pane", txt_single(pal.muted, FONT_UI_SMALL))
			}
			// the bars in a box of the surface's own size (a percent box has no content size): they
			// never make the surface wider than its place, even in a split's clipping pane, where a
			// grown child takes its content's size; inside it they shrink to fit as in any box
			if instructions {
				if e := instructions_editor(n.surface.view); e != nil do uit_editor(w, n, elem, e)
			} else if !mirror do if clay.UI()({layout = {sizing = {clay.SizingPercent(1), clay.SizingPercent(1)}, layoutDirection = .TopToBottom}}) do pane_chrome_layout(view)
		}
	case .Native:
		uit_native(w, i, parent)
	}
}

// Draws over on base (source over, straight alpha): a wash keeps its own strength over a
// translucent fill, as the browser layers it.
@(private = "file")
uit_over :: proc(base, over: core.Rgba) -> core.Rgba {
	if over.a == 0 do return base
	if base.a == 0 do return over
	oa, ba := f32(over.a) / 255, f32(base.a) / 255
	a := oa + ba * (1 - oa)
	c: core.Rgba
	for i in 0 ..< 3 do c[i] = u8(math.round((f32(over[i]) * oa + f32(base[i]) * ba * (1 - oa)) / a))
	c.a = u8(math.round(a * 255))
	return c
}

// A tab in a vertical tab list (Settings' rail): it selects a row, not a horizontal tab.
uit_vertical_tab :: proc(t: ^uiir.Tree, n: ^uiir.Node) -> bool {
	p := &t.nodes[n.parent]
	return n.kind == .Tab && p.kind == .Scroll && p.layout.dir != .Row && p.sem.role == 7 // tablist
}

// The selection edge (UI-API.md, "Selection"; web/src/uitree/tokens.ts selEdge is the same rule):
// a selected, enabled node without a border of its own draws a 2 px leading edge when it is a tab
// in a vertical tab list, a tree item, or a button that grows across its row, holds child nodes
// and is not centred. The edge is the area's <area>_accent when the fill is <area>_sel (Dry
// Docks' dock_sel, Atlas's atlas_sel), else the accent.
uit_sel_edge :: proc(t: ^uiir.Tree, n: ^uiir.Node, accent: core.Rgba) -> (core.Rgba, bool) {
	if .Selected not_in n.flags || .Disabled in n.flags || n.style.border != 0 do return {}, false
	edged := n.kind == .Tree_Item || uit_vertical_tab(t, n) || (n.kind == .Button && n.layout.w.kind == .Grow && n.first_child != 0 && n.layout.justify != 2)
	if !edged do return {}, false
	if n.style.bg != 0 && int(n.style.bg) <= len(t.theme.tokens) {
		name := uiir.str_get(t, t.theme.tokens[n.style.bg - 1].name)
		if strings.has_suffix(name, "_sel") && len(name) > 4 {
			want := fmt.tprintf("%s_accent", name[:len(name) - 4])
			for tok, i in t.theme.tokens do if uiir.str_get(t, tok.name) == want {
				if c, ok := ui_tree_token_color(t, uiir.Token(i + 1)); ok do return c, true
			}
		}
	}
	return accent, true
}

@(private = "file")
uit_kids_table :: proc(w: ^Walker, n: ^uiir.Node, ctx: Ctx) {
	if !ctx.row {
		uit_kids(w, n, ctx)
		return
	}
	for c := n.first_child; c != 0; c = w.t.nodes[c].next_sibling {
		cn := &w.t.nodes[c]
		if cn.kind == .Native || .Hidden in cn.flags {
			uit_node(w, c, ctx)
			continue
		}
		// a row: its children are cells
		rc := ctx
		rc.row, rc.cell = false, true
		if !uit_room_for(w, 1) do continue
		if clay.UI(uit_elem(w.s, c, .Row))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
			for cc_ := cn.first_child; cc_ != 0; cc_ = w.t.nodes[cc_].next_sibling do uit_node(w, cc_, rc)
		}
	}
}

// A markdown node as paragraphs (headings bold, code in the mono face), a diff as lines in their
// colours (added, removed, hunk headers).
@(private = "file")
uit_doc :: proc(w: ^Walker, n: ^uiir.Node, ctx: Ctx, room: f32) {
	text := uiir.str_get(w.t, n.text)
	rest := text
	code := false
	for line in strings.split_lines_iterator(&rest) {
		if !uit_room_for(w, 1) do break // an element a line
		l := strings.trim_right(line, "\r")
		col, weight := ctx.fg, u16(WEIGHT_REGULAR)
		if n.kind == .Diff {
			weight = FONT_MONO
			switch {
			case strings.has_prefix(l, "@@"):                                       col = w.pal.accent
			case strings.has_prefix(l, "+") && !strings.has_prefix(l, "+++"):        col = w.pal.ok
			case strings.has_prefix(l, "-") && !strings.has_prefix(l, "---"):        col = w.pal.danger
			case strings.has_prefix(l, "diff ") || strings.has_prefix(l, "index "): col = w.pal.muted
			}
			shown := ui_tree_text_lines(l, room, weight, clip_lines = true)
			clay.TextDynamic(shown == "" ? " " : shown, txt_single(col, weight))
			continue
		}
		if strings.has_prefix(l, "```") {
			code = !code
			continue
		}
		if code {
			uit_text(ui_tree_text_lines(l, room, FONT_MONO, clip_lines = true), txt_single(col, FONT_MONO))
			continue
		}
		if h := strings.trim_left(l, "#"); len(h) < len(l) && len(l) - len(h) <= 6 && strings.has_prefix(h, " ") {
			l, weight = strings.trim_space(h), WEIGHT_BOLD
		}
		if l == "" {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(SP_2))}}}) {}
			continue
		}
		uit_text(ui_tree_text_lines(l, room, weight, wrap = true), txt_wrap(col, weight, ctx.popup_w > 0 ? .Words : .Newlines))
	}
}

@(private = "file")
uit_split :: proc(w: ^Walker, i: u32, ctx_in: Ctx, elem: clay.ElementId) {
	t, s := w.t, w.s
	n := &t.nodes[i]
	ctx := ctx_in
	row := n.layout.dir == .Row
	d := uit_decl(w, n, n.layout.dir)
	if n.layout.w.kind == .Fit do d.layout.sizing.width = clay.SizingGrow()
	if n.layout.h.kind == .Fit do d.layout.sizing.height = clay.SizingGrow()
	// The layout may be narrower than the window in which this ratio was saved.
	// Enforce each pane's minimum for this frame only; widening restores the ratio.
	total := uit_width(w, elem, wrap = true, vertical = !row)
	ratio := uit_split_clamp(t, n, uit_split_ratio(s, i, total), total, 0)
	uit_item(w, i, ctx, elem)
	handle := uit_elem(s, i, .Split)
	if clay.UI(elem)(d) {
		first := n.first_child
		if first == 0 do return
		pane := clay.Sizing{clay.SizingPercent(ratio), clay.SizingGrow()}
		if !row do pane = {clay.SizingGrow(), clay.SizingPercent(ratio)}
		if clay.UI(uit_elem(s, i, .Pane))({layout = {sizing = pane, layoutDirection = .TopToBottom}, clip = {horizontal = true, vertical = true}}) {
			pc := ctx
			pc.clip = uit_clip_push(s, uit_elem(s, i, .Pane), ctx.clip)
			uit_node(w, first, pc)
		}
		if t.nodes[first].next_sibling == 0 do return
		hs := row ? clay.Sizing{clay.SizingFixed(px(UIT_SPLIT_HANDLE)), clay.SizingGrow()} : clay.Sizing{clay.SizingGrow(), clay.SizingFixed(px(UIT_SPLIT_HANDLE))}
		on := s.focused == n.id || s.drag == n.id || s.hover == n.id
		if clay.UI(handle)({layout = {sizing = hs}, backgroundColor = cc(on ? w.pal.accent : w.pal.line)}) {}
		uit_item(w, i, ctx, handle, role = .Split_Handle, hit = true, focus = true)
		if clay.UI(uit_elem(s, i, .Rest))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = row ? .LeftToRight : .TopToBottom}, clip = {horizontal = true, vertical = true}}) {
			pc := ctx
			pc.clip = uit_clip_push(s, uit_elem(s, i, .Rest), ctx.clip)
			for c := t.nodes[first].next_sibling; c != 0; c = t.nodes[c].next_sibling do uit_node(w, c, pc)
		}
	}
}

// The first side's share its children's grow weights give (along the split's axis, else across;
// 0.5 when they give none): the core's ratio, which the bundled root writes as the two sides' weights.
uit_grow_ratio :: proc(t: ^uiir.Tree, i: u32, span: f32 = 0) -> f32 {
	row := t.nodes[i].layout.dir == .Row
	first, total := f32(0), f32(0)
	for c := t.nodes[i].first_child; c != 0; c = t.nodes[c].next_sibling {
		l := t.nodes[c].layout
		main, cross := row ? l.w : l.h, row ? l.h : l.w
		g := main.kind == .Grow ? main.v : cross.kind == .Grow ? cross.v : 0
		if (main.kind == .Grow || cross.kind == .Grow) && g <= 0 do g = 1
		if c == t.nodes[i].first_child do first = g
		total += g
	}
	// The Bridge's first weight is the preferred width. Cap only its
	// automatic share, not a live drag past the previous preference.
	if span > 0 && uit_trusted(t, &t.nodes[i]) && uiir.str_get(t, t.nodes[i].key) == "rail:left" do total = max(total, span / px(1))
	r := total > 0 && first > 0 ? first / total : 0.5
	return r != r ? 0.5 : clamp(r, 0.05, 0.95)
}

// Split i's ratio as shown: the hand's (a drag, a key) while its children's grow weights stay what
// they were when it was set; once they move (the drag's set_split came back from the core, an
// equalize, another window), or a view newer than the one it was committed at comes with the same
// weights (the core refused it, or it changed nothing), the weights' share again.
uit_split_ratio :: proc(s: ^UI_Tree_State, i: u32, span: f32 = 0) -> f32 {
	key := uit_split_key(s.tree.nodes[i])
	if r, ok := s.splits[key]; ok {
		g := uit_grow_ratio(s.tree, i)
		rev, sent := s.split_sent[key]
		settled := sent && s.tree.view_rev > rev
		if b, has := s.split_base[key]; (!has || b == g) && !settled do return r
		delete_key(&s.splits, key)
		delete_key(&s.split_base, key)
		delete_key(&s.split_sent, key)
	}
	return uit_grow_ratio(s.tree, i, span)
}

// The hand let go of split i (a drag's release, a key, a double-click): its Change, the ratio as
// its value, when it has one (the bundled root's panes: set_split).
@(private = "file")
uit_split_commit :: proc(s: ^UI_Tree_State, i: u32) {
	if s.tree.nodes[i].events[.Change] == 0 do return
	if uit_dispatch(s, i, .Change, fmt.tprintf("%.5f", uit_split_ratio(s, i))) { // (the core's per_100k)
		s.split_sent[uit_split_key(s.tree.nodes[i])] = s.tree.view_rev
	}
}

@(private = "file")
uit_split_clamp :: proc(t: ^uiir.Tree, n: ^uiir.Node, ratio, total, limit: f32) -> f32 {
	lo, hi := limit, 1 - limit
	if total > 0 && n.first_child != 0 {
		first := &t.nodes[n.first_child]
		if first.next_sibling != 0 {
			a, b := first.layout, t.nodes[first.next_sibling].layout
			row := n.layout.dir == .Row
			lo = max(lo, px(max(UIT_SPLIT_MIN, row ? a.w.min : a.h.min)) / total)
			hi = min(hi, 1 - (px(max(UIT_SPLIT_MIN, row ? b.w.min : b.h.min)) + px(UIT_SPLIT_HANDLE)) / total)
		}
	}
	if lo > hi do return 0.5
	return clamp(ratio != ratio ? 0.5 : ratio, lo, hi)
}

// Drags and keys also constrain the stored share to [0.1, 0.9].
@(private = "file")
uit_split_set :: proc(s: ^UI_Tree_State, i: u32, r: f32) {
	t := s.tree
	n := &t.nodes[i]
	s.split_base[uit_split_key(n^)] = uit_grow_ratio(t, i)
	delete_key(&s.split_sent, uit_split_key(n^)) // the hand's again: kept until it commits
	b := clay.GetElementData(uit_elem(s, i))
	total := !b.found ? 0 : n.layout.dir == .Row ? b.boundingBox.width : b.boundingBox.height
	s.splits[uit_split_key(n^)] = uit_split_clamp(t, n, r, total, 0.1)
	s.last_bounds = {}
}

@(private = "file")
uit_field_metrics :: proc(t: ^uiir.Tree, n: ^uiir.Node) -> (Font_Kind, f32) {
	if .Wrap in n.flags && .Code in n.flags do return .Mono, f32(pu(23))
	return .UI, text_line_height(.UI)
}

// Byte spans for both drawing and hit testing. Unlike a label, an editable line must keep its
// indentation, spaces at soft breaks and the empty row after a final newline.
@(private = "file")
uit_field_rows :: proc(text: string, room: f32, kind: Font_Kind) -> [][2]int {
	if room <= 0 do return make([][2]int, 1, context.temp_allocator)
	rows := make([dynamic][2]int, context.temp_allocator)
	lo := 0
	for len(rows) < UIT_MAX_LINES {
		win := uit_fit_window(text[lo:], room)
		if nl := strings.index_byte(win, '\n'); nl >= 0 do win = win[:nl]
		uit_fit_bytes += len(win)
		cut := text_fit(win, room, kind)
		if cut < len(win) {
			if space := strings.last_index_byte(win[:cut], ' '); space >= 0 do cut = space + 1
			if cut == 0 do _, cut = utf8.decode_rune_in_string(win)
		}
		hi := lo + cut
		append(&rows, [2]int{lo, hi})
		if hi == len(text) do break
		lo = hi
		if text[lo] == '\n' do lo += 1
	}
	return rows[:]
}

uit_editor_get :: proc(m: Embedded_Editor) -> ^Editor {
	return m.draft != nil ? m.draft : instructions_editor(m.doc)
}

@(private = "file")
uit_editor_release :: proc(m: ^Embedded_Editor) {
	context.allocator = runtime.heap_allocator()
	if e := uit_editor_get(m^); e != nil {
		if target, ok := menu.target.(Menu_Editor); ok && target.embedded == e do menu_close()
		ed_outline_close_for(e)
		if m.draft != nil do editor_free(e)
		else {
			if e.bar != .None do close_bar(e)
			md_view_free(e.modal_preview)
			e.modal_node, e.modal_preview, e.modal_focus, e.wrap_initialized = 0, nil, "", false
		}
	}
	m^ = {}
}

uit_editors_clear :: proc(s: ^UI_Tree_State) {
	for _, &m in s.embedded do uit_editor_release(&m)
	clear(&s.embedded)
}

@(private = "file")
uit_editor :: proc(w: ^Walker, n: ^uiir.Node, elem: clay.ElementId, doc: ^Editor) {
	context.allocator = runtime.heap_allocator()
	s := w.s
	if n.id not_in s.embedded do s.embedded[n.id] = {}
	m := &s.embedded[n.id]
	if m.doc != n.surface.view do uit_editor_release(m)
	m.doc, m.seen = n.surface.view, true
	e := doc
	if e == nil {
		text := uiir.str_get(w.t, n.text)
		e = m.draft
		// A Lua-side refresh wins. Never undo across two file snapshots.
		if e == nil || tb_slice(&e.buf, 0, tb_len(&e.buf), &e.scratch) != text {
			cursor, wrap := 0, true
			if e != nil {
				cursor, wrap = uit_snap(text, min(e.cursor, len(text))), e.wrap
				uit_editor_release(m)
			}
			e = new(Editor)
			e^ = {view = .File, cursor = cursor, anchor = cursor, mc_search_pos = -1, goal_col = -1, follow = true, wrap = wrap, wrap_initialized = true}
			tb_init(&e.buf, transmute([]u8)strings.clone(text))
			syntax_open(&e.sx, language_by_name("markdown"), &e.buf)
			detect_format(e)
			m.draft, m.seen = e, true
		}
		e.readonly = .Disabled in n.flags || n.events[.Change] == 0
	}
	editor_embedded_layout(e, u64(n.id), uit_room(w, elem, true))
}

@(private = "file")
uit_field :: proc(w: ^Walker, i: u32, ctx: Ctx, elem: clay.ElementId, focusable, hit: bool) {
	t, s := w.t, w.s
	n := &t.nodes[i]
	id := n.id
	pal := w.pal
	multi := .Wrap in n.flags
	kind, lh := uit_field_metrics(t, n)
	source := kind == .Mono
	focused := s.focused == id && .Disabled not_in n.flags
	d := uit_decl(w, n, .Row)
	if n.layout.h.kind == .Fit && n.layout.h.min == 0 do d.layout.sizing.height = clay.SizingFit({min = px(32)})
	if d.layout.padding == {} do d.layout.padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}
	d.layout.childAlignment = {y = multi ? .Top : .Center}
	if d.backgroundColor == {} do d.backgroundColor = cc(pal.field)
	if source {
		d.layout.padding.left, d.layout.padding.right = 0, pu(16)
		d.layout.childGap = pu(8)
		if focused && s.keyboard_focus do d.border = {color = cc(with_alpha(pal.accent, 0.33)), width = clay.BorderOutside(pu(1))}
	} else {
		ring := focused && s.keyboard_focus
		if ring || d.border.width == {} do d.border = {color = cc(ring ? pal.focus : pal.strong), width = clay.BorderOutside(pu(ring ? 2 : 1))}
		if d.cornerRadius == {} do d.cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD))
	}
	text := uiir.str_get(t, n.text)
	cursor := len(text)
	marked := ""
	if f, ok := &s.fields[id]; ok {
		text = tf_text(&f.field)
		cursor = f.field.cursor
		if focused && len(s.marked) > 0 {
			marked = string(s.marked[:])
			shown, lo, _ := tf_display(&f.field, marked)
			text, cursor = shown, lo + clamp(s.ime_caret, 0, len(marked))
		}
	}
	room := uit_room(w, elem, multi) - f32(d.layout.padding.left + d.layout.padding.right)
	ic := uit_icon(uiir.str_get(t, n.icon), .Disabled in n.flags)
	if ic != .None {
		d.layout.childGap = pu(7)
		room -= px(ICON_SIZE_SM + 7)
	}
	if source do room -= px(44) + f32(d.layout.childGap)
	cx, cy, scroll_x := f32(0), f32(0), f32(0)
	cursor = uit_snap(text, cursor)
	shown, gutter := text, ""
	body_h := clay.SizingFit()
	if multi {
		rows := uit_field_rows(text, room, kind)
		body_h = clay.SizingFixed(f32(len(rows)) * lh)
		body := strings.builder_make(context.temp_allocator)
		numbers := strings.builder_make(context.temp_allocator)
		line := 0
		for span, j in rows {
			if j > 0 {
				strings.write_byte(&body, '\n')
				if source do strings.write_byte(&numbers, '\n')
			}
			if source && (span.x == 0 || text[span.x - 1] == '\n') {
				line += 1
				strings.write_int(&numbers, line)
			}
			row := text[span.x:span.y]
			if j == UIT_MAX_LINES - 1 && span.y < len(text) do row = clip(strings.concatenate({row, "…"}, context.temp_allocator), room, u16(kind))
			strings.write_string(&body, row)
			if focused && span.x <= cursor && cursor <= span.y {
				cx = text_w(text[span.x:cursor], u16(kind))
				cy = (f32(j) + 0.5) * lh
			}
		}
		shown, gutter = strings.to_string(body), strings.to_string(numbers)
	} else if focused {
		cx = text_w(text[:cursor])
		scroll_x = max(0, cx - (room - px(CARET_W + 4)))
	}
	d.clip = {horizontal = true, vertical = true, childOffset = {-scroll_x, 0}}
	text_elem := uit_elem(s, i, .Text)
	it := uit_item(w, i, ctx, elem, event = n.events[.Submit], hit = hit, focus = focusable)
	it.text = text_elem
	if clay.UI(elem)(d) {
		if ic != .None do icon(ic, pal.muted, ICON_SIZE_SM)
		if source {
			if clay.UI(uit_elem(s, i, .Label))({layout = {sizing = {clay.SizingFixed(px(44)), body_h}, padding = {right = pu(8)}, childAlignment = {x = .Right}}}) {
				cfg := txt_wrap(pal.muted, FONT_MONO, align = .Right)
				cfg.lineHeight = u16(lh)
				uit_text(gutter, cfg)
			}
		}
		if clay.UI(text_elem)({layout = {sizing = {multi ? clay.SizingGrow() : clay.SizingFit(), body_h}}}) {
			if multi {
				cfg := txt_wrap(ctx.fg, u16(kind))
				cfg.lineHeight = u16(lh)
				if text == "" {
					cfg.textColor = cc(pal.muted)
					shown = clip(uiir.str_get(t, n.sem.desc), room, u16(kind))
				}
				uit_text(shown, cfg)
			} else if text == "" {
				if ph := uiir.str_get(t, n.sem.desc); ph != "" do uit_text(clip(ph, room), txt_single(pal.muted))
			} else {
				clay.TextDynamic(text, txt_single(ctx.fg))
			}
			if focused {
				if clay.UI(uit_elem(s, i, .Caret))({layout = {sizing = {clay.SizingFixed(px(CARET_W)), clay.SizingFixed(px(16))}}, backgroundColor = cc(pal.accent), floating = {attachTo = .Parent, attachment = {.LeftCenter, multi ? .LeftTop : .LeftCenter}, offset = {cx, cy}, zIndex = i16(ctx.layer), clipTo = .AttachedParent}}) {}
			}
		}
	}
}

ui_tree_close_id :: proc(dialog: uiir.Node_Id) -> uiir.Node_Id {return uiir.node_id_make("deckhand.uit.close", dialog, "")}

@(private = "file")
uit_dismissible :: proc(n: ^uiir.Node) -> bool {
	return n.events[.Toggle] != 0 && .No_Dismiss not_in n.flags && .Disabled not_in n.flags
}

@(private = "file")
uit_dialog :: proc(w: ^Walker, i: u32, ctx_in: Ctx, elem: clay.ElementId, trusted: bool, inline_page := false) {
	t, s := w.t, w.s
	n := &t.nodes[i]
	id := n.id
	pal := w.pal
	ctx := ctx_in
	// A bundled detail page can take its parent's modal layer while the
	// parent stays mounted. Don't cross another modal or a provider boundary.
	if trusted && .Modal in n.flags {
		for j := n.first_child; j != 0; {
			child := &t.nodes[j]
			if uit_trusted(t, child) && .Hidden not_in child.flags {
				if child.kind == .Dialog && .Modal in child.flags && .Replace_Parent in child.flags {
					uit_node(w, j, ctx_in)
					return
				}
				if child.kind != .Dialog && child.first_child != 0 {j = child.first_child; continue}
			}
			for j != i && t.nodes[j].next_sibling == 0 do j = t.nodes[j].parent
			if j == i do break
			j = t.nodes[j].next_sibling
		}
	}
	// only a bundled provider's dialog is modal: another's floats under every host modal layer
	modal := trusted && .Modal in n.flags
	layer := modal ? Layer.Modal : ctx.modal != 0 ? Layer.Modal_Popover : Layer.Popover
	z := i16(layer)
	scrim_node := uiir.node_id_make("deckhand.uit.scrim", id, "")
	scrim_elem := uit_elem(s, i, .Scrim)
	w.reg.elements[id] = elem
	if modal && !inline_page do w.reg.elements[scrim_node] = scrim_elem
	layer_open(layer, id, modal, modal && !inline_page, blocks_below = modal)
	defer layer_close()
	if inline_page {
		s.top_modal, s.popup, s.inline_modal = id, 0, id
		ctx.owner, ctx.layer, ctx.dialog, ctx.modal = id, layer, id, id
		ctx.group, ctx.nav, ctx.dir = 0, 0, .Column
		d := uit_decl(w, n, .Column)
		d.layout.sizing = {clay.SizingGrow(), clay.SizingGrow()}
		// a column's cross axis, as the page asks (uit_decl aligns rows and columns only)
		ax := [6]clay.LayoutAlignmentX{.Left, .Left, .Center, .Right, .Left, .Left}
		d.layout.childAlignment.x = ax[min(int(n.layout.align), 5)]
		// The registry needs the owner's own paint command to attach hits.
		if d.backgroundColor == {} do d.backgroundColor = cc(pal.bg)
		d.floating = {attachTo = .Parent, zIndex = z, clipTo = .AttachedParent}
		ctx.popup_w = uit_room(w, elem)
		uit_item(w, i, ctx, elem, hit = true)
		if clay.UI(elem)(d) {
			ctx.clip = uit_clip_push(s, elem, ctx.clip)
			uit_kids(w, n, ctx)
		}
		return
	}
	if modal {
		layer_claim(scrim_node)
		if clay.UI(scrim_elem)({
			layout = {sizing = {clay.SizingFixed(w.win.z), clay.SizingFixed(w.win.w)}},
			backgroundColor = cc(pal.scrim),
			floating = {attachTo = .Root, offset = {w.win.x, w.win.y}, zIndex = z},
		}) {}
		s.top_modal, s.popup = id, 0
	} else if ctx.modal == s.top_modal && (trusted || s.popup == 0 || !uit_trusted(t, &t.nodes[s.items[s.popup].index])) {
		s.popup = id
	}
	ctx.owner, ctx.layer, ctx.clip, ctx.dialog = id, layer, -1, id
	ctx.group, ctx.nav = 0, 0
	if modal do ctx.modal = id
	d := uit_decl(w, n, .Column)
	// within the window (8 px aside, 16 above and below); another provider's below the host's tab
	// strip and confirmation bar, 128 px of the window's height kept clear (uitree.css)
	maxw, maxh := max(w.win.z - px(16), 0), max(w.win.w - px(32), 0)
	top := f32(0)
	if !trusted {
		// the chrome's flow (ui.odin): tab strip, quit notice, confirmation bar; and the bar's
		// laid-out bottom (last frame's) when it is there
		bar_bottom := f32(0)
		if bar := clay.GetElementData(clay.ID("confirm_bar")); bar.found do bar_bottom = bar.boundingBox.y + bar.boundingBox.height - w.win.y + px(SP_2)
		top = max(px(UIT_MOD_DIALOG_TOP), px(TAB_STRIP_H) + quit_notice_h() + confirm_bar_h() + px(SP_2), bar_bottom)
		maxh = max(w.win.w - top - px(UIT_MOD_DIALOG_BOTTOM), 0)
	}
	cap :: proc(a: clay.SizingAxis, least, hi: f32) -> clay.SizingAxis {
		if a.type == .Fixed do return clay.SizingFixed(min(a.constraints.sizeMinMax.min, hi))
		if a.type == .Grow {
			// Settings grows to the available height, up to its design maximum.
			limit := a.constraints.sizeMinMax.max
			return clay.SizingFixed(limit > 0 ? min(limit, hi) : hi)
		}
		lo := least
		if a.type != .Percent do lo = max(lo, a.constraints.sizeMinMax.min)
		return clay.SizingFit({min = min(lo, hi), max = hi})
	}
	// a grown dialog (Settings) is the window's height, its own scrolls inside: it never scrolls as a
	// whole (Clay would not fit its children to it then: they would run past its bottom)
	grown := d.layout.sizing.height.type == .Grow
	d.layout.sizing = {cap(d.layout.sizing.width, px(420), maxw), cap(d.layout.sizing.height, 0, maxh)}
	if d.layout.padding == {} do d.layout.padding = {pu(16), pu(16), pu(16), pu(16)}
	ctx.popup_w = uit_popup_room(maxw, d)
	if d.layout.childGap == 0 do d.layout.childGap = pu(10)
	if d.backgroundColor == {} do d.backgroundColor = cc(pal.overlay)
	if d.border.width == {} do d.border = {color = cc(pal.strong), width = clay.BorderOutside(pu(1))}
	if d.cornerRadius == {} do d.cornerRadius = clay.CornerRadiusAll(px(14))
	off := s.scroll[id]
	// A body with its own scroll must shrink before the dialog. Clipping the
	// whole dialog here tells Clay to leave overflowing children at full height.
	for c := n.first_child; c != 0; c = t.nodes[c].next_sibling {
		child := &t.nodes[c]
		if child.kind == .Scroll && child.next_sibling != 0 && child.layout.h.kind != .Fixed && .Hidden not_in child.flags do grown = true
	}
	if !grown do d.clip = {vertical = true, childOffset = {0, -off.y}}
	d.floating = {attachTo = .Root, attachment = {.CenterCenter, .CenterCenter}, zIndex = z}
	if !trusted do d.floating = {attachTo = .Root, attachment = {.CenterTop, .CenterTop}, offset = {0, w.win.y + top}, zIndex = z}
	if .End_Sheet in n.flags && t.profile == uilua.PROFILE_DESKTOP {
		width := f32(380)
		switch n.layout.w.kind {
		case .Fit:
		case .Fixed: width = n.layout.w.v
		case .Grow: width = w.win.z / px(1)
		case .Percent: width = w.win.z * n.layout.w.v / (100 * px(1))
		}
		if n.layout.w.max > 0 do width = min(width, n.layout.w.max)
		wid := min(w.win.z, px(max(n.layout.w.min, width)))
		if trusted do maxh = w.win.w
		d.layout.sizing = {clay.SizingFixed(wid), clay.SizingFixed(maxh)}
		ctx.popup_w = uit_popup_room(wid, d)
		d.cornerRadius = {}
		x := w.win.x + w.win.z - wid
		if id not_in s.sheet_started do s.sheet_started[id] = time.tick_now()
		if dur := min(pal.motion[2], 200*time.Millisecond); !s.reduce_motion && dur > 0 {
			t := f32(time.duration_seconds(time.tick_since(s.sheet_started[id])) / time.duration_seconds(dur))
			if t < 1 {
				x += px(24) * (1-t) * (1-t) * (1-t)
				s.animating = true
			}
		}
		d.floating = {attachTo = .Root, offset = {x, w.win.y + top}, zIndex = z}
		if clay.UI()({
			layout = {sizing = d.layout.sizing}, backgroundColor = cc(pal.shadow),
			floating = {attachTo = .Root, offset = {x - px(SP_2), w.win.y + top}, zIndex = z},
		}) {}
	} else if modal {
		// A floating decoration, never part of the hit tree or the dialog's sizing.
		// Clay has no blur: stacked, widening, fading layers read as a soft shadow.
		if prev := clay.GetElementData(elem); prev.found {
			box := prev.boundingBox
			spread := [4]f32{2, 8, 18, 32}
			fade := [4]f32{0.55, 0.3, 0.16, 0.08}
			for k in 0 ..< 4 {
				c := pal.shadow
				c.a = u8(f32(c.a) * fade[k] * 1.6)
				if clay.UI()({
					layout = {sizing = {clay.SizingFixed(box.width + px(spread[k])), clay.SizingFixed(box.height + px(spread[k]))}},
					backgroundColor = cc(c), cornerRadius = clay.CornerRadiusAll(px(14 + spread[k] / 2)),
					// from the dialog's own box: a user or mod dialog is placed top-centre, not centred
					floating = {attachTo = .Root, offset = {box.x - px(spread[k]) / 2, box.y - px(spread[k]) / 2 + px(4 + spread[k] / 3)}, zIndex = z},
				}) {}
			}
		}
	}
	uit_item(w, i, ctx, elem, role = .Scroll, hit = true)
	if clay.UI(elem)(d) {
		ctx.clip = uit_clip_push(s, elem, -1)
		title := uiir.str_get(t, n.text)
		first := n.first_child
		if uit_dismissible(n) {
			// Keep the corner in the layout, even without a title: it can never cover a field.
			close := ui_tree_close_id(id)
			button := uit_elem(s, i, .Label)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childAlignment = {y = .Center}}}) {
				// A custom header (Settings, Chats) shares the row rather than adding an empty title bar.
				if title == "" && first != 0 && t.nodes[first].kind == .Row && t.nodes[first].layout.w.kind == .Fit {
					uit_node(w, first, ctx)
					first = t.nodes[first].next_sibling
				} else {
					room := max(0, uit_room(w, elem) - f32(d.layout.padding.left + d.layout.padding.right) - px(36))
					uit_text(uit_clip(title, room, WEIGHT_HEADER), txt_single(ctx.fg, WEIGHT_HEADER))
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {}
				}
				bd := clay.ElementDeclaration{
					layout = {sizing = {clay.SizingFixed(px(30)), clay.SizingFixed(px(30))}, childAlignment = {x = .Center, y = .Center}},
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
				}
				if s.hover == close do bd.backgroundColor = cc(s.active == close ? pal.pressed : pal.hover)
				if s.keyboard_focus && s.focused == close do bd.border = {color = cc(pal.focus), width = clay.BorderOutside(pu(2))}
				if clay.UI(button)(bd) do icon(.Close, ctx.fg, ICON_SIZE_SM)
			}
			ctx.igroup, ctx.inav = 0, 0
			uit_item(w, i, ctx, button, role = .Close, event = n.events[.Toggle], hit = true, focus = true, id = close)
			if uit_tipped(s, close) && uit_room_for(w, 2) {
				uit_offer_tip(w, close, {button, uit_elem(s, i, .Text), close, "Close (Esc)", trusted})
			}
		} else do uit_text(title, txt_single(ctx.fg, WEIGHT_HEADER))
		for c := first; c != 0; c = t.nodes[c].next_sibling do uit_node(w, c, ctx)
		uit_bars(w, id, elem, ctx.clip, z)
	}
}

@(private = "file")
uit_tipped :: proc(s: ^UI_Tree_State, id: uiir.Node_Id) -> bool {
	return s.focused == id && s.keyboard_focus || s.hover == id && s.tip_since == {}
}

@(private = "file")
uit_tooltip :: proc(w: ^Walker, i: u32, ctx: Ctx, parent: Ctx) {
	t, s := w.t, w.s
	n := &t.nodes[i]
	host_i := n.parent
	if host_i == 0 do return
	host := t.nodes[host_i].id
	// shown while its parent is hovered or focused
	if !uit_tipped(s, host) do return
	hit, ok := s.items[host]
	if !ok do return
	uit_offer_tip(w, host, {hit.elem, uit_elem(s, i), n.id, uiir.str_get(t, n.text), uit_trusted(t, n)})
}

@(private = "file")
uit_offer_tip :: proc(w: ^Walker, host: uiir.Node_Id, tip: UIT_Tip) {
	if host == w.s.hover && w.s.tip_since == {} do w.hover_tip = tip
	else do w.focus_tip = tip
}

@(private = "file")
uit_show_tip :: proc(w: ^Walker, tip: UIT_Tip) {
	id, elem, text, trusted := tip.id, tip.elem, tip.text, tip.trusted
	b := clay.GetElementData(tip.anchor)
	if !b.found || text == "" do return
	pref_w := min(text_w(text, FONT_UI_SMALL) + px(2 * SP_2) + 1, px(280))
	p := place_popover({b.boundingBox.x, b.boundingBox.y, b.boundingBox.width, b.boundingBox.height}, pref_w, px(26), w.win.z, w.win.w)
	w.reg.elements[id] = elem
	// a bundled tooltip on the Tooltip layer; another's on the Popover one's floor, under the host's
	// popovers and every host modal and prompt (and not shown while one is open: uit_node)
	layer, z := Layer.Tooltip, i16(Layer.Tooltip)
	if !trusted do layer, z = .Popover, i16(Layer.Popover)
	layer_open(layer, id, false, false)
	defer layer_close()
	if clay.UI(elem)({
		layout = {sizing = {clay.SizingFit({max = p.w}), clay.SizingFit({max = px(UIT_TIP_MAX_H)})}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
		backgroundColor = cc(w.host.pop),
		border = {color = cc(w.host.line), width = clay.BorderOutside(pu(1))},
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		clip = {horizontal = true, vertical = true},
		floating = {attachTo = .Root, offset = {w.win.x + p.x, w.win.y + p.y}, zIndex = z, pointerCaptureMode = .Passthrough},
	}) {
		uit_text(ui_tree_text_lines(text, p.w - px(2 * SP_2), FONT_UI_SMALL, wrap = true, max_lines = UIT_TIP_MAX_LINES), txt_wrap(w.host.fg, FONT_UI_SMALL, .Newlines))
	}
}

// The words a protected native shows are the host's (Renderer.tsx NATIVE_TEXT).
UIT_NATIVE_APPROVAL :: "Approval needed"
UIT_NATIVE_APPROVAL_NOTE :: "Review it in Deckhand’s confirmation bar. Nothing here approves it for you."
UIT_NATIVE_ATTENTION :: "Needs you"
UIT_NATIVE_RECOVERY :: "This part of the interface could not be shown"
UIT_NATIVE_RELOAD :: "Reload interface"

// The id of a recovery notice's reload button.
ui_tree_recover_id :: proc(native: uiir.Node_Id) -> uiir.Node_Id {return uiir.node_id_make("deckhand.uit.recover", native, "")}

// What an origin label says: for "tab:<id>" (its ref), the tab's own origin (a mod's card opened
// a browser tab: "Opened by mod <name>"; else "", drawn as nothing); without one, the provider that
// placed it. Never the node's words: a tree says where the label goes, not what it says.
uit_origin_text :: proc(t: ^uiir.Tree, n: ^uiir.Node) -> string {
	ref := uiir.str_get(t, n.text)
	if strings.has_prefix(ref, "tab:") {
		id, ok := strconv.parse_u64(ref[len("tab:"):], 10)
		if !ok do return ""
		_, tab, _ := find_tab(id)
		if tab == nil do return ""
		bt, is := tab.kind.(core.Browser_Tab)
		if !is || bt.opened_by_mod == "" do return ""
		return fmt.tprintf("Opened by mod %s", bt.opened_by_name != "" ? bt.opened_by_name : bt.opened_by_mod)
	}
	prov := int(n.provider) < len(t.providers) ? uiir.str_get(t, t.providers[n.provider].id) : "Deckhand"
	return fmt.tprintf("From %s", prov)
}

// A protected native, in the host's palette and words; nothing of the node but its kind, its
// provider (an origin's name) and a recovery's own detail (bundled only: uiir_check).
@(private = "file")
uit_native :: proc(w: ^Walker, i: u32, ctx: Ctx) {
	t := w.t
	n := &t.nodes[i]
	if uit_host_hidden(t, n) || !uit_room_for(w) do return
	// An origin label placed for a tab ("tab:<id>", the bundled tab strip's) says who opened it
	// from the tab's own record: "Opened by mod <name>" (mod_open.odin), or nothing at all.
	origin := ""
	if n.native == .Origin_Label {
		origin = uit_origin_text(t, n)
		if origin == "" do return
	}
	ctx := ctx
	ctx.igroup, ctx.inav = ctx.group, ctx.nav
	h := w.host
	elem := uit_elem(w.s, i)
	uit_item(w, i, ctx, elem)
	edge := h.line
	#partial switch n.native {
	case .Approval:  edge = h.warn
	case .Attention: edge = h.accent
	case .Recovery:  edge = h.danger
	}
	if n.native == .Origin_Label {
		if clay.UI(elem)({
			layout = {sizing = {clay.SizingFit(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(2), pu(2)}},
			backgroundColor = cc(h.pop),
			border = {color = cc(h.line), width = clay.BorderOutside(pu(1))},
			cornerRadius = clay.CornerRadiusAll(px(9)),
		}) {
			clay.TextDynamic(origin, txt_single(h.muted, FONT_UI_SMALL))
		}
		return
	}
	if clay.UI(uit_elem(w.s, i, .Native))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(6))}}) {
		if clay.UI(elem)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(10), pu(10)}, childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(h.pop),
			border = {color = cc(edge), width = clay.BorderOutside(pu(1))},
			cornerRadius = clay.CornerRadiusAll(px(10)),
		}) {
			// The native card sits inside a padded wrapper of its own.
			room := ctx.popup_w > 0 ? ctx.popup_w - 2 * f32(pu(6)) : uit_room(w, elem, n.native != .Attention)
			room = max(room - px(2 * SP_3), px(80))
			mode: clay.TextWrapMode = ctx.popup_w > 0 ? .Words : .Newlines
			#partial switch n.native {
			case .Approval:
				clay.TextDynamic(UIT_NATIVE_APPROVAL, txt_single(h.fg, WEIGHT_HEADER))
				clay.TextDynamic(ui_tree_text_lines(UIT_NATIVE_APPROVAL_NOTE, room, wrap = true), txt_wrap(h.muted, WEIGHT_REGULAR, mode))
			case .Attention:
				clay.TextDynamic(UIT_NATIVE_ATTENTION, txt_single(h.muted))
			case .Recovery:
				title := uiir.str_get(t, n.text)
				if title == "" do title = UIT_NATIVE_RECOVERY
				clay.TextDynamic(ui_tree_text_lines(title, room, WEIGHT_HEADER, wrap = true), txt_wrap(h.fg, WEIGHT_HEADER, mode))
				rid := ui_tree_recover_id(n.id)
				belem := uit_elem(w.s, i, .Reload)
				uit_item(w, i, ctx, belem, role = .Recover, hit = true, focus = true, id = rid)
				bd := clay.ElementDeclaration {
					layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(UIT_ROW_H))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childAlignment = {y = .Center}},
					backgroundColor = cc(h.rail),
					border = {color = cc(w.s.focused == rid ? h.accent : h.line), width = clay.BorderOutside(pu(w.s.focused == rid ? 2 : 1))},
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
				}
				if clay.UI(belem)(bd) do clay.TextDynamic(UIT_NATIVE_RELOAD, txt_single(h.fg))
			}
		}
	}
}

// Clay text, none for "" (Clay is never given an empty text element).
@(private = "file")
uit_text :: proc(s: string, cfg: clay.TextElementConfig) {
	if s != "" do clay.TextDynamic(s, cfg)
}

// ---- after the layout ----

uit_box :: proc(e: clay.ElementId) -> (r: [4]f32, ok: bool) {
	d := clay.GetElementData(e)
	if !d.found do return {}, false
	b := d.boundingBox
	return {b.x, b.y, b.width, b.height}, true
}

uit_meet :: proc(a, b: [4]f32) -> [4]f32 {
	x0, y0 := max(a.x, b.x), max(a.y, b.y)
	x1, y1 := min(a.x + a.z, b.x + b.z), min(a.y + a.w, b.y + b.w)
	return {x0, y0, max(x1 - x0, 0), max(y1 - y0, 0)}
}

// Reveal a keyboard target in its nearest scroll container, not the whole dialog.
@(private = "file")
uit_reveal :: proc(s: ^UI_Tree_State, index: u32, box: [4]f32) {
	for p := s.tree.nodes[index].parent; p != 0; p = s.tree.nodes[p].parent {
		id := s.tree.nodes[p].id
		sc := s.items[id]
		if sc.role != .Scroll do continue
		view, ok := uit_box(sc.elem)
		if !ok || view.w <= 0 do return
		delta := min(box.y - view.y, 0) + max(box.y + box.w - view.y - view.w, 0)
		if delta != 0 {
			off := s.scroll[id]
			off.y = max(0, off.y + delta)
			s.scroll[id] = off
			s.reflow = true
		}
		return
	}
}

// ---- scroll bars ----
// A scroll area (a ui.scroll or virtual list, a menu or dialog that scrolls) shows a thin bar at
// its trailing edge for each axis its content is longer than it on (right: vertical; bottom:
// horizontal, a row scroll's only), and none on an axis it cannot scroll. The bar is drawn over the
// content (the layout does not change). It adds no hit region: a press goes to what is under the
// point, then to the bar of the innermost scroll area around that (uit_bar_at) when it lands on the
// thumb (a drag, while the left button is held), or on the track where nothing of the area's own
// takes a press (a page). A control, a drop or a row drag under the track stays the control's.

UIT_BAR_LANE :: 10 // the lane along the edge (logical px): the track the pointer finds the bar on
UIT_BAR_THICK :: 5 // the thumb drawn at rest
UIT_BAR_THICK_HOT :: 7 // the thumb (and a faint track) hovered or dragged
UIT_BAR_INSET :: 2 // the thumb from the edge
UIT_BAR_END :: 4 // the track from the area's corners
UIT_BAR_MIN :: 24 // the shortest thumb

UIT_Bar :: struct {
	track, thumb:       [4]f32, // the lane and the thumb's part of it (framebuffer px, lane-thick)
	view, content, off: f32, // along the axis
}

// The thumb for a view of length view over content of length content scrolled by off, on a track of
// length track: its start along the track and its length. ok false (no bar) when the content fits.
uit_bar_thumb :: proc(view, content, off, track: f32) -> (pos, length: f32, ok: bool) {
	room := content - view
	if view <= 0 || track <= 0 || room <= 0.5 do return 0, 0, false
	length = clamp(track * view / content, min(px(UIT_BAR_MIN), track), track)
	return (track - length) * clamp(off, 0, room) / room, length, true
}

// The offset that puts the thumb's start at pos on its track (uit_bar_thumb's inverse), in [0, content - view].
uit_bar_offset :: proc(view, content, track, pos: f32) -> f32 {
	_, length, ok := uit_bar_thumb(view, content, 0, track)
	if !ok || track - length < 0.5 do return 0
	return clamp(pos / (track - length), 0, 1) * (content - view)
}

// A click on the track before (forward: after) the thumb: back (on) by most of a view, in [0, content - view].
uit_bar_page :: proc(view, content, off: f32, forward: bool) -> f32 {
	step := max(view * 0.9, 1)
	return clamp(off + (forward ? step : -step), 0, max(content - view, 0))
}

// What scroll item sc shows and holds: its viewport (its last laid-out box), its content's size (the
// viewport's when unknown: it cannot scroll) and the axes it clips (a bar only on those). The wheel's
// and the bars' one source.
@(private = "file")
uit_scroll_extent :: proc(s: ^UI_Tree_State, sc: UI_Tree_Item) -> (view: [4]f32, content: [2]f32, axes: [2]bool) {
	view, _ = uit_box(sc.elem)
	content = {view.z, view.w}
	n := &s.tree.nodes[sc.index]
	data := clay.GetScrollContainerData(sc.elem)
	if data.found {
		content = {data.contentDimensions.width, data.contentDimensions.height}
		axes = {data.config.vertical, data.config.horizontal && (n.kind == .Scroll || n.kind == .Virtual_List)}
	}
	if n.kind == .Virtual_List {
		count := 0
		for c := n.first_child; c != 0; c = s.tree.nodes[c].next_sibling do count += 1
		row_h := f32(UIT_VLIST_ROW_H)
		if f := n.first_child; f != 0 && s.tree.nodes[f].layout.h.kind == .Fixed && s.tree.nodes[f].layout.h.v > 0 do row_h = s.tree.nodes[f].layout.h.v
		content.y = f32(count) * px(row_h)
		axes[0] = true
	}
	return
}

// Scroll area id's bars (0: vertical, 1: horizontal) where it was last laid out.
@(private = "file")
uit_bars_of :: proc(s: ^UI_Tree_State, id: uiir.Node_Id) -> (bars: [2]UIT_Bar, has: [2]bool) {
	sc, ok := s.items[id]
	if !ok || sc.role != .Scroll || s.tree == nil do return
	box, content, axes := uit_scroll_extent(s, sc)
	off := s.scroll[id]
	has = {axes[0] && content.y - box.w > 0.5, axes[1] && content.x - box.z > 0.5}
	lane, end := px(UIT_BAR_LANE), px(UIT_BAR_END)
	if has[0] {
		tr := [4]f32{box.x + box.z - lane, box.y + end, lane, box.w - 2 * end - (has[1] ? lane : 0)}
		pos, length, shown := uit_bar_thumb(box.w, content.y, off.y, tr.w)
		bars[0] = {tr, {tr.x, tr.y + pos, lane, length}, box.w, content.y, off.y}
		has[0] = shown
	}
	if has[1] {
		tr := [4]f32{box.x + end, box.y + box.w - lane, box.z - 2 * end - (has[0] ? lane : 0), lane}
		pos, length, shown := uit_bar_thumb(box.z, content.x, off.x, tr.z)
		bars[1] = {tr, {tr.x + pos, tr.y, length, lane}, box.z, content.x, off.x}
		has[1] = shown
	}
	return
}

// Clip c's box within its clipping ancestors and the window (the boxes last laid out).
@(private = "file")
uit_clip_rect :: proc(s: ^UI_Tree_State, c: i32, win: [4]f32) -> [4]f32 {
	r := win
	for k := c; k >= 0 && int(k) < len(s.clips); k = s.clips[k].parent {
		b, ok := uit_box(s.clips[k].elem)
		if !ok do return {}
		r = uit_meet(r, b)
	}
	return r
}

// Scroll area id's bars, over its content: call inside its element, after its children. z: its layer's.
@(private = "file")
uit_bars :: proc(w: ^Walker, id: uiir.Node_Id, elem: clay.ElementId, clip: i32, z: i16) {
	s := w.s
	bars, has := uit_bars_of(s, id)
	if !has[0] && !has[1] do return
	box, _ := uit_box(elem)
	vis := uit_clip_rect(s, clip, w.win)
	hot := s.bar_hover == id || s.bar_drag == id
	thick, ins := px(hot ? UIT_BAR_THICK_HOT : UIT_BAR_THICK), px(UIT_BAR_INSET)
	rect :: proc(r, vis, box: [4]f32, c: core.Rgba, round: f32, z: i16) {
		m := uit_meet(r, vis)
		if m.z < 0.5 || m.w < 0.5 do return
		if clay.UI()({
			layout = {sizing = {clay.SizingFixed(m.z), clay.SizingFixed(m.w)}},
			backgroundColor = cc(c), cornerRadius = clay.CornerRadiusAll(round),
			floating = {attachTo = .Parent, offset = {m.x - box.x, m.y - box.y}, zIndex = z, clipTo = .AttachedParent},
		}) {}
	}
	for b, k in bars do if has[k] {
		track, thumb := b.track, b.thumb
		if k == 0 {
			track.x, track.z = track.x + track.z - ins - thick, thick
			thumb.x, thumb.z = track.x, thick
		} else {
			track.y, track.w = track.y + track.w - ins - thick, thick
			thumb.y, thumb.w = track.y, thick
		}
		// the secondary text colour, faded: solid in every theme (line_strong is an alpha edge)
		if hot do rect(track, vis, box, with_alpha(w.pal.muted, 0.1), thick / 2, z)
		rect(thumb, vis, box, with_alpha(w.pal.muted, hot ? 0.65 : 0.4), thick / 2, z)
	}
}

// The bar at (x, y) of the innermost scroll area around item it (what the point hits; it or an
// ancestor), its axis, and whether the point is on its thumb (0: no bar there).
@(private = "file")
uit_bar_at :: proc(s: ^UI_Tree_State, it: ^UI_Tree_Item, x, y: f32) -> (id: uiir.Node_Id, axis: int, thumb: bool) {
	if it == nil || s.tree == nil do return
	for at, d := it.index, 0; at != 0 && d <= uiir.MAX_DEPTH; at, d = s.tree.nodes[at].parent, d + 1 {
		nid := s.tree.nodes[at].id
		if sc, ok := s.items[nid]; !ok || sc.role != .Scroll do continue
		bars, has := uit_bars_of(s, nid)
		for b, k in bars do if has[k] && uit_contains(b.track, x, y) do return nid, k, uit_contains(b.thumb, x, y)
	}
	return
}

// Scroll area id's offset on axis set to v (an area at its origin keeps none).
@(private = "file")
uit_scroll_to :: proc(s: ^UI_Tree_State, id: uiir.Node_Id, axis: int, v: f32) {
	off := s.scroll[id]
	off[axis == 0 ? 1 : 0] = v
	if off == {} do delete_key(&s.scroll, id)
	else do s.scroll[id] = off
}

// A press at p (along the axis) on scroll area id's bar: on the thumb, a drag starts; on the track, a page.
@(private = "file")
uit_bar_press :: proc(s: ^UI_Tree_State, id: uiir.Node_Id, axis: int, p: f32) {
	bars, has := uit_bars_of(s, id)
	if !has[axis] do return
	b := bars[axis]
	start, length := axis == 0 ? b.thumb.y : b.thumb.x, axis == 0 ? b.thumb.w : b.thumb.z
	if p >= start && p < start + length {
		s.bar_drag, s.bar_axis, s.bar_grab = id, axis, p - start
		return
	}
	uit_scroll_to(s, id, axis, uit_bar_page(b.view, b.content, b.off, p >= start + length))
}

// The dragged thumb follows the pointer at p (along the axis), from where it was grabbed.
@(private = "file")
uit_bar_drag :: proc(s: ^UI_Tree_State, p: f32) {
	bars, has := uit_bars_of(s, s.bar_drag)
	if !has[s.bar_axis] do return
	b := bars[s.bar_axis]
	start, track := s.bar_axis == 0 ? b.track.y : b.track.x, s.bar_axis == 0 ? b.track.w : b.track.z
	uit_scroll_to(s, s.bar_drag, s.bar_axis, uit_bar_offset(b.view, b.content, track, p - s.bar_grab - start))
}

// The frame's hit regions (each clipped by its clipping ancestors, explicitly) and focus order
// (within the topmost blocking dialog when there is one) from the laid-out boxes, then the
// registry's commit, then focus restored if the focused node is gone (§5.5: the same node, its
// nearest focusable ancestor in the tree it was in, the focused pane's surface).
ui_tree_commit :: proc(state: ^UI_Tree_State, cmds: clay.ClayArray(clay.RenderCommand)) {
	reg := &surface_registry
	win := reg.win
	rects := make([][4]f32, len(state.clips), context.temp_allocator)
	for c, k in state.clips {
		r, ok := uit_box(c.elem)
		if !ok do r = {}
		// A split drag or a wrapped sibling can resize a list without a tree change.
		if c.window_size != {} && c.window_size != ([2]f32{r.z, r.w}) {
			state.last_bounds = {}
			// Disabled rows are absent from the hit order below.
			if state.culled > 0 && (r.w > c.window_size.y || r.z > c.window_size.x) do state.reflow = true
		}
		rects[k] = uit_meet(r, c.parent >= 0 ? rects[c.parent] : win)
	}
	if f, ok := &state.fields[state.focused]; ok && f.reveal && f.field.multiline {
		if it, laid_out := state.items[state.focused]; laid_out {
			if caret, found := uit_box(uit_elem(state, it.index, .Caret)); found {
				uit_reveal(state, it.index, caret)
				f.reveal = false
			}
		}
	}
	for id in state.order {
		it := state.items[id]
		rect, ok := uit_box(it.elem)
		if !ok || rect.z <= 0 || rect.w <= 0 do continue
		clip := it.clip >= 0 ? rects[it.clip] : win
		clip = uit_meet(clip, win)
		vis := uit_meet(rect, clip)
		if vis.z < 0.5 || vis.w < 0.5 do continue // shown nowhere: neither hit nor focused
		// Check the final, clipped geometry, not just the estimated viewport. A
		// newly visible shell needs a full walk even after the last input event.
		if it.culled do state.last_bounds, state.reflow = {}, true
		if it.hit do hit_add({rect = rect, clip = clip, has_clip = true, node = id, event = it.event, owner = it.owner, tip = it.role == .Close ? "Close" : ""})
		if it.focus && (state.top_modal == 0 || it.modal == state.top_modal) do focus_add(id, vis)
	}
	surface_registry_commit(cmds)
	// the layout moved under a still pointer (a scroll, a new tree): which rows it is over now
	if uit_reveal_hover(state) do app.redraw = true
	else if state.reveal_new {
		// a reveal node now drawn under a still pointer is what it is over (its wash, its tip)
		state.reveal_new = false
		x, y := state.pointer.x, state.pointer.y
		if h, _ := surface_hit_at(x, y, false); h != nil && h.node != state.hover && state.active == 0 && state.drag == 0 && state.row_args == "" && state.bar_drag == 0 {
			if it, ok := state.items[h.node]; ok {
				for k, d := it.index, 0; k != 0 && d <= uiir.MAX_DEPTH; k, d = state.tree.nodes[k].parent, d + 1 {
					if state.tree.nodes[k].style.reveal == 0 do continue
					state.hover, state.tip_since = h.node, time.tick_now()
					app.redraw = true
					break
				}
			}
		}
	}
	for id, &m in state.embedded {
		it, ok := state.items[id]
		if !ok || !m.seen {
			uit_editor_release(&m)
			delete_key(&state.embedded, id)
			continue
		}
		m.clip = {}
		if m.draft == nil do continue // only an interactive registered document can lend its tab
		r, _ := uit_box(it.elem)
		m.clip = uit_meet(r, it.clip >= 0 ? rects[it.clip] : win)
		for &layer in reg.layers do if layer.owner == it.owner do layer.surfaces = true
	}
	// A read-only terminal and the in-place Instructions editor paint after their owning
	// dialog, clipped by all scroll parents. Only the editor receives input.
	for &entry in reg.surfaces do if entry.visible {
		// Interactive panes draw after Clay (and outside its scissor stack).
		// Fit and hit-test only the visible intersection, including during drags.
		if entry.interactive && entry.layer == .Surfaces {
			if it, ok := state.items[entry.node]; ok && it.clip >= 0 {
				entry.clip = uit_meet(entry.rect, rects[it.clip])
				entry.visible = entry.clip.z > 0 && entry.clip.w > 0
				if entry.visible do entry.rect, entry.last_rect = entry.clip, entry.clip
			}
			continue
		}
		instructions := entry.interactive && entry.kind == .Editor && entry.layer == .Modal
		if !instructions && (entry.interactive || entry.kind != .Terminal) do continue
		it, ok := state.items[entry.node]
		if !ok || !uit_trusted(state.tree, &state.tree.nodes[it.index]) do continue
		if instructions && state.tree.nodes[it.index].surface.view_kind != 2 do continue
		entry.clip = uit_meet(entry.rect, it.clip >= 0 ? rects[it.clip] : win)
		if instructions do if m, found := &state.embedded[entry.node]; found {
			if e := uit_editor_get(m^); e != nil && e.tab_id == entry.view do m.clip = entry.clip
		}
		for &layer in reg.layers do if layer.owner == it.owner do layer.surfaces = true
	}
	// Prefer a visible input over title-bar controls, without changing Tab order.
	modal_target :: proc(s: ^UI_Tree_State) -> (target: uiir.Node_Id) {
		for f in surface_registry.focus_order {
			it := s.items[f]
			if it.modal != s.top_modal do continue
			if s.tree.nodes[it.index].kind == .Field do return f
			if target == 0 || s.items[target].role == .Close do target = f
		}
		return
	}
	if state.sheet_focus != state.top_modal {
		if state.sheet_focus != 0 && state.top_modal == 0 {
			for f in reg.focus_order do if f == state.sheet_return {uit_set_focus(state, f); break}
			state.sheet_focus = 0
		} else if sheet, ok := state.items[state.top_modal]; ok {
			// Record every opening, even when it needs no initial focus. A draft
			// can make an existing dialog non-dismissible without reopening it.
			state.sheet_focus, state.sheet_return = state.top_modal, 0
			n := &state.tree.nodes[sheet.index]
			if .End_Sheet in n.flags || (state.focused == 0 && .No_Dismiss in n.flags && n.kind == .Dialog && uit_trusted(state.tree, n)) {
				state.sheet_return = state.anchor_node
				uit_set_focus(state, modal_target(state))
			}
		}
	}
	// Move into a newly opened bundled menu once. Preserve the invoker
	// separately: the menu item's own press also updates the popup anchor.
	if state.menu_focus != state.popup {
		if state.menu_focus != 0 && state.popup == 0 {
			for f in reg.focus_order do if f == state.menu_return {uit_set_focus(state, f); break}
		}
		state.menu_focus = 0
		if pop, ok := state.items[state.popup]; ok && state.tree.nodes[pop.index].kind == .Menu && uit_trusted(state.tree, &state.tree.nodes[pop.index]) {
			state.menu_focus, state.menu_return = state.popup, state.anchor_node
			for f in reg.focus_order do if state.items[f].group == state.popup {
				uit_set_focus(state, f)
				break
			}
		}
	}
	if state.focused == 0 do return
	for f in reg.focus_order do if f == state.focused do return
	// the tree it was in, as far as focus_restore reads it: the chain of ids, each the parent of the next
	old: uiir.Tree
	old.nodes = make([dynamic]uiir.Node, 1, len(state.focus_chain) + 1, context.temp_allocator)
	for id, k in state.focus_chain do append(&old.nodes, uiir.Node{id = id, parent = u32(k)})
	if len(state.focus_chain) == 0 || state.focus_chain[len(state.focus_chain) - 1] != state.focused {
		append(&old.nodes, uiir.Node{id = state.focused, parent = u32(len(old.nodes) - 1)})
	}
	node, view := focus_restore(state.focused, &old, state.pane)
	if state.top_modal != 0 {
		// under a blocking modal focus stays in it: its first focusable item, never a surface behind its scrim
		view = 0
		if it, ok := state.items[node]; node == 0 || !ok || it.modal != state.top_modal {
			node = modal_target(state)
		}
	}
	uit_set_focus(state, node)
	state.focus_view = view
}

// ---- input ----

@(private = "file")
uit_hit_node :: proc(s: ^UI_Tree_State, x, y: f32) -> (uiir.Node_Id, ^UI_Tree_Item) {
	h := surface_hit(x, y)
	if h == nil do return 0, nil
	if it, ok := &s.items[h.node]; ok do return h.node, it
	return 0, nil
}

uit_dispatch :: proc(s: ^UI_Tree_State, i: u32, ev: uiir.Event_Kind, value := "") -> bool {
	t := s.tree
	if t == nil || i == 0 || int(i) >= len(t.nodes) do return false
	n := &t.nodes[i]
	ref := n.events[ev]
	if int(ref) >= len(t.actions) do return false
	// A keyboard follow-up can use the same intent's new preset, or a Submit
	// that just became enabled. Never follow a replacement action or provider.
	if keys := s.key_tree; keys != nil && (ref == 0 || t.actions[ref].kind == u8(UI_Tree_Action_Kind.Intent)) {
		if ref == 0 && .Disabled not_in n.flags && ev != .Submit do return false
		j := uit_index(keys, n.id)
		if j == 0 do return false
		next := &keys.nodes[j]
		if next.kind != n.kind || next.component != n.component do return false
		old, cur := t.providers[n.provider], keys.providers[next.provider]
		if old.trust != cur.trust || uiir.str_get(t, old.id) != uiir.str_get(keys, cur.id) do return false
		for p := j; p != 0; p = keys.nodes[p].parent do if keys.nodes[p].flags & {.Hidden, .Disabled} != {} do return false
		binding := next.events[ev]
		if binding == 0 || keys.actions[binding].kind != u8(UI_Tree_Action_Kind.Intent) do return false
		if ref != 0 && uiir.str_get(t, t.actions[ref].id) != uiir.str_get(keys, keys.actions[binding].id) do return false
		t, n, ref = keys, next, binding
	}
	if .Disabled in n.flags || ref == 0 do return false
	a := t.actions[ref]
	if a.id.len == 0 || int(n.provider) >= len(t.providers) do return false
	p := t.providers[n.provider]
	if a.kind > u8(max(UI_Tree_Action_Kind)) do return false // a kind this client does not know: refused, never routed
	kind := UI_Tree_Action_Kind(a.kind)
	e := UI_Tree_Event {
		gen              = t.generation,
		node_id          = n.id,
		event            = ev,
		action           = ref,
		action_id        = uiir.str_get(t, a.id),
		action_kind      = kind,
		preset_args_json = uiir.str_get(t, a.args_json),
		value            = value,
		provider         = uiir.str_get(t, p.id),
		provider_trust   = p.trust,
		component        = n.component,
		// only a bundled provider's .Core action runs as a command; anything else (another
		// provider's .Core included) goes as a ui.event, run as that provider
		route            = kind == .Core && p.trust == .Bundled ? .Command : .Event,
	}
	if ev == .Context || ev == .Press || ev == .Double_Click {
		if box, ok := uit_box(ui_tree_elem(s, n.id)); ok do s.anchor, s.anchor_node = box, n.id
	}
	if s.on_event != nil do s.on_event(e, s.user)
	return true
}

// The recovery reload: the host's own (no action of the tree).
@(private = "file")
uit_recover :: proc(s: ^UI_Tree_State, i: u32) {
	t := s.tree
	if s.on_event == nil do return
	s.on_event(UI_Tree_Event{gen = t.generation, node_id = t.nodes[i].id, event = .Press, action_id = "deckhand.ui.recover", action_kind = .Native, provider = "deckhand", provider_trust = .Bundled, route = .Host}, s.user)
}

// Moves focus (0: none). Leaving a field with a draft that is not its text sends its change.
@(private = "file")
uit_set_focus :: proc(s: ^UI_Tree_State, to: uiir.Node_Id) {
	if s.focused == to do return
	from := s.focused
	s.focused, s.keyboard_focus = to, false
	if to != 0 do s.focus_view = 0
	clear(&s.marked)
	s.ime_caret = 0
	if from != 0 && s.tree != nil {
		if f, ok := &s.fields[from]; ok {
			if idx := uit_index(s.tree, from); idx != 0 {
				if f.dirty && !f.sent && tf_text(&f.field) != uit_field_text(uiir.str_get(s.tree, s.tree.nodes[idx].text), f.field.multiline) do uit_dispatch(s, idx, .Change, tf_text(&f.field))
			}
			f.live, f.sent = false, false // (sent now, if at all)
			if !f.dirty {
				delete(f.field.buf)
				delete_key(&s.fields, from)
			}
		}
	}
	if to != 0 && s.tree != nil {
		if it, ok := s.items[to]; ok && it.role == .Node && s.tree.nodes[it.index].kind == .Field && to not_in s.fields {
			f := UI_Tree_Field{field = {multiline = .Wrap in s.tree.nodes[it.index].flags}}
			f.field.buf = make([dynamic]u8, s.allocator)
			tf_insert(&f.field, uiir.str_get(s.tree, s.tree.nodes[it.index].text))
			// Select the initial value when the field takes focus, never on a later layout.
			if .Selected in s.tree.nodes[it.index].flags do tf_select_all(&f.field)
			s.fields[to] = f
		}
		if f, ok := &s.fields[to]; ok do f.reveal = true
	}
}

// Keyboard navigation takes priority until the pointer moves again.
ui_tree_focus :: proc(s: ^UI_Tree_State, node: uiir.Node_Id, keyboard := false) {
	if node != 0 && (keyboard || node != s.focused) do s.hover, s.tip_since = 0, {}
	uit_set_focus(s, node)
	s.keyboard_focus = keyboard && node != 0
}

// The activation of item it (a click, Enter or Space).
@(private = "package")
uit_activate :: proc(s: ^UI_Tree_State, id: uiir.Node_Id, it: ^UI_Tree_Item, mods: u32 = 0) -> bool {
	t := s.tree
	switch it.role {
	case .Close:
		return uit_dispatch(s, it.index, .Toggle, "false")
	case .Recover:
		uit_recover(s, it.index)
		return true
	case .Split_Handle, .Scroll:
		return false
	case .Node:
	}
	n := &t.nodes[it.index]
	ev := uit_activation(n)
	#partial switch n.kind {
	case .Field: return false
	case .Tree_Item:
		if mods & sapp.MODIFIER_SUPER != 0 && n.events[.Toggle] != 0 do ev = .Toggle
		else if mods & sapp.MODIFIER_SHIFT != 0 && n.events[.Select] != 0 do ev = .Select
	case .Toggle: return uit_dispatch(s, it.index, .Toggle, .Selected in n.flags ? "false" : "true")
	}
	return uit_dispatch(s, it.index, ev)
}

@(private = "file")
uit_contains :: proc(r: [4]f32, x, y: f32) -> bool {return x >= r.x && y >= r.y && x < r.x + r.z && y < r.y + r.w}

// Local drags only connect visible, bundled intents. A tree item's box includes
// its whole subtree; only its own label row can receive or start a drop.
ui_tree_drop_target :: proc(s: ^UI_Tree_State, x, y: f32, finder := false) -> u32 {
	if s.tree == nil || s.top_modal != 0 || s.popup != 0 do return 0
	_, it := uit_hit_node(s, x, y)
	if it == nil do return 0
	n := &s.tree.nodes[it.index]
	// Finder may hit a control or scroll area inside a receiving rail. Only
	// inherit a bundled slot's intent, never another row's or a surface's.
	if finder && n.events[.Drop] == 0 && (it.role == .Node || it.role == .Scroll) && it.dialog == 0 {
		for p := n; p.parent != 0 && uit_trusted(s.tree, p) && p.kind != .Surface; {
			p = &s.tree.nodes[p.parent]
			if p.kind != .Slot || p.events[.Drop] == 0 do continue
			slot, ok := &s.items[p.id]
			if !ok || !slot.hit || slot.owner != it.owner do return 0
			r, shown := uit_box(slot.elem)
			if !shown || !uit_contains(r, x, y) do return 0
			it, n = slot, p
			break
		}
	}
	if it.role != .Node do return 0
	ref := n.events[.Drop]
	if ref == 0 || !uit_trusted(s.tree, n) || s.tree.actions[ref].kind != u8(UI_Tree_Action_Kind.Intent) do return 0
	if n.kind == .Tree_Item {
		r, ok := uit_box(uit_elem(s, it.index, .Label))
		if !ok || !uit_contains(r, x, y) do return 0
	}
	return it.index
}

// A pane can wrap a surface that has a separate Finder handler. Walk only
// bundled ancestors of the hit, never through another layer or a tree row.
@(private = "file")
uit_drag_target :: proc(s: ^UI_Tree_State, it: ^UI_Tree_Item, x, y: f32) -> u32 {
	if it == nil || it.owner != 0 || s.top_modal != 0 || s.popup != 0 do return 0
	t := s.tree
	for i := it.index; i != 0; i = t.nodes[i].parent {
		n := &t.nodes[i]
		if !uit_trusted(t, n) || n.flags & {.Disabled, .Mirror} != {} do return 0
		if n.kind == .Tree_Item && i != it.index do return 0
		ref := n.events[.Drop]
		if ref == 0 || t.actions[ref].kind != u8(UI_Tree_Action_Kind.Intent) do continue
		item := s.items[n.id]
		if !item.hit || item.owner != it.owner || item.role != .Node do continue
		elem := n.kind == .Tree_Item ? uit_elem(s, i, .Label) : item.elem
		r, shown := uit_box(elem)
		if !shown || !uit_contains(r, x, y) do continue
		o := uilua.drag_preset(uiir.str_get(t, t.actions[ref].args_json))
		if !(o["accept_drag"].(json.Boolean) or_else false) do continue
		s.row_block_x, s.row_block_y = false, false
		if axes, ok := o["split_axes"].(json.Object); ok && !s.row_tree {
			from := uilua.drag_preset(s.row_args)["pane"].(json.Integer) or_else 0
			allowed := string(axes[fmt.tprintf("%d", from)].(json.String) or_else "")
			s.row_block_x, s.row_block_y = !strings.contains(allowed, "x"), !strings.contains(allowed, "y")
		}
		return i
	}
	return 0
}

// v0.25 pane geometry: nearest relative edge of the outer quarter, capped
// at 40…120 pt and a third of the extent. Preview the half a split would take.
@(private = "file")
uit_drag_zone :: proc(r: [4]f32, x, y: f32) -> (zone: string, preview: [4]f32) {
	bw := min(clamp(r.z / 4, px(40), px(120)), r.z / 3)
	bh := min(clamp(r.w / 4, px(40), px(120)), r.w / 3)
	d := [4]f32{(x-r.x)/bw, (r.x+r.z-x)/bw, (y-r.y)/bh, (r.y+r.w-y)/bh}
	best, edge := f32(1), -1
	for v, i in d do if v < best do best, edge = v, i
	switch edge {
	case 0: return "left", {r.x, r.y, r.z/2, r.w}
	case 1: return "right", {r.x+r.z/2, r.y, r.z/2, r.w}
	case 2: return "top", {r.x, r.y, r.z, r.w/2}
	case 3: return "bottom", {r.x, r.y+r.w/2, r.z, r.w/2}
	}
	return "center", r
}

@(private = "file")
uit_drag_feedback :: proc(w: ^Walker) {
	s := w.s
	src, ok := s.items[s.active]
	if !ok || !src.hit do return
	pal := w.host
	if s.row_target != 0 && s.row_rect != {} {
		r := s.row_rect
		if clay.UI()({
			layout = {sizing = {clay.SizingFixed(r.z), clay.SizingFixed(r.w)}},
			backgroundColor = cc(with_alpha(pal.accent, 0.18)),
			border = {color = cc(pal.accent), width = clay.BorderOutside(pu(2))},
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			floating = {attachTo = .Root, offset = {r.x, r.y}, zIndex = i16(Layer.Chrome_Over), pointerCaptureMode = .Passthrough},
		}) {}
	}
	label := uit_label(w, &s.tree.nodes[src.index])
	width := min(px(240), text_w(label, FONT_UI_SMALL) + px(2*SP_2) + 1)
	x := max(w.win.x, min(s.row_point.x + px(12), w.win.x + w.win.z - width))
	y := max(w.win.y, min(s.row_point.y + px(12), w.win.y + w.win.w - px(32)))
	if clay.UI()({
		layout = {sizing = {clay.SizingFixed(width), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
		backgroundColor = cc(pal.pop),
		border = {color = cc(pal.accent), width = clay.BorderOutside(pu(1))},
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		clip = {horizontal = true, vertical = true},
		floating = {attachTo = .Root, offset = {x, y}, zIndex = i16(Layer.Chrome_Over)+1, pointerCaptureMode = .Passthrough},
	}) {
		uit_text(label, txt_single(pal.fg, FONT_UI_SMALL))
	}
}

ui_tree_cancel_row :: proc(s: ^UI_Tree_State) {
	if s.row_args == "" do return
	delete(s.row_args, s.allocator)
	s.row_args, s.row_drag, s.active, s.row_target = "", false, 0, 0
}

@(private = "file")
uit_click :: proc(s: ^UI_Tree_State, id: uiir.Node_Id, it: ^UI_Tree_Item, mods: u32) -> bool {
	double := app.clicks == 2 && s.last_click == id
	s.last_click = id
	if double && it.role == .Node && s.tree.nodes[it.index].events[.Double_Click] != 0 do return uit_dispatch(s, it.index, .Double_Click)
	return uit_activate(s, id, it, mods)
}

// Only the nearest tree can reserve file commands for its bundled rows.
uit_file_keys :: proc(t: ^uiir.Tree, row: ^uiir.Node) -> bool {
	if row.kind != .Tree_Item || !uit_trusted(t, row) do return false
	for i := row.parent; i != 0; i = t.nodes[i].parent {
		n := &t.nodes[i]
		if n.kind == .Tree do return .File_Keys in n.flags && uit_trusted(t, n)
	}
	return false
}

// A pointer at (x, y) (framebuffer px): Move hovers (and drags a split's handle), Down presses
// (a field or split handle: and focuses; anything else: clears the focus) (button 1: the context event), Up activates what Down pressed, Wheel scrolls the
// nearest scroll container under it by (dx, dy). true when the tree took it.
ui_tree_pointer :: proc(s: ^UI_Tree_State, kind: UI_Tree_Pointer, x, y: f32, button := 0, dx: f32 = 0, dy: f32 = 0, mods: u32 = 0) -> bool {
	t := s.tree
	if t == nil do return false
	// a dragged thumb follows the pointer wherever it goes while the left button is held: a move
	// without it (its release went elsewhere: a prompt, a menu, a surface) or a press ends the drag
	if s.bar_drag != 0 {
		if kind == .Move && mods & sapp.MODIFIER_LMB != 0 || kind == .Up && button == 0 {
			uit_bar_drag(s, s.bar_axis == 0 ? y : x)
			if kind == .Up do s.bar_drag = 0
			return true
		}
		if kind == .Move || kind == .Down do s.bar_drag = 0
	}
	id, it := uit_hit_node(s, x, y)
	s.pointer, s.pointer_in = {x, y}, true
	if kind == .Move && uit_reveal_hover(s) do app.redraw = true // a row's reveal nodes show or go
	// the bar of the innermost scroll area around what is hit (none during a split or row drag)
	bar, axis, thumb := uiir.Node_Id(0), 0, false
	if s.drag == 0 && s.row_args == "" do bar, axis, thumb = uit_bar_at(s, it, x, y)
	if kind == .Move && bar != s.bar_hover {
		s.bar_hover = bar
		app.redraw = true // thin again (or thick) without another event
	}
	if s.row_args != "" {
		if kind == .Down do ui_tree_cancel_row(s)
		if kind == .Move || kind == .Up {
			defer if kind == .Up do ui_tree_cancel_row(s)
			if button != 0 || s.top_modal != 0 || s.popup != 0 do return true
			src, ok := s.items[s.active]
			if !ok || !src.hit do return true
			n := &t.nodes[src.index]
			ref := n.events[.Drag]
			typed := ref != 0
			if typed != s.row_typed || !typed && n.kind != .Tree_Item do return true
			if !typed do ref = n.events[.Drop]
			if !uit_trusted(t, n) || ref == 0 || t.actions[ref].kind != u8(UI_Tree_Action_Kind.Intent) || uiir.str_get(t, t.actions[ref].args_json) != s.row_args do return true
			if kind == .Move && abs(x - s.row_start.x) + abs(y - s.row_start.y) > px(n.kind == .Tab ? 4 : 5) do s.row_drag = true
			if !s.row_drag {
				if kind == .Up && id == s.active do uit_click(s, id, it, mods)
				return true
			}
			if typed && s.row_gen != t.generation {ui_tree_cancel_row(s); return true}
			s.row_point = {x, y}
			if typed && (id != s.hover || kind == .Up) do s.row_target = id == s.active ? 0 : uit_drag_target(s, it, x, y)
			s.hover = id
			if dst := s.row_target; dst != 0 {
				target := &t.nodes[dst]
				r, found := uit_box(target.kind == .Tree_Item ? uit_elem(s, dst, .Label) : s.items[target.id].elem)
				if !found do return true
				zone, preview := uit_drag_zone(r, x, y)
				if target.kind == .Tab && n.kind == .Tab {
					right := x > r.x + r.z/2
					zone = right ? "right" : "left"
					preview = {right ? r.x+r.z-px(2) : r.x, r.y, px(2), r.w}
				} else if target.kind == .Tab || target.kind == .Tree_Item {
					zone, preview = "center", r
				}
				if s.row_block_x && (zone == "left" || zone == "right") || s.row_block_y && (zone == "top" || zone == "bottom") {
					s.row_rect = {}
					return true
				}
				s.row_rect = preview
				if kind == .Up {
					payload := uilua.drag_payload(t, n)
					if payload != "" do uit_dispatch(s, dst, .Drop, fmt.tprintf(`{{"payload":%s,"zone":"%s","alt":%v}}`, payload, zone, mods & sapp.MODIFIER_ALT != 0))
				}
			} else if kind == .Up && n.kind == .Tree_Item && n.events[.Drop] != 0 && id != s.active {
				if dst := ui_tree_drop_target(s, x, y); dst != 0 && t.nodes[dst].component == n.component {
					row := uiir.str_get(t, t.actions[n.events[.Drop]].args_json)
					if row != "" do uit_dispatch(s, dst, .Drop, fmt.tprintf(`{{"row":%s}}`, row))
				}
			}
			return true
		}
	}
	// Claim both halves of an outside click. A drag that began inside has
	// no claim, and a layer removed between Down and Up cannot dismiss its successor. An in-place
	// modal's is any button's (below).
	if kind == .Down || kind == .Up && s.outside != 0 && (button == 0 || s.outside == s.inline_modal) {
		front := s.popup != 0 ? s.popup : s.top_modal
		if kind == .Down do s.outside = 0
		if kind == .Up && s.outside != 0 && s.outside != front {
			s.outside = 0
			return true
		}
		if front != 0 {
			pop := s.items[front]
			n := &t.nodes[pop.index]
			inside := false
			if it != nil {
				for i := it.index; i != 0; i = t.nodes[i].parent do if i == pop.index {inside = true; break}
			}
			// An in-place modal has no scrim to say the rest is blocked. An outside press asks it to
			// close (its on_toggle, enabled: uit_kids; a clean form closes, a dirty one asks first),
			// never silently nothing.
			can := uit_dismissible(n) || front == s.inline_modal
			if kind == .Up && s.outside != 0 {
				s.outside = 0
				if !inside && can do uit_dispatch(s, pop.index, .Toggle, "false")
				return true
			}
			// Opening another context menu replaces the old one, without
			// treating a secondary click as a dialog dismissal.
			if button == 1 && !inside && n.kind == .Menu && it != nil && t.nodes[it.index].events[.Context] != 0 {
				uit_dispatch(s, pop.index, .Toggle, "false")
			}
			protected := it != nil && (it.index == 0 || t.nodes[it.index].kind == .Native)
			// a right or middle press beside an in-place modal reads as a press on what it shows: the
			// same answer as a left one
			if (button == 0 || front == s.inline_modal) && !inside && !protected && (can || front == s.top_modal) {
				s.active, s.outside = 0, front
				if can do uit_set_focus(s, 0)
				return true
			}
		}
	}
	// a surface's own pixels (its terminal, editor, page or app) are the window's: a press there
	// takes the tree's focus off what it had and goes on to the surface's handlers (and
	// pane_press, which focuses its pane), as do a move, a release and the wheel.
	// A drop-only rail still receives Finder drops, but the window owns
	// its title-bar press, just as the terminal owns its own pixels.
	if it != nil && s.drag == 0 && it.role == .Node && (t.nodes[it.index].kind == .Surface || t.nodes[it.index].kind == .Slot) {
		n := &t.nodes[it.index]
		events := n.events
		if uit_trusted(t, n) do events[.Drop] = 0
		if events == {} {
			#partial switch kind {
			case .Down:
				s.active = 0
				uit_set_focus(s, 0)
			case .Up:
				s.active = 0 // a tree button pressed, then the pointer let go over a surface: not left pressed
			case .Move:
				s.hover = 0
			}
			return false
		}
	}
	// the bar's own: its thumb, or its track where the area itself is hit (no control of its own
	// there). A press drags the thumb or pages, never activating or focusing what is under it.
	if bar != 0 && (thumb || id == bar) {
		#partial switch kind {
		case .Move:
			s.hover, s.tip_since = 0, {}
			return true
		case .Down:
			s.active, s.hover, s.tip_since = 0, 0, {}
			if button == 0 do uit_bar_press(s, bar, axis, axis == 0 ? y : x)
			return true
		}
	}
	switch kind {
	case .Move:
		if s.drag != 0 {
			if sp, ok := s.items[s.drag]; ok {
				if b, found := uit_box(uit_elem(s, sp.index)); found {
					// the handle's leading edge follows the pointer as it was pressed: the first
					// side is then that wide (uit_split's percent of the whole split)
					row := t.nodes[sp.index].layout.dir == .Row
					r := row ? (x - s.drag_grab - b.x) / max(1, b.z) : (y - s.drag_grab - b.y) / max(1, b.w)
					uit_split_set(s, sp.index, r)
					s.drag_moved = true
				}
			}
			return true
		}
		if it == nil do s.tip_since = {}
		else if id != s.hover do s.tip_since = time.tick_now()
		s.hover = it != nil ? id : 0
		return it != nil
	case .Down:
		if it == nil {
			s.active = 0
			uit_set_focus(s, 0)
			return false
		}
		n := &t.nodes[it.index]
		if button != 0 && it.role == .Close do return true
		if button == 1 {
			if !uit_dispatch(s, it.index, .Context, fmt.tprintf("%v,%v", x, y)) do return false
			// The menu takes focus at commit, after its first layout. Don't
			// draw the previous target's hover or focus tip over that frame.
			s.hover = 0
			uit_set_focus(s, 0)
			return true
		}
		if id != s.hover do s.tip_since = time.tick_now()
		s.active, s.hover = id, id
		if button == 0 && (n.kind == .Tree_Item || n.kind == .Tab) && uit_trusted(t, n) && s.top_modal == 0 && s.popup == 0 {
			ref := n.events[.Drag]
			if ref == 0 && n.kind == .Tree_Item do ref = n.events[.Drop]
			if ref != 0 && t.actions[ref].kind == u8(UI_Tree_Action_Kind.Intent) {
				box, shown := uit_box(n.kind == .Tree_Item ? uit_elem(s, it.index, .Label) : it.elem)
				if shown && uit_contains(box, x, y) {
					s.row_args = strings.clone(uiir.str_get(t, t.actions[ref].args_json), s.allocator)
					s.row_typed = n.events[.Drag] != 0
					s.row_tree = n.kind == .Tree_Item
					s.row_start, s.row_gen, s.hover = {x, y}, t.generation, id
				}
			}
		}
		if it.role == .Split_Handle {
			uit_set_focus(s, n.id)
			if app.clicks >= 2 { // Lua can supply a reset; otherwise a double-click evens it
				s.active = 0
				if n.events[.Toggle] != 0 do return uit_dispatch(s, it.index, .Toggle, "true")
				uit_split_set(s, it.index, 0.5)
				uit_split_commit(s, it.index)
				return true
			}
			s.drag = n.id
			s.drag_moved = false
			s.drag_grab = px(UIT_SPLIT_HANDLE) / 2
			if hb, found := uit_box(uit_elem(s, it.index, .Split)); found do s.drag_grab = n.layout.dir == .Row ? x - hb.x : y - hb.y
			return true
		}
		// A field or a selectable tree row keeps the keyboard. Other controls
		// give it back to the pane they show (a terminal's Enter, Tab, arrows).
		keep := n.kind == .Field || (n.kind == .Tree_Item && (n.events[.Context] != 0 || n.events[.Drag] != 0 || uit_file_keys(t, n)))
		uit_set_focus(s, it.focus && it.role == .Node && keep ? id : 0)
		if it.role == .Node && n.kind == .Field {
			if f, ok := &s.fields[id]; ok {
				if b, found := uit_box(it.text); found {
					txt := tf_text(&f.field)
					kind_, lh := uit_field_metrics(t, n)
					span := [2]int{0, len(txt)}
					if f.field.multiline {
						rows := uit_field_rows(txt, b.z, kind_)
						row := max(0, int((y - b.y) / lh))
						if row < len(rows) do span = rows[row]
						else do span.x = span.y
					}
					line := txt[span.x:span.y]
					off := text_fit(line, x - b.x, kind_)
					if f.field.multiline && off < len(line) {
						_, size := utf8.decode_rune_in_string(line[off:])
						mid := (text_width(line[:off], kind_) + text_width(line[:off + size], kind_)) / 2
						if x - b.x >= mid do off += size
					}
					tf_click(&f.field, uit_snap(txt, span.x + off), app.clicks, false)
				} else do tf_end(&f.field, false)
			}
		}
		return true
	case .Up:
		was := s.active
		s.active = 0
		if s.drag != 0 {
			// a press and release without a move (a click, a double-click's first) sets nothing: no
			// set_split, and no ratio of the hand's left over the core's
			if sp, ok := s.items[s.drag]; ok {
				if s.drag_moved do uit_split_commit(s, sp.index)
				else {
					key := uit_split_key(t.nodes[sp.index])
					delete_key(&s.splits, key)
					delete_key(&s.split_base, key)
					delete_key(&s.split_sent, key)
				}
			}
			s.drag, s.drag_moved = 0, false
			return true
		}
		if it == nil || was != id do return false
		return uit_click(s, id, it, mods)
	case .Wheel:
		// the nearest scroll container under the point: the hit node's or an ancestor's
		at := u32(0)
		if it != nil do at = it.index
		for d := 0; at != 0 && d <= uiir.MAX_DEPTH; d += 1 {
			nid := t.nodes[at].id
			if sc, ok := s.items[nid]; ok && sc.role == .Scroll && sc.hit {
				off := s.scroll[nid]
				view, content, _ := uit_scroll_extent(s, sc)
				max_x, max_y := max(0, content.x - view.z), max(0, content.y - view.w)
				nx := clamp(off.x - dx * px(UIT_SCROLL_STEP), 0, max_x)
				ny := clamp(off.y - dy * px(UIT_SCROLL_STEP), 0, max_y)
				if nx == 0 && ny == 0 do delete_key(&s.scroll, nid)
				else do s.scroll[nid] = {nx, ny}
				return true
			}
			at = t.nodes[at].parent
		}
		return false
	}
	return false
}

// A key (KEY_DOWN) for the focused node: Tab / Shift+Tab through the focus order, arrows, Home and
// End within a focus group (a split's handle: its ratio; a tree item: Left folds, Right opens), Enter
// and Space activate, Escape closes the dialog it is in; a field edits (tf_edit_key) and submits on
// Enter (a multi-line one on ⌘/Ctrl+Enter), never while composing. true when the tree took it.
// A filter or search field (by its key: "filter", "search", "find", "query", or "…:filter"),
// which Esc clears. Other inline fields keep their text unless they opt into Cancel.
uit_clears_on_escape :: proc(key: string) -> bool {
	switch key {
	case "filter", "search", "find", "query": return true
	}
	return strings.has_suffix(key, ":filter")
}

ui_tree_key :: proc(s: ^UI_Tree_State, e: ^sapp.Event) -> bool {
	t := s.tree
	if t == nil || e.type != .KEY_DOWN do return false
	if e.key_code == .ESCAPE && s.popup != 0 {
		if pop := s.items[s.popup]; pop.modal == s.top_modal do return uit_dispatch(s, pop.index, .Toggle, "false")
	}
	if e.key_code == .ESCAPE && s.focused == 0 && s.top_modal != 0 {
		if di := uit_index(t, s.top_modal); di != 0 do return uit_dispatch(s, di, .Toggle, "false")
	}
	shift := e.modifiers & sapp.MODIFIER_SHIFT != 0
	cmd := e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL) != 0
	if e.key_code == .TAB {
		// only while the tree has the keyboard: a Tab typed in a terminal or an editor (shell
		// completion) is theirs, never a jump into the tree; but under a blocking dialog (nothing
		// focused in it: a toggle clicked, a dialog with no field) Tab goes into the dialog, its
		// first (last) focusable control (the focus order holds only its items then)
		if s.focused == 0 && s.top_modal == 0 do return false
		ui_tree_focus(s, focus_next(s.focused, shift), keyboard = true)
		return s.focused != 0
	}
	it, ok := s.items[s.focused]
	if s.focused == 0 || !ok do return false
	n := &t.nodes[it.index]
	if it.role == .Node && n.kind == .Field && .Disabled not_in n.flags {
		f, has := &s.fields[s.focused]
		if !has do return false
		if len(s.marked) > 0 do return true // the input method has the keys
		#partial switch e.key_code {
		case .ENTER, .KP_ENTER:
			if f.field.multiline && !cmd {
				tf_insert(&f.field, "\n")
				uit_field_edited(s, it.index, f)
				return true
			}
			if f.submit do return true // an Enter already queued this frame
			// typed since the last frame: its Change now, the Submit with the next frame (what it
			// runs may name the field's value, as the tree built after the Change has it)
			if f.live && f.dirty && n.events[.Change] != 0 {
				f.live = false
				f.sent = uit_dispatch(s, it.index, .Change, tf_text(&f.field))
				f.submit = true
				return true
			}
			uit_dispatch(s, it.index, .Submit, tf_text(&f.field))
			return true
		case .UP, .DOWN:
			if f.field.multiline {
				tf_line_move(&f.field, e.key_code == .UP ? -1 : 1)
				f.reveal = true
				return true
			}
		case .ESCAPE:
			// a field outside a dialog: Esc gives the keyboard back (the pane's again), and a filter
			// or search field (the Bridge's session filter, ⌥⇧⌘F) is cleared too; any other field
			// (a reply's draft, a job's prompt) keeps its text. The answer dialog
			// can disappear before the next frame flushes the final keystroke.
			if it.dialog != 0 && f.live && f.dirty && uit_trusted(t, n) && uiir.str_get(t, t.nodes[uit_index(t, it.dialog)].key) == "answer_dialog" {
				uit_set_focus(s, 0)
			}
			if it.dialog == 0 {
				// An inline editor can opt into Cancel instead of keeping its draft.
				if n.events[.Toggle] != 0 && uit_dispatch(s, it.index, .Toggle, "false") {
					f.dirty = false
					uit_set_focus(s, 0)
					return true
				}
				if uit_clears_on_escape(uiir.str_get(t, n.key)) && tf_text(&f.field) != "" {
					tf_set(&f.field, "")
					f.dirty = true
				}
				uit_set_focus(s, 0)
				return true
			}
		case:
			before := len(f.field.buf)
			text_before := strings.clone(tf_text(&f.field), context.temp_allocator)
			if tf_edit_key(&f.field, e) {
				f.reveal = true
				if len(f.field.buf) != before || tf_text(&f.field) != text_before do uit_field_edited(s, it.index, f)
				return true
			}
		}
	}
	if it.role == .Split_Handle {
		cur := uit_split_ratio(s, it.index)
		#partial switch e.key_code {
		case .LEFT, .UP:    uit_split_set(s, it.index, cur - 0.05)
		case .RIGHT, .DOWN: uit_split_set(s, it.index, cur + 0.05)
		case .HOME:         uit_split_set(s, it.index, 0.1)
		case .END:          uit_split_set(s, it.index, 0.9)
		case:               return false
		}
		uit_split_commit(s, it.index)
		return true
	}
	// Explorer expansion belongs to the core. A collapsed folder has no children
	// in this tree; an expanded one can also be empty or end a page.
	if it.role == .Node && (e.key_code == .LEFT || e.key_code == .RIGHT) && uit_file_keys(t, n) && n.events[.Press] != 0 {
		args := uilua.drag_preset(uiir.str_get(t, t.actions[n.events[.Press]].args_json))
		if args["dir"].(json.Boolean) or_else false {
			if bool(args["expanded"].(json.Boolean) or_else false) == (e.key_code == .RIGHT) do return true
			return uit_dispatch(s, it.index, .Press)
		}
	}
	if it.role == .Node && n.kind == .Tree_Item && n.first_child != 0 {
		#partial switch e.key_code {
		case .LEFT:
			// A selectable tree owns its expansion: never hide selected children from it.
			if n.events[.Toggle] != 0 && n.events[.Press] != 0 do return uit_dispatch(s, it.index, .Press)
			s.last_bounds = {} // folding changes the row geometry without a new tree
			s.collapsed[n.id] = true
			return true
		case .RIGHT:
			s.last_bounds = {}
			delete_key(&s.collapsed, n.id)
			return true
		}
	}
	#partial switch e.key_code {
	case .ENTER, .KP_ENTER, .SPACE:
		if e.key_code == .SPACE && n.kind == .Button && n.events[.Press] != 0 && n.events[.Select] != 0 &&
		   it.focus && it.modal == s.top_modal && uit_trusted(t, n) && .Disabled not_in n.flags {
			return uit_dispatch(s, it.index, .Select)
		}
		return uit_activate(s, s.focused, &it)
	case .ESCAPE:
		if it.dialog != 0 {
			if di := uit_index(t, it.dialog); di != 0 do return uit_dispatch(s, di, .Toggle, "false")
		}
		return false
	case .UP, .DOWN, .LEFT, .RIGHT, .HOME, .END, .J, .K:
		if it.group == 0 do return false
		letter := e.key_code == .J || e.key_code == .K
		if letter && (it.nav != 1 || e.modifiers != 0 || n.kind == .Field || n.kind == .Surface) do return false
		items := make([dynamic]uiir.Node_Id, context.temp_allocator)
		// Include rows farther down a scroll view, but not auxiliary buttons
		// (negative focus order), hidden nodes or controls behind a modal.
		for f in s.order {
			g := s.items[f]
			if g.focus && g.modal == it.modal && g.group == it.group && t.nodes[g.index].focus.order >= 0 do append(&items, f)
		}
		if len(items) == 0 do return false
		at := -1
		for f, k in items do if f == s.focused do at = k
		nav := it.nav
		next := e.key_code == .J || (nav == 1 && e.key_code == .DOWN) || (nav == 2 && e.key_code == .RIGHT) || (nav == 3 && (e.key_code == .DOWN || e.key_code == .RIGHT))
		prev := e.key_code == .K || (nav == 1 && e.key_code == .UP) || (nav == 2 && e.key_code == .LEFT) || (nav == 3 && (e.key_code == .UP || e.key_code == .LEFT))
		to := -1
		switch {
		case next:                  to = at < 0 ? 0 : (at + 1) % len(items)
		case prev:                  to = at < 0 ? len(items) - 1 : (at - 1 + len(items)) % len(items)
		case e.key_code == .HOME:   to = 0
		case e.key_code == .END:    to = len(items) - 1
		}
		if to < 0 do return false
		if shift && n.kind == .Tree_Item && n.events[.Toggle] != 0 && n.events[.Select] != 0 {
			// Do not wrap a range from the first row to the last (or vice versa).
			if (prev && to > at) || (next && to < at) do return true
			other := s.items[items[to]]
			if t.nodes[other.index].kind != .Tree_Item || t.nodes[other.index].component != n.component do return true
			if !uit_dispatch(s, other.index, .Select) do return true
		}
		target := s.items[items[to]]
		if box, found := uit_box(target.elem); found do uit_reveal(s, target.index, box)
		ui_tree_focus(s, items[to], keyboard = true)
		return true
	}
	return false
}

// Text typed (a character, an input method's commit) into the focused field. true when taken.
ui_tree_text_input :: proc(s: ^UI_Tree_State, text: string) -> bool {
	if s.tree == nil || s.focused == 0 do return false
	f, has := &s.fields[s.focused]
	if !has do return false
	idx := uit_index(s.tree, s.focused)
	if idx == 0 || .Disabled in s.tree.nodes[idx].flags do return false
	clear(&s.marked)
	s.ime_caret = 0
	before := len(f.field.buf)
	tf_insert(&f.field, text)
	if len(f.field.buf) != before || text != "" do uit_field_edited(s, idx, f)
	return true
}

// The hand changed a field's text: a draft (kept until the tree's text catches up) whose Change
// goes with the next frame (ui_tree_build), so a search or filter follows the keys as they are
// typed (leaving the field sends it again only when the tree has not caught up)
@(private = "file")
uit_field_edited :: proc(s: ^UI_Tree_State, idx: u32, f: ^UI_Tree_Field) {
	f.dirty, f.live, f.sent, f.reveal = true, true, false, true
}

// The input method's composition in the focused field ("" ends it) and its caret (bytes in it).
ui_tree_ime :: proc(s: ^UI_Tree_State, marked: string, caret := 0) {
	clear(&s.marked)
	s.ime_caret = 0
	f, ok := &s.fields[s.focused]
	if s.focused == 0 || !ok || !utf8.valid_string(marked) do return
	append(&s.marked, marked)
	s.ime_caret = uit_snap(marked, caret)
	f.reveal = true
}

// A field's text as the hand has it (its draft, else the node's) and its caret.
ui_tree_field :: proc(s: ^UI_Tree_State, node: uiir.Node_Id) -> (text: string, cursor: int, draft: bool) {
	if f, ok := &s.fields[node]; ok do return tf_text(&f.field), f.field.cursor, f.dirty
	if s.tree != nil do if idx := uit_index(s.tree, node); idx != 0 {
		text = uiir.str_get(s.tree, s.tree.nodes[idx].text)
		return text, len(text), false
	}
	return "", 0, false
}

// A split's ratio (0.5 until moved).
ui_tree_split_ratio :: proc(s: ^UI_Tree_State, node: uiir.Node_Id) -> f32 {
	if s.tree == nil do return 0.5
	idx := uit_index(s.tree, node)
	if idx == 0 do return 0.5
	return uit_split_ratio(s, idx)
}
