//! A terminal on screen: [`TerminalView`] draws a [`TermStream`]'s copy and sends it the user's input.
//!
//! Nothing here runs by itself. The view draws after a frame from the core, an event or a setting
//! ([`Context::notify`]), and while it is drawn it has at most one timer, for the next thing that is
//! due: a cursor's blink (only with the keyboard), a drag that scrolls, a search of new output, an
//! animated image. An idle terminal, or one off screen, has none.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deckhand_wire::{Frame, Kind};
use ghostty_sys::raw::{GHOSTTY_KEY_ARROW_DOWN, GHOSTTY_KEY_ARROW_UP};
use ghostty_sys::{
    CursorShape, ImageLayer, ImagePlacement, KeyAction, KeyEncoder, KittyImage, Mods, MouseAction, MouseEncoder, MouseGeometry, MouseInput, PixelFormat, PointSpace, Screen, Terminal, Wide,
    encode_paste,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, KeyDownEvent, KeyUpEvent, LayoutId, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage, ScrollDelta,
    ScrollEvent, SharedString, Subscription, Task, TextAlign, TextRun, TouchPhase, UTF16Selection, Window, div, fill, point, px, relative, size,
};

use crate::grid::{Grid, GridStats, Metrics, TermFont, hsla, mask};
use crate::keys::{self, TermKey};
use crate::links::{LinkContext, LinkTarget, Segment, TermLink, first_there, link_label, links_at};
use crate::palette::TermPalette;
use crate::search::{Match, Query, Refresh, Search};
use crate::selection::{Drag, Unit};
use crate::stream::{Outgoing, StreamState, TermStream};

/// Parsing and restoring scrollback take at most this much of a frame.
const PUMP_BUDGET: Duration = Duration::from_millis(2);
/// A terminal off screen this long gives up its copy (HIDDEN_DETACH).
pub const HIDDEN_DETACH: Duration = Duration::from_secs(2);
/// A pane that is being resized asks for its new grid at most this often (RESIZE_THROTTLE).
const RESIZE_THROTTLE: Duration = Duration::from_millis(120);
const BLINK: Duration = Duration::from_millis(600);
/// A drag past the edge scrolls a row this often.
const AUTOSCROLL: Duration = Duration::from_millis(50);
/// A program that says it is drawing (DEC mode 2026) is waited for this long.
const HOLD: Duration = Duration::from_millis(250);
/// An animated image shows its next frame no sooner than this (one of a 120 Hz display).
const ANIMATION_MIN: Duration = Duration::from_millis(8);
/// A copied selection shines once, for this long, in a band this wide.
const SHINE: Duration = Duration::from_millis(250);
const SHINE_W: f32 = 0.3;
const SHINE_ALPHA: f32 = 0.22;
const SCROLLBAR_W: Pixels = px(8.0);
const LINK_TIP_MAX: usize = 160;

#[derive(Clone, Debug)]
pub struct TerminalOptions {
    pub font: TermFont,
    pub palette: TermPalette,
    /// between the pane's edge and the cells
    pub padding: Pixels,
    /// false: another machine's terminal, whose file paths mean nothing here
    pub local: bool,
    /// what file paths are relative to until the shell says where it is
    pub cwd: Option<PathBuf>,
}

impl Default for TerminalOptions {
    fn default() -> Self {
        Self { font: TermFont::default(), palette: TermPalette::default(), padding: px(12.0), local: true, cwd: None }
    }
}

/// What the window around a terminal has to do for it.
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalEvent {
    /// ⌘-click. `in_tab`: ⇧ too, open a URL in one of the session's browser tabs. The core checks the
    /// target again.
    OpenLink { link: LinkTarget, in_tab: bool },
    /// Right-click or ⌃-click on a link: show its menu there, in window coordinates.
    LinkMenu { link: LinkTarget, position: Point<Pixels> },
    /// The search's matches or its current one changed ([`TerminalView::search`]).
    SearchChanged,
    /// The stream attached, or the terminal went ([`TerminalView::state`]).
    StateChanged(StreamState),
    /// The user put something in what the program reads: by a key (never Enter or Escape alone), a paste or
    /// an input method. Text of the core's own goes to the program there and never through a view.
    Typed,
}

struct Selecting {
    drag: Drag,
    at: Point<Pixels>,
    scrolled: Option<Instant>,
}

/// Where a link was looked for, and in what.
#[derive(Clone, Copy, PartialEq)]
struct LinkKey {
    cell: ghostty_sys::Point,
    generation: u64,
    offset: u64,
}

/// What may be a link under the pointer, and which of it is one.
struct Hovered {
    key: LinkKey,
    candidates: Vec<TermLink>,
    link: Option<TermLink>,
    /// the look for the candidates' files (None: `link` is the answer)
    looking: Option<Task<()>>,
}

/// A click on what may be a file: what it does waits for the look for it.
struct Click {
    down: MouseDownEvent,
    /// what the mouse did since, which waits too: a program gets it all in order
    then: Vec<Input>,
    _look: Task<()>,
}

type Input = Box<dyn FnOnce(&mut TerminalView, &mut Context<TerminalView>)>;

struct Preedit {
    text: String,
    /// the caret, in UTF-16 units
    selected: Range<usize>,
}

type Send = Box<dyn Fn(Outgoing)>;

/// A terminal. Make one per tab with where its frames go, give it the core's
/// ([`TerminalView::on_json`], [`TerminalView::on_frame`]), and tell it when its tab is on screen
/// ([`TerminalView::set_visible`]): it attaches and detaches itself, also when it is dropped. (One dropped
/// before the core answered its attach can't: a `term.attached` that no view says is its own has a channel
/// to detach.)
pub struct TerminalView {
    stream: TermStream,
    send: Send,
    options: TerminalOptions,
    focus: FocusHandle,
    grid: Grid,
    key_encoder: KeyEncoder,
    mouse_encoder: MouseEncoder,
    metrics: Option<(TermFont, Metrics)>,
    bounds: Bounds<Pixels>,
    visible: bool,
    /// has the keyboard, in the active window
    focused: bool,
    told: StreamState,
    told_focus: bool,
    resized: Option<Instant>,
    // input
    selecting: Option<Selecting>,
    /// the buttons the program was told are down, the last pressed last
    reported: Vec<ghostty_sys::MouseButton>,
    /// where the mouse was in the last report
    reported_at: Point<Pixels>,
    click: Option<Click>,
    hover: Option<Point<Pixels>>,
    modifiers: Modifiers,
    scroll_rest: f32,
    /// where in the scrollbar's thumb it is held
    thumb_held: Option<Pixels>,
    preedit: Option<Preedit>,
    // drawing
    /// the user changed something: draw it even while the program holds its screen
    touched: bool,
    held: Option<Instant>,
    blink_on: bool,
    blink_at: Option<Instant>,
    copied: Option<Instant>,
    search: Option<Search>,
    link: Option<Hovered>,
    placements: Vec<ImagePlacement>,
    placements_generation: u64,
    images: HashMap<(u32, u64), Option<Arc<RenderImage>>>,
    started: Instant,
    /// the one timer
    wake: Option<(Instant, Task<()>)>,
    hidden: Option<Task<()>>,
    wakes: u64,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Drop for TerminalView {
    /// A pane that closes: the core streams to nobody.
    fn drop(&mut self) {
        self.stream.detach();
        for out in self.stream.take_outgoing() {
            (self.send)(out);
        }
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The cells that are whole in `room`.
fn fits(room: Pixels, cell: Pixels) -> i32 {
    (room / cell).floor() as i32
}

impl TerminalView {
    /// `send` is called with every frame for the core, in order.
    pub fn new(tab_id: u64, options: TerminalOptions, send: impl Fn(Outgoing) + 'static, window: &mut Window, cx: &mut Context<Self>) -> Result<Self, ghostty_sys::Error> {
        let focus = cx.focus_handle();
        let subscriptions = [
            cx.on_focus(&focus, window, |v, window, cx| v.focus_changed(window, cx)),
            cx.on_blur(&focus, window, |v, window, cx| v.focus_changed(window, cx)),
            cx.observe_window_activation(window, |v, window, cx| v.focus_changed(window, cx)),
        ];
        Ok(Self {
            stream: TermStream::new(tab_id, options.palette.clone()),
            send: Box::new(send),
            options,
            focus,
            grid: Grid::new()?,
            key_encoder: KeyEncoder::new()?,
            mouse_encoder: MouseEncoder::new()?,
            metrics: None,
            bounds: Bounds::default(),
            visible: false,
            focused: false,
            told: StreamState::Detached,
            told_focus: false,
            resized: None,
            selecting: None,
            reported: Vec::new(),
            reported_at: Point::default(),
            click: None,
            hover: None,
            modifiers: Modifiers::default(),
            scroll_rest: 0.0,
            thumb_held: None,
            preedit: None,
            touched: false,
            held: None,
            blink_on: true,
            blink_at: None,
            copied: None,
            search: None,
            link: None,
            placements: Vec::new(),
            placements_generation: 0,
            images: HashMap::new(),
            started: cx.background_executor().now(),
            wake: None,
            hidden: None,
            wakes: 0,
            _subscriptions: subscriptions,
        })
    }

    // ---- the stream ----

    pub fn tab_id(&self) -> u64 {
        self.stream.tab_id()
    }

    pub fn state(&self) -> StreamState {
        self.stream.state()
    }

    /// The channel the core gave the stream (0: none yet), to route frames by.
    pub fn channel(&self) -> u32 {
        self.stream.channel()
    }

    pub fn stream(&self) -> &TermStream {
        &self.stream
    }

    /// This window's copy of the terminal, once its snapshot came.
    pub fn terminal(&self) -> Option<&Terminal> {
        self.stream.terminal()
    }

    /// The tab came on screen, or left it. Off screen for [`HIDDEN_DETACH`] it detaches.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if visible {
            self.hidden = None;
            if self.stream.state() == StreamState::Detached {
                self.stream.attach();
                self.flush(cx);
            }
        } else if self.visible {
            self.wake = None;
            self.blink_at = None;
            self.let_go(cx);
            self.hidden = Some(cx.spawn(async move |view, cx| {
                cx.background_executor().timer(HIDDEN_DETACH).await;
                let _ = view.update(cx, |v, cx| {
                    v.stream.detach();
                    v.flush(cx);
                });
            }));
        }
        self.visible = visible;
        cx.notify();
    }

    /// The connection to the core went: input goes nowhere until [`TerminalView::connected`].
    pub fn disconnected(&mut self, cx: &mut Context<Self>) {
        self.stream.disconnected();
        self.flush(cx);
        cx.notify();
    }

    /// There is a connection again.
    pub fn connected(&mut self, cx: &mut Context<Self>) {
        if self.visible {
            self.stream.attach();
            self.flush(cx);
            cx.notify();
        }
    }

    /// A JSON message (channel 0). True: it was this terminal's.
    pub fn on_json(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let mine = self.stream.on_json(text);
        if mine {
            self.touched = true; // scrolled down, maybe
            self.flush(cx);
            cx.notify();
        }
        mine
    }

    /// A frame on a terminal channel. True: it was this terminal's. It is parsed at the next draw.
    pub fn on_frame(&mut self, frame: &Frame<'_>, cx: &mut Context<Self>) -> bool {
        let now = cx.background_executor().now();
        if !self.stream.on_frame(frame, now) {
            return false;
        }
        if self.visible {
            cx.notify();
        }
        // Undrawn, nothing else keeps the core's credit coming until it detaches. And a snapshot is another
        // terminal: what is typed from now on is for its modes.
        if !self.visible || frame.kind == Kind::Snapshot as u8 {
            self.pump(now);
        }
        self.flush(cx);
        true
    }

    /// Parses what waits. True: there is more.
    fn pump(&mut self, now: Instant) -> bool {
        let done = self.stream.pump(PUMP_BUDGET, now);
        if done.replaced {
            // what these say is about the terminal that went
            self.selecting = None;
            self.forget_buttons();
            self.link = None;
            self.held = None;
            self.touched = true;
            self.grid.clear();
            if let Some(s) = &mut self.search {
                s.invalidate();
            }
        }
        done.more
    }

    fn flush(&mut self, cx: &mut Context<Self>) {
        // a new stream does not know who has the keyboard
        if self.stream.channel() == 0 {
            self.told_focus = false;
        } else if self.told_focus != self.focused {
            self.told_focus = self.focused;
            self.stream.focus(self.focused);
        }
        for out in self.stream.take_outgoing() {
            (self.send)(out);
        }
        if self.told != self.stream.state() {
            self.told = self.stream.state();
            cx.emit(TerminalEvent::StateChanged(self.told));
        }
    }

    // ---- settings ----

    pub fn options(&self) -> &TerminalOptions {
        &self.options
    }

    pub fn set_font(&mut self, font: TermFont, cx: &mut Context<Self>) {
        self.options.font = font;
        cx.notify();
    }

    pub fn set_palette(&mut self, palette: TermPalette, cx: &mut Context<Self>) {
        self.stream.set_palette(palette.clone());
        self.options.palette = palette;
        self.touched = true;
        cx.notify();
    }

    pub fn set_cwd(&mut self, cwd: Option<PathBuf>) {
        self.options.cwd = cwd;
        self.link = None;
    }

    // ---- input ----

    /// [`Self::input`] that adds to what the user is writing.
    fn write(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if !bytes.is_empty() && self.stream.takes_input() {
            cx.emit(TerminalEvent::Typed);
        }
        self.input(bytes, cx);
    }

    /// Bytes for the program, as typed: the view goes to the bottom.
    pub fn input(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if bytes.is_empty() {
            return;
        }
        self.stream.input(bytes);
        self.scroll_to_bottom(cx);
        self.blink_at = None;
        if !std::mem::replace(&mut self.blink_on, true) {
            cx.notify(); // a cursor that is typed at shows
        }
        self.flush(cx);
    }

    /// Text as a paste. `submit`: with bracketed paste on, its last newlines are an Enter after it, so
    /// that a shell runs it (term_paste_bytes).
    pub fn paste_text(&mut self, text: &str, submit: bool, cx: &mut Context<Self>) {
        let Some(t) = self.stream.terminal() else { return };
        let bracketed = t.dec_mode(2004) == Some(true);
        let body = if submit && bracketed { text.trim_end_matches(['\r', '\n']) } else { text };
        let mut out = if body.is_empty() { Vec::new() } else { encode_paste(body, bracketed) };
        if body.len() < text.len() {
            out.push(b'\r');
        }
        self.write(&out, cx);
    }

    /// Pastes the clipboard's text. False: it has none.
    pub fn paste(&mut self, cx: &mut Context<Self>) -> bool {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).filter(|t| !t.is_empty());
        if let Some(text) = &text {
            self.paste_text(text, false, cx);
        }
        text.is_some()
    }

    /// The selected text ("" without a selection).
    pub fn selection_text(&self) -> String {
        self.stream.terminal().map(Terminal::selection_text).unwrap_or_default()
    }

    /// Copies the selection. False: there is none.
    pub fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.selection_text();
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = (!cx.reduce_motion()).then(|| cx.background_executor().now());
        cx.notify();
        true
    }

    fn focus_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        let focused = self.focus.is_focused(window) && window.is_window_active();
        if focused == self.focused {
            return;
        }
        if !focused {
            self.let_go(cx); // before the core hears of the focus, which it tells the program
        }
        self.focused = focused;
        (self.blink_on, self.blink_at) = (true, None);
        if !focused {
            self.preedit = None;
            self.modifiers = Modifiers::default();
        }
        self.flush(cx);
        cx.notify();
    }

    fn key_down(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let (k, m) = (&e.keystroke, &e.keystroke.modifiers);
        let clipboard = if cfg!(target_os = "macos") { *m == Modifiers::command() } else { *m == Modifiers::control_shift() };
        let handled = match k.key.as_str() {
            "c" if clipboard => self.copy(cx),
            "v" if clipboard => self.paste(cx),
            "up" if *m == Modifiers::command_shift() => self.scroll(cx, |t| t.scroll_by_prompts(-1)),
            "down" if *m == Modifiers::command_shift() => self.scroll(cx, |t| t.scroll_by_prompts(1)),
            _ => {
                let Some(t) = self.stream.terminal() else { return };
                let mut out = Vec::new();
                let action = if e.is_held { KeyAction::Repeat } else { KeyAction::Press };
                if let Some(text) = k.key_char.as_ref().filter(|_| e.prefer_character_input) {
                    out.extend_from_slice(text.as_bytes());
                } else if let Some(fixed) = keys::mac_editing(k, t.kitty_keyboard_flags() != 0) {
                    out.extend_from_slice(fixed);
                } else if let Some(key) = TermKey::of(k) {
                    key.encode(&mut self.key_encoder, t, action, &mut out);
                } else {
                    return; // the window's
                }
                // (Enter sends what is there, Escape adds nothing)
                if matches!(k.key.as_str(), "enter" | "escape") {
                    self.input(&out, cx)
                } else {
                    self.write(&out, cx)
                }
                true
            }
        };
        if handled {
            cx.stop_propagation(); // or the system types it too
        }
    }

    fn key_up(&mut self, e: &KeyUpEvent, cx: &mut Context<Self>) {
        let Some(t) = self.stream.terminal() else { return };
        if keys::mac_editing(&e.keystroke, t.kitty_keyboard_flags() != 0).is_some() {
            return; // its press was text, not a key
        }
        let mut out = Vec::new();
        if let Some(key) = TermKey::of(&e.keystroke) {
            key.encode(&mut self.key_encoder, t, KeyAction::Release, &mut out);
        }
        self.stream.input(&out);
        self.flush(cx);
    }

    /// Its own listener calls this while it has the keyboard; else whoever shows it does.
    pub fn modifiers_changed(&mut self, now: Modifiers, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.modifiers, now);
        if before == now {
            return;
        }
        if self.focused
            && let Some(t) = self.stream.terminal()
        {
            let mut out = Vec::new();
            for (action, key) in keys::modifier_keys(&before, &now) {
                key.encode(&mut self.key_encoder, t, action, &mut out);
            }
            self.stream.input(&out);
            self.flush(cx);
        }
        if keys::command(&before) != keys::command(&now) && self.hover.is_some() {
            cx.notify(); // links show while it is held
        }
    }

    // ---- scrolling ----

    fn scroll(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Terminal)) -> bool {
        let Some(t) = self.stream.terminal_mut() else { return false };
        let before = t.scrollbar().offset;
        f(t);
        if t.scrollbar().offset != before {
            self.touched = true;
            cx.notify();
        }
        true
    }

    pub fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.scroll(cx, Terminal::scroll_to_bottom);
    }

    pub fn scroll_to_top(&mut self, cx: &mut Context<Self>) {
        self.scroll(cx, Terminal::scroll_to_top);
    }

    /// By rows, down for a positive number.
    pub fn scroll_by(&mut self, rows: isize, cx: &mut Context<Self>) {
        self.scroll(cx, |t| t.scroll_by(rows));
    }

    /// By shell prompts (OSC 133), down for a positive number.
    pub fn scroll_by_prompts(&mut self, prompts: isize, cx: &mut Context<Self>) {
        self.scroll(cx, |t| t.scroll_by_prompts(prompts));
    }

    /// Whole rows of a scroll, up for a positive number; what is left of one waits for the next event.
    fn scroll_rows(&mut self, e: &ScrollEvent) -> isize {
        let Some((_, m)) = &self.metrics else { return 0 };
        let rows = match e.delta {
            ScrollDelta::Pixels(d) => d.y / m.cell_h,
            ScrollDelta::Lines(d) => d.y,
            ScrollDelta::Pages(d) => d.y * self.stream.terminal().map_or(0.0, |t| f32::from(t.rows())),
        };
        // a new gesture, or one that turned round, starts from nothing
        if e.touch_phase == TouchPhase::Started || self.scroll_rest * rows < 0.0 {
            self.scroll_rest = 0.0;
        }
        self.scroll_rest += rows;
        let whole = self.scroll_rest.trunc();
        self.scroll_rest = if e.touch_phase == TouchPhase::Cancelled { 0.0 } else { self.scroll_rest - whole };
        whole as isize
    }

    /// The wheel: to a program that tracks the mouse as its buttons, as arrow keys on the alternate
    /// screen, else through the scrollback.
    fn wheel(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let rows = self.scroll_rows(e);
        let Some(t) = self.stream.terminal().filter(|_| rows != 0) else { return };
        if t.mouse_tracking() {
            let button = if rows > 0 { ghostty_sys::MouseButton::WheelUp } else { ghostty_sys::MouseButton::WheelDown };
            for _ in 0..rows.unsigned_abs() {
                self.report(MouseAction::Press, Some(button), e.position, &e.modifiers);
            }
        } else if t.active_screen() == Screen::Alternate {
            let key = TermKey { key: if rows > 0 { GHOSTTY_KEY_ARROW_UP } else { GHOSTTY_KEY_ARROW_DOWN }, mods: Mods::NONE, text: String::new(), unshifted: None };
            let mut out = Vec::new();
            for _ in 0..rows.unsigned_abs() {
                key.encode(&mut self.key_encoder, t, KeyAction::Press, &mut out);
            }
            self.stream.input(&out);
        } else {
            self.scroll_by(-rows, cx);
        }
        self.flush(cx);
    }

    // ---- the mouse ----

    /// The viewport cell nearest to a point of the window.
    fn cell_at(&self, p: Point<Pixels>) -> Option<ghostty_sys::Point> {
        let (t, (_, m)) = (self.stream.terminal()?, self.metrics.as_ref()?);
        let at = p - self.origin();
        let nearest = |v: f32, n: u16| v.floor().clamp(0.0, f32::from(n.saturating_sub(1)));
        Some(ghostty_sys::Point::new(nearest(at.x / m.cell_w, t.cols()) as u16, nearest(at.y / m.cell_h, t.rows()) as u32))
    }

    /// The middle of a cell in the window, for a scene script: also of one that would be off the grid. None:
    /// it is not drawn yet.
    pub fn cell_center(&self, col: f32, row: f32) -> Option<Point<Pixels>> {
        let (_, m) = self.metrics.as_ref()?;
        Some(self.origin() + point(m.cell_w * (col + 0.5), m.cell_h * (row + 0.5)))
    }

    /// The columns that fit in a pane this wide.
    pub fn cols_in(&self, width: Pixels) -> Option<u16> {
        let (_, m) = self.metrics.as_ref()?;
        Some(fits(width - self.options.padding * 2.0, m.cell_w).clamp(0, i32::from(u16::MAX)) as u16)
    }

    /// The top left cell's corner.
    fn origin(&self) -> Point<Pixels> {
        self.bounds.origin + point(self.options.padding, self.options.padding)
    }

    fn report(&mut self, action: MouseAction, button: Option<ghostty_sys::MouseButton>, at: Point<Pixels>, modifiers: &Modifiers) {
        self.reported_at = at;
        let (Some(t), Some((_, m))) = (self.stream.terminal(), &self.metrics) else { return };
        let device = |v: Pixels| f32::from(v) * m.scale;
        let geometry = MouseGeometry {
            width: device(self.bounds.size.width) as u32,
            height: device(self.bounds.size.height) as u32,
            cell_width: device(m.cell_w).round() as u32,
            cell_height: device(m.cell_h).round() as u32,
            padding: device(self.options.padding).round() as u32,
        };
        let at = at - self.bounds.origin;
        let input = MouseInput { action, button, mods: keys::mods(modifiers), x: device(at.x), y: device(at.y), pressed: !self.reported.is_empty() };
        let mut out = Vec::new();
        let _ = self.mouse_encoder.encode(t, geometry, &input, &mut out);
        self.stream.input(&out);
    }

    /// What may be the link at a point of the window, the likeliest first.
    fn links_at(&self, p: Point<Pixels>) -> Vec<TermLink> {
        let (Some(t), Some(cell)) = (self.stream.terminal(), self.cell_at(p)) else { return Vec::new() };
        let cx = if self.options.local { LinkContext::local(t, self.options.cwd.clone()) } else { LinkContext::default() };
        links_at(t, cell.x, cell.y, &cx)
    }

    /// Which of the candidates is the link, if that is known without a look at the disk.
    fn known_link(&self, candidates: &[TermLink]) -> Option<Option<TermLink>> {
        match candidates.first() {
            None => Some(None),
            Some(l) if matches!(l.target, LinkTarget::Url(_)) => Some(Some(l.clone())),
            Some(_) => self.link.as_ref().filter(|h| h.looking.is_none() && h.candidates == candidates).map(|h| h.link.clone()),
        }
    }

    /// Looks which candidate is there, on a background thread, then calls `then` unless the task is
    /// dropped first.
    fn look(candidates: Vec<TermLink>, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Option<TermLink>, &mut Context<Self>) + 'static) -> Task<()> {
        let found = cx.background_executor().spawn(async move { first_there(candidates, std::env::home_dir().as_deref()) });
        cx.spawn(async move |view, cx| {
            let found = found.await;
            let _ = view.update(cx, |v, cx| then(v, found, cx));
        })
    }

    /// The link that is underlined: under the pointer while ⌘ is held. (A file's once it was found.)
    pub fn hovered_link(&self) -> Option<&TermLink> {
        self.link.as_ref()?.link.as_ref()
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.settle_click(None, cx); // one that still waits is the program's: this one is not held up by it
        self.cancel_drag();
        cx.notify();
        let (m, left, right) = (&e.modifiers, e.button == MouseButton::Left, e.button == MouseButton::Right);
        // over the scrollbar's strip
        if left && let Some(thumb) = self.thumb().filter(|_| e.position.x >= self.bounds.right() - SCROLLBAR_W) {
            let held = e.position.y - thumb.origin.y;
            self.thumb_held = Some(if (px(0.0)..thumb.size.height).contains(&held) { held } else { thumb.size.height / 2.0 });
            self.drag_thumb(e.position.y, cx);
            return;
        }
        // only these clicks are for links: any other is the program's, or selects
        let mac = cfg!(target_os = "macos");
        let open = left && keys::command(m) && !(mac && m.control);
        let menu = !keys::command(m) && (right || (left && mac && m.control));
        if open || menu {
            let (in_tab, position) = (m.shift, e.position);
            let event = move |link: TermLink| match link.target {
                link if open => TerminalEvent::OpenLink { link, in_tab },
                link => TerminalEvent::LinkMenu { link, position },
            };
            let candidates = self.links_at(e.position);
            match self.known_link(&candidates) {
                Some(Some(link)) => return cx.emit(event(link)),
                Some(None) => {}
                None => {
                    let look = Self::look(candidates, cx, move |v, found, cx| v.settle_click(found.map(event), cx));
                    self.click = Some(Click { down: e.clone(), then: Vec::new(), _look: look });
                    return;
                }
            }
        }
        self.press(e, cx);
    }

    /// The click that waits, if one does, was on this link, or on none: a click like any other. Then what
    /// came after it.
    fn settle_click(&mut self, link: Option<TerminalEvent>, cx: &mut Context<Self>) {
        let Some(click) = self.click.take() else { return };
        match link {
            Some(link) => cx.emit(link),
            None => self.press(&click.down, cx),
        }
        for input in click.then {
            input(self, cx);
        }
    }

    /// What the mouse does goes behind a click that waits.
    fn after_click(&mut self, cx: &mut Context<Self>, input: impl FnOnce(&mut Self, &mut Context<Self>) + 'static) {
        match &mut self.click {
            Some(click) => click.then.push(Box::new(input)),
            None => input(self, cx),
        }
    }

    /// A click that is not on a link or the scrollbar: the program's, or it selects.
    fn press(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let m = &e.modifiers;
        let Some(cell) = self.cell_at(e.position) else { return };
        let Some(t) = self.stream.terminal_mut() else { return };
        self.touched = true;
        if t.mouse_tracking() && !m.shift {
            t.clear_selection();
            if let Some(button) = program_button(e.button) {
                self.reported.retain(|b| *b != button);
                self.reported.push(button);
                self.report(MouseAction::Press, Some(button), e.position, m);
                self.flush(cx);
            }
        } else if e.button == MouseButton::Left
            && let Some(drag) = Drag::begin(t, cell, Unit::of_clicks(e.click_count), m.shift)
        {
            self.selecting = Some(Selecting { drag, at: e.position, scrolled: None });
        }
        cx.notify();
    }

    /// Tells the program that a button it was told is down is not any more.
    fn release(&mut self, button: ghostty_sys::MouseButton, at: Point<Pixels>, modifiers: &Modifiers, cx: &mut Context<Self>) {
        self.reported.retain(|b| *b != button);
        self.report(MouseAction::Release, Some(button), at, modifiers);
        self.mouse_encoder.reset();
        self.flush(cx);
    }

    /// The mouse is someone else's now: whatever it held here is released where it was last.
    fn let_go(&mut self, cx: &mut Context<Self>) {
        self.settle_click(None, cx);
        self.cancel_drag();
        let (at, modifiers) = (self.reported_at, self.modifiers);
        while let Some(button) = self.reported.last() {
            self.release(*button, at, &modifiers, cx);
        }
    }

    /// The program that was told of buttons is gone: another is told nothing.
    fn forget_buttons(&mut self) {
        self.reported.clear();
        self.mouse_encoder.reset();
        self.click = None;
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, inside: bool, cx: &mut Context<Self>) {
        let hover = inside.then_some(e.position);
        if self.hover != hover {
            let near = |p: Option<Point<Pixels>>| p.is_some_and(|p| p.x >= self.bounds.right() - SCROLLBAR_W);
            if near(self.hover) != near(hover) || keys::command(&e.modifiers) {
                cx.notify();
            }
            self.hover = hover;
        }
        self.modifiers = e.modifiers;
        let e = e.clone();
        self.after_click(cx, move |v, cx| v.moved(&e, inside, cx));
    }

    /// What a move of the mouse does to what it holds, and in the program.
    fn moved(&mut self, e: &MouseMoveEvent, inside: bool, cx: &mut Context<Self>) {
        // released where nobody told us (`dragging` is about the left button only)
        while e.pressed_button.is_none()
            && let Some(button) = self.reported.last()
        {
            self.release(*button, e.position, &e.modifiers, cx);
        }
        if self.thumb_held.is_some() {
            if e.dragging() {
                self.drag_thumb(e.position.y, cx)
            } else {
                self.thumb_held = None
            }
            return;
        }
        if self.selecting.is_some() {
            if e.dragging() {
                self.select_to(e.position, cx);
            } else {
                self.cancel_drag(); // released where nobody told us
            }
            return;
        }
        if !inside && self.reported.is_empty() {
            return;
        }
        if self.stream.terminal().is_some_and(Terminal::mouse_tracking) {
            // with the button that is down: programs that follow drags only ignore motion without one
            self.report(MouseAction::Motion, self.reported.last().copied(), e.position, &e.modifiers);
            self.flush(cx);
        }
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        // only the button that went up: others may still be down
        if let Some(button) = program_button(e.button).filter(|b| self.reported.contains(b)) {
            self.release(button, e.position, &e.modifiers, cx);
            return;
        }
        if e.button == MouseButton::Left && (self.selecting.is_some() || self.thumb_held.is_some()) {
            self.cancel_drag();
            cx.notify();
        }
    }

    fn select_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let cell = self.cell_at(at);
        let (Some(s), Some(cell), Some(t)) = (&mut self.selecting, cell, self.stream.terminal_mut()) else { return };
        // the frame after this one looks whether the drag is past an edge
        let was = std::mem::replace(&mut s.at, at);
        if s.drag.move_to(t, cell) || was.y != at.y {
            self.touched = true;
            cx.notify();
        }
    }

    /// No drag of ours any more. The selection stays.
    fn cancel_drag(&mut self) {
        self.thumb_held = None;
        if let (Some(s), Some(t)) = (self.selecting.take(), self.stream.terminal_mut()) {
            s.drag.end(t);
        }
    }

    /// A drag above or below the cells scrolls. When to look again.
    fn autoscroll(&mut self, now: Instant) -> Option<Instant> {
        let (at, scrolled) = self.selecting.as_ref().map(|s| (s.at, s.scrolled))?;
        let (top, (_, m)) = (self.origin().y, self.metrics.as_ref()?);
        let bottom = top + m.cell_h * f32::from(self.stream.terminal()?.rows());
        let step = if at.y < top { -1 } else { isize::from(at.y >= bottom) };
        if step == 0 {
            return None;
        }
        if let Some(due) = scrolled.map(|s| s + AUTOSCROLL).filter(|due| now < *due) {
            return Some(due);
        }
        let cell = self.cell_at(at)?;
        let (s, t) = (self.selecting.as_mut()?, self.stream.terminal_mut()?);
        let before = t.scrollbar().offset;
        t.scroll_by(step);
        if t.scrollbar().offset == before {
            return None; // at the end: the next move or output looks again
        }
        s.drag.move_to(t, cell);
        s.scrolled = Some(now);
        self.touched = true;
        Some(now + AUTOSCROLL)
    }

    // ---- the scrollbar ----

    /// The scrollbar's thumb, if there is something to scroll.
    fn thumb(&self) -> Option<Bounds<Pixels>> {
        let bar = self.stream.terminal()?.scrollbar();
        if bar.total <= bar.len || self.bounds.size.height <= px(0.0) {
            return None;
        }
        let track = self.bounds.size.height;
        let height = (track * (bar.len as f32 / bar.total as f32)).max(px(24.0)).min(track);
        let top = (track - height) * (bar.offset as f32 / (bar.total - bar.len) as f32);
        Some(Bounds { origin: point(self.bounds.right() - SCROLLBAR_W, self.bounds.top() + top), size: size(SCROLLBAR_W, height) })
    }

    fn drag_thumb(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let (Some(held), Some(thumb)) = (self.thumb_held, self.thumb()) else { return };
        let room = self.bounds.size.height - thumb.size.height;
        let part = if room > px(0.0) { ((y - held - self.bounds.top()) / room).clamp(0.0, 1.0) } else { 0.0 };
        self.scroll(cx, |t| {
            let bar = t.scrollbar();
            t.scroll_to_row(((bar.total - bar.len) as f32 * part).round() as usize);
        });
    }

    // ---- search ----

    /// The search and its matches, while one is open. (The find bar is the window's: this view only
    /// marks the matches, so opening one never resizes the terminal.)
    pub fn search(&self) -> Option<&Search> {
        self.search.as_ref()
    }

    /// Searches scrollback and screen, showing the current match. Opens the search if none is.
    pub fn set_search(&mut self, query: Query, cx: &mut Context<Self>) {
        let generation = self.stream.generation();
        self.stream.finish_history();
        let search = self.search.get_or_insert_default();
        if let Some(t) = self.stream.terminal_mut() {
            search.set_query(query, t, generation, cx.background_executor().now());
            search.reveal(t);
        }
        self.touched = true;
        cx.emit(TerminalEvent::SearchChanged);
        cx.notify();
    }

    /// Goes to the next (newer) or previous match.
    pub fn step_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        let generation = self.stream.generation();
        if let (Some(s), Some(t)) = (&mut self.search, self.stream.terminal_mut()) {
            s.step(t, generation, forward, cx.background_executor().now());
            self.touched = true;
            cx.emit(TerminalEvent::SearchChanged);
            cx.notify();
        }
    }

    pub fn close_search(&mut self, cx: &mut Context<Self>) {
        if self.search.take().is_some() {
            cx.emit(TerminalEvent::SearchChanged);
            cx.notify();
        }
    }

    // ---- drawing ----

    /// Counts of what drawing cost.
    pub fn stats(&self) -> GridStats {
        self.grid.stats()
    }

    /// How often the view's timer fired.
    pub fn wakes(&self) -> u64 {
        self.wakes
    }

    /// Whether a timer is set.
    pub fn waiting(&self) -> bool {
        self.wake.is_some()
    }

    /// Calls for a frame at `at`, and only then.
    fn wake_at(&mut self, at: Option<Instant>, now: Instant, cx: &mut Context<Self>) {
        let Some(at) = at else {
            self.wake = None;
            return;
        };
        if self.wake.as_ref().is_some_and(|(a, _)| *a == at) {
            return;
        }
        let timer = cx.background_executor().timer(at.saturating_duration_since(now));
        let task = cx.spawn(async move |view, cx| {
            timer.await;
            let _ = view.update(cx, |v, cx| {
                v.wake = None;
                v.wakes += 1;
                cx.notify();
            });
        });
        self.wake = Some((at, task));
    }

    fn follow_link(&mut self, cx: &mut Context<Self>) {
        let key = (|| {
            let at = self.hover.filter(|_| keys::command(&self.modifiers))?;
            Some(LinkKey { cell: self.cell_at(at)?, generation: self.stream.generation(), offset: self.stream.terminal()?.scrollbar().offset })
        })();
        let (Some(key), Some(at)) = (key, self.hover) else {
            self.link = None;
            return;
        };
        if self.link.as_ref().is_some_and(|h| h.key == key) {
            return;
        }
        let candidates = self.links_at(at);
        if let Some(h) = self.link.as_mut().filter(|h| h.candidates == candidates) {
            h.key = key; // output elsewhere, or the next cell of the same: not looked for again
            return;
        }
        let known = self.known_link(&candidates);
        let looking = known.is_none().then(|| {
            Self::look(candidates.clone(), cx, |v, found, cx| {
                if let Some(h) = &mut v.link {
                    (h.link, h.looking) = (found, None);
                    cx.notify();
                }
            })
        });
        self.link = Some(Hovered { key, candidates, link: known.flatten(), looking });
    }

    /// Lays the grid out in the pane and brings what is drawn up to date.
    fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.bounds = bounds;
        let scale = window.scale_factor();
        if self.metrics.as_ref().is_none_or(|(f, m)| *f != self.options.font || m.scale != scale) {
            self.metrics = Some((self.options.font.clone(), Metrics::of(&self.options.font, window)));
        }
        let Some((_, m)) = &self.metrics else { return };
        let mut due = self.stream.tick(now);
        let mut wake = |at: Option<Instant>| due = [due, at].into_iter().flatten().min();

        // the grid the pane fits
        if let Some((cols, rows)) = m.fits(bounds.size, self.options.padding) {
            let cell = (f32::from(m.cell_w) * scale, f32::from(m.cell_h) * scale);
            match self.resized.map(|at| at + RESIZE_THROTTLE).filter(|at| now < *at) {
                Some(at) if self.stream.would_resize(cols, rows, cell) => wake(Some(at)),
                Some(_) => {}
                None => {
                    if self.stream.would_resize(cols, rows, cell) {
                        self.stream.request_size(cols, rows, cell);
                        self.resized = Some(now);
                    }
                }
            }
        }

        if let Some(t) = self.stream.terminal_mut() {
            // a program in the middle of drawing its screen: the last whole one stays
            let holds = t.dec_mode(2026) == Some(true) && !self.touched && self.grid.colors().is_some();
            self.held = holds.then(|| self.held.unwrap_or(now));
            let held = self.held.map(|at| at + HOLD).filter(|until| now < *until);
            wake(held);

            if let Some(at) = self.blink_at.as_mut().filter(|at| now >= **at) {
                *at = now + BLINK;
                self.blink_on = !self.blink_on;
            }
            // the only place that takes anything over from the terminal, once a frame: whatever else is due
            // while the program draws, its screen is not looked at
            if held.is_none() {
                // before the update, which takes over the frame this shows
                let next = t.kitty_animation_tick(now.duration_since(self.started).as_millis() as u64);
                self.grid.update(t, m, self.blink_on, window);
                self.touched = false;
                let generation = self.grid.state.images_generation();
                if generation != self.placements_generation {
                    self.placements_generation = generation;
                    self.placements = self.grid.state.images();
                    load_images(&mut self.images, &self.placements, t, window);
                }
                // one out of sight moves on when it comes back
                if !self.placements.is_empty() {
                    wake(next.map(|ms| (self.started + Duration::from_millis(ms)).max(now + ANIMATION_MIN)));
                }
            }
            // only a cursor with the keyboard blinks, and text with it
            let cursor = self.grid.cursor();
            if self.focused && ((cursor.blinking && cursor.visible && cursor.at.is_some()) || self.grid.blinks()) {
                wake(Some(*self.blink_at.get_or_insert(now + BLINK)));
            } else {
                (self.blink_on, self.blink_at) = (true, None);
            }
            if cursor.shape == CursorShape::Block {
                self.grid.prepare_cursor(window);
            }
        }
        wake(self.search.as_ref().and_then(Search::due));
        let due = [due, self.autoscroll(now)].into_iter().flatten().min();
        self.wake_at(due.filter(|_| self.visible), now, cx);
        if self.copied.is_some_and(|at| now.saturating_duration_since(at) >= SHINE) {
            self.copied = None;
        }
        self.flush(cx);
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, m)) = &self.metrics else { return };
        let palette = &self.options.palette;
        let background = hsla(self.grid.colors().map_or(palette.bg, |c| c.background));
        let foreground = hsla(self.grid.colors().map_or(palette.fg, |c| c.foreground));
        window.paint_layer(bounds, |window| window.paint_quad(fill(bounds, background)));
        let Some(t) = self.stream.terminal() else { return };
        // whole device pixels, or neighbouring cells would show seams
        let snap = |v: Pixels| px((f32::from(v) * m.scale).round() / m.scale);
        let origin = self.origin();
        let origin = point(snap(origin.x), snap(origin.y));
        let bar = t.scrollbar();

        self.paint_images(ImageLayer::BelowBackground, origin, m, window);
        window.paint_layer(bounds, |window| self.grid.paint_fills(origin, m, window));
        self.paint_images(ImageLayer::BelowText, origin, m, window);
        let selected: Vec<_> = self.grid.selected().map(|(y, a, b)| m.cells(origin, y, a, b)).collect();
        if !selected.is_empty() {
            window.paint_layer(bounds, |window| {
                for cells in &selected {
                    window.paint_quad(fill(*cells, hsla(palette.selection)));
                }
            });
            if let Some(at) = self.copied {
                let k = cx.background_executor().now().saturating_duration_since(at).as_secs_f32() / SHINE.as_secs_f32();
                window.paint_layer(bounds, |window| paint_shine(&selected, k, foreground, m, window));
                let view = cx.entity_id();
                window.on_next_frame(move |_, cx| cx.notify(view));
            }
        }
        if let Some(s) = self.search.as_ref().filter(|s| !s.matches().is_empty()) {
            window.paint_layer(bounds, |window| {
                for (i, found) in s.visible(bar.offset..bar.offset + bar.len) {
                    let tint = if Some(i) == s.current() { palette.find_current } else { palette.find_match };
                    for (y, a, b) in match_rows(found, bar.offset, bar.len, t.cols()) {
                        window.paint_quad(fill(m.cells(origin, y, a, b), hsla(tint.color).opacity(tint.alpha)));
                    }
                }
            });
        }
        self.grid.paint_text(origin, bounds, m, window, cx);
        self.paint_images(ImageLayer::AboveText, origin, m, window);
        if let Some(link) = self.hovered_link() {
            window.paint_layer(bounds, |window| {
                for Segment { row, start, end } in &link.segments {
                    window.paint_quad(fill(m.underline(origin, *row as i32, *start, end + 1), foreground));
                }
            });
        }
        self.paint_cursor(origin, bounds, background, foreground, window, cx);
        if let Some(thumb) = self.thumb().filter(|_| !bar.at_bottom() || self.thumb_held.is_some() || self.hover.is_some_and(|p| p.x >= bounds.right() - SCROLLBAR_W)) {
            let inner = Bounds { origin: thumb.origin + point(px(1.0), px(1.0)), size: size(thumb.size.width - px(3.0), thumb.size.height - px(2.0)) };
            window.paint_layer(bounds, |window| window.paint_quad(fill(inner, foreground.opacity(0.35)).corner_radii(px(2.5))));
        }
    }

    fn paint_cursor(&self, origin: Point<Pixels>, bounds: Bounds<Pixels>, background: Hsla, foreground: Hsla, window: &mut Window, cx: &mut App) {
        let (Some((_, m)), Some((y, x, span)), cursor) = (&self.metrics, self.grid.cursor_cells(), self.grid.cursor()) else { return };
        let cells = m.cells(origin, y, x, x + span);
        let color = self.grid.colors().and_then(|c| c.cursor).map_or(foreground, hsla);
        if let Some(p) = &self.preedit {
            // the composition, over the cells, with its caret
            let line = window.text_system().shape_line(
                SharedString::new(p.text.replace('\n', " ")),
                m.font_size(),
                &[TextRun { len: p.text.len(), font: m.font(), color: foreground, background_color: None, underline: None, strikethrough: None }],
                None,
            );
            let width = line.width();
            let left = cells.origin.x.min(bounds.right() - width).max(bounds.left());
            let at = point(left, cells.origin.y);
            window.paint_layer(bounds, |window| {
                window.paint_quad(fill(Bounds { origin: at, size: size(width, m.cell_h) }, background));
            });
            let _ = line.paint(at, m.cell_h, TextAlign::Left, None, window, cx);
            let caret = line.x_for_index(utf8_index(&p.text, p.selected.end));
            window.paint_layer(bounds, |window| {
                window.paint_quad(fill(Bounds { origin: at + point(px(0.0), m.cell_h - m.line), size: size(width, m.line) }, foreground));
                window.paint_quad(fill(Bounds { origin: at + point(caret, px(0.0)), size: size(m.line, m.cell_h) }, color));
            });
            return;
        }
        if !cursor.visible || (cursor.blinking && self.focused && !self.blink_on) {
            return;
        }
        let shape = if self.focused { cursor.shape } else { CursorShape::Hollow };
        let rect = |x: Pixels, y: Pixels, w: Pixels, h: Pixels| fill(Bounds { origin: cells.origin + point(x, y), size: size(w, h) }, color);
        let (w, h, line, zero) = (cells.size.width, cells.size.height, m.line, px(0.0));
        window.paint_layer(bounds, |window| match shape {
            CursorShape::Block => window.paint_quad(fill(cells, color)),
            CursorShape::Hollow => {
                for q in [rect(zero, zero, w, line), rect(zero, h - line, w, line), rect(zero, line, line, h - line * 2.0), rect(w - line, line, line, h - line * 2.0)] {
                    window.paint_quad(q);
                }
            }
            CursorShape::Bar => window.paint_quad(rect(zero, zero, px((f32::from(m.cell_w) * m.scale / 8.0).round().max(2.0) / m.scale), h)),
            CursorShape::Underline => window.paint_quad(rect(zero, h - line * 2.0, w, line * 2.0)),
        });
        if shape == CursorShape::Block {
            window.paint_layer(bounds, |window| self.grid.paint_cursor_text(cells.origin, m, window, cx));
        }
    }

    fn paint_images(&self, layer: ImageLayer, origin: Point<Pixels>, m: &Metrics, window: &mut Window) {
        for p in self.placements.iter().filter(|p| p.layer == layer) {
            let Some(Some(image)) = self.images.get(&(p.image_id, p.generation)) else { continue };
            let points = |v: f32| px(v / m.scale);
            let shown = Bounds {
                origin: origin + point(m.cell_w * p.col as f32 + points(p.offset.0 as f32), m.cell_h * p.row as f32 + points(p.offset.1 as f32)),
                size: size(points(p.size.0 as f32), points(p.size.1 as f32)),
            };
            let [x, y, w, h] = p.source.map(|v| v as f32);
            if w <= 0.0 || h <= 0.0 {
                continue;
            }
            // the whole image, where its part `source` covers `shown`
            let full = image.size(0);
            let (sx, sy) = (shown.size.width / w, shown.size.height / h);
            let whole = Bounds { origin: point(shown.origin.x - sx * x, shown.origin.y - sy * y), size: size(sx * full.width.0 as f32, sy * full.height.0 as f32) };
            let _ = window.paint_image(shown, whole, Default::default(), image.clone(), 0, false);
        }
    }
}

/// The shine of a copy, `k` of the way through: a soft slanted band that crosses the selection.
fn paint_shine(selected: &[Bounds<Pixels>], k: f32, color: Hsla, m: &Metrics, window: &mut Window) {
    let Some(all) = selected.iter().copied().reduce(|a, b| a.union(&b)) else { return };
    let span = (all.size.width + all.size.height * 0.5).max(px(1.0));
    for row in selected {
        let mut x = px(0.0);
        while x < row.size.width {
            let cell = Bounds { origin: row.origin + point(x, px(0.0)), size: size(m.cell_w, m.cell_h) };
            let middle = cell.center() - all.origin;
            let alpha = shine((middle.x + middle.y * 0.5) / span, k);
            if alpha > 0.0 {
                window.paint_quad(fill(cell, color.opacity(alpha)));
            }
            x += m.cell_w;
        }
    }
}

/// The shine's strength at `u` (0 to 1 across the selection), 0 everywhere at both ends of its time.
fn shine(u: f32, k: f32) -> f32 {
    if !(0.0..1.0).contains(&k) {
        return 0.0;
    }
    let eased = k * k * (3.0 - 2.0 * k);
    let d = 1.0 - (u - (-SHINE_W + (1.0 + 2.0 * SHINE_W) * eased)).abs() / SHINE_W;
    if d <= 0.0 { 0.0 } else { SHINE_ALPHA * d * d * (3.0 - 2.0 * d) }
}

/// A match's cells on each viewport row it is on: row, first and end column.
fn match_rows(m: &Match, offset: u64, len: u64, cols: u16) -> impl Iterator<Item = (i32, u16, u16)> {
    let (first, last) = (u64::from(m.start_row).max(offset), u64::from(m.end_row).min(offset + len.max(1) - 1));
    (first..=last).filter_map(move |row| {
        let start = if row == u64::from(m.start_row) { m.start_col } else { 0 };
        let end = if row == u64::from(m.end_row) { m.end_col } else { cols };
        (end > start).then_some(((row - offset) as i32, start, end))
    })
}

/// Decodes the images that came and drops the ones that went.
fn load_images(images: &mut HashMap<(u32, u64), Option<Arc<RenderImage>>>, placements: &[ImagePlacement], t: &Terminal, window: &mut Window) {
    for (_, gone) in images.extract_if(|(id, generation), _| !placements.iter().any(|p| (p.image_id, p.generation) == (*id, *generation))) {
        if let Some(image) = gone {
            let _ = window.drop_image(image);
        }
    }
    for p in placements {
        images.entry((p.image_id, p.generation)).or_insert_with(|| t.kitty_image(p.image_id).and_then(|i| render_image(&i)));
    }
}

fn render_image(i: &KittyImage) -> Option<Arc<RenderImage>> {
    // GPUI wants BGRA
    let pixels = i.pixels.chunks_exact(i.format.bytes());
    let bgra: Vec<u8> = match i.format {
        PixelFormat::Rgb => pixels.flat_map(|p| [p[2], p[1], p[0], 255]).collect(),
        PixelFormat::Rgba => pixels.flat_map(|p| [p[2], p[1], p[0], p[3]]).collect(),
        PixelFormat::Gray => pixels.flat_map(|p| [p[0], p[0], p[0], 255]).collect(),
        PixelFormat::GrayAlpha => pixels.flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
    };
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_raw(i.width, i.height, bgra)?)])))
}

/// A button as programs know it.
fn program_button(b: MouseButton) -> Option<ghostty_sys::MouseButton> {
    match b {
        MouseButton::Left => Some(ghostty_sys::MouseButton::Left),
        MouseButton::Right => Some(ghostty_sys::MouseButton::Right),
        MouseButton::Middle => Some(ghostty_sys::MouseButton::Middle),
        MouseButton::Navigate(_) => None,
    }
}

/// The cells of the terminal's cursor now: viewport row, first column, columns.
fn cursor_cells(t: &Terminal) -> Option<(i32, u16, u16)> {
    let p = t.convert(PointSpace::Active, t.cursor(), PointSpace::Viewport)?;
    let (x, span) = match t.cell(PointSpace::Viewport, p)?.wide() {
        Wide::SpacerTail => (p.x.saturating_sub(1), 2),
        Wide::Wide => (p.x, 2),
        _ => (p.x, 1),
    };
    Some((p.y as i32, x, span))
}

/// The byte where UTF-16 unit `at` of `s` is.
fn utf8_index(s: &str, at: usize) -> usize {
    let mut units = 0;
    s.char_indices()
        .find(|(_, c)| {
            units += c.len_utf16();
            units > at
        })
        .map_or(s.len(), |(i, _)| i)
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.focus_changed(window, cx); // it may have had the keyboard before it was drawn
        let now = cx.background_executor().now();
        if self.pump(now) {
            let view = cx.entity_id();
            window.on_next_frame(move |_, cx| cx.notify(view));
        }
        let generation = self.stream.generation();
        if let (Some(s), Some(t)) = (&mut self.search, self.stream.terminal()) {
            let before = (s.matches().len(), s.current());
            s.refresh(t, generation, Refresh::Output, now);
            if before != (s.matches().len(), s.current()) {
                cx.emit(TerminalEvent::SearchChanged);
            }
        }
        self.follow_link(cx);

        let palette = &self.options.palette;
        let (raised, text) = (hsla(palette.selection), hsla(palette.fg));
        let away = self.stream.terminal().is_some_and(|t| !t.scrollbar().at_bottom());
        let tip = self.hovered_link().map(|l| match &l.target {
            LinkTarget::Url(url) => link_label(url, LINK_TIP_MAX),
            LinkTarget::File(f) => link_label(&f.line.map_or_else(|| f.path.display().to_string(), |n| format!("{}:{n}", f.path.display())), LINK_TIP_MAX),
        });
        div()
            .id(("terminal", self.stream.tab_id()))
            .key_context("Terminal")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .on_key_down(cx.listener(|v, e, window, cx| {
                if v.focus.is_focused(window) {
                    v.key_down(e, cx);
                }
            }))
            .on_key_up(cx.listener(|v, e, window, cx| {
                if v.focus.is_focused(window) {
                    v.key_up(e, cx);
                }
            }))
            .on_modifiers_changed(cx.listener(|v, e: &ModifiersChangedEvent, _, cx| v.modifiers_changed(e.modifiers, cx)))
            .child(TerminalElement { view: cx.entity() })
            .when(away, |d| {
                d.child(
                    div()
                        .id("to-bottom")
                        .role(gpui_kit::Role::Button)
                        .aria_label("Jump to bottom")
                        .tab_index(0)
                        .focus_visible(move |style| style.border_1().border_color(text))
                        .cursor_pointer()
                        .occlude()
                        .absolute()
                        .bottom(px(12.0))
                        .right(px(20.0))
                        .size(px(28.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(raised)
                        .text_color(text)
                        .child("↓")
                        .on_click(cx.listener(|v, _, window, cx| {
                            cx.stop_propagation();
                            v.scroll_to_bottom(cx);
                            window.focus(&v.focus, cx);
                        })),
                )
            })
            .when_some(tip, |d, tip| {
                d.child(
                    div()
                        .absolute()
                        .left(px(8.0))
                        .bottom(px(8.0))
                        .max_w(relative(0.9))
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(raised)
                        .text_color(text)
                        .text_size(px(12.0))
                        .truncate()
                        .child(deckhand_kit::read(tip)),
                )
            })
    }
}

/// The cells of a [`TerminalView`], as large as its pane.
struct TerminalElement {
    view: Entity<TerminalView>,
}

impl gpui_kit::Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = gpui_kit::Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Hitbox {
        self.view.update(cx, |v, cx| v.layout(bounds, window, cx));
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), hitbox: &mut Hitbox, window: &mut Window, cx: &mut App) {
        let (focus, style) = {
            let v = self.view.read(cx);
            let reports = v.stream.terminal().is_some_and(Terminal::mouse_tracking);
            (
                v.focus.clone(),
                if v.hovered_link().is_some() {
                    CursorStyle::PointingHand
                } else if reports || v.thumb_held.is_some() {
                    CursorStyle::Arrow
                } else {
                    CursorStyle::IBeam
                },
            )
        };
        window.set_cursor_style(style, hitbox);
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.view.clone()), cx);
        window.with_content_mask(mask(bounds), |window| self.view.update(cx, |v, cx| v.paint(bounds, window, cx)));

        let (view, over) = (self.view.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase.bubble() && over.is_hovered(window) {
                view.update(cx, |v, cx| v.mouse_down(e, window, cx));
            }
        });
        // moves and releases also outside the pane: a drag goes on there
        let (view, over) = (self.view.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
            if phase.bubble() {
                let inside = over.is_hovered(window);
                view.update(cx, |v, cx| v.mouse_move(e, inside, cx));
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
            if phase.bubble() {
                let e = e.clone();
                view.update(cx, |v, cx| v.after_click(cx, move |v, cx| v.mouse_up(&e, cx)));
            }
        });
        let (view, over) = (self.view.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
            if phase.bubble() && over.should_handle_scroll(window) {
                let e = e.clone();
                view.update(cx, |v, cx| v.after_click(cx, move |v, cx| v.wheel(&e, cx)));
                cx.stop_propagation();
            }
        });
    }
}

/// Input methods: a composition is drawn at the cursor, and what it commits is typed.
impl EntityInputHandler for TerminalView {
    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let text = &self.preedit.as_ref()?.text;
        let (start, end) = (utf8_index(text, range.start), utf8_index(text, range.end));
        let part = text.get(start..end)?;
        let from = text[..start].encode_utf16().count();
        *adjusted = Some(from..from + part.encode_utf16().count());
        Some(part.to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.preedit.as_ref().map_or(0..0, |p| p.selected.clone()), reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.preedit.as_ref().map(|p| 0..p.text.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.preedit = None;
        cx.notify();
    }

    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = item.text() {
            self.paste_text(&text, false, cx);
        }
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.preedit = None;
        self.write(text.as_bytes(), cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, selected: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        let end = text.encode_utf16().count();
        self.preedit = (!text.is_empty()).then(|| Preedit { text: text.into(), selected: selected.unwrap_or(end..end) });
        if self.preedit.is_some() {
            self.scroll_to_bottom(cx); // it is typed at the cursor
        }
        cx.notify();
    }

    fn bounds_for_range(&mut self, _: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        // where the cursor is now, not where the last frame had it: the view may just have scrolled to it.
        // (While the program draws its screen, the cursor is anywhere.)
        let drawn = self.held.and_then(|_| self.grid.cursor_cells());
        let ((_, m), (y, x, span)) = (self.metrics.as_ref()?, drawn.or_else(|| cursor_cells(self.stream.terminal()?))?);
        Some(m.cells(self.origin(), y, x, x + span))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}
