package main

// Clay layout: left column (projects, then the selected project's sessions),
// the tab strip and terminal pane, and an optional right column; widths come
// from State.layout. Clay runs only on frames that redraw; its render
// commands are drawn with the same sokol_gl quads as the terminal. All units
// are framebuffer pixels; every size and colour comes from theme.odin.
//
// Motion: hover and selection fade (ease-out), a pulsing dot for running
// tabs, a one-shot flash when a status turns waiting, finished or error (and
// a copied terminal selection's shine). Each only redraws while it moves and
// is seen (ui_wants_frame); nothing animates while idle, and
// Settings.reduce_motion turns them all off.

import "core:fmt"
import "core:math"
import "core:strconv"
import "core:strings"
import "core:time"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"
import sgl "../vendor/sokol-odin/sokol/gl"

// Renaming the selected project (its row in the left column).
rename_field: Text_Field
rename_session: string // the Claude session whose row the rename field takes (focus widget rename_session; ui_sidebar.odin)

ui_memory: []u8

// What the pointer is over (from the last layout), for hover states.
ui_hover: Hit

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
	return {text_width(string(text.chars[:text.length]), kind, bold, font_id_italic(config.fontId), font_id_semibold(config.fontId)), text_line_height(kind)}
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
	return text_width(s, kind, bold, font_id_italic(weight), font_id_semibold(weight))
}

// Clips s to max_w pixels (temp allocator when cut), with an ellipsis.
clip :: proc(s: string, max_w: f32, weight: u16 = WEIGHT_REGULAR) -> string {
	kind, bold := font_id_split(weight)
	return text_clip(s, max_w, kind, bold, font_id_italic(weight), font_id_semibold(weight))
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
		fit := text_fit(rest, max_w, kind, bold, font_id_italic(weight), font_id_semibold(weight))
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

Fade :: struct {
	from, to, value: f32,
	t0:              time.Tick,
}

@(private = "file")
fades: map[u32]Fade
@(private = "file")
animating: bool // a fade is mid-way: draw the next frame
@(private = "file")
pulsing: bool // a running dot is on screen: draw at PULSE_FPS
@(private = "file")
pulse_drawn: i64 // pulse step of the last drawn frame

@(private = "file")
pulse_step :: proc() -> i64 {
	// reduce motion: the dot is static; redraw once a second so it still
	// turns idle when output stops
	step := state.settings.reduce_motion ? time.Second : time.Second / PULSE_FPS
	return time.tick_now()._nsec / i64(step)
}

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

// PULSE_MIN..1 brightness of a running dot, stepped at PULSE_FPS.
@(private = "file")
pulse :: proc() -> f32 {
	pulsing = true // keeps redraws coming until no running dot is left
	if state.settings.reduce_motion do return 1
	period := f64(PULSE_PERIOD) / f64(time.Second)
	t := f64(time.tick_now()._nsec / i64(time.Second / PULSE_FPS)) / PULSE_FPS
	wave := 0.5 + 0.5 * math.cos(2 * math.PI * t / period) // 1 -> 0 -> 1
	return PULSE_MIN + (1 - PULSE_MIN) * f32(wave)
}

// True for motion, or once more after scrolling a panel after layout (built at the old offset).
ui_wants_frame :: proc() -> bool {
	again := scroll_adjusted
	scroll_adjusted = false
	return again || animating || peek_moving || flash_seen || shine_drawn || pane_motion.moving || ((pulsing || spinning) && pulse_step() != pulse_drawn) || (ages_shown && age_minute() != age_minute_drawn)
}

// ---- flash: a one-shot 1 -> 0 ----

Flash :: struct {
	stamp: i64, // what it last saw (0 = at rest)
	t0:    time.Tick, // when stamp last changed to a non-zero one; {} = done
}

FLASHES_MAX :: 512 // entries kept; past it the ones at rest go (flash_prune)
FLASH_LIT_MAX :: 16

@(private = "file")
flashes: map[u64]Flash
@(private = "file")
flash_lit: [FLASH_LIT_MAX]u32 // the elements that host a running flash this layout (flash_host)
@(private = "file")
flash_lit_n: int
@(private = "file")
flash_seen: bool // one of them is drawn where it can be seen (motion_visible): draw the next frame
@(private = "file")
shine_drawn: bool // a terminal drew a copy shine this frame (term_draw): draw the next one

// 1 the frame stamp changes for key (to anything but 0), decaying linearly to 0 over dur; 0 at
// rest, for stamp 0 and under Reduce motion. A key first seen with a stamp starts too (the caller
// decides what is new: status_flash). No allocation but a new key's entry; the table is bounded.
flash :: proc(key: u64, stamp: i64, dur: time.Duration = DUR_FLASH) -> f32 {
	return flash_at(key, stamp, dur, flash_held.tick != {} ? flash_held.tick : time.tick_now())
}

// Tests: the flashes' clock held at one instant (flash_hold_for_test), so a layout that a busy
// machine makes late still sees the age the test set (flash_age_for_test); {} = the real clock.
@(private = "file")
flash_held: struct {
	tick: time.Tick,
	wall: time.Time,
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

// The element id drawing a running flash: frames come while it is on screen (motion_visible).
flash_host :: proc(id: clay.ElementId) {
	if flash_lit_n < FLASH_LIT_MAX do flash_lit[flash_lit_n] = id.id
	flash_lit_n += 1 // past the table: frames, seen or not (motion_visible)
}

// A terminal drew a shine (term_view.odin): the next frame is drawn too.
shine_frame :: proc() {shine_drawn = true}

// Whether the last layout has a running flash where it can be seen (tests).
ui_flashing :: proc() -> bool {return flash_seen}

// Every flash back to its start (tests: n ms ago).
flash_age_for_test :: proc(d: time.Duration) {
	for _, &f in flashes do if f.t0 != {} do f.t0 = time.tick_add(f.t0, -d)
}

flashes_for_test :: proc() -> map[u64]Flash {return flashes}

// Tests: the flashes' clock stops now (on), or runs again.
flash_hold_for_test :: proc(on: bool) {
	flash_held = on ? {tick = time.tick_now(), wall = time.now()} : {}
}

flash_reset_for_test :: proc() {
	flash_held = {}
	clear(&flashes)
	flash_quiet_until = {}
	clear(&flash_machines)
}

// ---- status flash: a row or tab whose status turns waiting, finished or error ----

// Statuses before this began with the window's link (flash_quiet): a connect's rows stay still.
@(private = "file")
flash_quiet_until: time.Time

Flash_Machine :: struct {
	live:  bool,
	until: time.Time,
}
@(private = "file")
flash_machines: map[u64]Flash_Machine

// The window's link to the core is (again) up: statuses that came with it do not flash.
flash_quiet :: proc(now := time.Time{}) {
	now := now != {} ? now : time.now()
	flash_quiet_until = time.time_add(now, FLASH_SETTLE)
}

// The statuses that flash: the ones that ask for the user (waiting, a question, finished not seen,
// an error). Working and idle change too often.
status_flashes :: proc(dot: core.Row_Status) -> bool {
	#partial switch dot {
	case .Waiting, .Question, .Unseen, .Error: return true
	}
	return false
}

// The colour a status washes its row and tab in.
flash_color :: proc(dot: core.Row_Status) -> core.Rgba {
	th := theme()
	#partial switch dot {
	case .Waiting, .Question: return th.waiting
	case .Error:              return th.error
	case .Unseen:             return th.accent
	}
	return {}
}

// A row's or tab's flash for its status v (1 -> 0; key: what it is, stable across reorders),
// drawn on element host. machine: whose status (0 = this Mac's), live: that machine is online.
// It starts when v's status began (since) a moment ago, as a status that flashes, after that
// machine's link settled; a repeat report keeps since, so it never starts again.
status_flash :: proc(host: clay.ElementId, key: u64, v: core.Tab_Status_View, machine: u64 = 0, live := true, now := time.Time{}) -> f32 {
	now := now != {} ? now : flash_held.wall != {} ? flash_held.wall : time.now()
	if flash_quiet_until == {} do flash_quiet(now) // the window's first frames
	quiet := flash_quiet_until
	if machine != 0 {
		m, seen := flash_machines[machine]
		if !seen || (live && !m.live) do m.until = time.time_add(now, FLASH_SETTLE) // its link came up
		m.live = live
		flash_machines[machine] = m
		if time.diff(quiet, m.until) > 0 do quiet = m.until
	}
	stamp: i64
	if live && status_flashes(v.dot) && v.since != {} && time.diff(v.since, now) < FLASH_FRESH && time.diff(quiet, v.since) > 0 do stamp = v.since._nsec
	r := flash(key, stamp)
	if r > 0 do flash_host(host)
	return r
}

// bg with a status's wash over it, at FLASH_ALPHA * r² (r: status_flash's 1 -> 0, so it eases out).
flash_wash :: proc(bg: clay.Color, dot: core.Row_Status, r: f32) -> clay.Color {
	if r <= 0 do return bg
	c := flash_color(dot)
	wa := FLASH_ALPHA * r * r * f32(c.a) / 255
	ba := bg.a / 255
	oa := wa + ba * (1 - wa)
	if oa <= 0 do return bg
	out: clay.Color
	for i in 0 ..< 3 do out[i] = (f32(c[i]) * wa + bg[i] * ba * (1 - wa)) / oa
	out[3] = oa * 255
	return out
}

// A mark's size while it flashes (r 1 -> 0): it grows to 1 + FLASH_POP soon after the start and
// settles back to 1 by FLASH_POP_PART of the flash (a fast rise, a slower settle); 1 at rest.
flash_pop :: proc(r: f32) -> f32 {
	k := (1 - r) / FLASH_POP_PART
	if r <= 0 || k >= 1 do return 1
	return 1 + FLASH_POP * math.sin(math.PI * math.sqrt(max(k, 0)))
}

@(private = "file")
spinning: bool // a working mark turns where it can be seen (spin_visible): draw at PULSE_FPS

// Whether the last layout has a turning mark on screen (tests).
ui_spinning :: proc() -> bool {return spinning}

// Whether a working mark (spin) and a running flash's element (lit: flash_host) are drawn where
// they can be seen: inside the window and the list that clips them. Motion off (Reduce motion):
// they hold still, and ask for nothing.
@(private = "file")
motion_visible :: proc(cmds: clay.ClayArray(clay.RenderCommand), w, h: f32) -> (spin, lit: bool) {
	if state.settings.reduce_motion do return false, false
	if flash_lit_n > FLASH_LIT_MAX do lit = true // more than the table holds: frames until they end
	clip := [4]f32{0, 0, w, h}
	stack: [dynamic][4]f32
	stack.allocator = context.temp_allocator
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		b := c.boundingBox
		seen := b.x < clip[2] && b.x + b.width > clip[0] && b.y < clip[3] && b.y + b.height > clip[1]
		#partial switch c.commandType {
		case .ScissorStart:
			append(&stack, clip)
			clip = {max(clip[0], b.x), max(clip[1], b.y), min(clip[2], b.x + b.width), min(clip[3], b.y + b.height)}
		case .ScissorEnd:
			if len(stack) > 0 do clip = pop(&stack)
		case .Rectangle:
			// a washed row or tab (its background is drawn while the wash shows)
			if !lit && seen do for x in flash_lit[:min(flash_lit_n, FLASH_LIT_MAX)] do if x == c.id do lit = true
		case .Custom:
			ic, _, _ := icon_of_command(c)
			if ic == .Mark_Working && seen do spin = true
		}
		if spin && lit do break
	}
	return
}

@(private = "file")
ages_shown: bool // a status's age ("4m") is on screen: draw again when the minute turns
@(private = "file")
age_minute_drawn: i64

@(private = "file")
age_minute :: proc() -> i64 {return time.now()._nsec / i64(time.Minute)}

// How long a status has been what it is ("now", "4m", "1h"): "" with no status (none, or a dead
// tab's) or no known start. Keeps the row's age fresh: a frame when the minute turns.
status_age :: proc(v: core.Tab_Status_View) -> string {
	if v.dot == .None || v.dot == .Exited || v.since == {} do return ""
	ages_shown = true
	return core.ago(v.since)
}

// ---- status ----

// A tab's status in the tab strip: its status (the bridge, OSC 7501 or unseen:
// agent_status.odin), else recent output or an agent acting in a browser tab.
tab_strip_view :: proc(tab: core.Tab, active: bool) -> core.Tab_Status_View {
	view := core.tab_status_view(tab)
	_, is_pi := tab.kind.(core.Pi_Tab)
	if view.dot != .None || is_pi do return view // a status (done or idle: none) leaves room for recent output
	if tab.status == .Running && tab.output_recent do view.dot = .Running // recent output (the core's terminal, in the replica's record)
	else if !active && browser_act_recent(tab.id) do view.dot = .Running // an agent acts in this tab behind (browser_act.odin)
	return view
}

tab_strip_status :: proc(tab: core.Tab, active: bool) -> core.Row_Status {return tab_strip_view(tab, active).dot}

// Whether a tab has a status mark: every tab that can have a status (a terminal, a page an agent
// may act in) keeps its mark's room, a quiet dot while nothing goes on, so it never moves.
tab_shows_mark :: proc(tab: core.Tab) -> bool {
	#partial switch _ in tab.kind {
	case core.Pi_Tab, core.Shell_Tab, core.Claude_Tab, core.Browser_Tab: return true
	}
	return tab.has_term
}


status_color :: proc(st: core.Row_Status) -> core.Rgba {
	th := theme()
	switch st {
	case .None:     return {}
	case .Running:  return with_alpha(th.running, pulse())
	case .Waiting:  return th.waiting
	case .Question: return with_alpha(th.waiting, QUESTION_ALPHA)
	case .Error:    return th.error
	case .Exited:   return with_alpha(th.text_muted, EXITED_ALPHA)
	case .Unseen:   return th.accent // "finished, not seen yet": the accent, as unread is in the Jobs tab and the bell (green is "online", "ran ok")
	}
	return {}
}

// The icon each status mark is drawn with (icons.odin draw_mark).
MARK_ICONS := [core.Status_Mark]core.Icon {
	.None       = .None,
	.Idle       = .Mark_Idle,
	.Exited     = .Mark_Exited,
	.Working    = .Mark_Working,
	.Progress   = .Mark_Progress,
	.Waiting    = .Mark_Waiting,
	.Permission = .Mark_Permission,
	.Question   = .Mark_Question,
	.Auth       = .Mark_Auth,
	.Done       = .Mark_Done,
	.Error      = .Mark_Error,
}

// A status mark's colour: its status's (status_color), but working is steady (the arc's turn is
// its motion, not a pulse) and idle is a quiet grey.
mark_color :: proc(m: core.Status_Mark, st: core.Row_Status) -> core.Rgba {
	th := theme()
	#partial switch m {
	case .None:              return {}
	case .Idle:              return with_alpha(th.text_muted, IDLE_ALPHA)
	case .Working, .Progress: return th.running
	}
	return status_color(st)
}

// A working mark's step: it turns at PULSE_FPS while one is on screen (spin_visible); still under
// Reduce motion.
@(private = "file")
spin_step :: proc() -> u8 {
	if state.settings.reduce_motion do return 0
	return u8(pulse_step() % SPIN_STEPS) // its frames: spin_visible, after the layout
}

// A status's mark (core.status_mark), MARK px square: every state the same box, so a row or tab
// never moves when its status changes. flash: its row's status_flash (the mark pops: flash_pop,
// drawn larger about its centre; the box stays).
status_mark_el :: proc(v: core.Tab_Status_View, flash: f32 = 0) {
	m := core.status_mark(v)
	param: u8
	#partial switch m {
	case .Working:  param = spin_step()
	case .Progress: param = u8(clamp(v.progress, 0, 1) * 100 + 0.5)
	}
	icon(MARK_ICONS[m], mark_color(m, v.dot), MARK, param, flash_pop(flash))
}

// A mark in a colour of its own (the fleet's counts, ui_fleet.odin): working turns as every
// working mark does (spin_visible gives it frames only where it is seen).
mark_el :: proc(m: core.Status_Mark, col: core.Rgba) {
	icon(MARK_ICONS[m], col, MARK, m == .Working ? spin_step() : 0)
}

// ---- building blocks ----

SALT_SELECT :: 0x9e3779b9
// status_flash keys: a tab's and an open row's flash are their own (by tab or session id, never
// the element's index: rows reorder when they turn waiting)
SALT_FLASH_TAB :: 0x5bd1e995_00000000
SALT_FLASH_ROW :: 0x27d4eb2f_00000000
SALT_SHINE :: 0x165667b1_00000000

// Background of a row/tab/button: selection and hover overlays, faded.
overlay :: proc(id: clay.ElementId, selected, hovered: bool) -> (bg: clay.Color, emphasis: f32) {
	th := theme()
	s := fade(id, SALT_SELECT, selected ? 1 : 0, DUR_SWITCH)
	h := fade(id, 0, hovered ? 1 : 0, DUR_HOVER)
	a := f32(th.selected.a) * s + f32(th.hover.a) * h
	return cc({th.selected.r, th.selected.g, th.selected.b, u8(min(a, 255))}), max(s, h)
}

row_cfg :: proc(bg: clay.Color, direction := clay.LayoutDirection.LeftToRight) -> clay.ElementDeclaration {
	return {
		layout = {
			sizing = {clay.SizingGrow(), clay.SizingFixed(px(ROW_H))},
			padding = {pu(PAD_ROW), pu(PAD_ROW), 0, 0},
			childGap = pu(GAP_INLINE),
			childAlignment = {y = .Center},
			layoutDirection = direction,
		},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
	}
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

@(private = "file")
section_header :: proc(id: clay.ElementId, label: string) {
	if clay.UI(id)({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(HEADER_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
	}) {
		clay.TextDynamic(label, txt_single(theme().text_muted, WEIGHT_BOLD))
	}
}

// A thin vertical line between button groups, GAP_GROUP wide.
group_separator :: proc() {
	if clay.UI()({layout = {sizing = {clay.SizingFixed(px(GAP_GROUP)), clay.SizingFixed(px(SEPARATOR_H))}, childAlignment = {x = .Center}}}) {
		if clay.UI()({layout = {sizing = {clay.SizingFixed(px(core.BORDER_W)), clay.SizingGrow()}}, backgroundColor = cc(theme().border)}) {}
	}
}

// The centre's width (framebuffer px): the window less the columns.
centre_width :: proc() -> f32 {
	left, right := column_widths()
	return ui_win_w - (left + right) * app.dpi
}

// Two lines in a list that has nothing to show (hint wraps up to 2 lines).
empty_state :: proc(title, hint: string, width: f32) {
	th := theme()
	if clay.UI()({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_2), pu(SP_2)}, childGap = pu(SP_1), layoutDirection = .TopToBottom},
	}) {
		room := max(width - px(2 * SP_2), px(40))
		clay.TextDynamic(clip(title, room), txt_single(th.text_secondary))
		if hint != "" {
			hw, _ := wrap_clip(hint, room, 2)
			clay.TextDynamic(hw, txt_wrap(th.text_muted))
		}
	}
}

// ---- layout ----

// Layout passes so far (ui_layout): what was laid out in the last one is on screen.
ui_layout_pass: u64

ui_layout :: proc(w, h: f32) -> clay.ClayArray(clay.RenderCommand) {
	ui_layout_pass += 1
	ui_hit_reset()
	animating, pulsing, ages_shown = false, false, false
	flash_lit_n, shine_drawn = 0, false
	usage_section_shown = false // usage_section sets it again (ui_usage.odin)
	usage_peek_check()
	pulse_drawn = pulse_step()
	age_minute_drawn = age_minute()
	ui_win_w = w
	ui_win_h = h
	fleet_tally_frame() // once per frame: the pill's, the machine headers', the Dock's (ui_fleet.odin)
	deck_sync() // a session shown again: the Deck view goes (ui_deck.odin)
	settings_page_sync() // and the Settings page (ui_settings_page.odin)
	usage_page_sync() // and the Usage page (ui_usage_page.odin)
	project_search_sync() // and project search (project_search.odin)
	atlas_page_sync() // and the Atlas Control Center (ui_atlas.odin)
	confirm_bar_sync_focus()
	if ui_bridge_live != nil do return ui_bridge_live_layout(w, h) // DECKHAND_UI_TREE=1 (ui_host_bridge.odin)
	clay.SetLayoutDimensions({w, h})
	chrome_scroll_flush() // the wheel since the last layout, once (chrome_scroll.odin)
	clay.BeginLayout()
	cs := core.cur_view() // another machine's session too: its tab bar and "Connecting…"
	palette_sync()
	panel_prompt_sync()
	mod_prompt_sync()
	if clay.UI(clay.ID("root"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .LeftToRight},
		backgroundColor = cc(theme().bg_app),
	}) {
		sidebar(cs, h)
		// the top bar (tabs) spans the centre and the right column; it is
		// the window's title bar too (empty parts drag the window)
		if clay.UI(clay.ID("main"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom}}) {
			tab_strip(cs, w)
			quit_notice_bar() // the first close over a background core (quit_notice.odin)
			if len(state.pending_confirmations) > 0 do confirm_bar(state.pending_confirmations[0])
			mod_bars_layout(cs)
			if clay.UI(clay.ID("body"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .LeftToRight}}) {
				centre(cs)
				if right_column_shown() do right_column(cs, h)
			}
		}
		files_drag_layout()
		tab_drag_layout() // a tab being dragged: its drop indicator and ghost (panes_drag.odin)
		ed_outline_layout(w, h)
		menu_layout(w, h)
		picker_layout(w, h)
		settings_layout(w, h)
		bell_layout(w, h)
		shortcuts_layout(w, h)
		setup_layout(w, h) // the first-run sheet (ui_setup.odin)
		job_sheet_layout(w, h) // the job sheet (ui_job_sheet.odin)
		action_item_layout(w, h) // action item answer overlay (ui_action_item.odin)
		peek_layout(w, h) // a peeked tab over the centre (ui_peek.odin)
		if palette_is_open() do palette_layout(w, h)
		if mod_prompt_open() do mod_prompt_layout(w, h)
		term_link_tip_layout() // a terminal link's URL while ⌘ is held (term_links.odin)
		toast_layout(w, h) // a menu choice's outcome (toast.odin)
		tooltip_layout(w, h)
	}
	cmds := clay.EndLayout(0)
	hidden_field_note() // the Atlas / Job Sheet field the keyboard is on: drawn this time? (hidden_field_drops)
	chrome_scroll_sync()
	if tab_drag.dirty do tab_drag_refresh()
	files_drop_cache_rects()
	spinning, flash_seen = motion_visible(cmds, w, h) // frames for a turning mark or a flash only where it is seen
	pane_motion_layout(cs) // split panes: dim, the focus line's glide, a zoom's outline (ui_pane_motion.odin)
	if atlas_inbox_reveal() do scroll_adjusted = true
	if panels_scroll_clamp() do scroll_adjusted = true // drawn again at the clamped offset (ui_wants_frame)
	return cmds
}

// DECKHAND_UI_TREE=1: the host's own layers over the Lua tree (ui_host_bridge.odin), in its
// layout: the confirmation bar the approval natives point at, menus, the palette, a mod's
// prompt, toasts and tooltips. Each is a layer of the registry over the tree (as the legacy
// shadow names them): the palette, a menu, the picker and a mod's prompt block everything below
// them; the confirmation bar and a toast take the points they paint (a hit region with no tree
// node). So a click on the bar's Allow, a palette row, a menu item or a toast's button never
// reaches a tree node under it (uit_hit_node finds no tree item there; ui_bridge_live_event
// leaves the event to the window's own handlers).
ui_bridge_host_overlays :: proc() {
	w, h := ui_win_w, ui_win_h
	pop := z_for_popover()
	ui_bridge_overlay_layer({"uit_confirm", "confirm_bar"}, i16(Layer.Modal_Prompt), false)
	ui_bridge_overlay_layer({"palette_scrim"}, Z_MODAL, true)
	ui_bridge_overlay_layer({"menu_shadow", "menu"}, pop, true)
	ui_bridge_overlay_layer({"picker_shadow", "picker"}, pop, true)
	ui_bridge_overlay_layer({"mod_prompt_scrim"}, Z_MODAL_PROMPT, true)
	ui_bridge_overlay_layer({"toast"}, Z_TOAST, false)
	if len(state.pending_confirmations) > 0 {
		if clay.UI(clay.ID("uit_confirm"))({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, layoutDirection = .TopToBottom}, floating = {attachTo = .Root, zIndex = i16(Layer.Modal_Prompt)}}) {
			confirm_bar(state.pending_confirmations[0])
		}
	}
	menu_layout(w, h)
	if palette_is_open() do palette_layout(w, h)
	if mod_prompt_open() do mod_prompt_layout(w, h)
	toast_layout(w, h)
	tooltip_layout(w, h)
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

// The keyboard must not reach a field that is not on screen (a Job Sheet form field behind the Run
// History tab, an Atlas Memory edit box behind the Search mode): after each layout, the guarded
// field that had focus and whether that layout drew it. A field focused since then counts as
// shown until the next layout draws (or does not draw) it.
Hidden_Field :: struct {
	box:   u32,
	shown: bool,
}
hidden_field: Hidden_Field

// The box of the focused field this guard covers: the Job Sheet's and Atlas's (0 = none).
@(private = "file")
hidden_field_box :: proc() -> clay.ElementId {
	if mod_prompt_open() || picker_open() do return {}
	if job_sheet_open() do return clay.ID("jsfield", u32(job_sheet.focus))
	if action_item_open() || !atlas_input_focused() do return {}
	_, _, box := atlas_focused_field()
	return box
}

hidden_field_note :: proc() {
	box := hidden_field_box()
	hidden_field = {box.id, box.id != 0 && clay.GetElementData(box).found}
}

// True when the focused Job Sheet / Atlas field was not drawn by the last layout: its text, Enter
// and ⌘↩ go nowhere, and an Atlas field loses the focus.
hidden_field_drops :: proc() -> bool {
	box := hidden_field_box()
	if box.id == 0 || box.id != hidden_field.box || hidden_field.shown do return false
	if !job_sheet_open() do atlas_focus_clear()
	app.redraw = true
	return true
}

// A text field's text (with an input method's composition at the caret);
// the caret, selection and composition underline are drawn after the
// layout (ui_draw_field_cursor).
field_text :: proc(id: clay.ElementId, f: ^Text_Field, placeholder: string) {
	th := theme()
	shown, _, _ := tf_display(f, ime.marked)
	if clay.UI(id)({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
		if shown == "" && placeholder != "" do clay.TextDynamic(placeholder, txt_single(th.text_muted))
		else do clay.TextDynamic(shown, txt_single(th.text))
	}
}

// The focused text field, its text element and its box (for clicks).
focused_field :: proc() -> (f: ^Text_Field, text_id, box_id: clay.ElementId) {
	if mod_prompt_open() {
		if state.mod_prompt.kind == .Input do return &mod_prompt_ui.field, clay.ID("mod_prompt_field"), clay.ID("mod_prompt_input")
		if mod_prompt_pick_searchable() do return &mod_prompt_ui.filter, clay.ID("mod_prompt_filter_text"), clay.ID("mod_prompt_filter_box")
		return nil, {}, {}
	}
	if picker_open() {
		if picker_searchable() do return &picker.search, clay.ID("picker_search_text"), clay.ID("picker_search_box")
		return nil, {}, {}
	}
	if job_sheet_open() do return &job_sheet.fields[job_sheet.focus], clay.ID("jstext"), clay.ID("jsfield", u32(job_sheet.focus))
	if action_item_open() do return action_item_focused_field()
	if setup_open() && setup_ui.edit != SETUP_EDIT_NONE do return &setup_ui.field, clay.ID("setup_field_text"), clay.ID("setup_field_box") // the setup sheet's accounts step
	switch state.focus_widget {
	case "rename_project", "rename_session": return &rename_field, clay.ID("rename_text"), clay.ID("rename_field")
	case "palette":        return &palette.field, clay.ID("palette_text"), clay.ID("palette_input")
	case "sidebar_filter": return &filter_field, clay.ID("filter_text"), clay.ID("filter_box")
	case "atlas_input", "atlas_memory_search", "atlas_sr_search":
		return atlas_focused_field()
	case "files_filter":   return &files_filter_field, clay.ID("files_filter_text"), clay.ID("files_filter_box")
	case "settings_page":  return settings_page_field() // its search, or its add/rename field (ui_settings_page.odin)
	case "project_search": return project_search_field() // query or file-path filter (project_search.odin)
	case "files_name":     return &files_name_field, clay.ID("files_name_text"), clay.ID("files_name_box")
	case "changes_message": return &changes_message_field, fid("ch_field_text"), fid("ch_field")
	case "comment_edit":   return &comment_edit_field, clay.ID("cm_edit_text"), clay.ID("cm_edit_box")
	case "comment_new":    return &comment_new_field, clay.ID("cm_new_text"), clay.ID("cm_new_box")
	case "browser_url":    return &browser_url_field, fid("br_url_text"), fid("br_url_box") // browser_nav.odin
	case "browser_find":   return &page_find_field, fid("pg_find_text"), fid("pg_find_box") // browser_polish.odin
	case "browser_prompt": return &page_prompt_field, fid("pg_prompt_text"), fid("pg_prompt_box")
	case "panel_prompt":
		if !panel_prompt_visible() do return nil, {}, {}
		return &panel_ui.prompt.field, clay.ID("panel_prompt_text"), clay.ID("panel_prompt_field")
	case "term_find":      return term_search_focused_field() // term_search.odin
	case:                  return editor_focused_field()
	}
}

// A per-tab bar's field id: the focused pane's (the keyboard's field is always in it), wherever
// the pointer or the layout is.
@(private = "file")
fid :: proc(name: string) -> clay.ElementId {return pid(core.focused_pane(), name)}

// A press on the focused field's box (focused_field): a pane's field (fid, the editor's bars) only
// inside its pane, where it shows (pane_inside: a field reaching past a narrow pane's edge is cut
// there); the others anywhere on their box.
field_inside :: proc(box_id: clay.ElementId, x, y: f32) -> bool {
	switch state.focus_widget {
	case "changes_message", "browser_url", "browser_find", "browser_prompt", "editor_find", "editor_replace", "editor_goto", "term_find":
		return pane_inside(core.focused_pane(), box_id, x, y)
	}
	return inside(box_id, x, y)
}

// ---- command palette ----

// A scrim over the window and a box near its top: the query field, then the
// results. Drawn above the terminal (ui_draw draws the terminal first).
@(private = "file")
palette_layout :: proc(w, h: f32) {
	th := theme()
	rs := palette_results()
	palette.selected = clamp(palette.selected, 0, max(len(rs) - 1, 0))
	palette_keep_visible()
	box_w := min(px(PALETTE_W), max(w - px(2 * SP_4), px(240)))
	vis_rows := palette_vis_rows(h)
	if clay.UI(clay.ID("palette_scrim"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(h)}, padding = {0, 0, pu(PALETTE_TOP), pu(SP_4)}, childAlignment = {x = .Center}},
		backgroundColor = cc(th.scrim),
		floating = {attachTo = .Root, zIndex = Z_MODAL},
	}) {
		if clay.UI(clay.ID("palette_box"))({
			layout = {sizing = {clay.SizingFixed(box_w), clay.SizingFit({max = max(h - px(PALETTE_TOP + SP_4), px(120))})}, layoutDirection = .TopToBottom, padding = clay.PaddingAll(pu(SP_2))},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD + SP_1)),
		}) {
			if clay.UI(clay.ID("palette_input"))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(ROW_H + SP_2))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childAlignment = {y = .Center}},
			}) {
				ph := palette.files ? "Open a file in this project (or @ for symbols)" : palette.problems ? "Pick a problem (sends redacted transcript & tool-output excerpts to investigator model)" : palette.flags_for != nil ? "Flags, as on a command line: --model opus" : palette.apps ? "A command to run in an app tab" : palette.pages ? "A port on that machine, e.g. 3000 or 3000/admin" : palette.folder_for != 0 ? "A folder on that machine, e.g. ~/code/app or /srv/app" : palette.machine_pick == .Remove ? "Which machine to remove" : palette.machine_pick == .Connect ? "Which machine to connect to" : "Search actions, tabs, sessions, projects"
				ui_text_input_inner(clay.ID("palette_text"), &palette.field, ph, true, max(box_w - px(2 * SP_2 + 2 * SP_3), px(80)))
			}
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(core.BORDER_W))}}, backgroundColor = cc(th.border)}) {}
			gap(SP_1)
			if len(rs) == 0 {
				if palette.problems {
					title, sub := problem_palette_empty_state()
					empty_state(title, sub, box_w - px(2 * SP_2))
				} else {
					empty_state("No matches", "Try fewer letters", box_w - px(2 * SP_2))
				}
			}
			for i in palette.first ..< min(len(rs), palette.first + vis_rows) {
				palette_row(rs[i], i, box_w - px(2 * SP_2))
			}
		}
	}
}

@(private = "file")
palette_row :: proc(it: Palette_Item, i: int, width: f32) {
	th := theme()
	id := clay.ID("palrow", u32(i))
	sel := i == palette.selected
	bg, _ := overlay(id, sel, ui_hover == Hit(Hit_Palette_Row(i)))
	if clay.UI(id)(row_cfg(bg)) {
		inner := width - px(2 * PAD_ROW)
		right := it.hint != "" ? it.hint : (it.chat ? "Chat" : PALETTE_KIND_NAMES[it.kind])
		// where a session or project is: a folder (a project) or a bubble (a chat)
		ic := core.Icon.None
		if it.kind == .Project || it.kind == .Session do ic = it.chat ? .Chat : .Folder
		room := inner - max(px(PALETTE_KIND_W), text_w(right)) - 2 * px(GAP_INLINE) // a spacer between title and kind
		if ic != .None do room -= px(KIND_ICON + GAP_INLINE)
		detail := clip(it.detail, room * 0.4)
		if detail != "" do room -= text_w(detail) + px(GAP_INLINE)
		title := clip(it.title, room)
		if ic != .None do icon(ic, th.text_muted, KIND_ICON)
		// matched characters at full strength, the rest secondary
		if clay.UI()({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
			start, ri := 0, 0
			cur_on := false
			for _, off in title {
				on := ri < 64 && it.matched & (1 << u64(ri)) != 0
				if off > start && on != cur_on {
					clay.TextDynamic(title[start:off], txt_single(cur_on ? th.text : th.text_secondary, cur_on ? WEIGHT_BOLD : WEIGHT_REGULAR))
					start = off
				}
				cur_on = on
				ri += 1
			}
			if start < len(title) do clay.TextDynamic(title[start:], txt_single(cur_on ? th.text : th.text_secondary, cur_on ? WEIGHT_BOLD : WEIGHT_REGULAR))
		}
		if detail != "" do clay.TextDynamic(detail, txt_single(th.text_muted))
		spacer()
		clay.TextDynamic(right, txt_single(th.text_muted))
	}
}

@(private = "file")
centre :: proc(cs: ^core.Open_Session) {
	if clay.UI(clay.ID("centre"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom}}) {
		update_bar() // a Deckhand update: available, downloading, ready (ui_update.odin)
		holder_bar() // the session holder lost: what it means, Restart session holder (ui_holder.odin)
		reload_bars() // hot reload: pi settings changed, pi updated (ui_reload.odin)
		claude_reload_bars() // and Claude Code's (ui_claude_reload.odin)
		comments_bars() // pending comments: the close prompt, the strip and its list (ui_comments.odin)
		machine_bar() // another machine's session while it is not online (ui_dead_tab.odin)
		if cs != nil && cs.home do atlas_notes_warning(centre_width()) // Atlas main-folder setup notice
		if cs != nil && cs.home do atlas_session_bars(centre_width()) // Harness Health and Receipts, above every Atlas tab (ui_atlas_banner.odin)
		// the session's panes (panes.odin): its layout tree, or its one (implicit) pane; with no
		// session current, the Deck view in the empty centre's place (ui_deck.odin)
		if clay.UI(clay.ID("panes"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}}}) {
			if settings_page_shown() do settings_page_layout() // Settings (ui_settings_page.odin): no pane under it
			else if usage_page_shown() do usage_page_layout() // full Usage page (ui_usage_page.odin)
			else if project_search_shown() do project_search_layout() // project-wide search (project_search.odin)
			else if deck_shown() do deck_layout()
			// zoomed (zoom_pane): that pane alone fills the area; the others are not laid out (not drawn, not hit)
			else if zp := core.session_pane(cs, core.session_zoomed(cs)); zp != nil do pane_layout(cs, zp)
			else if cs != nil && len(cs.nodes) > 0 && len(cs.panes) > 0 do pane_tree_layout(cs, cs.root)
			else do pane_layout(cs, core.session_focused_pane(cs))
		}
	}
}

// A node of cs's layout tree: a split lays out child a at its share, the divider, then child b
// in the rest (so b takes the divider and any rounding); a leaf, its pane.
@(private = "file")
pane_tree_layout :: proc(cs: ^core.Open_Session, n: int) {
	node := cs.nodes[n]
	if node.leaf {
		pane_layout(cs, core.session_pane(cs, node.pane))
		return
	}
	th := theme()
	across := node.dir == .Right
	ratio := pane_drag_ratio(node.id, node.ratio) // a divider being dragged: where it is now
	// kept off the panes' minimum sizes at the split's last laid-out size (pane_rects does the same);
	// not laid out last frame (a zoom just ended): its place in the tree inside the last centre
	if d := clay.GetElementData(clay.ID("pane_split", u32(node.id))); d.found {
		kept := core.pane_split_share(cs, n, ratio, (across ? d.boundingBox.width : d.boundingBox.height) - px(core.BORDER_W), app.dpi)
		if abs(kept - ratio) > 0.0005 do app.redraw = true // laid out at last frame's size: once more at this one's
		ratio = kept
	} else if app.centre.z > 0 {
		div, mw, mh := core.pane_mins(app.dpi)
		if r, ok := core.pane_split_rect(cs, node.id, {0, 0, app.centre.z, app.centre.w}, div, mw, mh); ok {
			ratio = core.pane_split_share(cs, n, ratio, (across ? r.z : r.w) - div, app.dpi)
		}
	}
	sz_a := across ? clay.Sizing{clay.SizingPercent(ratio), clay.SizingGrow()} : clay.Sizing{clay.SizingGrow(), clay.SizingPercent(ratio)}
	sz_div := across ? clay.Sizing{clay.SizingFixed(px(core.BORDER_W)), clay.SizingGrow()} : clay.Sizing{clay.SizingGrow(), clay.SizingFixed(px(core.BORDER_W))}
	if clay.UI(clay.ID("pane_split", u32(node.id)))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = across ? .LeftToRight : .TopToBottom}}) {
		if clay.UI(clay.ID("pane_side_a", u32(node.id)))({layout = {sizing = sz_a}}) do pane_tree_layout(cs, node.a)
		hot := pane_divider_hot(node.id)
		if clay.UI(clay.ID("pane_div", u32(node.id)))({layout = {sizing = sz_div}, backgroundColor = cc(hot ? th.accent : th.border)}) {}
		if clay.UI(clay.ID("pane_side_b", u32(node.id)))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}}}) do pane_tree_layout(cs, node.b)
	}
}

// Transient notice shown only when a runtime policy or guardrail nudged this tab.
@(private = "file")
nudge_notice_bar_layout :: proc(p: ^core.Pane) {
	tab := core.pane_shown(p)
	if tab == nil || tab.nudge_notice == "" do return
	_, is_pi := tab.kind.(core.Pi_Tab)
	ct, is_claude := tab.kind.(core.Claude_Tab)
	if !is_pi && !is_claude do return
	th := theme()
	raw_msg := strings.trim_suffix(tab.nudge_notice, " · Why?")
	msg := raw_msg
	if !strings.has_prefix(raw_msg, "Deckhand ") {
		who := "pi"
		if is_claude {
			switch ct.harness {
			case .Claude: who = "Claude"
			case .Codex:  who = "Codex"
			case .Pi:     who = "pi"
			case .Agy:     who = "Antigravity"
			case .Copilot: who = "Copilot"
			}
		}
		msg = fmt.tprintf("Deckhand nudged %s · %s", who, raw_msg)
	}
	hov := ui_hover == Hit(Hit_Atlas{what = .Open_Policies})
	bar_w := p != nil && p.frame.z > 0 ? p.frame.z : centre_width()
	if clay.UI(pid(p, "nudge_notice_bar"))({
		layout = {
			sizing = {clay.SizingGrow(), clay.SizingFixed(px(ROW_H))},
			padding = {pu(SP_3), pu(SP_2), 0, 0},
			childGap = pu(SP_2),
			childAlignment = {y = .Center},
		},
		backgroundColor = cc(with_alpha(th.waiting, 0.12)),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		clay.TextDynamic(clip(msg, max(f32(80), bar_w - px(120)), FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
		spacer()
		if clay.UI(pid(p, "nudge_notice_why"))({
			layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - 6))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {x = .Center, y = .Center}},
			backgroundColor = cc(hov ? with_alpha(th.waiting, 0.28) : with_alpha(th.waiting, 0.18)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		}) {
			clay.Text("Why?", txt(th.waiting, FONT_UI_SMALL | FONT_BOLD))
		}
	}
}

// One pane: its strip when the session is split (the tabs leave the title bar), its tab's bars,
// then its content (pid(p, "pane_body"): the rect its tabs are sized to) holding the
// "terminal" element its tab draws in. Every id inside is the pane's (cid, pid).
@(private = "file")
pane_layout :: proc(cs: ^core.Open_Session, p: ^core.Pane) {
	th := theme()
	old := ids_pane_begin(p)
	defer ids_pane_end(old)
	split := cs != nil && len(cs.panes) > 1
	shown := core.pane_tab(cs, p) // another machine's too: its terminals are relayed
	av, is_av := core.Atlas_View_Tab{}, false
	is_home_pi := false
	if shown != nil {
		av, is_av = shown.kind.(core.Atlas_View_Tab)
		if _, is_pi := shown.kind.(core.Pi_Tab); is_pi && cs != nil && cs.home {
			is_home_pi = true
		}
	}
	atlas_chat_empty := is_home_pi && (!shown.has_term || shown.status != .Running || atlas_restarting())
	empty := !is_av && (shown == nil || !shown.has_term) && pane_editor(p) == nil && pane_browser(p) == nil && pane_app(p) == nil
	if clay.UI(pid(p, "pane"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom}}) {
		if split do pane_strip_layout(cs, p)
		// the tab's bars, clipped across: a bar wider than a narrow pane (its buttons, an agent's
		// strip) hides its end rather than widening the pane (a clip container has no minimum width)
		if clay.UI(pid(p, "pane_bars"))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom}, clip = {horizontal = true}}) {
			nudge_notice_bar_layout(p) // transient pi runtime policy nudge notice (cleared on next prompt)
			claude_bars(p) // a Claude tab's held messages (ui_claude.odin)
			app_bar_layout(p) // an app tab that exited or stopped drawing (app_tab.odin)
			dead_tab_bar_layout(p) // a pi tab whose process exited: how, Restart (dead_tab.odin)
			browser_bar_layout(p) // a browser tab: Back, Forward, Reload / Stop, the URL field, Annotate (browser_nav.odin)
			changes_bars_layout(p) // a Changes tab: branch, actions, commit (ui_changes.odin)
			editor_bars_layout(p) // find, replace, go to line, changed on disk (editor_view.odin)
		}
		// a Changes tab's file list sits left of its diff (ui_changes.odin); an Atlas view fills the pane; other tabs: the pane alone
		if clay.UI(pid(p, "pane_body"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}}}) {
			if is_av {
				atlas_view_pane_layout(av.view, pane_width())
			} else {
				changes_list_layout(p)
				if clay.UI(pid(p, "centre_main"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom}}) {
					changes_file_bar_layout(p)
					if clay.UI(pid(p, "terminal"))({
						layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom, childGap = pu(SP_2), childAlignment = {x = .Center, y = .Center}},
						backgroundColor = cc(th.bg_app),
					}) {
						if atlas_chat_empty {
							atlas_chat_empty_layout()
						} else if empty && cs != nil && cs.missing {
							ui_placeholder("Session gone", "Its session file or folder no longer exists", pane_width())
							action_button(.Empty_Close, false)
						} else if b := pane_browser(p); b != nil && b.message != "" {
							ui_placeholder(b.message, "", pane_width())
							if b.closed_by_page do browser_reload_button() // browser.odin
						} else if away := core.pane_shown(p); empty && away != nil && core.tab_held_away(away) != 0 {
							ui_placeholder("Still running in the session holder", core.HELD_AWAY_TEXT, pane_width())
						} else if empty && cs != nil && cs.machine != 0 {
							// another machine's session: its terminals are relayed; its other tabs show there only
							ui_placeholder("Shown on its machine only", fmt.tprintf("This tab runs on %s. Its terminals work from here; this kind of tab does not yet.", core.machine_name(cs.machine)), pane_width())
						} else if empty && cs == nil && core.fleet_any(fleet) {
							fleet_empty_layout() // what runs and what needs you, instead of the bare prompt (ui_fleet.odin)
						} else if empty {
							ui_placeholder("No session open", "Pick one on the left, or start a new chat", pane_width())
							if clay.UI()({layout = {childGap = pu(SP_2)}}) {
								if button_enabled(.Empty_New_Chat) do action_button(.Empty_New_Chat, true)
								action_button(.Empty_Add_Project, false) // "Add project…", as the Projects header's "+"
							}
						}
						term_search_bar_layout(p) // floating ⌘F find bar over the terminal (term_search.odin)
					}
					changes_more_layout(p)
				}
			}
		}
	}
}

// A pane's own strip (the session is split): its scrollable tabs, "+" (the new-tab menu, for it)
// outside the scroll clip so overflowing tabs never push "+" or the zoom badge off-screen, and the
// zoomed pane's "⤢ 1 of 3" (a click restores). The focused pane's accent line along its bottom is
// drawn over the strips' border (ui_pane_motion.odin: it glides when the focus moves).
@(private = "file")
pane_strip_layout :: proc(cs: ^core.Open_Session, p: ^core.Pane) {
	th := theme()
	zoomed := core.session_zoomed(cs) == p.id
	zoom_label := zoomed ? pane_zoom_label(cs, p) : ""
	if clay.UI(pid(p, "pane_strip"))({
		clip = {horizontal = true},
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(TAB_STRIP_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childGap = pu(SP_1), childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_app),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		new_w := px(TOOL_BUTTON + SP_1)
		zoom_w := zoomed ? text_w(zoom_label, FONT_UI_SMALL) + px(2 * SP_2 + SP_1) + px(SP_1) : 0
		tabs_room := max(f32(0), pane_width() - px(2 * SP_2) - new_w - zoom_w)
		strip_scroll_box(cs, p, tabs_room)
		hovered := ui_hover == Hit(Hit_Pane_New(p.id))
		if clay.UI(pid(p, "pane_new"))({
			layout = {sizing = {clay.SizingFixed(px(TOOL_BUTTON)), clay.SizingFixed(px(TOOL_BUTTON))}, childAlignment = {x = .Center, y = .Center}},
			backgroundColor = cc(mix(th.bg_app, th.text, hovered ? TINT_BUTTON_HOVER : 0)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		}) {
			icon(.Plus, th.text_secondary, ICON_SIZE_SM)
		}
		if zoomed {
			spacer() // the marker at the strip's right end; "+" stays after the tabs
			zid := pid(p, "pane_zoom")
			zbg, zem := overlay(zid, false, ui_hover == Hit(Hit_Pane_Zoom(p.id)))
			if clay.UI(zid)({
				layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - SP_1))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
				backgroundColor = zbg,
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
			}) {
				clay.TextDynamic(zoom_label, txt_single(mix(th.text_secondary, th.text, zem), FONT_UI_SMALL))
			}
		}
	}
}

// Queue badge shown in the confirmation bar when more than one confirmation is pending.
confirm_queue_text :: proc() -> string {
	n := len(state.pending_confirmations)
	if n <= 1 do return ""
	return fmt.tprintf("1 of %d", n)
}

// The oldest pending confirmation's summary as the bar shows it: wrapped to
// the room left of its buttons, at most CONFIRM_LINES lines (the last cut
// with an ellipsis), so Cancel and Confirm always stay in the window.
@(private = "file")
confirm_text :: proc(pc: core.Pending_Confirmation) -> (text: string, lines: int) {
	left, _ := column_widths()
	bar_w := ui_win_w - left * app.dpi // the bar spans the centre and the right column
	focused := confirm_bar_is_focused()
	used := px(2 * TERM_PAD + DOT + SP_1 + 4 * SP_2 + 4 * SP_3) + text_w("Cancel")
	if focused do used += px(SP_2) + text_w("Esc", FONT_UI_SMALL)
	if pc.command != nil {
		used += text_w("Confirm", WEIGHT_BOLD)
		if focused do used += px(SP_2) + text_w("Enter", FONT_UI_SMALL)
	}
	if q := confirm_queue_text(); q != "" do used += text_w(q, FONT_UI_SMALL) + px(2 * SP_1 + 2 * SP_2)
	return wrap_clip(pc.summary, max(bar_w - used, px(80)), CONFIRM_LINES)
}

// The confirmation bar's height (0 without one): one line's bar, taller
// when its summary wraps.
confirm_bar_h :: proc() -> f32 {
	if len(state.pending_confirmations) == 0 do return 0
	_, n := confirm_text(state.pending_confirmations[0])
	return max(px(BAR_H), f32(n) * text_line_height(.UI) + px(2 * SP_2))
}

// The oldest pending confirmation, as a bar above the tabs.
@(private = "file")
confirm_bar :: proc(pc: core.Pending_Confirmation) {
	th := theme()
	focused := confirm_bar_is_focused()
	text, _ := confirm_text(pc)
	queue_lbl := confirm_queue_text()
	if clay.UI(clay.ID("confirm_bar"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(confirm_bar_h())}, padding = {pu(TERM_PAD), pu(TERM_PAD), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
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
		ui_button(clay.ID("confirm_no"), "Cancel", .Secondary, hovered = ui_hover == Hit(Hit_Cancel(pc.token)), keys = focused ? "Esc" : "")
		if pc.command != nil do ui_button(clay.ID("confirm_yes"), "Confirm", .Primary, hovered = ui_hover == Hit(Hit_Confirm(pc.token)), keys = focused ? "Enter" : "") // nil: a newer core's command (confirm_pending)
	}
}

KEYS_ALPHA :: 0.7 // a button's shortcut beside its label

// The top bar: (the left column's buttons while it is hidden), the tabs of
// the open session (pi tab first, then shells; later browser, markdown, app
// tabs), "+" and its menu, the search pill, Settings, the right column's
// toggle, and the agent's button at the far right. Every tab has a close button: a pi tab's closes its
// session (with the usual confirmation).
@(private = "file")
tab_strip :: proc(cs: ^core.Open_Session, w: f32) {
	th := theme()
	{
		left, _ := column_widths()
		bar_compact = w - left * app.dpi < px(TOP_BAR_COMPACT_W)
		fleet_pill_decide(cs, w - left * app.dpi) // the pill whole, its most urgent part, or none: where the tabs keep their room (ui_fleet.odin)
		changes_button_decide(cs, w - left * app.dpi) // the "±" only where the tabs keep their room
	}
	if clay.UI(clay.ID("tabs"))({
		// left edge of the first tab lines up with the terminal's cell grid
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(TAB_STRIP_H))}, padding = {pu(TERM_PAD), pu(TERM_PAD), 0, 0}, childGap = pu(SP_1), childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_app),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		if !state.layout.left_open do lights_buttons(px(LIGHTS_X + LIGHTS_W + SP_2 - TERM_PAD), px(SP_2))
		if cs != nil {
			strip_scroll_prune(cs)
			// another machine's session: one quiet marker of where it runs, before its tabs
			marker_w := remote_marker_w(cs)
			if cs.machine != 0 {
				label := clip(fmt.tprintf("on %s", core.machine_name(cs.machine)), px(140), FONT_UI_SMALL)
				if clay.UI(clay.ID("remote_marker"))({
					layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - SP_1))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
				}) {
					clay.TextDynamic(label, txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
			if len(cs.panes) <= 1 {
				left, _ := column_widths()
				tabs_room := max(f32(0), w - left * app.dpi - top_bar_fixed_w() - marker_w - 2 * px(SP_1))
				strip_scroll_box(cs, nil, tabs_room)
			}
			tool_button(.New_Tab)
			tool_button(.New_Menu, menu.open && menu.target == Menu_Target(Menu_New{}))
			if core.restart_session_offered(cs) do tool_button(.Restart_Session)
			if changes_btn_shown do changes_tab_button(cs) // "±": the checkout's changed files (ui_changes.odin; the palette has it too)
		} else {
			strip_scroll_reset()
		}
		left, _ := column_widths()
		wide := search_wide(cs, w - left * app.dpi)
		spacer()
		search_pill(wide)
		if deck_btn_shown do tool_button(.Deck, deck_shown()) // the Deck view: every session as a card (ui_deck.odin; it gives way in a narrow bar: fleet_pill_decide)
		fleet_pill() // what needs you and what works, on every machine (ui_fleet.odin)
		bell_button() // the notification centre (ui_bell.odin)
		tool_button(.Settings, settings_open())
		tool_button(.Toggle_Right)
	}
}

// The width of the "on <machine>" marker before another machine's session's tabs (0: this Mac's).
remote_marker_w :: proc(cs: ^core.Open_Session) -> f32 {
	if cs == nil || cs.machine == 0 do return 0
	return text_w(clip(fmt.tprintf("on %s", core.machine_name(cs.machine)), px(140), FONT_UI_SMALL), FONT_UI_SMALL) + px(2 * SP_2 + SP_1)
}

// Whether a tab is pinned in its strip (no close button, compact width, stays ahead of dynamic tabs).
tab_is_pinned :: proc(cs: ^core.Open_Session, tab: core.Tab, idx: int) -> bool {
	return tab.pinned || (cs != nil && cs.home && idx == 0)
}

// Compact badge for the pinned Atlas Inbox tab (pending approval count, or "!" when paused/tripped).
atlas_inbox_tab_badge :: proc() -> (label: string, is_err: bool) {
	if n := atlas_pending_count(); n > 0 {
		return n > 99 ? "99+" : fmt.tprint(n), false
	}
	if atlas_page.overview.review_circuit.tripped || atlas_page.overview.mod_circuit.tripped {
		return "!", true
	}
	if state.settings.learning_paused || state.settings.mods_paused {
		return "!", false
	}
	return "", false
}

@(private = "file")
tab_inbox_badge :: proc(tab: core.Tab) -> (label: string, is_err: bool) {
	if av, is_av := tab.kind.(core.Atlas_View_Tab); is_av && av.view == .Inbox {
		return atlas_inbox_tab_badge()
	}
	return "", false
}

@(private = "file")
inbox_badge_w :: proc(badge: string) -> f32 {
	if badge == "" do return 0
	return max(px(16), text_w(badge, FONT_UI_SMALL | FONT_BOLD) + px(8))
}

// Built-in icon glyph for each pinned Atlas management view (reuses existing core.Icon values).
atlas_view_icon :: proc(v: core.Atlas_View) -> core.Icon {
	switch v {
	case .Inbox:          return .Bell
	case .Memory:         return .File_Doc
	case .Insights:       return .Search
	case .History_Safety: return .Mark_Permission
	case .Skills_Rules:   return .File_Agent
	case .Mods:           return .File_Package
	case .Jobs:           return .Clock
	}
	return .None
}

// Per-pane horizontal scroll state for overflowing tab strips (top bar when unsplit, and each
// pane's own strip when split). Keyed by pane id; pruned when sessions or panes change.
Tab_Strip_Scroll :: struct {
	x:            f32, // horizontal scroll offset (framebuffer px, >= 0)
	max_x:        f32, // max horizontal scroll offset = max(0, content_w - last_room)
	content_w:    f32, // total content width of all tabs + divider + gaps (framebuffer px)
	last_room:    f32, // visible viewport width of the clip container (framebuffer px)
	last_active:  u64, // last laid-out active tab id (auto-scrolls active tab into view when changed)
	last_session: u64, // last laid-out session id (resets x on session switch)
}
strip_scroll: map[u64]Tab_Strip_Scroll

strip_scroll_key :: proc(cs: ^core.Open_Session, p: ^core.Pane) -> u64 {
	if p != nil do return p.id
	if cs != nil && len(cs.panes) > 0 do return cs.panes[0].id
	return 0
}

strip_scroll_clip_id :: proc(p: ^core.Pane) -> clay.ElementId {
	return p == nil ? clay.ID("tabs_scroll") : pid(p, "pane_tabs_scroll")
}

strip_scroll_reset :: proc() {
	clear(&strip_scroll)
}

@(private = "file")
strip_scroll_prune :: proc(cs: ^core.Open_Session) {
	if cs == nil {
		clear(&strip_scroll)
		return
	}
	stale := make([dynamic]u64, context.temp_allocator)
	for k, v in strip_scroll {
		if v.last_session != cs.id {
			append(&stale, k)
			continue
		}
		if len(cs.panes) == 0 {
			if k != 0 do append(&stale, k)
		} else {
			found := false
			for p in cs.panes do if p.id == k {
				found = true
				break
			}
			if !found do append(&stale, k)
		}
	}
	for k in stale do delete_key(&strip_scroll, k)
}

// Handles mouse wheel / trackpad horizontal scrolling over ANY visible tab strip clip container
// (top bar `tabs_scroll` when unsplit, or any split pane's `pane_tabs_scroll`).
tabs_scroll_event :: proc(e: ^sapp.Event) -> bool {
	if e.type != .MOUSE_SCROLL || over_overlay() do return false
	cs := core.cur_view()
	if cs == nil do return false
	key: u64
	matched := false
	if len(cs.panes) <= 1 {
		if inside(clay.ID("tabs_scroll"), e.mouse_x, e.mouse_y) {
			key = strip_scroll_key(cs, nil)
			matched = true
		}
	} else {
		for &p in cs.panes {
			if core.pane_zoom_hidden(cs, p.id) do continue
			if inside(pid(&p, "pane_tabs_scroll"), e.mouse_x, e.mouse_y) {
				key = p.id
				matched = true
				break
			}
		}
	}
	if !matched do return false
	sc, ok := &strip_scroll[key]
	if !ok || sc.max_x <= 0.5 do return false
	delta := e.scroll_x != 0 ? -e.scroll_x : -e.scroll_y
	if delta == 0 do return false
	next := clamp(sc.x + delta * px(24), 0, sc.max_x)
	if next != sc.x {
		sc.x = next
		if tab_dragging() do tab_drag.dirty = true
		app.redraw = true
	}
	return true
}

// Display label for a tab in a strip: shortens the two long Atlas view names and suppresses
// verbose status suffixes on pinned tabs when squeezed.
tab_display_label :: proc(cs: ^core.Open_Session, tab: core.Tab, squeezed: bool) -> (ic: core.Icon, label, extra: string) {
	ic, label, extra = tab_label(cs, tab)
	if squeezed {
		if tab.pinned || (cs != nil && cs.home && len(cs.tabs) > 0 && cs.tabs[0].id == tab.id) {
			extra = ""
		}
		if av, is_av := tab.kind.(core.Atlas_View_Tab); is_av {
			#partial switch av.view {
			case .Insights:       label = "Insights"
			case .History_Safety: label = "Activity"
			case .Skills_Rules:   label = "Skills"
			}
		}
	}
	return
}

// Exact horizontal width of a row of child items separated by `gap` inside `pad_l`/`pad_r`.
@(private = "file")
tab_children_w :: proc(pad_l, pad_r, gap: f32, items: ..f32) -> f32 {
	w := pad_l + pad_r
	n := 0
	for x in items do if x > 0 {
		if n > 0 do w += gap
		w += x
		n += 1
	}
	return w
}

@(private = "file")
pinned_tab_w :: proc(ic: core.Icon, show_mark, dirty: bool, title, extra, badge, inbox_badge: string, font: u16) -> f32 {
	return tab_children_w(
		px(SP_2), px(SP_2), px(SP_1),
		show_mark ? px(MARK) : 0,
		dirty ? px(DOT) : 0,
		ic != .None ? px(KIND_ICON) : 0,
		title != "" ? text_w(title, font) : 0,
		inbox_badge != "" ? inbox_badge_w(inbox_badge) : 0,
		badge != "" ? text_w(badge, FONT_UI_SMALL) : 0,
		extra != "" ? text_w(extra) : 0,
	)
}

TAB_PIN_DIV_W :: core.BORDER_W + 2 * SP_1 // 1px vertical divider + SP_1 padding on each side

// One planned tab slot inside a strip (shared by scroll sync and rendering — single width pass).
Tab_Slot :: struct {
	idx:            int,
	tab_id:         u64,
	w:              f32,
	ic:             core.Icon,
	title:          string,
	extra:          string,
	badge:          string,
	inbox_badge:    string,
	badge_warn:     bool,
	inbox_err:      bool,
	show_mark:      bool,
	dirty:          bool,
	active:         bool,
	quiet:          bool,
	close:          bool,
	pinned:         bool,
	icon_only:      bool,
	divider_before: bool,
	font:           u16,
}

Tab_Strip_Plan :: struct {
	slots:     []Tab_Slot, // temp-allocated
	content_w: f32,
	squeezed:  bool,
}

// Single-pass tab strip planner with 3 clean tiers:
//   1. Full (total_full <= room): full labels on all pinned tabs, natural widths + close buttons on dynamic tabs.
//   2. Short (total_short <= room): shortened long Atlas view labels ("Skills", "Safety"), inactive dynamic close hidden.
//   3. Icon-only (total_short > room): Atlas_View_Tabs collapse to icon-only (keeping Inbox badge & hover tooltip),
//      while Chat keeps its label longest (collapsing to icon-only only when pinned tabs alone exceed room);
//      any remaining overflow scrolls smoothly inside the strip's clip container.
tab_strip_plan :: proc(cs: ^core.Open_Session, p: ^core.Pane, room: f32) -> Tab_Strip_Plan {
	if cs == nil || len(cs.tabs) == 0 do return {}

	Raw_Tab :: struct {
		idx:         int,
		tab_id:      u64,
		pinned:      bool,
		is_av:       bool,
		active:      bool,
		quiet:       bool,
		show_mark:   bool,
		dirty:       bool,
		font:        u16,
		ic:          core.Icon,
		full_label:  string,
		short_label: string,
		full_extra:  string,
		short_extra: string,
		badge:       string,
		badge_warn:  bool,
		inbox_badge: string,
		inbox_err:   bool,
	}

	raw := make([dynamic]Raw_Tab, 0, len(cs.tabs), context.temp_allocator)
	n_pin, n_dyn: int
	pinned_full, pinned_short, pinned_icon_chat, dyn_nat: f32
	active_is_dyn := false

	for tab, i in cs.tabs {
		if p != nil && tab.pane != p.id do continue
		pinned := tab_is_pinned(cs, tab, i)
		_, is_av := tab.kind.(core.Atlas_View_Tab)
		active := p != nil ? tab.id == p.active : tab.id == cs.active_tab
		quiet := active && p != nil && p.id != cs.focused_pane
		show_mark := tab_shows_mark(tab)
		dirty := editor_dirty(editor_of(tab.id))
		font: u16 = WEIGHT_REGULAR
		if et, is := tab.kind.(core.Editor_Tab); is && et.preview do font |= FONT_ITALIC
		ic, full_label, full_extra := tab_display_label(cs, tab, false)
		_, short_label, short_extra := tab_display_label(cs, tab, true)
		badge, badge_warn := tab_badge(tab)
		inbox_badge, inbox_err := tab_inbox_badge(tab)

		append(&raw, Raw_Tab{
			idx         = i,
			tab_id      = tab.id,
			pinned      = pinned,
			is_av       = is_av,
			active      = active,
			quiet       = quiet,
			show_mark   = show_mark,
			dirty       = dirty,
			font        = font,
			ic          = ic,
			full_label  = full_label,
			short_label = short_label,
			full_extra  = full_extra,
			short_extra = short_extra,
			badge       = badge,
			badge_warn  = badge_warn,
			inbox_badge = inbox_badge,
			inbox_err   = inbox_err,
		})

		if pinned {
			n_pin += 1
			pinned_full += min(pinned_tab_w(ic, show_mark, dirty, full_label, full_extra, badge, inbox_badge, font), px(TAB_MAX_W))
			w_short := min(pinned_tab_w(ic, show_mark, dirty, short_label, short_extra, badge, inbox_badge, font), px(TAB_MAX_W))
			pinned_short += w_short
			if is_av && ic != .None {
				pinned_icon_chat += pinned_tab_w(ic, show_mark, dirty, "", "", badge, inbox_badge, font)
			} else {
				pinned_icon_chat += w_short
			}
		} else {
			n_dyn += 1
			if active do active_is_dyn = true
			dyn_nat += clamp(text_w(full_label, font) + tab_fixed_w(ic, show_mark, dirty, full_extra, close = true, badge = badge), px(TAB_MIN_W), px(TAB_MAX_W) + tab_close_w())
		}
	}

	n_total := len(raw)
	if n_total == 0 do return {}

	gap := px(SP_1)
	div_w := n_pin > 0 && n_dyn > 0 ? px(TAB_PIN_DIV_W + SP_1) : 0
	gaps := f32(max(n_total - 1, 0)) * gap
	active_close := active_is_dyn ? tab_close_w() : 0
	dyn_min := f32(n_dyn) * px(TAB_MIN_W) + active_close

	total_full := pinned_full + div_w + dyn_nat + gaps
	total_short := pinned_short + div_w + dyn_min + gaps

	squeezed := total_full > room
	av_icon_only := squeezed && n_pin > 0 && total_short > room
	pin_gaps := f32(max(n_pin - 1, 0)) * gap
	chat_icon_only := av_icon_only && (pinned_icon_chat + pin_gaps > room)

	// Compute pinned width actually used to determine dynamic tab max_w
	pinned_used: f32
	for r in raw {
		if !r.pinned do continue
		io := (r.is_av ? av_icon_only : chat_icon_only) && r.ic != .None
		if io {
			pinned_used += pinned_tab_w(r.ic, r.show_mark, r.dirty, "", "", r.badge, r.inbox_badge, r.font)
		} else {
			lbl := squeezed ? r.short_label : r.full_label
			ext := squeezed ? r.short_extra : r.full_extra
			pinned_used += min(pinned_tab_w(r.ic, r.show_mark, r.dirty, lbl, ext, r.badge, r.inbox_badge, r.font), px(TAB_MAX_W))
		}
	}

	max_tab := px(TAB_MAX_W)
	if squeezed && n_dyn > 0 {
		dyn_avail := room - pinned_used - div_w - gaps - active_close
		max_tab = clamp(dyn_avail / f32(n_dyn), px(TAB_MIN_W), px(TAB_MAX_W))
	}

	slots := make([]Tab_Slot, n_total, context.temp_allocator)
	cursor: f32 = 0
	has_pinned := false
	divider_drawn := false

	for r, si in raw {
		div_before := false
		if r.pinned {
			has_pinned = true
		} else if has_pinned && !divider_drawn {
			divider_drawn = true
			div_before = true
			if cursor > 0 do cursor += gap
			cursor += px(TAB_PIN_DIV_W)
		}
		if cursor > 0 do cursor += gap

		slot := Tab_Slot{
			idx            = r.idx,
			tab_id         = r.tab_id,
			ic             = r.ic,
			badge          = r.badge,
			badge_warn     = r.badge_warn,
			inbox_badge    = r.inbox_badge,
			inbox_err      = r.inbox_err,
			show_mark      = r.show_mark,
			dirty          = r.dirty,
			active         = r.active,
			quiet          = r.quiet,
			pinned         = r.pinned,
			divider_before = div_before,
			font           = r.font,
		}

		if r.pinned {
			io := (r.is_av ? av_icon_only : chat_icon_only) && r.ic != .None
			slot.icon_only = io
			if io {
				slot.title = ""
				slot.extra = ""
				slot.w = pinned_tab_w(r.ic, r.show_mark, r.dirty, "", "", r.badge, r.inbox_badge, r.font)
			} else {
				lbl := squeezed ? r.short_label : r.full_label
				ext := squeezed ? r.short_extra : r.full_extra
				slot.extra = ext
				fixed_no_txt := pinned_tab_w(r.ic, r.show_mark, r.dirty, "", ext, r.badge, r.inbox_badge, r.font)
				// Add one gap for the text when another element is present
				has_other := r.show_mark || r.dirty || r.ic != .None || r.inbox_badge != "" || r.badge != "" || ext != ""
				room_txt := max(px(TAB_MAX_W) - fixed_no_txt - (has_other ? px(SP_1) : 0), text_w("…", r.font))
				slot.title = clip(lbl, room_txt, r.font)
				slot.w = pinned_tab_w(r.ic, r.show_mark, r.dirty, slot.title, ext, r.badge, r.inbox_badge, r.font)
			}
		} else {
			slot.close = !squeezed || r.active
			slot.extra = r.full_extra
			fixed := tab_fixed_w(r.ic, r.show_mark, r.dirty, slot.extra, slot.close, r.badge)
			min_title_w := text_w("mmmmmm", r.font) // keep at least ~6 characters readable before scrolling
			tab_min := max(px(TAB_MIN_W), fixed + min_title_w)
			title_room := max(max_tab + (slot.close ? tab_close_w() : 0) - fixed, min_title_w)
			slot.title = clip(r.full_label, title_room, r.font)
			slot.w = max(tab_min, text_w(slot.title, r.font) + fixed)
		}

		slots[si] = slot
		cursor += slot.w
	}

	return Tab_Strip_Plan{slots = slots, content_w = cursor, squeezed = squeezed}
}

// Syncs per-pane scroll state from `plan` (keeping the active tab in view on tab switch or resize)
// and returns the scroll state for rendering.
@(private = "file")
strip_scroll_sync :: proc(cs: ^core.Open_Session, p: ^core.Pane, plan: Tab_Strip_Plan, room: f32) -> Tab_Strip_Scroll {
	key := strip_scroll_key(cs, p)
	if cs == nil || len(plan.slots) == 0 || room <= 0 {
		strip_scroll[key] = {}
		return {}
	}
	sc := strip_scroll[key]
	if cs.id != sc.last_session {
		sc = {last_session = cs.id}
	}
	gap := px(SP_1)
	cursor: f32 = 0
	act_left, act_right: f32 = 0, 0
	found_act := false
	for slot in plan.slots {
		if slot.divider_before {
			if cursor > 0 do cursor += gap
			cursor += px(TAB_PIN_DIV_W)
		}
		if cursor > 0 do cursor += gap
		if slot.active {
			act_left = cursor
			act_right = cursor + slot.w
			found_act = true
		}
		cursor += slot.w
	}
	active_id := p != nil ? p.active : cs.active_tab
	prev_room := sc.last_room
	sc.content_w = plan.content_w
	sc.last_room = room
	sc.max_x = max(f32(0), plan.content_w - room)
	if active_id != sc.last_active || abs(room - prev_room) > 0.5 {
		sc.last_active = active_id
		if found_act {
			if act_right > sc.x + room do sc.x = act_right - room
			if act_left < sc.x do sc.x = act_left
		}
	}
	sc.x = clamp(sc.x, 0, sc.max_x)
	strip_scroll[key] = sc
	return sc
}

// One shared scrollable tab strip container used by BOTH the top bar (`p == nil`, `tabs_scroll`)
// and every split pane (`p != nil`, `pane_tabs_scroll`).
@(private = "file")
strip_scroll_box :: proc(cs: ^core.Open_Session, p: ^core.Pane, room: f32) {
	th := theme()
	plan := tab_strip_plan(cs, p, room)
	sc := strip_scroll_sync(cs, p, plan, room)
	can_left := sc.x > 1
	can_right := sc.x + sc.last_room < sc.content_w - 1
	if clay.UI(strip_scroll_clip_id(p))({
		clip = {horizontal = true, childOffset = {-sc.x, 0}},
		layout = {sizing = {clay.SizingFit({max = max(f32(0), room)}), clay.SizingFixed(px(TAB_H))}, childGap = pu(SP_1), childAlignment = {y = .Center}},
		border = (can_left || can_right) ? {
			color = cc(with_alpha(th.text_muted, 0.45)),
			width = {left = can_left ? pu(2) : 0, right = can_right ? pu(2) : 0},
		} : {},
	}) {
		for slot in plan.slots {
			if slot.divider_before {
				if clay.UI(p == nil ? clay.ID("tab_pin_div") : pid(p, "tab_pin_div"))({
					layout = {
						sizing = {clay.SizingFixed(px(TAB_PIN_DIV_W)), clay.SizingFixed(px(TAB_H - 10))},
						padding = {pu(SP_1), pu(SP_1), 0, 0},
						childAlignment = {x = .Center, y = .Center},
					},
				}) {
					if clay.UI()({
						layout = {sizing = {clay.SizingFixed(px(core.BORDER_W)), clay.SizingGrow()}},
						backgroundColor = cc(th.border),
					}) {}
				}
			}
			tab := cs.tabs[slot.idx]
			id := clay.ID("tab", u32(slot.idx))
			close_id := clay.ID("tabclose", u32(slot.idx))
			close_hover := !slot.pinned && ui_hover == Hit(Hit_Close_Tab(slot.tab_id))
			hovered := ui_hover == Hit(Hit_Tab(slot.tab_id)) || close_hover
			bg, em := overlay(id, slot.active && !slot.quiet, hovered || slot.quiet)
			view := tab_strip_view(tab, slot.active)
			// it turned waiting, finished or error just now: a brief wash, its mark pops
			lit := slot.show_mark ? status_flash(id, slot.tab_id ~ SALT_FLASH_TAB, view, tab.machine) : 0
			bg = flash_wash(bg, view.dot, lit)
			tab_sizing := slot.pinned ? clay.SizingFixed(slot.w) : clay.SizingFit({min = px(TAB_MIN_W)})
			tab_pad: clay.Padding = slot.pinned ? {pu(SP_2), pu(SP_2), 0, 0} : {pu(SP_3), pu(SP_1), 0, 0}
			tab_gap := slot.pinned ? pu(SP_1) : pu(SP_2)
			if clay.UI(id)({
				clip = slot.pinned ? clay.ClipElementConfig{horizontal = true} : {},
				layout = {
					sizing = {tab_sizing, clay.SizingFixed(px(TAB_H))},
					padding = tab_pad,
					childGap = tab_gap,
					childAlignment = {x = slot.icon_only ? .Center : .Left, y = .Center},
				},
				backgroundColor = bg,
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			}) {
				if slot.show_mark do status_mark_el(view, lit)
				if slot.dirty do dot(th.text_secondary) // unsaved changes
				col := mix(th.text_secondary, th.text, em)
				if tab.status != .Running do col = th.text_muted
				if slot.ic != .None do icon(slot.ic, col, KIND_ICON)
				if slot.title != "" do clay.TextDynamic(slot.title, txt_single(col, slot.font))
				if slot.inbox_badge != "" {
					if clay.UI(clay.ID("tab_inbox_badge"))({
						layout = {sizing = {clay.SizingFit({min = px(16)}), clay.SizingFixed(px(16))}, padding = {pu(4), pu(4), 0, 0}, childAlignment = {x = .Center, y = .Center}},
						backgroundColor = cc(slot.inbox_err ? th.error : th.waiting),
						cornerRadius = clay.CornerRadiusAll(px(8)),
					}) {
						clay.TextDynamic(slot.inbox_badge, {textColor = cc(th.bg_app), fontId = FONT_UI_SMALL | FONT_BOLD, wrapMode = .None})
					}
				}
				if slot.badge != "" do clay.TextDynamic(slot.badge, txt_single(slot.badge_warn ? th.waiting : th.text_muted, FONT_UI_SMALL))
				if slot.extra != "" do clay.TextDynamic(slot.extra, txt_single(th.text_muted))
				if slot.close {
					spacer() // the close button sits at the right edge of a padded tab
					cbg, _ := overlay(close_id, false, close_hover)
					show := max(em, f32(slot.active ? 1 : 0))
					if clay.UI(close_id)({
						layout = {sizing = {clay.SizingFixed(px(TAB_H - SP_2)), clay.SizingFixed(px(TAB_H - SP_2))}, childAlignment = {x = .Center, y = .Center}},
						backgroundColor = cbg,
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						icon(.Close, with_alpha(close_hover ? th.text : th.text_muted, show), ICON_SIZE_SM)
					}
				}
			}
		}
	}
}

// What a tab shows: the pi tab says where its session runs (a folder and the
// project, or a bubble and "Chat"); other tabs their title. `extra`: a muted
// note (exited, not started).
tab_label :: proc(cs: ^core.Open_Session, tab: core.Tab) -> (ic: core.Icon, label, extra: string) {
	label = tab.title
	if _, is_pi := tab.kind.(core.Pi_Tab); is_pi && cs != nil {
		if !cs.home {
			_, label = core.session_place(cs)
			ic = core.harness_icon(.Pi) // which agent (sidebar.odin: Harness); the place is in the label
		} else {
			ic = .Chat
		}
	}
	if av, is_av := tab.kind.(core.Atlas_View_Tab); is_av {
		ic = atlas_view_icon(av.view)
	}
	ct, is_claude := tab.kind.(core.Claude_Tab)
	tag := ""
	if is_claude {
		ic = core.harness_icon(core.claude_kind_harness(ct.harness))
		// several accounts: which one (claude_accounts.odin)
		tag = core.claude_account_tag(ct.account, ct.harness)
		if tag != "" do label = fmt.tprintf("%s · %s", tab.title, tag)
	}
	// a Claude-only session's main tab: Claude and where it runs
	if cs != nil && cs.agent == .Claude && len(cs.tabs) > 0 && cs.tabs[0].id == tab.id {
		_, place := core.session_place(cs)
		who := is_claude ? core.harness_short(ct.harness) : "Claude"
		label = tag != "" ? fmt.tprintf("%s · %s · %s", who, tag, place) : fmt.tprintf("%s · %s", who, place)
	}
	if tab.status == .Exited do extra = "exited"
	if tab.status == .Not_Started do extra = cs != nil && cs.missing ? "gone" : "not started"
	if tc := tab; core.tab_held_away(&tc) != 0 do extra = "in the session holder" // not reachable: never started here
	// a kind this window does not know: a newer core's (the replica decodes it as nil, state_read.odin)
	if tab.kind == nil do extra = "needs a newer Deckhand"
	return
}

// Minimum width needed by cs's top-bar tabs (used by fleet_pill_decide and changes_button_decide).
tab_strip_min_w :: proc(cs: ^core.Open_Session) -> f32 {
	if cs == nil || len(cs.panes) > 1 || len(cs.tabs) == 0 do return 0
	n_pin, n_dyn: int
	pinned_compact: f32
	for tab, i in cs.tabs {
		if tab_is_pinned(cs, tab, i) {
			n_pin += 1
			badge, _ := tab_badge(tab)
			inbox_badge, _ := tab_inbox_badge(tab)
			ic, l_short, extra := tab_display_label(cs, tab, true)
			_, is_av := tab.kind.(core.Atlas_View_Tab)
			if is_av && ic != .None {
				pinned_compact += pinned_tab_w(ic, tab_shows_mark(tab), false, "", "", badge, inbox_badge, WEIGHT_REGULAR)
			} else {
				pinned_compact += min(pinned_tab_w(ic, tab_shows_mark(tab), false, l_short, extra, badge, inbox_badge, WEIGHT_REGULAR), px(TAB_MAX_W))
			}
		} else {
			n_dyn += 1
		}
	}
	div_w := n_pin > 0 && n_dyn > 0 ? px(TAB_PIN_DIV_W + SP_1) : 0
	return pinned_compact + div_w + f32(n_dyn) * px(TAB_MIN_W) + (n_dyn > 0 ? tab_close_w() : 0) + f32(n_pin + n_dyn) * px(SP_1)
}

// A narrow top bar (under TOP_BAR_COMPACT_W): the agent's button shows its
// initial without its name (set by tab_strip for the layout).
bar_compact: bool

// The top bar's width besides the tabs at their narrowest: padding, the
// buttons (the search pill as an icon), the agent's button, the gaps.
top_bar_fixed_w :: proc() -> f32 {
	w := px(2 * TERM_PAD) + 5 * px(TOOL_BUTTON + SP_1) + px(NEW_MENU_W + SP_1) + bell_extra_w()
	if core.restart_session_offered(core.cur_view()) do w += px(TOOL_BUTTON + SP_1) // the Restart session button, while offered
	if deck_btn_shown do w += px(TOOL_BUTTON + SP_1) // the Deck view's button, while it shows
	if pw := fleet_pill_w(); pw > 0 do w += pw + px(SP_1) // the fleet pill, while it shows
	if changes_btn_shown do w += changes_button_w(core.cur()) // the "±" button (ui_changes.odin), when it fits
	if !state.layout.left_open do w += px(LIGHTS_X + LIGHTS_W + SP_2 - TERM_PAD) + 2 * px(TOOL_BUTTON + SP_1) + px(SP_2) + 2 * px(SP_1) // lead and trail spacers also have childGap SP_1
	return w
}

// A tab's close button and the gap before it.
tab_close_w :: proc() -> f32 {return px(TAB_H - SP_2 + SP_2)}

// A harness tab's permission-mode badge ("" = none: the default, or not known; claude_mode.odin)
// and whether it is the warning's (acts without asking).
tab_badge :: proc(tab: core.Tab) -> (label: string, warn: bool) {
	ct, is := tab.kind.(core.Claude_Tab)
	if !is do return "", false
	return core.claude_mode_label(ct.permission_mode)
}

// A tab's width besides its title: padding, icon, status mark, unsaved dot, mode badge, note, close
// button, gaps.
tab_fixed_w :: proc(ic: core.Icon, show_mark, dirty: bool, extra: string, close := true, badge := "") -> f32 {
	w := px(SP_3 + SP_1) + px(SP_2) // padding, the gap before the spacer
	if badge != "" do w += text_w(badge, FONT_UI_SMALL) + px(SP_2)
	if close do w += tab_close_w()
	if ic != .None do w += px(KIND_ICON + SP_2)
	if show_mark do w += px(MARK + SP_2)
	if dirty do w += px(DOT + SP_2)
	if extra != "" do w += text_w(extra) + px(SP_2)
	return w
}

// The open session of a listed pi session in a project (0 = not open).
open_session_of :: proc(project_id: u64, pi_session_id: string) -> u64 {
	for s in state.open_sessions do if !s.home && s.project_id == project_id && s.pi_session_id == pi_session_id do return s.id
	return 0
}

// The tab whose panels the right column showed last (0 = none).
@(private = "file")
panels_shown: u64

// The last layout adjusted a scroll offset: one more frame (ui_wants_frame clears it).
@(private = "file")
scroll_adjusted: bool

// Clay clamps a scroll offset only on wheel input: when the panels get shorter while scrolled
// (rows removed), the offset is clamped to the new end after the layout. Whether it moved.
@(private = "file")
panels_scroll_clamp :: proc() -> bool {
	d := clay.GetScrollContainerData(clay.ID("panels"))
	if !d.found do return false
	end := -max(d.contentDimensions.height - d.scrollContainerDimensions.height, 0)
	if d.scrollPosition.y >= end do return false
	d.scrollPosition.y = end
	return true
}

// Right column: the current session's pi tab panels, published by its
// bridge (subagents, shells, todos), as foldable sections.
@(private = "file")
right_column :: proc(cs: ^core.Open_Session, h: f32) {
	th := theme()
	_, right := column_widths()
	col_w := right * app.dpi
	edge := th.border // the divider: highlighted while hovered or dragged
	if divider.active && divider.which == 1 do edge = th.accent
	else if d, ok := ui_hover.(Hit_Divider); ok && int(d) == 1 do edge = mix(th.border, th.accent, 0.6)
	inner_w := col_w - px(2 * SP_2) // inside the column's padding
	pt := core.right_panels_tab(cs) // the active Claude tab's, else pi's (claude_panels.odin)
	from_claude := false
	from_agy := false
	if pt != nil {
		if ct, is := pt.kind.(core.Claude_Tab); is {
			from_claude = true
			from_agy = ct.harness == .Agy
		}
	}
	if clay.UI(clay.ID("right"))({
		layout = {
			sizing = {clay.SizingFixed(col_w), clay.SizingGrow()},
			layoutDirection = .TopToBottom,
			padding = {pu(SP_2), pu(SP_2), pu(SP_3), pu(SP_3)},
		},
		backgroundColor = cc(th.bg_panel),
		border = {color = cc(edge), width = {left = pu(core.BORDER_W)}},
	}) {
		// another tab's panels start at the top: Clay keeps the offset by element id, so the last
		// tab's would carry over (past the end of a shorter list)
		shown := pt != nil ? pt.id : 0
		if shown != panels_shown {
			panels_shown = shown
			if d := clay.GetScrollContainerData(clay.ID("panels")); d.found do d.scrollPosition^ = {}
		}
		if clay.UI(clay.ID("panels"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom},
			clip = {vertical = true, childOffset = clay.GetScrollOffset()},
		}) {
			if cs != nil && cs.home {
				atlas_sidebar_health_card(inner_w)
				gap(SP_2)
			}
			mod_panel_n := mod_panels_for_session_count(cs)
			has_action_items := pt != nil && len(pt.action_items) > 0
			if (pt == nil || (len(pt.panels) == 0 && !has_action_items)) && mod_panel_n == 0 {
				if cs != nil && cs.home do empty_state("Nothing running", "Atlas subagents, shells and todos show here", inner_w)
				else if from_agy do empty_state("Nothing running", "Subagents from Antigravity", inner_w)
				else if from_claude do empty_state("Nothing running", "Todos and subagents from Claude", inner_w)
				else do empty_state("Nothing running", RIGHT_EMPTY_HINT, inner_w)
			} else {
				if pt != nil {
					if has_action_items {
						action_item_section(cs, pt, inner_w)
						if len(pt.panels) > 0 || mod_panel_n > 0 do gap(SP_2)
					}
					for &p, i in pt.panels {
						if i > 0 do gap(SP_2)
						panel_section_draw(cs, pt, &p, i, inner_w)
					}
					if len(pt.panels) > 0 && mod_panel_n > 0 do gap(SP_2)
				}
				mod_panels_layout(cs, inner_w)
			}
		}
		usage_section(inner_w - px(2 * PAD_ROW), h) // pinned at the foot of the right sidebar (ui_usage.odin)
	}
}

// A panel's header text and its body rows: a leading head row ("Todos 2/5")
// is the header text.
panel_parts :: proc(p: core.Panel) -> (title: string, rows: []core.Panel_Row) {
	rows = p.rows[:]
	title = p.title != "" ? p.title : p.id
	if len(rows) > 0 && rows[0].head {
		title = rows[0].text
		rows = rows[1:]
	}
	return
}

// Whether a panel has rows under its header (blank spacer rows aside): a
// panel without is just its header, not a fold.
panel_has_body :: proc(p: core.Panel) -> bool {
	_, rows := panel_parts(p)
	for r in rows do if r.text != "" || panel_row_is_card(r) do return true
	return false
}

// Foldable section header shared by pi panels and Action items in the right sidebar.
right_section_header :: proc(id: clay.ElementId, fold_id: string, title: string, width: f32, body: bool, folded: bool) {
	th := theme()
	bg, em := overlay(id, false, body && ui_hover == Hit(Hit_Panel_Head(fold_id)))
	chevron := !body ? "" : folded ? "▸" : "▾"
	if clay.UI(id)({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(HEADER_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		col := mix(th.text_muted, th.text_secondary, em)
		room := width - px(3 * SP_2) - text_w(chevron)
		if chevron != "" do clay.TextDynamic(chevron, txt_single(col))
		clay.TextDynamic(clip(title, room, WEIGHT_HEADER), txt(col, WEIGHT_HEADER))
	}
}

// Panel tones onto the look's text and status colours.
tone_color :: proc(t: core.Panel_Tone) -> core.Rgba {
	th := theme()
	switch t {
	case .Normal:  return th.text
	case .Accent:  return th.running // a producer's accent marks running work
	case .Muted:   return th.text_secondary
	case .Dim:     return th.text_muted
	case .Warning: return th.waiting
	case .Success: return th.done
	case .Error:   return th.error
	}
	return th.text
}

// What the click at the current pointer position hit, from the last layout.
// List positions stay in here: hits carry ids.
Hit :: union {
	Hit_Project,
	Hit_Session,
	Hit_New,
	Hit_Tab,
	Hit_Close_Tab,
	Hit_Pane_New,
	Hit_Pane_Zoom,
	Hit_Pane_Divider,
	Hit_Confirm,
	Hit_Cancel,
	Hit_Confirm_Bar,
	Hit_Panel_Head,
	Hit_Panel_Row,
	Hit_Mod_Panel_Btn,
	Hit_Mod_Bar,
	Hit_Palette_Row,
	Hit_Home,
	Hit_Close_Session,
	// left column (ui_sidebar.odin)
	Hit_Chat,
	Hit_Open_Row,
	Hit_Pin_Project,
	Hit_Pin_Session,
	Hit_New_In,
	Hit_Add_Project,
	Hit_Sort,
	Hit_Fold,
	Hit_Filter,
	Hit_Filter_Clear,
	Hit_Quick,
	Hit_Menu_Row,
	Hit_Divider,
	Hit_Waiting_Filtered,
	Hit_Atlas,
	Hit_More_Project,
	Hit_More_Session,
	Hit_More_Open,
	Hit_Show_More,
	Hit_Group,
	Hit_Kids,
	Hit_Info_Session,
	Hit_New_Job_In,
	Hit_Machine, // another machine's button (ui_sidebar.odin)
	Hit_Machine_Head, // its header: the tooltip says why, a click folds it, right click its menu
	Hit_Machine_More, // its header's "…": its menu
	Hit_Machine_Add, // + Add a machine…
	Hit_Machine_Add_Folder, // + Add folder on <machine>… (its empty list)
	Hit_Forget_Missing, // Show hidden's "Remove missing projects…": Settings › Folders (ui_sidebar.odin)
	Hit_Usage_Row, // a USAGE row: hover and click to open the Usage page (ui_usage.odin)
	Hit_Usage_Open, // right sidebar USAGE header's Details button (ui_usage_page.odin)
	Hit_Upage, // the full Usage page's controls (ui_usage_page.odin)
	// the toolbar, settings popover, shortcuts sheet (ui_toolbar.odin)
	Hit_Button,
	Hit_Pop,
	Hit_Sheet_Close,
	Hit_Setup, // the first-run sheet (ui_setup.odin)
	Hit_Job_Sheet, // the job sheet (ui_job_sheet.odin)
	Hit_Action_Item, // right sidebar action item row (ui_action_item.odin)
	Hit_Action_Item_UI, // action item overlay controls (ui_action_item.odin)
	Hit_Panel_Prompt, // right sidebar inline panel prompt controls (ui_panel.odin)
	Hit_Editor_Tool, // the editor's toolbar (editor_view.odin)
	Hit_Files, // the left column's tab switch and the Files tab (ui_files.odin)
	Hit_Reload, // the hot-reload bars' buttons (ui_reload.odin)
	Hit_Claude_Reload, // Claude Code's (ui_claude_reload.odin)
	Hit_Dead_Tab, // the bar over a pi tab whose process exited (dead_tab.odin)
	Hit_Update, // the update bar's buttons (ui_update.odin)
	Hit_Holder_Bar, // the lost session holder's bar (ui_holder.odin)
	Hit_Quit_Notice, // the first close's notice over a background core (quit_notice.odin)
	Hit_Comments, // the pending comments' strip, list and close prompt (ui_comments.odin)
	Hit_Claude, // a Claude tab's held messages bar (ui_claude.odin)
	Hit_Bell, // the bell's popover (ui_bell.odin)
	Hit_Jobs, // the Jobs tab (ui_jobs.odin)
	Hit_Changes, // the Changes tab and the top bar's "±" (ui_changes.odin)
	Hit_Fleet_Row, // a row of the empty centre's summary (ui_fleet.odin)
	Hit_Attention, // the Sessions column's By project | Attention switch, IDLE's header, the footer (ui_sidebar.odin)
	Hit_Peek, // a peek's header buttons (ui_peek.odin)
	Hit_Peek_Row, // a row's eye button: peek at its session (ui_peek.odin)
	Hit_Deck_Card, // a card of the Deck view (ui_deck.odin)
	Hit_Deck_More, // its "…"
	Hit_Spage, // an item of the Settings page (ui_settings_page.odin)
	Hit_Spage_Ex, // layout-registered controls on Settings subpages (ui_settings_*.odin)
	Hit_Project_Search, // project-wide search controls and results (project_search.odin)
	Hit_Overflow, // banner/bar `…` overflow menu trigger (ui_kit.odin)
	Hit_Picker, // searchable virtualized floating picker (ui_picker.odin)
}
Hit_Attention :: distinct int // a core.Sidebar_View (the switch), ATTN_HIT_IDLE, ATTN_HIT_FOOTER
Hit_Editor_Tool :: distinct int // button index
Hit_Project :: distinct u64 // project id
Hit_Session :: distinct string // pi session id
Hit_New :: struct {}
Hit_Tab :: distinct u64 // tab id
Hit_Close_Tab :: distinct u64 // tab id (a pi tab's closes its session)
Hit_Pane_New :: distinct u64 // a pane strip's "+": the new-tab menu, for that pane (pane id)
Hit_Pane_Zoom :: distinct u64 // the zoomed pane's "⤢ 1 of 3": restores the layout (pane id)
Hit_Pane_Divider :: distinct u64 // a divider between panes (its split's id)
Hit_Confirm :: distinct string // confirmation token
Hit_Cancel :: distinct string
Hit_Confirm_Bar :: struct {} // confirm bar background (click focuses it for Enter/Esc)
Hit_Panel_Head :: distinct string // panel id: folds its section
Hit_Palette_Row :: distinct int // result index
Hit_Home :: struct {}
Hit_Close_Session :: distinct u64 // open session id
Hit_Chat :: distinct string // pi session id of a chat
Hit_Open_Row :: distinct u64 // open session id (the Open group)
Hit_Pin_Project :: distinct u64 // project id
Hit_Pin_Session :: distinct string // pi session id
Hit_New_In :: distinct u64 // project id (Chats too): a new chat there
Hit_Add_Project :: struct {}
Hit_Sort :: distinct core.Sort_Section
Hit_Fold :: distinct core.Sidebar_Fold
Hit_Filter :: struct {}
Hit_Filter_Clear :: struct {}
Hit_Quick :: distinct int // 0 running, 1 waiting, 2 pinned
Hit_Menu_Row :: distinct int
Hit_Divider :: distinct int // 0 left column's edge, 1 right column's, 2 the agent drawer's left edge
Hit_Waiting_Filtered :: struct {} // "N waiting (filtered)": clears the filter
Hit_More_Project :: distinct u64 // a row's "…": its context menu
Hit_More_Session :: distinct string // pi session id (a project's or a chat)
Hit_More_Open :: distinct u64 // open session id (the Open group)
Hit_Show_More :: distinct int // 0: the selected project's sessions, 1: Chats
Hit_Group :: distinct string // a group row of the Projects tree: its folder (opens or collapses it)
Hit_Kids :: distinct u64 // a parent row's "N folders": opens or collapses its nested rows
Hit_Info_Session :: distinct string // a session row's ⓘ: its info menu (pi session id)
Hit_New_Job_In :: distinct u64 // "New job…" under the selected project (project id)
Hit_Machine :: distinct u64 // a machine row's button: Log in…, Connect, Take back… (machine number)
Hit_Machine_Head :: distinct u64 // a machine's header (machine number)
Hit_Machine_More :: distinct u64 // another machine's header's "…" (machine number)
Hit_Machine_Add :: struct {}
Hit_Machine_Add_Folder :: distinct u64 // machine number
Hit_Forget_Missing :: struct {}
Hit_Usage_Row :: distinct int // a USAGE row (index into state.usage): its hover (ui_usage.odin)
Hit_Button :: distinct Button
Hit_Pop :: distinct Pop_Item
Hit_Sheet_Close :: struct {}

ui_hit :: proc() -> Hit {
	if mod_prompt_open() do return nil // mod_prompt covers everything under it (Z_MODAL_PROMPT)
	if picker_open() && modal_open() do return picker_hit() // picker opened from inside another modal (Z_MODAL_POPOVER)
	if menu.open && modal_open() do return menu_hit() // dropdown opened from inside another modal (Z_MODAL_POPOVER)
	if peek_is_open() do return peek_hit() // a peek's scrim covers everything: nothing under it is hit (ui_peek.odin)
	if palette_is_open() do return palette_hit() // the palette covers everything: nothing under it is hit
	if shortcuts_open() do return sheet_hit() // so does the shortcuts sheet
	if setup_open() do return setup_hit() // and the first-run sheet (ui_setup.odin)
	if job_sheet_open() do return job_sheet_hit() // and the job sheet (ui_job_sheet.odin)
	if action_item_open() do return action_item_hit() // and the action item overlay (ui_action_item.odin)
	if settings_open() do return settings_hit() // and the settings popover
	if bell_open() do return bell_hit() // and the bell's
	if picker_open() do return picker_hit() // the floating picker covers everything too
	if menu.open do return menu_hit() // the menu covers everything too
	if h := toolbar_hit(); h != nil do return h
	if h := ui_hit_lookup(); h != nil do return h // layout-registered interactive controls (ui_kit.odin)
	return ui_hit_rest()
}

// The palette's rows under the pointer.
palette_hit :: proc() -> Hit {
	for i in palette.first ..< palette.first + palette_vis_rows() do if clay.PointerOver(clay.ID("palrow", u32(i))) do return Hit_Palette_Row(i)
	return nil
}

// The chrome's hits after the toolbar and the layout-registered controls (ui_hit), when no
// overlay covers it; the surface registry's shadow resolves its Chrome layer with it too
// (surface_registry.odin).
ui_hit_rest :: proc() -> Hit {
	// the per-tab bars below are tested with the ids of the pane under the pointer (cid)
	old_ids := ids_pane_begin(hit_pane())
	defer ids_pane_end(old_ids)
	if h := pane_hit(); h != nil do return h // a pane strip's "+" (ui_panes.odin)
	if (state.atlas_pending > 0 || state.settings.learning_paused || state.settings.mods_paused) && clay.PointerOver(clay.ID("atlas_pending_badge")) do return Hit_Atlas{what = .Open_Inbox}
	if clay.PointerOver(clay.ID("homebutton")) do return Hit_Home{}
	if h := deck_hit(); h != nil do return h // the Deck view's cards (ui_deck.odin)
	if h := settings_page_hit(); h != nil do return h // the Settings page (ui_settings_page.odin)
	if h := usage_page_hit(); h != nil do return h // the Usage page (ui_usage_page.odin)
	if h := project_search_hit(); h != nil do return h // project-wide search (project_search.odin)
	if h := empty_hit(); h != nil do return h
	if clay.PointerOver(clay.ID("new")) do return Hit_New{}
	if h := quit_notice_hit(); h != nil do return h
	if len(state.pending_confirmations) > 0 {
		token := state.pending_confirmations[0].token
		if clay.PointerOver(clay.ID("confirm_yes")) do return Hit_Confirm(token)
		if clay.PointerOver(clay.ID("confirm_no")) do return Hit_Cancel(token)
		if clay.PointerOver(clay.ID("confirm_bar")) do return Hit_Confirm_Bar{}
	}
	if h := comments_hit(); h != nil do return h
	if pane_inside(hit_pane(), cid("nudge_notice_why"), app.pointer.x, app.pointer.y) do return Hit_Atlas{what = .Open_Policies}
	if h := claude_hit(); h != nil do return h
	if h := update_hit(); h != nil do return h
	if h := mod_bars_hit(); h != nil do return h
	if h := holder_bar_hit(); h != nil do return h
	if h := reload_hit(); h != nil do return h
	if h := claude_reload_hit(); h != nil do return h
	if h := dead_tab_hit(); h != nil do return h
	if h := machine_bar_hit(); h != nil do return h
	if h := changes_hit(); h != nil do return h
	if h := editor_tool_hit(); h != nil do return h
	if h := files_hit(); h != nil do return h
	if h := jobs_hit(); h != nil do return h
	if h := sidebar_hit(); h != nil do return h
	if state.layout.right_open {
		if h := usage_hit(); h != nil do return h
		if h := mod_panels_hit(); h != nil do return h
		right_cs := core.cur_view()
		if pt := core.right_panels_tab(right_cs); pt != nil {
			if h := action_item_sidebar_hit(right_cs, pt); h != nil do return h
			for p, i in pt.panels do if panel_has_body(p) && clay.PointerOver(clay.ID("panelhead", u32(i))) do return Hit_Panel_Head(p.id)
			if h := panel_sidebar_hit(right_cs, pt); h != nil do return h
		}
	}
	if cs := core.cur(); cs != nil {
		split := len(cs.panes) > 1
		single_ok := !split && (!clay.GetElementData(clay.ID("tabs_scroll")).found || clay.PointerOver(clay.ID("tabs_scroll")))
		tab_clip_ok :: proc(cs: ^core.Open_Session, tab: core.Tab, split, single_ok: bool) -> bool {
			if !split do return single_ok
			p := core.session_pane(cs, tab.pane)
			if p == nil || core.pane_zoom_hidden(cs, p.id) do return false
			cid := pid(p, "pane_tabs_scroll")
			return !clay.GetElementData(cid).found || clay.PointerOver(cid)
		}
		for t, i in cs.tabs do if !tab_is_pinned(cs, t, i) && tab_clip_ok(cs, t, split, single_ok) && clay.PointerOver(clay.ID("tabclose", u32(i))) do return Hit_Close_Tab(t.id)
		for t, i in cs.tabs do if tab_clip_ok(cs, t, split, single_ok) && clay.PointerOver(clay.ID("tab", u32(i))) do return Hit_Tab(t.id)
	}
	return nil
}

// The caret rect of a multi-line Clay text element (shared by ui_job_sheet.odin and ui_action_item.odin).
multiline_caret_rect :: proc(cmds: clay.ClayArray(clay.RenderCommand), shown: string, caret_at: int) -> ([4]f32, bool) {
	if shown == "" do return {}, false
	base := uintptr(raw_data(shown))
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType != .Text do continue
		td := c.renderData.text
		p := uintptr(td.stringContents.chars)
		if p < base || p >= base + uintptr(len(shown)) do continue
		start := int(p - base)
		n := int(td.stringContents.length)
		if caret_at < start || caret_at >= start + n do continue
		kind, bold := font_id_split(td.fontId)
		b := c.boundingBox
		x := b.x + text_width(shown[start:caret_at], kind, bold)
		return {x, b.y, px(CARET_W), b.height}, true
	}
	return {}, false
}

// Caret, selection and composition underline of the focused field (after
// ui_draw). Also remembers the caret for the input method's candidate window.
ui_draw_field_cursor :: proc(cmds: clay.ClayArray(clay.RenderCommand)) {
	if mod_prompt_open() && state.mod_prompt.kind != .Input && !mod_prompt_pick_searchable() do return
	f, text_id, box_id := focused_field()
	if f == nil do return
	d := clay.GetElementData(text_id)
	if !d.found do return
	if !mod_prompt_open() && !picker_open() && (job_sheet_open() || action_item_open()) {
		// multi-line fields draw their own caret and composition;
		// the input method's candidate window goes under that caret
		r: [4]f32
		ok: bool
		if job_sheet_open() do r, ok = job_sheet_caret_rect(cmds)
		else do r, ok = action_item_caret_rect(cmds)
		if ok {
			ime.caret_rect = r
			return
		}
		b := d.boundingBox
		ime.caret_rect = {b.x, b.y + b.height - text_line_height(.UI), px(CARET_W), text_line_height(.UI)}
		return
	}
	th := theme()
	b := d.boundingBox
	weight := ui_input_weight(text_id)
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

// The focused pane's content rect (its "terminal" element, or "pane_body" on Atlas views) at the last layout.
ui_terminal_rect :: proc() -> (x, y, w, h: f32, ok: bool) {
	p := core.focused_pane()
	d := clay.GetElementData(pid(p, "terminal"))
	if !d.found do d = clay.GetElementData(pid(p, "pane_body"))
	if !d.found do return
	b := d.boundingBox
	return b.x, b.y, b.width, b.height, true
}

// Every pane of cs from the last layout: p.rect its content container (pid(p, "pane_body")),
// p.frame the whole pane; app.centre the panes' area. A pane not laid out: {}.
ui_pane_rects :: proc(cs: ^core.Open_Session) {
	box :: proc(id: clay.ElementId) -> [4]f32 {
		d := clay.GetElementData(id)
		if !d.found do return {}
		b := d.boundingBox
		return {b.x, b.y, b.width, b.height}
	}
	app.centre = box(clay.ID("panes"))
	core.pane_centre_set(app.centre.z, app.centre.w, app.dpi) // the room and ratio checks' (panes_commands.odin)
	if cs == nil do return
	for &p in cs.panes {
		p.rect = box(pid(&p, "pane_body"))
		p.frame = box(pid(&p, "pane"))
	}
}

// Where pane p's tab draws: its "terminal" element (a Changes tab's diff, right of its list),
// else its content rect.
pane_draw_rect :: proc(p: ^core.Pane) -> [4]f32 {
	d := clay.GetElementData(pid(p, "terminal"))
	if !d.found do return pane_rect(p)
	b := d.boundingBox
	return {b.x, b.y, b.width, b.height}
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
	round :: proc(radius, w, h, side_a, side_b: f32) -> f32 {
		k := corner_px(radius, w, h)
		return side_a > 0 && side_b > 0 && side_a < k && side_b < k ? k : 0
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

// Index of the first command of an overlay element (the Home pane, the
// palette's scrim), or cmds.length: terminals are drawn between the chrome
// and the overlays (floating elements come last, by zIndex).
ui_overlay_start :: proc(cmds: clay.ClayArray(clay.RenderCommand), name: string) -> i32 {
	id := clay.ID(name).id
	for i in 0 ..< cmds.length do if cmds.internalArray[i].id == id do return i
	return cmds.length
}

// Draws Clay's commands [from, to) (inside draw_begin/draw_end).
ui_draw :: proc(cmds: clay.ClayArray(clay.RenderCommand), from, to: i32) {
	scissor_stack: [dynamic][4]f32
	scissor_stack.allocator = context.temp_allocator
	for i in from ..< to {
		cmd := &cmds.internalArray[i]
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
			draw_text(b.x, b.y, string(t.stringContents.chars[:t.stringContents.length]), col, kind, bold, font_id_italic(t.fontId), font_id_semibold(t.fontId))
		case .Border:
			draw_border(b.x, b.y, b.width, b.height, cmd.renderData.border)
		case .ScissorStart:
			sgl.end()
			next := [4]f32{b.x, b.y, b.x + b.width, b.y + b.height}
			if len(scissor_stack) > 0 {
				cur_s := scissor_stack[len(scissor_stack) - 1]
				next = {max(cur_s[0], next[0]), max(cur_s[1], next[1]), min(cur_s[2], next[2]), min(cur_s[3], next[3])}
			}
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
			x, y, iw, ih := icon_draw_box(cmd) // a flashing mark pops about its centre (status_mark_el)
			draw_icon(ic, x, y, iw, ih, col, param)
		case .None, .Image, .OverlayColorStart, .OverlayColorEnd:
		}
	}
}

// The right column's empty state.
RIGHT_EMPTY_HINT :: "Subagents, shells and todos show here"
