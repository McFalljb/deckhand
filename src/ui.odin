package main

// The window's Clay frame (W14 cutover): the Lua UI tree is the window's UI. Each frame lays out
// the tree through the live bridge (ui_host_bridge.odin: ui_bridge_live_layout, ui_tree.odin, the
// Surface & Layer Registry, surface_registry.odin) and, over it, the host's own protected layers
// (ui_bridge_host_overlays): the confirmation bar the approval natives point at, the quit notice,
// a mod's prompt and toasts. No screen is built here. What is left: Clay's lifecycle, the text,
// size and colour primitives the tree walker and the protected overlays use, hover fades, the
// flashes native surfaces draw (a copied selection's shine), and the painting of Clay's commands
// with the same sokol_gl quads as the terminal. All units are framebuffer pixels; every size and
// colour comes from theme.odin. Nothing animates while idle, and Settings.reduce_motion turns
// motion off.

import "core:fmt"
import "core:math"
import "core:strconv"
import "core:strings"
import "core:time"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"
import sgl "../vendor/sokol-odin/sokol/gl"

ui_memory: []u8

ui_init :: proc() {
	// the agent's chat lays out a line per element: room for long chats
	clay.SetMaxElementCount(1 << 16)
	clay.SetMaxMeasureTextCacheWordCount(1 << 17)
	size := clay.MinMemorySize()
	ui_memory = make([]u8, size)
	arena := clay.CreateArenaWithCapacityAndMemory(uint(size), raw_data(ui_memory))
	clay.Initialize(arena, {1, 1}, {handler = ui_error})
	clay.SetMeasureTextFunction(ui_measure_text, nil)
}

ui_error_count: int

ui_error :: proc "c" (e: clay.ErrorData) {
	context = core.app_context
	ui_error_count += 1
	fmt.eprintln("clay:", e.errorType, string(e.errorText.chars[:e.errorText.length]))
}

// Clay's fontId = font kind | FONT_BOLD (font.odin); UI text is proportional.
ui_measure_text :: proc "c" (text: clay.StringSlice, config: ^clay.TextElementConfig, user: rawptr) -> clay.Dimensions {
	context = core.app_context
	kind, bold := font_id_split(config.fontId)
	return {text_width(string(text.chars[:text.length]), kind, bold, font_id_italic(config.fontId), font_id_semibold(config.fontId), font_id_medium(config.fontId)), text_line_height(kind)}
}

// ---- token helpers ----

px :: proc(v: f32) -> f32 {return v * app.dpi}
// Logical px as Clay's u16 (padding, gaps, borders): clamped to u16's range (NaN: 0), never wrapped.
pu :: proc(v: f32) -> u16 {
	r := math.round(v * app.dpi)
	if !(r > 0) do return 0
	return u16(min(r, 65535))
}
cc :: proc(c: core.Rgba) -> clay.Color {return {f32(c.r), f32(c.g), f32(c.b), f32(c.a)}}
to_rgba :: proc(c: clay.Color) -> core.Rgba {return {u8(c.r), u8(c.g), u8(c.b), u8(c.a)}}

with_alpha :: proc(c: core.Rgba, k: f32) -> core.Rgba {return {c.r, c.g, c.b, u8(f32(c.a) * clamp(k, 0, 1))}}

mix :: proc(a, b: core.Rgba, t: f32) -> core.Rgba {
	k := clamp(t, 0, 1)
	l :: proc(x, y: u8, k: f32) -> u8 {return u8(math.round(f32(x) + (f32(y) - f32(x)) * k))}
	return {l(a.r, b.r, k), l(a.g, b.g, k), l(a.b, b.b, k), l(a.a, b.a, k)}
}

txt :: proc(col: core.Rgba, weight: u16 = WEIGHT_REGULAR) -> clay.TextElementConfig {
	return {textColor = cc(col), fontId = weight, wrapMode = .None}
}

text_w :: proc(s: string, weight: u16 = WEIGHT_REGULAR) -> f32 {
	kind, bold := font_id_split(weight)
	return text_width(s, kind, bold, font_id_italic(weight), font_id_semibold(weight), font_id_medium(weight))
}

// Clips s to max_w pixels (temp allocator when cut), with an ellipsis.
clip :: proc(s: string, max_w: f32, weight: u16 = WEIGHT_REGULAR) -> string {
	kind, bold := font_id_split(weight)
	return text_clip(s, max_w, kind, bold, font_id_italic(weight), font_id_semibold(weight), font_id_medium(weight))
}

// s as at most max_lines lines no wider than max_w, joined with "\n" (temp
// allocator; draw with wrapMode .Newlines): broken at spaces, a word wider
// than a line cut between characters, the last line cut with an ellipsis
// when text is left over. n: the number of lines.
wrap_clip :: proc(s: string, max_w: f32, max_lines: int, weight: u16 = WEIGHT_REGULAR) -> (text: string, n: int) {
	kind, bold := font_id_split(weight)
	flat, _ := strings.replace_all(s, "\n", " ", context.temp_allocator)
	rest := strings.trim_space(flat)
	if rest == "" || max_w <= 0 || max_lines <= 0 do return "", 0
	b := strings.builder_make(context.temp_allocator)
	for rest != "" {
		if n > 0 do strings.write_byte(&b, '\n')
		n += 1
		fit := text_fit(rest, max_w, kind, bold, font_id_italic(weight), font_id_semibold(weight), font_id_medium(weight))
		if n == max_lines || fit == len(rest) {
			strings.write_string(&b, clip(rest, max_w, weight))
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

// "2026-08-21 01:20" (UTC, from the file name) -> "now", "5m", "3h", "2d", "6w", "1y".
rel_time :: proc(when_: string) -> string {
	if len(when_) < 16 do return ""
	n :: proc(s: string) -> int {v, _ := strconv.parse_int(s); return v}
	t, ok := time.components_to_time(n(when_[0:4]), n(when_[5:7]), n(when_[8:10]), n(when_[11:13]), n(when_[14:16]), 0)
	if !ok do return ""
	m := int(time.duration_minutes(time.since(t)))
	switch {
	case m < 1:              return "now"
	case m < 60:             return fmt.tprintf("%dm", m)
	case m < 24 * 60:        return fmt.tprintf("%dh", m / 60)
	case m < 7 * 24 * 60:    return fmt.tprintf("%dd", m / (24 * 60))
	case m < 365 * 24 * 60:  return fmt.tprintf("%dw", m / (7 * 24 * 60))
	}
	return fmt.tprintf("%dy", m / (365 * 24 * 60))
}

// ---- motion ----

// Single-line text config (wrapMode = .None). Pair with clip() or a horizontal-clip leaf box.
txt_single :: proc(col: core.Rgba, weight: u16 = WEIGHT_REGULAR) -> clay.TextElementConfig {
	return {textColor = cc(col), fontId = weight, wrapMode = .None}
}

// Multi-line wrapping text config. Default `.Newlines` pairs with wrap_clip().
txt_wrap :: proc(col: core.Rgba, weight: u16 = WEIGHT_REGULAR, mode: clay.TextWrapMode = .Newlines, align: clay.TextAlignment = .Left) -> clay.TextElementConfig {
	return {textColor = cc(col), fontId = weight, wrapMode = mode, textAlignment = align}
}

// The window's size at the last layout (framebuffer px).
ui_win_w, ui_win_h: f32

// ---- motion ----

Fade :: struct {
	from, to, value: f32,
	t0:              time.Tick,
}

@(private = "file")
fades: map[u32]Fade
@(private = "file")
animating: bool // a fade is mid-way: draw the next frame
@(private = "file")
shine_drawn: bool // a terminal drew a copy shine this frame (term_draw): draw the next one

// Eases towards target (0..1) over dur; returns the current value. An
// element seen for the first time starts at its target.
fade :: proc(id: clay.ElementId, salt: u32, target: f32, dur: time.Duration) -> f32 {
	key := id.id ~ salt
	f, seen := fades[key]
	if !seen || state.settings.reduce_motion {
		fades[key] = {from = target, to = target, value = target}
		return target
	}
	if f.to != target do f.from, f.to, f.t0 = f.value, target, time.tick_now()
	k := f32(time.duration_seconds(time.tick_since(f.t0)) / time.duration_seconds(dur))
	if k >= 1 {
		f.value = f.to
	} else {
		e := 1 - (1 - k) * (1 - k) * (1 - k) // ease-out cubic
		f.value = f.from + (f.to - f.from) * e
		animating = true
	}
	fades[key] = f
	return f.value
}

// Advance once in the window tick, never during layout or one of its retries.
ui_tree_tip_tick :: proc(s: ^UI_Tree_State, now: time.Tick) -> bool {
	if s.tip_since == {} || time.tick_diff(s.tip_since, now) < TIP_DELAY do return false
	s.tip_since = {}
	return true
}

// All visible working marks share one clock. Advance by elapsed time, never
// by the number of paints (or the number of marks on screen).
@(private = "file")
spin_start: time.Tick
@(private = "file")
spin_step: u8
@(private = "file")
spin_drawn: bool

@(private = "file")
spin_phase :: proc(now: time.Tick) -> u8 {
	return u8(time.tick_diff(spin_start, now) / (time.Second / PULSE_FPS) % SPIN_STEPS)
}

ui_wants_frame :: proc() -> bool {
	if ui_bridge_live == nil do return animating || shine_drawn
	s := &ui_bridge_live.tree_state
	now := time.tick_now()
	return ui_tree_tip_tick(s, now) || animating || shine_drawn || s.reflow || s.animating ||
	       (spin_drawn && spin_phase(now) != spin_step)
}

Flash :: struct {
	stamp: i64, // what it last saw (0 = at rest)
	t0:    time.Tick, // when stamp last changed to a non-zero one; {} = done
}

FLASHES_MAX :: 512 // entries kept; past it the ones at rest go (flash_prune)

@(private = "file")
flashes: map[u64]Flash

// 1 the frame stamp changes for key (to anything but 0), decaying linearly to 0 over dur; 0 at
// rest, for stamp 0 and under Reduce motion (a terminal's copied selection: term_view.odin).
flash :: proc(key: u64, stamp: i64, dur: time.Duration = DUR_FLASH) -> f32 {
	return flash_at(key, stamp, dur, time.tick_now())
}

flash_at :: proc(key: u64, stamp: i64, dur: time.Duration, now: time.Tick) -> f32 {
	f, seen := flashes[key]
	if !seen || f.stamp != stamp {
		if !seen && len(flashes) >= FLASHES_MAX do flash_prune()
		f = {stamp = stamp}
		if stamp != 0 && !state.settings.reduce_motion do f.t0 = now
		flashes[key] = f
	}
	if f.t0 == {} do return 0
	if state.settings.reduce_motion {
		flashes[key] = {stamp = stamp}
		return 0
	}
	k := f32(time.duration_seconds(time.tick_diff(f.t0, now)) / time.duration_seconds(dur))
	if k >= 1 || k < 0 {
		flashes[key] = {stamp = stamp}
		return 0
	}
	return 1 - k
}

// Entries at rest go (a running one stays): the table never grows past FLASHES_MAX for long.
@(private = "file")
flash_prune :: proc() {
	rest := make([dynamic]u64, context.temp_allocator)
	for k, f in flashes do if f.t0 == {} do append(&rest, k)
	for k in rest do delete_key(&flashes, k)
}

// A terminal drew a shine (term_view.odin): the next frame is drawn too.
shine_frame :: proc() {shine_drawn = true}

SALT_SELECT :: 0x9e3779b9
SALT_SHINE :: 0x165667b1_00000000

// A hovered or selected element's background and emphasis (0..1), faded.
overlay :: proc(id: clay.ElementId, selected, hovered: bool) -> (bg: clay.Color, emphasis: f32) {
	th := theme()
	s := fade(id, SALT_SELECT, selected ? 1 : 0, DUR_SWITCH)
	h := fade(id, 0, hovered ? 1 : 0, DUR_HOVER)
	a := f32(th.selected.a) * s + f32(th.hover.a) * h
	return cc({th.selected.r, th.selected.g, th.selected.b, u8(min(a, 255))}), max(s, h)
}

spacer :: proc() {
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {}
}

gap :: proc(h: f32) {
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(h))}}}) {}
}

dot :: proc(col: core.Rgba) {
	if clay.UI()({
		layout = {sizing = {clay.SizingFixed(px(DOT)), clay.SizingFixed(px(DOT))}},
		backgroundColor = cc(col),
		cornerRadius = clay.CornerRadiusAll(px(DOT / 2)),
	}) {}
}

// ---- the protected overlays' controls ----

UI_Button_Variant :: enum u8 {
	Primary,
	Secondary,
}

KEYS_ALPHA :: 0.7 // a button's shortcut beside its label

// A host overlay's button (the confirmation bar, the quit notice, a mod's prompt): hovered when
// the pointer is over it. The overlay's own event handler hit-tests it by id (inside).
ui_button :: proc(id: clay.ElementId, label: string, variant: UI_Button_Variant = .Secondary, hovered := false, small := false, keys := "") {
	th := theme()
	font: u16 = variant == .Primary ? (small ? FONT_UI_SMALL | WEIGHT_BOLD : WEIGHT_BOLD) : (small ? FONT_UI_SMALL : WEIGHT_REGULAR)
	pad_x := f32(small ? SP_2 : SP_3)
	h := fade(id, 0, hovered || inside(id, app.pointer.x, app.pointer.y) ? 1 : 0, DUR_HOVER)
	bg: clay.Color
	fg := th.text
	switch variant {
	case .Primary:
		bg = cc(mix(th.accent, th.text, h * TINT_PRIMARY_HOVER))
		fg = th.text_on_accent
	case .Secondary:
		bg = cc(mix(th.bg_elevated, th.text, TINT_BUTTON + h * (TINT_BUTTON_HOVER - TINT_BUTTON)))
	}
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(small ? SEGMENT_H : BUTTON_H))}, padding = {pu(pad_x), pu(pad_x), 0, 0}, childAlignment = {x = .Center, y = .Center}},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(small ? RADIUS_SM : RADIUS_MD)),
	}) {
		clay.TextDynamic(label, txt_single(fg, font))
		if keys != "" {
			if clay.UI()({layout = {sizing = {clay.SizingFixed(px(SP_2)), clay.SizingFit()}}}) {}
			clay.TextDynamic(keys, txt_single(with_alpha(fg, KEYS_ALPHA), FONT_UI_SMALL))
		}
	}
}

UI_Text_Input_Cfg :: struct {
	box_id:      clay.ElementId,
	text_id:     clay.ElementId,
	field:       ^Text_Field,
	placeholder: string,
	focused:     bool,
	width:       f32, // 0 = SizingGrow()
	height:      f32, // logical px, default FIELD_H
	radius:      f32, // logical px, default RADIUS_MD
	bg:          core.Rgba,
	weight:      u16,
	lead_icon:   core.Icon,
	show_clear:  bool,
	clear_id:    clay.ElementId,
}

// A single-line field of a host overlay (a mod's prompt): its text scrolled so the caret shows;
// the caret and selection are drawn after the layout (ui_draw_field_cursor).
ui_text_input :: proc(cfg: UI_Text_Input_Cfg) {
	th := theme()
	h := cfg.height > 0 ? cfg.height : FIELD_H
	radius := cfg.radius > 0 ? cfg.radius : RADIUS_MD
	bg := cfg.bg != {} ? cfg.bg : th.bg_field
	box_w := cfg.width > 0 ? cfg.width : px(200)
	extra := cfg.lead_icon != .None ? px(ICON_SIZE_SM + SP_1) : 0
	if cfg.show_clear do extra += px(ROW_BUTTON + SP_1)
	inner_w := max(box_w - px(2 * SP_2) - extra, px(24))
	f := cfg.field
	// the caret stays in view
	shown, mlo, mhi := tf_display(f, cfg.focused ? ime.marked : "")
	caret := ime.marked != "" && cfg.focused ? mlo + clamp(ime.caret, 0, mhi - mlo) : clamp(f.cursor, 0, len(shown))
	cx := text_w(shown[:caret], cfg.weight)
	margin := px(CARET_W + 4)
	if !cfg.focused do f.scroll_x = 0
	else if cx - f.scroll_x > inner_w - margin do f.scroll_x = cx - (inner_w - margin)
	else if cx < f.scroll_x do f.scroll_x = cx
	f.scroll_x = max(0, min(f.scroll_x, max(0, text_w(shown, cfg.weight) - inner_w + margin)))
	if clay.UI(cfg.box_id)({
		layout = {sizing = {cfg.width > 0 ? clay.SizingFixed(cfg.width) : clay.SizingGrow(), clay.SizingFixed(px(h))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childGap = pu(SP_1), childAlignment = {y = .Center}},
		backgroundColor = cc(bg),
		cornerRadius = clay.CornerRadiusAll(px(radius)),
		border = {color = cc(cfg.focused ? th.accent : th.border), width = clay.BorderOutside(pu(cfg.focused ? FOCUS_RING_W : core.BORDER_W))},
	}) {
		if cfg.lead_icon != .None do icon(cfg.lead_icon, th.text_muted, ICON_SIZE_SM)
		if clay.UI(clay.ID("ui_in_clip", cfg.text_id.id))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childAlignment = {y = .Center}},
			clip = {horizontal = true, childOffset = {-f.scroll_x, 0}},
		}) {
			if clay.UI(cfg.text_id)({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
				if shown == "" && cfg.placeholder != "" do clay.TextDynamic(clip(cfg.placeholder, inner_w, cfg.weight), txt_single(th.text_muted, cfg.weight))
				else do clay.TextDynamic(shown, txt_single(th.text, cfg.weight))
			}
		}
		if cfg.show_clear {
			hov := inside(cfg.clear_id, app.pointer.x, app.pointer.y)
			cbg, _ := overlay(cfg.clear_id, false, hov)
			if clay.UI(cfg.clear_id)({
				layout = {sizing = {clay.SizingFixed(px(ROW_BUTTON)), clay.SizingFixed(px(ROW_BUTTON))}, childAlignment = {x = .Center, y = .Center}},
				backgroundColor = cbg,
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				icon(.Close, hov ? th.text : th.text_muted, ICON_SIZE_SM)
			}
		}
	}
}

// ---- layout ----

// A new frame: what asked for the next one (a fade, a shine, a spinner) asks again (ui_layout; tests).
ui_frame_requests_reset :: proc() {animating, shine_drawn, spin_drawn = false, false, false}

// Layout passes so far (ui_layout): what was laid out in the last one is on screen.
ui_layout_pass: u64

// The frame's layout: the Lua tree with the host's protected layers over it (ui_host_bridge.odin).
ui_layout :: proc(w, h: f32) -> clay.ClayArray(clay.RenderCommand) {
	ui_layout_pass += 1
	ui_frame_requests_reset()
	ui_win_w = w
	ui_win_h = h
	confirm_bar_sync_focus()
	mod_prompt_sync()
	return ui_bridge_live_layout(w, h)
}

// The host's own layers over the Lua tree, in its layout: the confirmation bar the approval
// natives point at (in the room the tree leaves it at the window's top: host_bars_h) with the quit
// notice under it (over the desk: it keeps no room), a mod's prompt (below them both: the core's
// confirmation is never trapped behind it) and toasts. Each is a layer of
// the registry over the tree: a mod's prompt blocks everything below it; the bar and a toast take
// the points they paint (a region of no tree node), so a click on the bar's Confirm, a prompt's
// row or a toast's button never reaches a tree node under it (ui_bridge_live_event leaves the
// event to the window's own handlers: host_overlay_event).
ui_bridge_host_overlays :: proc() {
	w, h := ui_win_w, ui_win_h
	ui_bridge_overlay_layer({"uit_confirm", "confirm_bar", "quit_notice"}, i16(Layer.Modal_Prompt), false)
	ui_bridge_overlay_layer({"mod_prompt_scrim"}, Z_MODAL_PROMPT, true)
	ui_bridge_overlay_layer({"toast"}, Z_TOAST, false)
	if quit_notice.shown || len(state.pending_confirmations) > 0 {
		// over a mod's prompt (Z_MODAL_PROMPT), in the same layer
		if clay.UI(clay.ID("uit_confirm"))({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, layoutDirection = .TopToBottom}, floating = {attachTo = .Root, zIndex = i16(Layer.Modal_Prompt) + 1}}) {
			if len(state.pending_confirmations) > 0 do confirm_bar(state.pending_confirmations[0])
			quit_notice_bar() // the first close over a background core (quit_notice.odin)
		}
	}
	pane_chrome_overlays(w, h) // a surface's menu, the outline, a link's tip (pane_chrome.odin)
	if mod_prompt_open() do mod_prompt_layout(w, h, min(host_bars_h() + quit_notice_h(), h))
	toast_layout(w, h)
	if inspect.on do inspect_layout(w, h)
}

// The room the window keeps above the tree (ui_bridge_live_layout): the confirmation bar's (0
// without one). Not the quit notice's: it shows over the desk for a moment (a close), and taking
// room for it would resize every terminal and back. The bar's own height never changes with its
// focus or its queue (confirm_text), so neither resizes one either.
host_bars_h :: proc() -> f32 {return confirm_bar_h()}

// The leading room of a host bar. The topmost one (the confirmation bar, else the quit notice) is
// where the window's title bar is: the traffic lights, which the OS draws over the window's top
// left (LIGHTS_X, LIGHTS_W), sit at its start, so its dot and words begin past them.
// Logical px.
host_bar_lead :: proc(topmost: bool) -> f32 {return topmost ? LIGHTS_X + LIGHTS_W + SP_2 : TERM_PAD}

// "" when the confirmation bar and the tree s laid out in a window w wide agree (AGENTS.md rule 1):
// the bar's box is the window's top host_bars_h() (none laid out without one), and the tree starts
// at its bottom (its dialogs, sheets and menus within it: ui_tree_layout), so no node of the tree is
// under the bar. After each live layout (ui_bridge_live_layout) in test builds.
host_bars_check :: proc(s: ^UI_Tree_State, w: f32) -> string {
	h := host_bars_h()
	d := clay.GetElementData(clay.ID("confirm_bar"))
	if h == 0 {
		if d.found do return "host bars: a confirmation bar laid out without one"
	} else {
		b := d.boundingBox
		if !d.found || abs(b.x) > 0.5 || abs(b.y) > 0.5 || abs(b.width - w) > 0.5 || abs(b.height - h) > 0.5 {
			return fmt.tprintf("host bars: the bar's box %v is not the window's top %v", b, h)
		}
	}
	if s.tree == nil || s.tree.root == 0 do return ""
	if r := clay.GetElementData(uit_elem(s, s.tree.root, .Root)); r.found && abs(r.boundingBox.y - h) > 0.5 {
		return fmt.tprintf("host bars: the tree starts at %v, not at the bar's bottom %v", r.boundingBox.y, h)
	}
	return ""
}

// A host overlay's layer (claimed by its Clay elements; nothing when it is not laid out): blocks
// everything below it, or takes the points it paints (a region of no tree node).
@(private = "file")
ui_bridge_overlay_layer :: proc(names: []string, z: i16, blocks: bool) {
	owner := shadow_node(clay.ID(names[0]))
	layer_open(layer_of_z(z), owner, blocks, strings.has_suffix(names[0], "_scrim"), blocks_below = blocks)
	for name in names[1:] do layer_claim(shadow_node(clay.ID(name)))
	layer_close()
	if !blocks do hit_add({rect = surface_registry.win, owner = owner})
}

// A press on a protected overlay's control (before the tree): the confirmation bar's Confirm,
// Cancel or its body, the quit notice's buttons. True: taken.
host_overlay_press :: proc(x, y: f32) -> bool {
	if h, ok := quit_notice_hit(x, y); ok {
		quit_notice_answer(h)
		return true
	}
	if len(state.pending_confirmations) > 0 {
		pc := state.pending_confirmations[0]
		switch {
		case inside(clay.ID("confirm_yes"), x, y):
			if pc.command != nil && bar_click_ok(pc.token) do confirm_pending(pc.token)
			return true
		case inside(clay.ID("confirm_no"), x, y):
			if bar_click_ok(pc.token) do cancel_pending(pc.token)
			return true
		case inside(clay.ID("confirm_bar"), x, y):
			confirm_bar_focus_head()
			return true
		}
	}
	return inside(clay.ID("quit_notice"), x, y)
}

// ---- the confirmation bar ----

// Queue badge shown in the confirmation bar when more than one confirmation is pending.
confirm_queue_text :: proc() -> string {
	n := len(state.pending_confirmations)
	if n <= 1 do return ""
	return fmt.tprintf("1 of %d", n)
}

// The oldest pending confirmation's summary as the bar shows it: wrapped to
// the room left of its buttons, at most CONFIRM_LINES lines (the last cut
// with an ellipsis), so Cancel and Confirm always stay in the window. The
// room keeps the focused bar's Esc and Enter hints and a queue count's badge
// whether they show or not: focusing the bar or another confirmation queued
// never changes its lines, so never the bar's height (and the terminals under it).
@(private = "file")
confirm_text :: proc(pc: core.Pending_Confirmation) -> (text: string, lines: int) {
	bar_w := ui_win_w // the bar spans the window
	used := px(host_bar_lead(true) + TERM_PAD + DOT + SP_1 + 4 * SP_2 + 4 * SP_3) + text_w("Cancel")
	used += px(SP_2) + text_w("Esc", FONT_UI_SMALL)
	if pc.command != nil do used += text_w("Confirm", WEIGHT_BOLD) + px(SP_2) + text_w("Enter", FONT_UI_SMALL)
	used += text_w("1 of 9999", FONT_UI_SMALL) + px(2 * SP_1 + 2 * SP_2) // the queue count's badge
	return wrap_clip(pc.summary, max(bar_w - used, px(80)), CONFIRM_LINES)
}

// The confirmation bar's height (0 without one): one line's bar, taller
// when its summary wraps.
confirm_bar_h :: proc() -> f32 {
	if len(state.pending_confirmations) == 0 do return 0
	_, n := confirm_text(state.pending_confirmations[0])
	return max(px(BAR_H), f32(n) * text_line_height(.UI) + px(2 * SP_2))
}

// The oldest pending confirmation, as a bar above the tabs (the quit notice, when it shows, under it).
confirm_bar :: proc(pc: core.Pending_Confirmation) {
	th := theme()
	focused := confirm_bar_is_focused()
	text, _ := confirm_text(pc)
	queue_lbl := confirm_queue_text()
	if clay.UI(clay.ID("confirm_bar"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(confirm_bar_h())}, padding = {pu(host_bar_lead(true)), pu(TERM_PAD), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_elevated),
		border = {color = cc(focused ? th.accent : th.border), width = {bottom = pu(focused ? FOCUS_RING_W : core.BORDER_W)}},
	}) {
		dot(th.waiting)
		gap_w :: proc() {if clay.UI()({layout = {sizing = {clay.SizingFixed(px(SP_1)), clay.SizingFit()}}}) {}}
		gap_w()
		if queue_lbl != "" {
			if clay.UI(clay.ID("confirm_count"))({
				layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(18))}, padding = {pu(SP_1), pu(SP_1), 0, 0}, childAlignment = {y = .Center}},
				backgroundColor = cc(with_alpha(th.waiting, 0.16)),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				clay.TextDynamic(queue_lbl, txt_single(th.waiting, FONT_UI_SMALL))
			}
		}
		// takes the room between the dot and the buttons (clipped, should a line still be too wide)
		if clay.UI(clay.ID("confirm_text"))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}, clip = {horizontal = true}}) {
			cfg := txt(th.text)
			cfg.wrapMode = .Newlines
			clay.TextDynamic(text, cfg)
		}
		ui_button(clay.ID("confirm_no"), "Cancel", .Secondary, keys = focused ? "Esc" : "")
		if pc.command != nil do ui_button(clay.ID("confirm_yes"), "Confirm", .Primary, keys = focused ? "Enter" : "") // nil: a newer core's command (confirm_pending)
	}
}

// ---- fields ----

// The focused host text field, its text element and its box: a mod's prompt's, else a surface
// bar's (pane_chrome.odin). The tree draws its own fields' carets.
focused_field :: proc() -> (f: ^Text_Field, text_id, box_id: clay.ElementId) {
	if inspect.composing do return &inspect.field, clay.ID("inspect_text"), clay.ID("inspect_input")
	if !mod_prompt_open() do return surface_focused_field()
	if state.mod_prompt.kind == .Input do return &mod_prompt_ui.field, clay.ID("mod_prompt_field"), clay.ID("mod_prompt_input")
	if mod_prompt_pick_searchable() do return &mod_prompt_ui.filter, clay.ID("mod_prompt_filter_text"), clay.ID("mod_prompt_filter_box")
	return nil, {}, {}
}

// Caret, selection and composition underline of the focused field (after
// ui_draw). Also remembers the caret for the input method's candidate window.
ui_draw_field_cursor :: proc(cmds: clay.ClayArray(clay.RenderCommand)) {
	f, text_id, box_id := focused_field()
	if f == nil do return
	d := clay.GetElementData(text_id)
	if !d.found do return
	th := theme()
	b := d.boundingBox
	weight := mod_prompt_open() ? mod_prompt_field_weight() : ui_input_weight(text_id)
	kind, _ := font_id_split(weight)
	lh := text_line_height(kind)
	// Intersect caret/selection/IME rectangles with the inner text clip box (ui_in_clip) when present,
	// so selection never paints over leading icons or trailing clear buttons; fall back to box_id.
	clip_x0, clip_x1: f32 = -1e9, 1e9
	if cd := clay.GetElementData(clay.ID("ui_in_clip", text_id.id)); cd.found && cd.boundingBox.width > 0 {
		clip_x0 = cd.boundingBox.x
		clip_x1 = cd.boundingBox.x + cd.boundingBox.width
	} else if bd := clay.GetElementData(box_id); bd.found && bd.boundingBox.width > 0 {
		clip_x0 = bd.boundingBox.x + px(core.BORDER_W)
		clip_x1 = bd.boundingBox.x + bd.boundingBox.width - px(core.BORDER_W)
	}
	draw_clipped_rect :: proc(x, y, w, h, c0, c1: f32, col: core.Rgba) {
		rx0 := max(x, c0)
		rx1 := min(x + w, c1)
		if rx1 > rx0 do draw_rect(rx0, y, rx1 - rx0, h, col)
	}
	shown, mlo, mhi := tf_display(f, ime.marked)
	if ime.marked != "" {
		x0, x1 := text_w(shown[:mlo], weight), text_w(shown[:mhi], weight)
		draw_clipped_rect(b.x + x0, b.y + lh - px(core.BORDER_W), x1 - x0, px(core.BORDER_W), clip_x0, clip_x1, th.text)
		xc := text_w(shown[:mlo + clamp(ime.caret, 0, mhi - mlo)], weight)
		cw := max(1, px(CARET_W))
		draw_clipped_rect(b.x + xc, b.y, cw, lh, clip_x0, clip_x1, th.accent)
		ime.caret_rect = {clamp(b.x + xc, clip_x0, clip_x1), b.y, px(CARET_W), lh}
		return
	}
	lo, hi := tf_selection(f)
	s := tf_text(f)
	xc, xlo, xhi := text_w(s[:f.cursor], weight), text_w(s[:lo], weight), text_w(s[:hi], weight)
	if hi > lo do draw_clipped_rect(b.x + xlo, b.y, xhi - xlo, lh, clip_x0, clip_x1, th.selection)
	cw := max(1, px(CARET_W))
	draw_clipped_rect(b.x + xc, b.y, cw, lh, clip_x0, clip_x1, th.accent)
	ime.caret_rect = {clamp(b.x + xc, clip_x0, clip_x1), b.y, px(CARET_W), lh}
}

// Byte offset in the focused field under x (framebuffer px).
field_offset_at :: proc(f: ^Text_Field, text_id: clay.ElementId, x: f32) -> int {
	d := clay.GetElementData(text_id)
	if !d.found do return len(f.buf)
	kind, _ := font_id_split(ui_input_weight(text_id))
	return text_offset_at(tf_text(f), x - d.boundingBox.x, kind)
}

// Where pane p's tab draws: below its bars in the surface the tree placed (its pane's rect).
pane_draw_rect :: proc(p: ^core.Pane) -> [4]f32 {
	if p == nil do return app.pane
	return pane_rect(p)
}

// Where draw_round_rect and draw_border put their quads: draw_rect, or a test's recorder.
Rect_Sink :: #type proc(x, y, w, h: f32, col: core.Rgba)

// A corner's radius in whole px: at most half the box (a pill), 0 when under 1 px.
corner_px :: proc(radius, w, h: f32) -> f32 {
	r := math.floor(min(radius, w / 2, h / 2))
	return r < 1 ? 0 : r
}

// How far row i of a corner of radius r (row 0 the box's outer edge) starts in from the side:
// the circle's edge at the row's centre.
corner_inset :: proc(r: f32, i: int) -> f32 {
	if f32(i) >= r do return 0
	dy := r - f32(i) - 0.5
	return r - math.sqrt(r * r - dy * dy)
}

// One pixel row of the cover between a and b px in from a side (a < b, fractional), each end's
// partly covered pixel at its share of col's alpha. From the left side (x up) or the right (x + w
// down), so a right corner is the left one mirrored to the pixel. A pixel under 1% is left out.
row_span :: proc(x, w, row_y, a, b: f32, right: bool, col: core.Rgba, rect: Rect_Sink) {
	put :: proc(x, w, row_y, from, n: f32, right: bool, col: core.Rgba, rect: Rect_Sink) {
		rect(right ? x + w - from - n : x + from, row_y, n, 1, col)
	}
	if b - a <= 0.01 do return
	full, last := math.ceil(a), math.floor(b)
	if full > last { 	// both ends in one pixel
		put(x, w, row_y, last, 1, right, with_alpha(col, b - a), rect)
		return
	}
	if full - a > 0.01 do put(x, w, row_y, full - 1, 1, right, with_alpha(col, full - a), rect)
	if last > full do put(x, w, row_y, full, last - full, right, col, rect)
	if b - last > 0.01 do put(x, w, row_y, last, 1, right, with_alpha(col, b - last), rect)
}

// A filled rectangle with rounded corners (each its own radius), drawn as one quad per pixel row
// in the corners, with an anti-aliased edge pixel.
draw_round_rect :: proc(x, y, w, h: f32, radius: clay.CornerRadius, col: core.Rgba, rect: Rect_Sink = draw_rect) {
	tl, tr := corner_px(radius.topLeft, w, h), corner_px(radius.topRight, w, h)
	bl, br := corner_px(radius.bottomLeft, w, h), corner_px(radius.bottomRight, w, h)
	top, bottom := max(tl, tr), max(bl, br)
	if top + bottom == 0 {
		rect(x, y, w, h, col)
		return
	}
	if h - top - bottom > 0 do rect(x, y + top, w, h - top - bottom, col)
	// rows from the top (y down) and from the bottom (y + h - 1 up)
	ends := [2]struct {
		l, r, n: f32,
		up:      bool,
	}{{tl, tr, top, false}, {bl, br, bottom, true}}
	for e in ends {
		for i in 0 ..< int(e.n) {
			row_y := e.up ? y + h - 1 - f32(i) : y + f32(i)
			l, r := corner_inset(e.l, i), corner_inset(e.r, i)
			lf, rf := math.ceil(l), math.ceil(r)
			rect(x + lf, row_y, w - lf - rf, 1, col)
			if lf - l > 0.01 do rect(x + lf - 1, row_y, 1, 1, with_alpha(col, lf - l))
			if rf - r > 0.01 do rect(x + w - rf, row_y, 1, 1, with_alpha(col, rf - r))
		}
	}
}

// A border inside the box: each side its own width, laid over the fill (draw_round_rect) and
// following its corners. A corner is rounded where it has a radius and both of its sides have a
// border narrower than the radius: rows of a ring, the fill's own outer edge (same rows, same
// edge pixels) and inside it the inner curve (radius minus each side's width; an ellipse when
// the two widths differ). Elsewhere sides stay straight: a lone side runs the box's full length,
// and at a square corner the top and bottom run through while the left and right stop at them,
// so no pixel is drawn twice (a see-through colour would darken there).
draw_border :: proc(x, y, w, h: f32, bd: clay.BorderRenderData, rect: Rect_Sink = draw_rect) {
	col := to_rgba(bd.color)
	if col.a == 0 do return
	t, b := f32(bd.width.top), f32(bd.width.bottom)
	l, r := f32(bd.width.left), f32(bd.width.right)
	// A corner follows the box's curve when a side meeting there is drawn and thinner than the
	// radius; with one side alone (a 2 px selection edge) it tapers along the curve, as CSS does.
	round :: proc(radius, w, h, side_a, side_b: f32) -> f32 {
		k := corner_px(radius, w, h)
		return (side_a > 0 || side_b > 0) && side_a < k && side_b < k ? k : 0
	}
	tl, tr := round(bd.cornerRadius.topLeft, w, h, t, l), round(bd.cornerRadius.topRight, w, h, t, r)
	bl, br := round(bd.cornerRadius.bottomLeft, w, h, b, l), round(bd.cornerRadius.bottomRight, w, h, b, r)

	if t > 0 && w - tl - tr > 0 do rect(x + tl, y, w - tl - tr, t, col)
	if b > 0 && w - bl - br > 0 do rect(x + bl, y + h - b, w - bl - br, b, col)
	// the left and right start below the top's straight run (or its rounded corner)
	if l > 0 {
		y0, y1 := tl > 0 ? tl : t, bl > 0 ? bl : b
		if h - y0 - y1 > 0 do rect(x, y + y0, l, h - y0 - y1, col)
	}
	if r > 0 {
		y0, y1 := tr > 0 ? tr : t, br > 0 ? br : b
		if h - y0 - y1 > 0 do rect(x + w - r, y + y0, r, h - y0 - y1, col)
	}

	// The rounded corners. k: the radius; across: the width of the top or bottom; side: the left
	// or right's. Row i lies within the top/bottom band (to the corner's end at k) or crosses the
	// inner curve, an ellipse with radii k - side by k - across centred k in from both sides.
	corners := [4]struct {
		k, across, side: f32,
		right, up:       bool,
	}{{tl, t, l, false, false}, {tr, t, r, true, false}, {bl, b, l, false, true}, {br, b, r, true, true}}
	for c in corners {
		if c.k == 0 do continue
		rx, ry := c.k - c.side, c.k - c.across
		for i in 0 ..< int(c.k) {
			row_y := c.up ? y + h - 1 - f32(i) : y + f32(i)
			inner := c.k
			if f32(i) >= c.across {
				dy := (c.k - f32(i) - 0.5) / ry
				inner = c.side + rx * (1 - math.sqrt(max(1 - dy * dy, 0)))
			}
			row_span(x, w, row_y, corner_inset(c.k, i), inner, c.right, col, rect)
		}
	}
}

ui_scissor_intersection :: proc(scissor_stack: [][4]f32, b: clay.BoundingBox) -> (clip: [4]f32, visible: bool) {
	// Snap both edges to pixel centres. Truncating origin and extent
	// separately can scissor off a field's one-pixel trailing border.
	next := [4]f32{math.round(b.x), math.round(b.y), math.round(b.x + b.width), math.round(b.y + b.height)}
	if len(scissor_stack) > 0 {
		cur_s := scissor_stack[len(scissor_stack) - 1]
		next = {max(cur_s[0], next[0]), max(cur_s[1], next[1]), min(cur_s[2], next[2]), min(cur_s[3], next[3])}
	}
	return next, next.x < next.z && next.y < next.w
}

// What ui_draw runs of Clay's commands: none inside an empty scissor (Metal's Sokol backend clamps
// an empty scissor to one pixel: the whole clipped subtree is skipped, nested scissors too; ui_draw
// opens the skip at its ScissorStart), and no paint inside a reveal node at rest (ui_tree.odin
// UIT_VEIL: from its OverlayColorStart to its End, matched by element id as Clay leaves out the
// start of an offscreen element). The veils are kept inside a skip too: Clay puts an element's
// OverlayColorStart before its own ScissorStart and its End before its ScissorEnd.
UI_Draw_Pass :: struct {
	skipping: int,
	veils:    [dynamic]u32,
}

ui_draw_pass :: proc(p: ^UI_Draw_Pass, cmd: ^clay.RenderCommand) -> (run: bool) {
	#partial switch cmd.commandType {
	case .OverlayColorStart:
		append(&p.veils, cmd.id)
		return false
	case .OverlayColorEnd:
		if len(p.veils) > 0 && p.veils[len(p.veils) - 1] == cmd.id do pop(&p.veils)
		return false
	}
	if p.skipping > 0 {
		if cmd.commandType == .ScissorStart do p.skipping += 1
		if cmd.commandType == .ScissorEnd do p.skipping -= 1
		return false
	}
	#partial switch cmd.commandType {
	case .Rectangle, .Text, .Border, .Custom, .Image:
		return len(p.veils) == 0
	}
	return true
}

// Draws Clay's commands [from, to) (inside draw_begin/draw_end).
ui_draw :: proc(cmds: clay.ClayArray(clay.RenderCommand), from, to: i32) {
	scissor_stack: [dynamic][4]f32
	scissor_stack.allocator = context.temp_allocator
	pass := UI_Draw_Pass{veils = make([dynamic]u32, context.temp_allocator)}
	// a veil opens and closes inside one Clay root, so inside one layer's range
	when ODIN_DEBUG || ODIN_TEST do defer assert(len(pass.veils) == 0, "ui_draw: a reveal veil left open")
	for i in from ..< to {
		cmd := &cmds.internalArray[i]
		if !ui_draw_pass(&pass, cmd) do continue
		b := cmd.boundingBox
		switch cmd.commandType {
		case .Rectangle:
			rd := cmd.renderData.rectangle
			if rd.backgroundColor.a == 0 do continue
			draw_round_rect(b.x, b.y, b.width, b.height, rd.cornerRadius, to_rgba(rd.backgroundColor))
		case .Text:
			t := cmd.renderData.text
			col := to_rgba(t.textColor)
			if col.a == 0 do continue
			kind, bold := font_id_split(t.fontId)
			draw_text(b.x, b.y, string(t.stringContents.chars[:t.stringContents.length]), col, kind, bold, font_id_italic(t.fontId), font_id_semibold(t.fontId), font_id_medium(t.fontId))
		case .Border:
			draw_border(b.x, b.y, b.width, b.height, cmd.renderData.border)
		case .ScissorStart:
			next, visible := ui_scissor_intersection(scissor_stack[:], b)
			if !visible {pass.skipping = 1; continue}
			sgl.end()
			append(&scissor_stack, next)
			sgl.scissor_rect(i32(next[0]), i32(next[1]), i32(max(f32(0), next[2] - next[0])), i32(max(f32(0), next[3] - next[1])), true)
			sgl.begin_quads()
		case .ScissorEnd:
			sgl.end()
			if len(scissor_stack) > 0 do pop(&scissor_stack)
			if len(scissor_stack) > 0 {
				cur_s := scissor_stack[len(scissor_stack) - 1]
				sgl.scissor_rect(i32(cur_s[0]), i32(cur_s[1]), i32(max(f32(0), cur_s[2] - cur_s[0])), i32(max(f32(0), cur_s[3] - cur_s[1])), true)
			} else {
				sgl.scissor_rect(0, 0, 1 << 15, 1 << 15, true)
			}
			sgl.begin_quads()
		case .Custom:
			ic, col, param := icon_of_command(cmd)
			if ic == .Mark_Working && col.a != 0 && ui_bridge_live != nil && !ui_bridge_live.tree_state.reduce_motion {
				clip, visible := ui_scissor_intersection(scissor_stack[:], b)
				if !visible || clip.z <= 0 || clip.w <= 0 || clip.x >= ui_win_w || clip.y >= ui_win_h do continue
				if !spin_drawn {
					now := time.tick_now()
					if spin_start == {} do spin_start = now
					spin_step, spin_drawn = spin_phase(now), true
				}
				param = spin_step
			}
			x, y, iw, ih := icon_draw_box(cmd) // a flashing mark pops about its centre (status_mark_el)
			draw_icon(ic, x, y, iw, ih, col, param)
		case .None, .Image, .OverlayColorStart, .OverlayColorEnd:
		}
	}
}
