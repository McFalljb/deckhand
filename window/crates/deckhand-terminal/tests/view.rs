//! A terminal view in a real (headless) window: GPUI's layout, text and Metal renderer.
#![cfg(target_os = "macos")]

#[path = "../../tests/time_budget.rs"]
mod time_budget;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::frame::{Grid, SnapshotFormat};
use deckhand_protocol::id::TabId;
use deckhand_session::InTerminal;
use deckhand_terminal::grid::Metrics;
use deckhand_terminal::links::LinkTarget;
use deckhand_terminal::search::Query;
use deckhand_terminal::snapshot;
use deckhand_terminal::view::HIDDEN_DETACH;
use deckhand_terminal::{Outgoing, StreamState, TermFont, TermPalette, TerminalEvent, TerminalOptions, TerminalView};
use ghostty_sys::{Rgb, Terminal};
use gpui_kit::prelude::*;
use gpui_kit::{
    Entity, EntityInputHandler, Focusable, HeadlessAppContext, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point,
    ScrollDelta, ScrollEvent, Window, WindowHandle, point, px, size,
};
use gpui_platform_apple::AppleTextSystem;

/// One GPU, and a time budget that wants it alone.
static ONE: Mutex<()> = Mutex::new(());
const PAD: f32 = 10.0;

struct Desk {
    cx: HeadlessAppContext,
    window: WindowHandle<TerminalView>,
    view: Entity<TerminalView>,
    sent: Rc<RefCell<Vec<Outgoing>>>,
    events: Rc<RefCell<Vec<TerminalEvent>>>,
    metrics: Metrics,
    _one: MutexGuard<'static, ()>,
}

impl Desk {
    /// A window with a `cols` by `rows` terminal that shows `bytes`, focused.
    fn new(cols: u16, rows: u16, bytes: &[u8]) -> Self {
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut cx = HeadlessAppContext::with_platform(Arc::new(AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
        cx.update(gpui_kit::init);
        let font = TermFont { family: "Menlo".into(), fallbacks: vec![], ..TermFont::default() };
        let sent = Rc::new(RefCell::new(Vec::new()));
        let events = Rc::new(RefCell::new(Vec::new()));
        // cells of Menlo 14: measured in a throwaway window
        let probe = cx.open_window(size(px(10.0), px(10.0)), |_, cx| cx.new(|_| gpui_kit::Empty)).unwrap();
        let metrics = cx.update_window(probe.into(), |_, window, _| Metrics::of(&font, window)).unwrap();
        let pane = size(metrics.cell_w * f32::from(cols) + px(2.0 * PAD), metrics.cell_h * f32::from(rows) + px(2.0 * PAD));
        let (out, options) = (sent.clone(), TerminalOptions { font, padding: px(PAD), ..TerminalOptions::default() });
        let window = cx.open_window(pane, |window, cx| cx.new(|cx| TerminalView::new(TabId::here(7), options, move |o| out.borrow_mut().push(o), window, cx).unwrap())).unwrap();
        let view = cx.update(|cx| window.entity(cx).unwrap());
        let seen = events.clone();
        cx.update(|cx| cx.subscribe(&view, move |_, e: &TerminalEvent, _| seen.borrow_mut().push(e.clone())).detach());
        let mut desk = Self { cx, window, view, sent, events, metrics, _one: one };
        desk.with(|v, window, cx| {
            window.activate_window();
            let focus = v.focus_handle(cx);
            window.focus(&focus, cx);
            v.set_visible(true, cx);
        });
        desk.is_on();
        desk.snapshot(cols, rows, bytes);
        desk.draw();
        desk.sent.borrow_mut().clear();
        desk
    }

    /// Runs `f` on the view, then what follows from it.
    fn with<R>(&mut self, f: impl FnOnce(&mut TerminalView, &mut Window, &mut gpui_kit::Context<TerminalView>) -> R) -> R {
        let view = self.view.clone();
        let r = self.cx.update_window(self.window.into(), |_, window, cx| view.update(cx, |v, cx| f(v, window, cx))).unwrap();
        self.cx.run_until_parked();
        r
    }

    /// Draws the window if anything asked for it.
    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update_window(self.window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
        self.cx.run_until_parked();
    }

    fn hears(&mut self, what: InTerminal) {
        self.with(|v, _, cx| v.hears(what, cx));
    }

    /// What was asked for is there, and its picture isn't yet.
    fn is_on(&mut self) {
        assert!(self.sent.borrow().contains(&Outgoing::Attach));
        self.hears(InTerminal::On { is_new: true, takes: true, grid: grid(20, 4) });
    }

    /// The picture of a terminal that shows `bytes`.
    fn snapshot(&mut self, cols: u16, rows: u16, bytes: &[u8]) {
        self.hears(snapshot_of(cols, rows, bytes));
    }

    fn output(&mut self, bytes: &str) {
        self.hears(InTerminal::Bytes(bytes.into()));
        self.draw();
    }

    /// What the program was sent since the last look.
    fn typed(&mut self) -> String {
        let sent = std::mem::take(&mut *self.sent.borrow_mut());
        String::from_utf8(sent.into_iter().flat_map(|o| if let Outgoing::Types { bytes, .. } = o { bytes } else { vec![] }).collect()).unwrap()
    }

    fn event(&mut self, e: PlatformInput) {
        self.cx.update_window(self.window.into(), |_, window, cx| window.dispatch_event(e, cx)).unwrap();
        self.draw();
    }

    /// `keys` in GPUI's notation, `>` before what the key types.
    fn key(&mut self, keys: &'static str) {
        let (name, char) = keys.split_once('>').map_or((keys, None), |(n, c)| (n, Some(c.to_string())));
        let keystroke = Keystroke { key_char: char, ..Keystroke::parse(name).unwrap() };
        self.event(PlatformInput::KeyDown(KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false }));
        self.event(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
    }

    /// The middle of a cell, in the window.
    fn at(&self, col: f32, row: f32) -> Point<Pixels> {
        point(px(PAD) + self.metrics.cell_w * (col + 0.5), px(PAD) + self.metrics.cell_h * (row + 0.5))
    }

    fn down(&mut self, button: MouseButton, at: (f32, f32), modifiers: Modifiers, click_count: usize) {
        let position = self.at(at.0, at.1);
        self.event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }));
        self.event(PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count, first_mouse: false }));
    }

    fn drag(&mut self, at: (f32, f32), modifiers: Modifiers) {
        let position = self.at(at.0, at.1);
        self.event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: Some(MouseButton::Left), modifiers }));
    }

    fn up(&mut self, button: MouseButton, at: (f32, f32), modifiers: Modifiers) {
        let position = self.at(at.0, at.1);
        self.event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count: 1 }));
    }

    fn wheel(&mut self, lines: f32) {
        let position = self.at(2.0, 1.0);
        self.event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }));
        self.event(PlatformInput::Scroll(ScrollEvent { position, delta: ScrollDelta::Lines(point(0.0, lines)), ..Default::default() }));
    }

    fn selected(&mut self) -> String {
        self.with(|v, _, _| v.selection_text())
    }

    fn picture(&mut self) -> Picture {
        self.draw();
        let image = self.cx.capture_screenshot(self.window.into()).unwrap();
        let m = &self.metrics;
        let device = |v: Pixels| f32::from(v) * m.scale;
        Picture { image, pad: PAD * m.scale, cell: (device(m.cell_w), device(m.cell_h)) }
    }
}

fn grid(cols: u16, rows: u16) -> Grid {
    Grid { cols, rows, width: cols * 16, height: rows * 32 }
}

fn snapshot_of(cols: u16, rows: u16, bytes: &[u8]) -> InTerminal {
    let mut t = Terminal::new(cols, rows).unwrap();
    snapshot::limits(&mut t);
    t.set_dec_mode(2027, true);
    t.resize(cols, rows, 16, 32).unwrap();
    t.write(bytes);
    InTerminal::Picture { grid: grid(cols, rows), format: SnapshotFormat::Ghostty, bytes: t.snapshot().unwrap() }
}

struct Picture {
    image: image::RgbaImage,
    pad: f32,
    cell: (f32, f32),
}

impl Picture {
    /// The pixel at a place in cells (0.5: a cell's middle).
    fn at(&self, col: f32, row: f32) -> [u8; 3] {
        let p = self.image.get_pixel((self.pad + col * self.cell.0) as u32, (self.pad + row * self.cell.1) as u32).0;
        [p[0], p[1], p[2]]
    }

    /// Pixels of a cell that are about this colour.
    fn count(&self, col: u32, row: u32, c: Rgb) -> usize {
        let (x0, y0) = (self.pad + col as f32 * self.cell.0, self.pad + row as f32 * self.cell.1);
        let mut n = 0;
        for y in y0 as u32..(y0 + self.cell.1) as u32 {
            for x in x0 as u32..(x0 + self.cell.0) as u32 {
                n += usize::from(near(self.image.get_pixel(x, y).0, c, 24));
            }
        }
        n
    }

    fn save(&self, name: &str) {
        if let Some(dir) = std::env::var_os("TERMINAL_PICTURES") {
            self.image.save(std::path::Path::new(&dir).join(name)).unwrap();
        }
    }
}

fn near(p: impl AsRef<[u8]>, c: Rgb, by: u8) -> bool {
    p.as_ref().iter().zip([c.r, c.g, c.b]).all(|(a, b)| a.abs_diff(b) <= by)
}

#[track_caller]
fn assert_color(got: [u8; 3], want: Rgb) {
    assert!(near(got, want, 3), "{got:?}, not {want:?}");
}

// ---- drawing ----

#[test]
fn draws_cells_in_their_colors() {
    let mut d = Desk::new(
        40,
        12,
        "\x1b[48;2;200;30;40m  \x1b[44m  \x1b[48;5;46m  \x1b[0m plain \x1b[1;38;2;0;255;0mMMMM\x1b[0m \x1b[7m  \x1b[0m\r\n\
         ██\x1b[31m▀▀▄▄\x1b[0m┌──┐╭─╮ ░▒▓ ═╗\r\n\
         日本語 👍 e\u{301} \u{2502}│└──┘╰─╯\r\n\
         \x1b[4;58;2;255;0;0m    \x1b[0m \x1b[4:3mcurly\x1b[0m \x1b[4:2mdouble\x1b[0m \x1b[4:4mdots\x1b[0m \x1b[4:5mdash\x1b[0m \x1b[9mstrike\x1b[0m\r\n\
         \x1b[2mfaint\x1b[0m \x1b[3mitalic\x1b[0m \x1b[1mbold\x1b[0m \x1b[8mhidden\x1b[0m ->\r\n"
            .as_bytes(),
    );
    let palette = TermPalette::default();
    let p = d.picture();
    p.save("cells.png");
    assert_color(p.at(-0.5, -0.2), palette.bg);
    assert_color(p.at(1.0, 0.5), Rgb::new(200, 30, 40));
    assert_color(p.at(3.0, 0.5), palette.ansi[4]);
    assert_color(p.at(5.0, 0.5), Rgb::new(0, 255, 0));
    assert_color(p.at(19.0, 0.5), palette.fg); // inverse
    assert!(p.count(13, 0, Rgb::new(0, 255, 0)) > 10, "green text");
    assert!(p.count(8, 0, palette.fg) > 4, "plain text");
    // blocks and lines meet across cells
    for x in 0..20 {
        assert_color(p.at(x as f32 / 10.0 + 0.01, 1.5), palette.fg);
    }
    assert_color(p.at(3.0, 1.2), palette.ansi[1]);
    assert_color(p.at(3.0, 1.8), palette.bg);
    assert_color(p.at(5.0, 1.8), palette.ansi[1]);
    // wide characters take their two cells, and the text after them is on its own
    for (col, row) in [(0, 2), (1, 2), (2, 2), (3, 2)] {
        assert!(p.count(col, row, palette.fg) > 4, "日本 at {col}");
    }
    assert!(p.count(12, 2, palette.fg) > 10, "│ after them, at its column");
    assert!(p.count(0, 3, Rgb::new(255, 0, 0)) > 4, "a red underline under blanks");
    assert_eq!(p.count(19, 4, palette.fg), 0, "hidden");
    assert!(p.count(0, 4, palette.fg) == 0 && p.count(13, 4, palette.fg) > 4, "faint and bold");
}

#[test]
fn draws_the_cursor_selection_and_matches() {
    let mut d = Desk::new(20, 5, b"abc def abc\x1b[1;1H\x1b[2 q");
    let palette = TermPalette::default();
    let p = d.picture();
    p.save("cursor.png");
    assert_color(p.at(0.05, 0.05), palette.cursor);
    assert!(p.count(0, 0, palette.bg) > 4, "the text under a block cursor is cut out");
    d.output("\x1b[6 q");
    let p = d.picture();
    assert_color(p.at(0.05, 0.5), palette.cursor);
    assert_color(p.at(0.95, 0.05), palette.bg);
    d.output("\x1b[4 q");
    assert_color(d.picture().at(0.5, 0.98), palette.cursor);
    // without the keyboard: hollow
    d.with(|_, window, cx| window.blur(cx));
    d.output("\x1b[2 q\x1b[2;5H");
    let p = d.picture();
    assert_color(p.at(4.02, 1.5), palette.cursor);
    assert_color(p.at(4.5, 1.5), palette.bg);
    d.output("\x1b[?25l");
    assert_color(d.picture().at(4.02, 1.5), palette.bg);

    d.down(MouseButton::Left, (4.0, 0.0), Modifiers::none(), 2);
    let p = d.picture();
    assert_color(p.at(4.05, 0.03), palette.selection);
    assert_color(p.at(7.05, 0.03), palette.bg);
    d.up(MouseButton::Left, (4.0, 0.0), Modifiers::none());
    d.with(|v, _, cx| v.set_search(Query { text: "abc".into(), ..Default::default() }, cx));
    let p = d.picture();
    p.save("search.png");
    let blend = |t: deckhand_terminal::palette::Tint| {
        let mix = |a: u8, b: u8| (f32::from(a) * t.alpha + f32::from(b) * (1.0 - t.alpha)).round() as u8;
        Rgb::new(mix(t.color.r, palette.bg.r), mix(t.color.g, palette.bg.g), mix(t.color.b, palette.bg.b))
    };
    assert!(near(p.at(0.05, 0.03), blend(palette.find_match), 6), "{:?}", p.at(0.05, 0.03));
    assert!(near(p.at(8.05, 0.03), blend(palette.find_current), 6), "{:?}", p.at(8.05, 0.03));
}

/// Images over and under the text (Kitty graphics).
#[test]
fn draws_images() {
    // 2 by 1 pixels, red and blue, over 4 by 2 cells
    let mut d = Desk::new(20, 6, b"\x1b[2;3H\x1b_Ga=T,f=24,s=2,v=1,i=1,c=4,r=2,q=2;/wAAAAD/\x1b\\");
    let p = d.picture();
    p.save("images.png");
    assert!(near(p.at(2.3, 1.5), Rgb::new(255, 0, 0), 8), "{:?}", p.at(2.3, 1.5));
    assert!(near(p.at(5.7, 2.5), Rgb::new(0, 0, 255), 8), "{:?}", p.at(5.7, 2.5));
    assert_color(p.at(6.5, 1.5), TermPalette::default().bg);
    d.output("\x1b_Ga=d,d=A,q=2\x1b\\");
    assert_color(d.picture().at(2.3, 1.5), TermPalette::default().bg);
}

/// An animation plays from the draw that first shows it, and never faster than the display.
#[test]
fn animations_play() {
    let mut d = Desk::new(20, 6, b"\x1b[2 q"); // a steady cursor: no other timer
    let gap = |ms: u32| {
        // red, then blue, `ms` each, for ever
        format!("\x1b_Ga=T,f=24,s=1,v=1,i=1,c=4,r=2,q=2;/wAA\x1b\\\x1b_Ga=f,f=24,s=1,v=1,i=1,z={ms},q=2;AAD/\x1b\\\x1b_Ga=a,i=1,r=1,z={ms},s=3,v=1,q=2\x1b\\")
    };
    let wakes = |d: &mut Desk| d.with(|v, _, _| v.wakes());
    d.output(&gap(50));
    assert!(d.with(|v, _, _| v.waiting()), "nothing else has to draw it first");
    let (red, blue) = (Rgb::new(255, 0, 0), Rgb::new(0, 0, 255));
    for color in [red, blue, red, blue] {
        let p = d.picture();
        assert!(near(p.at(1.0, 0.5), color, 8), "{:?}, not {color:?}", p.at(1.0, 0.5));
        d.cx.advance_clock(Duration::from_millis(50));
    }
    assert_eq!(wakes(&mut d), 4);
    // a millisecond a frame: drawn when its timer says so, 8 ms apart
    d.output("\x1b_Ga=d,d=A,q=2\x1b\\\x1b[H");
    assert!(!d.with(|v, _, _| v.waiting()));
    d.output(&gap(1));
    let mut last = wakes(&mut d);
    let before = last;
    for _ in 0..160 {
        d.cx.advance_clock(Duration::from_millis(1));
        d.cx.run_until_parked();
        let now = wakes(&mut d);
        if now != last {
            d.draw();
            last = now;
        }
    }
    assert!((15..=20).contains(&(last - before)), "{} frames in 160 ms", last - before);
}

/// Another font size shapes the text under a block cursor again, like all text.
#[test]
fn the_cursors_text_follows_the_font() {
    let mut d = Desk::new(20, 6, b"ab\x1b[H\x1b[2 q");
    d.draw();
    let font = TermFont { family: "Menlo".into(), fallbacks: vec![], size: px(26.0), ..TermFont::default() };
    d.with(|v, _, cx| v.set_font(font, cx));
    let changed = d.picture();
    changed.save("cursor-font.png");
    // over the other letter and back: certainly shaped now
    d.output("\x1b[1;2H");
    assert!(d.picture().image != changed.image);
    d.output("\x1b[H");
    assert!(d.picture().image == changed.image);
}

#[test]
fn colors_follow_the_look() {
    let mut d = Desk::new(20, 4, b"\x1b[31mxx\x1b[41m  ");
    let light = TermPalette::of(&deckhand_kit::ThemeRegistry::builtin().get("warm").unwrap().light);
    let to = light.clone();
    d.with(|v, _, cx| v.set_palette(to, cx));
    let p = d.picture();
    assert_color(p.at(10.0, 2.0), light.bg);
    assert_color(p.at(3.0, 0.5), light.ansi[1]);
    assert!(p.count(0, 0, light.ansi[1]) > 4, "text prepared in the old colours is not kept");
}

/// Scrolling shapes the rows that come into view, and nothing else.
#[test]
fn only_new_rows_are_prepared() {
    let lines: String = (0..200).map(|i| format!("\x1b[3{}mline {i}\x1b[0m\r\n", i % 8)).collect();
    let mut d = Desk::new(60, 20, lines.as_bytes());
    let prepared = |d: &mut Desk| d.with(|v, _, _| v.stats().prepared);
    let before = prepared(&mut d);
    d.output("one more\r\n");
    let now = prepared(&mut d);
    assert!((1..=2).contains(&(now - before)), "a new line prepared {} rows", now - before);
    d.with(|v, _, cx| v.scroll_by(-3, cx));
    d.draw();
    let scrolled = prepared(&mut d);
    assert_eq!(scrolled - now, 2, "the row that just left was still prepared");
    d.with(|v, _, cx| v.scroll_by(3, cx));
    d.draw();
    assert_eq!(prepared(&mut d), scrolled, "rows just seen are still prepared");
    d.with(|_, _, cx| cx.notify());
    d.draw();
    assert_eq!(prepared(&mut d), scrolled);
}

// ---- idle ----

#[test]
fn an_idle_terminal_has_no_timer() {
    let mut d = Desk::new(20, 4, b"text\x1b[2 q"); // a steady cursor
    let state = |d: &mut Desk| d.with(|v, _, _| (v.waiting(), v.wakes()));
    d.cx.advance_clock(Duration::from_secs(5));
    d.draw();
    assert_eq!(state(&mut d), (false, 0));
    // a blinking one, with the keyboard
    d.output("\x1b[1 q");
    let palette = TermPalette::default();
    assert_color(d.picture().at(4.05, 0.05), palette.cursor);
    for shown in [false, true, false] {
        d.cx.advance_clock(Duration::from_millis(600));
        assert_color(d.picture().at(4.05, 0.05), if shown { palette.cursor } else { palette.bg });
    }
    let (waiting, wakes) = state(&mut d);
    assert!(waiting && wakes == 3, "{waiting} {wakes}");
    // typing shows it at once
    d.key("a>a");
    assert_color(d.picture().at(4.05, 0.05), palette.cursor);
    // without the keyboard it is steady, and nothing runs
    d.with(|_, window, cx| window.blur(cx));
    d.draw();
    let (waiting, wakes) = state(&mut d);
    assert!(!waiting);
    d.cx.advance_clock(Duration::from_secs(5));
    assert_eq!(state(&mut d), (false, wakes));
    // nor off screen
    d.with(|v, window, cx| {
        let focus = v.focus_handle(cx);
        window.focus(&focus, cx);
    });
    d.draw();
    assert!(state(&mut d).0);
    d.with(|v, _, cx| v.set_visible(false, cx));
    d.draw();
    assert!(!state(&mut d).0);
    d.cx.advance_clock(HIDDEN_DETACH);
    d.cx.run_until_parked();
    assert_eq!(d.with(|v, _, _| v.state()), StreamState::Detached, "and then it gives up its copy");
    d.with(|v, _, cx| v.set_visible(true, cx));
    assert_eq!(d.with(|v, _, _| v.state()), StreamState::Attaching);
}

/// A program that says it is in the middle of a frame is waited for, but not for ever.
#[test]
fn half_drawn_frames_are_not_shown() {
    let mut d = Desk::new(20, 4, b"\x1b[41m    ");
    let (red, green, blue) = (TermPalette::default().ansi[1], TermPalette::default().ansi[2], TermPalette::default().ansi[4]);
    d.output("\x1b[?2026h\x1b[1;1H\x1b[42m    ");
    assert_color(d.picture().at(1.0, 0.5), red);
    d.output("\x1b[?2026l");
    assert_color(d.picture().at(1.0, 0.5), green);
    d.output("\x1b[?2026h\x1b[1;1H\x1b[44m    ");
    assert_color(d.picture().at(1.0, 0.5), green);
    d.cx.advance_clock(Duration::from_millis(300));
    assert_color(d.picture().at(1.0, 0.5), blue);
}

/// Neither a blink that is due nor the keyboard leaving shows a frame the program is still drawing.
#[test]
fn a_blink_does_not_show_half_a_frame() {
    // a blinking cursor, and blinking text next to it
    let mut d = Desk::new(20, 4, b"\x1b[1 q\x1b[41m    \x1b[0m \x1b[5mblink\x1b[0m");
    let (red, green, fg) = (TermPalette::default().ansi[1], TermPalette::default().ansi[2], TermPalette::default().fg);
    let blinks = |p: &Picture| (5..10).map(|x| p.count(x, 0, fg)).sum::<usize>() > 10;
    let half = "\x1b[?2026h\x1b[1;1H\x1b[42m    ";
    d.cx.advance_clock(Duration::from_millis(500));
    d.output(half);
    d.cx.advance_clock(Duration::from_millis(100));
    let p = d.picture();
    assert_eq!(d.with(|v, _, _| v.wakes()), 1, "the blink's, inside the hold");
    assert_color(p.at(1.0, 0.5), red);
    d.output("\x1b[?2026l");
    let p = d.picture();
    assert_color(p.at(1.0, 0.5), green);
    assert!(!blinks(&p), "the blink's other half came with the frame");
    // the keyboard goes while text is blinked away
    d.output("\x1b[41m\x1b[1;1H    ");
    d.output(half);
    d.with(|_, window, cx| window.blur(cx));
    assert_color(d.picture().at(1.0, 0.5), red);
    d.output("\x1b[?2026l");
    let p = d.picture();
    assert_color(p.at(1.0, 0.5), green);
    assert!(blinks(&p), "and is back");
}

/// A cursor that blinks alone reads and prepares no row.
#[test]
fn a_blinking_cursor_costs_no_rows() {
    let mut d = Desk::new(20, 4, b"text\x1b[1 q");
    let stats = |d: &mut Desk| d.with(|v, _, _| (v.stats(), v.wakes()));
    d.draw();
    let (before, _) = stats(&mut d);
    for _ in 0..4 {
        d.cx.advance_clock(Duration::from_millis(600));
        d.draw();
    }
    assert_eq!(stats(&mut d), (before, 4));
}

// ---- input ----

#[test]
fn jumping_to_the_bottom_returns_the_keyboard_without_typing() {
    let mut d = Desk::new(20, 4, "line\r\n".repeat(30).as_bytes());
    for key in ["enter", "space"] {
        d.with(|v, _, cx| v.scroll_to_top(cx));
        d.draw();
        d.with(|v, window, cx| {
            assert!(!v.terminal().unwrap().scrollbar().at_bottom());
            window.focus_next(cx);
            assert!(!v.focus_handle(cx).is_focused(window));
        });
        d.key(key);
        assert!(d.with(|v, window, cx| v.terminal().unwrap().scrollbar().at_bottom() && v.focus_handle(cx).is_focused(window)));
        assert_eq!(d.typed(), "");
    }
}

#[test]
fn typing_reaches_the_program() {
    let lines = "line\r\n".repeat(30);
    let mut d = Desk::new(20, 4, lines.as_bytes());
    d.with(|v, _, cx| v.scroll_to_top(cx));
    for keys in ["l>l", "s>s", "enter>\n", "ctrl-c", "alt-b>∫", "cmd-left", "up"] {
        d.key(keys);
    }
    assert_eq!(d.typed(), "ls\r\x03\x1bb\x01\x1b[A");
    assert!(d.with(|v, _, _| v.terminal().unwrap().scrollbar().at_bottom()), "typing shows the prompt");
    // releases and modifiers only for a program that asked
    d.output("\x1b[>11u");
    d.key("a>a");
    d.event(PlatformInput::ModifiersChanged(gpui_kit::ModifiersChangedEvent { modifiers: Modifiers::shift(), ..Default::default() }));
    assert_eq!(d.typed(), "\x1b[97u\x1b[97;1:3u\x1b[57441;2u");
}

#[test]
fn clipboard() {
    let mut d = Desk::new(20, 4, b"hello world");
    d.down(MouseButton::Left, (7.0, 0.0), Modifiers::none(), 2);
    d.up(MouseButton::Left, (7.0, 0.0), Modifiers::none());
    d.key("cmd-c");
    assert_eq!(d.cx.update(|cx| cx.read_from_clipboard()).and_then(|c| c.text()).as_deref(), Some("world"));
    d.key("cmd-v");
    assert_eq!(d.typed(), "world");
    let text = "two\nlines\x1b[201~\n";
    d.with(|v, _, cx| v.paste_text(text, false, cx));
    assert_eq!(d.typed(), "two\rlines [201~\r");
    d.output("\x1b[?2004h");
    d.with(|v, _, cx| v.paste_text(text, true, cx));
    assert_eq!(d.typed(), "\x1b[200~two\nlines [201~\x1b[201~\r");
}

/// What the user types is told apart from what the terminal says by itself: only the first says that the user is there.
#[test]
fn writing_is_said() {
    let mut d = Desk::new(20, 4, b"\x1b[?1000h\x1b[?1006hhello world");
    let said = |d: &mut Desk| d.sent.borrow_mut().drain(..).filter_map(|o| if let Outgoing::Types { by_itself, .. } = o { Some(by_itself) } else { None }).collect::<Vec<_>>();
    d.cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("from elsewhere".into())));
    for keys in ["a>a", "space> ", "ctrl-w", "backspace", "left", "cmd-backspace", "cmd-v", "enter", "escape"] {
        d.key(keys);
        assert_eq!(said(&mut d), [false], "{keys}");
    }
    d.with(|v, window, cx| v.replace_text_in_range(None, "日本", window, cx));
    assert_eq!(said(&mut d), [false], "what an input method commits");
    d.down(MouseButton::Left, (1.0, 0.0), Modifiers::none(), 1);
    d.up(MouseButton::Left, (1.0, 0.0), Modifiers::none());
    d.wheel(1.0);
    assert_eq!(said(&mut d), [true; 3], "the program hears the mouse");
    d.output("\x1b[?1000l\x1b[?1049h");
    d.wheel(1.0);
    assert_eq!(said(&mut d), [true], "a wheel that turns into arrow keys");
    d.with(|v, window, cx| v.replace_and_mark_text_in_range(None, "に", None, window, cx));
    d.with(|v, _, cx| v.set_visible(false, cx));
    d.cx.advance_clock(HIDDEN_DETACH);
    d.cx.run_until_parked();
    d.with(|v, _, cx| v.paste_text("lost", false, cx));
    assert!(said(&mut d).is_empty(), "nothing got there");
}

/// Typed text that never got to the program is told, and a link that is lost loses nothing of what is shown.
#[test]
fn a_lost_link_leaves_the_picture_and_says_what_was_lost() {
    let mut d = Desk::new(20, 4, b"$ ");
    d.output("before");
    d.events.borrow_mut().clear();
    d.with(|v, _, cx| v.link_lost(cx));
    d.key("a>a");
    assert_eq!(d.typed(), "");
    d.hears(InTerminal::NotTyped { bytes: 3, is_refused: false });
    d.hears(InTerminal::On { is_new: false, takes: true, grid: grid(20, 4) });
    d.output(" after");
    d.key("a>a");
    assert_eq!(d.typed(), "a");
    assert!(d.with(|v, _, _| v.terminal().unwrap().plain_text().unwrap().starts_with(b"$ before after")));
    use TerminalEvent::{NotTyped, StateChanged};
    assert_eq!(*d.events.borrow(), [StateChanged(StreamState::Attaching), NotTyped { bytes: 3, is_refused: false }, StateChanged(StreamState::Live)]);

    // its program ends, and another one starts: looked for at once, or, off screen, when it is seen
    for seen in [true, false] {
        d.hears(InTerminal::Gone(Refusal::new(ErrorCode::Gone, "It is over.")));
        if !seen {
            d.with(|v, _, cx| v.set_visible(false, cx));
        }
        d.sent.borrow_mut().clear();
        d.with(|v, _, cx| v.attach_again(cx));
        assert_eq!(d.sent.borrow().contains(&Outgoing::Attach), seen);
        d.with(|v, _, cx| v.set_visible(true, cx));
        d.is_on();
        d.snapshot(20, 4, b"new");
        assert_eq!(d.with(|v, _, _| v.state()), StreamState::Live);
    }
}

/// An input method's composition is drawn, not sent; what it commits is.
#[test]
fn compositions() {
    let mut d = Desk::new(20, 4, b"$ ");
    d.with(|v, window, cx| {
        v.replace_and_mark_text_in_range(None, "にほん", Some(1..1), window, cx);
        assert_eq!(v.marked_text_range(window, cx), Some(0..3));
        assert_eq!(v.selected_text_range(false, window, cx).unwrap().range, 1..1);
        let mut adjusted = None;
        assert_eq!(v.text_for_range(1..9, &mut adjusted, window, cx).as_deref(), Some("ほん"));
        assert_eq!(adjusted, Some(1..3));
    });
    let p = d.picture();
    p.save("composition.png");
    assert!(p.count(3, 0, TermPalette::default().fg) > 4, "drawn at the cursor");
    assert_eq!(d.typed(), "");
    let (cursor, want) = (d.with(|v, window, cx| v.bounds_for_range(0..0, Default::default(), window, cx)).unwrap(), d.at(1.5, -0.5));
    assert!((cursor.origin.x - want.x).abs() < px(1.0) && (cursor.origin.y - want.y).abs() < px(1.0), "{cursor:?} {want:?}");
    d.with(|v, window, cx| {
        v.replace_text_in_range(None, "日本", window, cx);
        assert_eq!(v.marked_text_range(window, cx), None);
    });
    assert_eq!(d.typed(), "日本");
}

/// A composition that begins in the scrollback shows where it is typed, and the input method is told
/// where that is at once, not a frame later.
#[test]
fn a_composition_scrolls_down() {
    let lines = "line\r\n".repeat(30);
    let mut d = Desk::new(20, 4, (lines + "$ ").as_bytes());
    let bounds = |d: &mut Desk| d.with(|v, window, cx| v.bounds_for_range(0..0, Default::default(), window, cx));
    let there = bounds(&mut d).unwrap();
    let want = d.at(1.5, 2.5);
    assert!((there.origin.x - want.x).abs() < px(1.0) && (there.origin.y - want.y).abs() < px(1.0), "{there:?} {want:?}");
    for up in [-1, -20] {
        d.with(|v, _, cx| v.scroll_by(up, cx));
        d.draw();
        let begun = d.with(|v, window, cx| {
            v.replace_and_mark_text_in_range(None, "に", None, window, cx);
            v.bounds_for_range(0..0, Default::default(), window, cx)
        });
        assert_eq!(begun, Some(there), "{up}");
        assert!(d.picture().count(2, 3, TermPalette::default().fg) > 4, "drawn there");
        assert_eq!(bounds(&mut d), Some(there));
        d.with(|v, window, cx| v.replace_and_mark_text_in_range(None, "", None, window, cx));
    }
    // giving one up scrolls nothing
    d.with(|v, window, cx| {
        v.scroll_to_top(cx);
        v.replace_and_mark_text_in_range(None, "", None, window, cx);
        assert_eq!(v.terminal().unwrap().scrollbar().offset, 0);
    });
}

/// A paste between a new channel and its snapshot would be encoded for the frozen copy's modes.
#[test]
fn a_paste_waits_for_the_new_copy() {
    let mut d = Desk::new(20, 4, b"$ ");
    d.with(|v, _, cx| v.set_visible(false, cx));
    d.cx.advance_clock(HIDDEN_DETACH);
    d.cx.run_until_parked();
    d.with(|v, _, cx| v.set_visible(true, cx));
    d.is_on();
    d.draw();
    assert_eq!(d.with(|v, _, _| (v.state(), v.terminal().is_some())), (StreamState::Attaching, true));
    let text = "rm -rf x\nls";
    d.with(|v, _, cx| v.paste_text(text, false, cx));
    d.key("a>a");
    assert_eq!(d.typed(), "", "not encoded for the terminal before");
    let picture = snapshot_of(20, 4, b"\x1b[?2004h$ ");
    d.with(|v, _, cx| {
        v.hears(picture, cx);
        v.paste_text(text, false, cx); // before anything is drawn
    });
    assert_eq!(d.typed(), "\x1b[200~rm -rf x\nls\x1b[201~");
}

/// A pane that goes gives its stream back.
#[test]
fn a_dropped_view_detaches() {
    let mut d = Desk::new(20, 4, b"");
    let sent = d.sent.clone();
    let other = d.cx.update_window(d.window.into(), |_, window, cx| {
        cx.new(|cx| {
            let mut v = TerminalView::new(TabId::here(8), TerminalOptions::default(), move |o| sent.borrow_mut().push(o), window, cx).unwrap();
            v.set_visible(true, cx);
            v
        })
    });
    let other = other.unwrap();
    assert_eq!(d.sent.borrow_mut().drain(..).collect::<Vec<_>>(), [Outgoing::Attach]);
    drop(other);
    d.with(|_, _, _| {}); // the app lets go of it after an update
    assert_eq!(*d.sent.borrow(), [Outgoing::Detach]);
}

#[test]
fn the_mouse_selects() {
    let mut d = Desk::new(30, 4, b"hello-world foo.bar\r\nsecond line");
    let (none, shift) = (Modifiers::none(), Modifiers::shift());
    d.down(MouseButton::Left, (2.0, 0.0), none, 1);
    assert_eq!(d.selected(), "");
    d.drag((8.0, 0.0), none);
    assert_eq!(d.selected(), "llo-wor");
    d.drag((3.0, 1.0), none);
    d.up(MouseButton::Left, (3.0, 1.0), none);
    assert_eq!(d.selected(), "llo-world foo.bar\nseco");
    d.down(MouseButton::Left, (4.0, 1.0), shift, 1);
    d.up(MouseButton::Left, (4.0, 1.0), shift);
    assert_eq!(d.selected(), "llo-world foo.bar\nsecon");
    d.down(MouseButton::Left, (14.0, 0.0), none, 3);
    d.up(MouseButton::Left, (14.0, 0.0), none);
    assert_eq!(d.selected(), "hello-world foo.bar");
    d.down(MouseButton::Left, (14.0, 0.0), none, 1);
    d.up(MouseButton::Left, (14.0, 0.0), none);
    assert_eq!((d.selected(), d.typed()), (String::new(), String::new()));
}

#[test]
fn a_drag_past_the_edge_scrolls() {
    let lines: String = (0..40).map(|i| format!("\r\nrow {i:02}")).collect();
    let mut d = Desk::new(20, 5, lines.as_bytes());
    let none = Modifiers::none();
    d.down(MouseButton::Left, (0.0, 2.0), none, 1);
    d.drag((0.0, -3.0), none);
    let top = d.selected();
    assert!(top.starts_with("row 34\n") && top.ends_with("row 36\nr") || top.starts_with("row 35\n"), "{top}");
    for _ in 0..10 {
        d.cx.advance_clock(Duration::from_millis(50));
        d.draw();
    }
    let further = d.selected();
    assert!(further.starts_with("row 24\n") || further.starts_with("row 25\n"), "{further}");
    d.up(MouseButton::Left, (0.0, -3.0), none);
    d.cx.advance_clock(Duration::from_secs(1));
    d.draw();
    assert_eq!(d.selected(), further, "released");
    assert!(!d.with(|v, _, _| v.waiting()));
}

#[test]
fn the_mouse_reports() {
    let mut d = Desk::new(20, 4, b"hello\x1b[?1002h\x1b[?1006h");
    let (none, shift) = (Modifiers::none(), Modifiers::shift());
    d.down(MouseButton::Left, (2.0, 0.0), none, 1);
    d.drag((5.0, 0.0), none);
    d.drag((5.2, 0.0), none); // in the same cell
    d.up(MouseButton::Left, (5.0, 0.0), none);
    assert_eq!(d.typed(), "\x1b[<0;3;1M\x1b[<32;6;1M\x1b[<0;6;1m");
    assert_eq!(d.selected(), "");
    d.down(MouseButton::Left, (0.0, 0.0), shift, 1);
    d.drag((3.0, 0.0), shift);
    d.up(MouseButton::Left, (3.0, 0.0), shift);
    assert_eq!((d.selected(), d.typed()), ("hell".into(), String::new()), "⇧ selects");
    d.wheel(2.0);
    assert_eq!(d.typed(), "\x1b[<64;3;2M\x1b[<64;3;2M");
}

/// Every button the program was told is down it is told is up, once, wherever and however that is.
#[test]
fn every_reported_button_is_released() {
    let mut d = Desk::new(20, 4, b"hello\x1b[?1002h\x1b[?1006h");
    let none = Modifiers::none();
    let go = |d: &mut Desk, at: (f32, f32), pressed_button| {
        let position = d.at(at.0, at.1);
        d.event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button, modifiers: Modifiers::none() }));
    };
    let press = |d: &mut Desk, button, at: (f32, f32)| {
        let position = d.at(at.0, at.1);
        d.event(PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers: Modifiers::none(), click_count: 1, first_mouse: false }));
    };
    // released outside the window, where nobody told us: known at the next move
    press(&mut d, MouseButton::Left, (2.0, 0.0));
    go(&mut d, (4.0, 0.0), Some(MouseButton::Left));
    assert_eq!(d.typed(), "\x1b[<0;3;1M\x1b[<32;5;1M");
    go(&mut d, (6.0, 1.0), None);
    assert_eq!(d.typed(), "\x1b[<0;7;2m");
    go(&mut d, (7.0, 1.0), None);
    d.up(MouseButton::Left, (7.0, 1.0), none);
    assert_eq!(d.typed(), "", "nothing is down any more");
    // any button drags, not only the left one
    press(&mut d, MouseButton::Right, (2.0, 0.0));
    go(&mut d, (4.0, 0.0), Some(MouseButton::Right));
    d.up(MouseButton::Right, (4.0, 9.0), none);
    assert_eq!(d.typed(), "\x1b[<2;3;1M\x1b[<34;5;1M\x1b[<2;5;4m", "below the pane too");
    // two at once, in the order they were pressed
    press(&mut d, MouseButton::Left, (2.0, 0.0));
    press(&mut d, MouseButton::Right, (2.0, 0.0));
    d.up(MouseButton::Middle, (2.0, 0.0), none); // never pressed here
    d.up(MouseButton::Left, (2.0, 0.0), none);
    go(&mut d, (4.0, 0.0), Some(MouseButton::Right));
    d.up(MouseButton::Right, (4.0, 0.0), none);
    assert_eq!(d.typed(), "\x1b[<0;3;1M\x1b[<2;3;1M\x1b[<0;3;1m\x1b[<34;5;1M\x1b[<2;5;1m");
    // another terminal was told nothing
    press(&mut d, MouseButton::Left, (2.0, 0.0));
    d.typed();
    d.snapshot(20, 4, b"\x1b[?1002h\x1b[?1006h");
    d.up(MouseButton::Left, (2.0, 0.0), none);
    go(&mut d, (4.0, 0.0), None);
    assert_eq!(d.typed(), "");
}

/// A button that is held when the keyboard goes, or the tab, is released there: nobody tells us when it is.
#[test]
fn a_drag_ends_with_the_focus() {
    let mut d = Desk::new(20, 4, b"hello\x1b[?1002h\x1b[?1006h");
    let none = Modifiers::none();
    let focus = |d: &mut Desk| {
        d.with(|v, window, cx| {
            let focus = v.focus_handle(cx);
            window.focus(&focus, cx);
        });
        d.draw();
    };
    let leave: [fn(&mut Desk); 2] = [|d| d.with(|_, window, cx| window.blur(cx)), |d| d.with(|v, _, cx| v.set_visible(false, cx))];
    for leave in leave {
        d.down(MouseButton::Left, (2.0, 0.0), none, 1);
        d.drag((4.0, 0.0), none);
        assert_eq!(d.typed(), "\x1b[<0;3;1M\x1b[<32;5;1M");
        leave(&mut d);
        d.draw();
        {
            // before the core hears of the focus, which it tells the program
            let sent = d.sent.borrow();
            let released = sent.iter().position(|o| matches!(o, Outgoing::Types { .. })).unwrap();
            assert!(sent.iter().position(|o| *o == Outgoing::Focus(false)).is_none_or(|focus| released < focus));
        }
        assert_eq!(d.typed(), "\x1b[<0;5;1m", "where it was last");
        // back, with the button up or still down: no drag
        d.with(|v, _, cx| v.set_visible(true, cx));
        focus(&mut d);
        d.drag((6.0, 0.0), none);
        d.up(MouseButton::Left, (6.0, 0.0), none);
        let position = d.at(8.0, 0.0);
        d.event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }));
        assert_eq!(d.typed(), "");
    }
}

/// In pixels (DEC mode 1016) the mouse moves within a cell too.
#[test]
fn the_mouse_reports_pixels() {
    let mut d = Desk::new(20, 4, b"\x1b[?1003h\x1b[?1016h");
    for x in [5.0, 5.2, 5.4] {
        let position = d.at(x, 0.0);
        d.event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }));
    }
    let typed = d.typed();
    assert_eq!(typed.matches("\x1b[<35;").count(), 3, "{typed:?}");
}

#[test]
fn the_wheel_scrolls() {
    let lines: String = (0..40).map(|i| format!("\r\nrow {i:02}")).collect();
    let mut d = Desk::new(20, 5, lines.as_bytes());
    let offset = |d: &mut Desk| d.with(|v, _, _| v.terminal().unwrap().scrollbar().offset);
    let bottom = offset(&mut d);
    d.wheel(3.0);
    assert_eq!(offset(&mut d), bottom - 3);
    // a trackpad's fractions add up, and a turn starts over
    let step = |d: &mut Desk, rows: f32| {
        let (position, y) = (d.at(2.0, 1.0), d.metrics.cell_h * rows);
        d.event(PlatformInput::Scroll(ScrollEvent { position, delta: ScrollDelta::Pixels(point(px(0.0), y)), ..Default::default() }));
        offset(d)
    };
    assert_eq!([step(&mut d, 0.6), step(&mut d, 0.6), step(&mut d, -0.6), step(&mut d, -0.6)], [bottom - 3, bottom - 4, bottom - 4, bottom - 3]);
    // the scrollbar shows, and drags
    let x = d.at(19.0, 0.0).x + d.metrics.cell_w * 0.5 + px(PAD - 3.0);
    d.event(PlatformInput::MouseMove(MouseMoveEvent { position: point(x, px(1.0)), ..Default::default() }));
    d.event(PlatformInput::MouseDown(MouseDownEvent { position: point(x, px(1.0)), click_count: 1, ..Default::default() }));
    assert_eq!(offset(&mut d), 0);
    d.event(PlatformInput::MouseUp(MouseUpEvent { position: point(x, px(1.0)), ..Default::default() }));
    d.with(|v, _, cx| v.scroll_to_bottom(cx));
    assert_eq!((offset(&mut d), d.typed()), (bottom, String::new()));
    // on the alternate screen it is arrow keys
    d.output("\x1b[?1049h");
    d.wheel(-2.0);
    assert_eq!(d.typed(), "\x1b[B\x1b[B");
}

#[test]
fn links() {
    let mut d = Desk::new(40, 4, b"see https://example.com/x now\r\n\x1b]8;;https://example.org/\x1b\\text\x1b]8;;\x1b\\");
    let (none, cmd) = (Modifiers::none(), Modifiers::command());
    let url = |u: &str| LinkTarget::Url(u.into());
    d.down(MouseButton::Left, (6.0, 0.0), none, 1);
    d.up(MouseButton::Left, (6.0, 0.0), none);
    assert_eq!(d.events.borrow_mut().drain(..).filter(|e| !matches!(e, TerminalEvent::StateChanged(_))).count(), 0);
    d.down(MouseButton::Left, (6.0, 0.0), cmd, 1);
    let position = d.at(6.0, 0.0);
    assert_eq!(d.with(|v, _, _| v.hovered_link().map(|l| l.segments.len())), Some(1), "underlined while ⌘ is held");
    let p = d.picture();
    p.save("link.png");
    d.down(MouseButton::Left, (1.0, 1.0), Modifiers::command_shift(), 1);
    d.down(MouseButton::Right, (6.0, 0.0), none, 1);
    d.down(MouseButton::Left, (1.0, 0.0), cmd, 1); // not on a link
    d.up(MouseButton::Left, (1.0, 0.0), cmd);
    assert_eq!(
        *d.events.borrow(),
        [
            TerminalEvent::OpenLink { link: url("https://example.com/x"), in_tab: false },
            TerminalEvent::OpenLink { link: url("https://example.org/"), in_tab: true },
            TerminalEvent::LinkMenu { link: url("https://example.com/x"), position },
        ]
    );
    d.event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }));
    assert!(d.with(|v, _, _| v.hovered_link().is_none()));
    // the keyboard is elsewhere, and the pointer rests on the link
    let typed = d.typed();
    d.with(|_, window, cx| window.blur(cx));
    d.draw();
    d.with(|v, _, cx| v.modifiers_changed(cmd, cx));
    d.draw();
    assert!(d.with(|v, _, _| v.hovered_link().is_some()));
    d.with(|v, _, cx| v.modifiers_changed(none, cx));
    d.draw();
    assert!(d.with(|v, _, _| v.hovered_link().is_none()));
    assert_eq!(d.typed(), typed, "the program is told of no key");
}

/// Whether a file is there is asked off the window's thread: until the answer comes there is no link, and
/// a click waits.
#[test]
fn files_are_looked_for_in_the_background() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.md"), "x").unwrap();
    let mut d = Desk::new(40, 4, b"a.md b.md");
    let cwd = dir.path().to_path_buf();
    d.with(|v, _, _| v.set_cwd(Some(cwd)));
    let (none, cmd) = (Modifiers::none(), Modifiers::command());
    let file = LinkTarget::File(deckhand_terminal::FileLink { path: dir.path().join("a.md"), line: None, column: None, anchor: None });
    // events and draws with no other task run between them
    let now = |d: &mut Desk, events: Vec<PlatformInput>| {
        let view = d.view.clone();
        let hovered = d.cx.update_window(d.window.into(), |_, window, cx| {
            for e in events {
                window.dispatch_event(e, cx);
            }
            window.draw(cx).clear(cx);
            view.read(cx).hovered_link().map(|l| l.target.clone())
        });
        hovered.unwrap()
    };
    let hover = |d: &Desk, x: f32| PlatformInput::MouseMove(MouseMoveEvent { position: d.at(x, 0.0), pressed_button: None, modifiers: cmd });
    let click = |d: &Desk, button, modifiers, x: f32| {
        let position = d.at(x, 0.0);
        vec![
            PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false }),
            PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count: 1 }),
        ]
    };
    d.events.borrow_mut().clear();
    let e = hover(&d, 1.0);
    assert_eq!(now(&mut d, vec![e]), None, "drawn without waiting for the disk");
    d.draw();
    assert_eq!(now(&mut d, vec![]), Some(file.clone()));
    // the next cell of the same, and output elsewhere: known
    let e = hover(&d, 2.0);
    assert_eq!(now(&mut d, vec![e]), Some(file.clone()));
    d.hears(InTerminal::Bytes(b"\r\nmore".to_vec()));
    assert_eq!(now(&mut d, vec![]), Some(file.clone()));
    let e = click(&d, MouseButton::Left, cmd, 2.0);
    now(&mut d, e);
    assert_eq!(d.events.borrow_mut().drain(..).collect::<Vec<_>>(), [TerminalEvent::OpenLink { link: file.clone(), in_tab: false }]);
    let e = hover(&d, 6.0);
    now(&mut d, vec![e]);
    d.draw();
    assert_eq!(now(&mut d, vec![]), None, "b.md is not there");
    // a click where nothing was looked for yet
    d.event(PlatformInput::MouseMove(MouseMoveEvent { position: d.at(20.0, 2.0), ..Default::default() }));
    let e = click(&d, MouseButton::Right, none, 1.0);
    now(&mut d, e);
    assert_eq!(*d.events.borrow(), []);
    d.draw();
    let position = d.at(1.0, 0.0);
    assert_eq!(d.events.borrow_mut().drain(..).collect::<Vec<_>>(), [TerminalEvent::LinkMenu { link: file, position }]);
    // on what turns out to be no link it is the program's after all, press and release
    d.output("\x1b[?1000h\x1b[?1006h");
    let e = click(&d, MouseButton::Right, none, 6.0);
    now(&mut d, e);
    assert_eq!(d.typed(), "");
    d.draw();
    assert_eq!(d.typed(), "\x1b[<2;7;1M\x1b[<2;7;1m");
    assert_eq!(*d.events.borrow(), []);
}

/// A click that waits for the look for a file holds back what the mouse does after it: the program gets all
/// of it, in order, whether the look ends first or another click comes.
#[test]
fn a_waiting_click_keeps_the_mouse_in_order() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.md"), "x").unwrap();
    let mut d = Desk::new(40, 4, b"a.md b.md c.md\x1b[?1003h\x1b[?1006h");
    let cwd = dir.path().to_path_buf();
    d.with(|v, _, _| v.set_cwd(Some(cwd)));
    let (left, right, modifiers) = (MouseButton::Left, MouseButton::Right, Modifiers::none());
    let down = |d: &Desk, button, x: f32| PlatformInput::MouseDown(MouseDownEvent { button, position: d.at(x, 0.0), modifiers, click_count: 1, first_mouse: false });
    let up = |d: &Desk, button, x: f32| PlatformInput::MouseUp(MouseUpEvent { button, position: d.at(x, 0.0), modifiers, click_count: 1 });
    let go = |d: &Desk, pressed_button, x: f32| PlatformInput::MouseMove(MouseMoveEvent { position: d.at(x, 0.0), pressed_button, modifiers });
    let wheel = |d: &Desk, x: f32| PlatformInput::Scroll(ScrollEvent { position: d.at(x, 0.0), delta: ScrollDelta::Lines(point(0.0, 1.0)), ..Default::default() });
    // with no other task run between them: no look ends
    let now = |d: &mut Desk, events: Vec<PlatformInput>| {
        let all = d.cx.update_window(d.window.into(), |_, window, cx| {
            for e in events {
                window.dispatch_event(e, cx);
            }
        });
        all.unwrap();
    };
    d.events.borrow_mut().clear();
    // no file, then a click elsewhere
    let e = vec![down(&d, right, 6.0), up(&d, right, 6.0), down(&d, left, 20.0), up(&d, left, 20.0)];
    now(&mut d, e);
    let clicks = "\x1b[<2;7;1M\x1b[<2;7;1m\x1b[<0;21;1M\x1b[<0;21;1m";
    assert_eq!(d.typed(), clicks, "the second click waits for no disk");
    d.draw();
    assert_eq!(d.typed(), "", "and nothing comes twice");
    // one that waits after one that waits
    let e = vec![down(&d, right, 6.0), up(&d, right, 6.0), down(&d, right, 11.0), up(&d, right, 11.0)];
    now(&mut d, e);
    assert_eq!(d.typed(), "\x1b[<2;7;1M\x1b[<2;7;1m");
    d.draw();
    assert_eq!(d.typed(), "\x1b[<2;12;1M\x1b[<2;12;1m");
    // a drag with another button down, a wheel, and moves after it
    let e = vec![down(&d, left, 20.0), down(&d, right, 6.0), go(&d, Some(right), 8.0), up(&d, left, 8.0), wheel(&d, 8.0), up(&d, right, 9.0), go(&d, None, 10.0)];
    now(&mut d, e);
    assert_eq!(d.typed(), "\x1b[<0;21;1M");
    d.draw();
    assert_eq!(d.typed(), "\x1b[<2;7;1M\x1b[<34;9;1M\x1b[<0;9;1m\x1b[<64;9;1M\x1b[<2;10;1m\x1b[<35;11;1M");
    // the keyboard goes first
    let e = vec![down(&d, right, 6.0), go(&d, Some(right), 8.0)];
    now(&mut d, e);
    d.with(|_, window, cx| window.blur(cx));
    d.draw();
    assert_eq!(d.typed(), "\x1b[<2;7;1M\x1b[<34;9;1M\x1b[<2;9;1m");
    assert_eq!(*d.events.borrow(), []);
    // a file: its menu, and the program is told of no button
    let e = vec![down(&d, right, 1.0), go(&d, Some(right), 2.0), up(&d, right, 2.0)];
    now(&mut d, e);
    d.draw();
    assert!(matches!(d.events.borrow()[..], [TerminalEvent::LinkMenu { .. }]), "{:?}", d.events.borrow());
    assert_eq!(d.typed(), "\x1b[<35;3;1M");
}

/// Output is searched again when the throttle is over on the app's clock.
#[test]
fn searches_are_on_the_apps_clock() {
    let mut d = Desk::new(20, 4, b"abc\r\n\x1b[2 q");
    let matches = |d: &mut Desk| d.with(|v, _, _| (v.search().unwrap().matches().len(), v.waiting()));
    d.cx.advance_clock(Duration::from_secs(3600));
    d.with(|v, _, cx| v.set_search(Query { text: "abc".into(), ..Default::default() }, cx));
    d.output("abc\r\n");
    assert_eq!(matches(&mut d), (1, true));
    d.cx.advance_clock(deckhand_terminal::search::THROTTLE);
    d.draw();
    assert_eq!(matches(&mut d), (2, false));
}

/// A font that is not here, or is no code font, is drawn in one that is: its cells are all as wide, and
/// bold and italic are faces of their own.
#[test]
fn a_font_that_is_not_there_is_never_a_proportional_one() {
    let mut d = Desk::new(20, 4, b"iiii MMMM\r\n\x1b[1miiii\x1b[0m \x1b[3miiii\x1b[0m");
    for family in ["No Such Mono", "Helvetica"] {
        let font = TermFont { family: family.into(), ..TermFont::default() };
        let drawn = d.with(|v, window, cx| {
            v.set_font(font.clone(), cx);
            Metrics::of(&font, window).font()
        });
        assert_ne!(drawn.family, family);
        d.metrics = d.with(|_, window, _| Metrics::of(&TermFont { family: drawn.family.clone(), ..TermFont::default() }, window));
        let p = d.picture();
        let cell = |col: u32, row: u32| {
            let (x, y) = ((p.pad + col as f32 * p.cell.0) as u32, (p.pad + row as f32 * p.cell.1) as u32);
            image::imageops::crop_imm(&p.image, x, y, p.cell.0 as u32, p.cell.1 as u32).to_image()
        };
        assert!(cell(0, 0) == cell(3, 0), "{}: each i on its cell", drawn.family);
        assert!(cell(0, 0) != cell(0, 1) && cell(0, 0) != cell(6, 1) && cell(0, 1) != cell(6, 1), "{}: regular, bold and italic", drawn.family);
    }
}

#[test]
fn a_copy_shines_unless_motion_is_reduced() {
    let mut d = Desk::new(30, 4, b"hello-world foo.bar");
    let none = Modifiers::none();
    d.down(MouseButton::Left, (14.0, 0.0), none, 3);
    d.up(MouseButton::Left, (14.0, 0.0), none);
    for reduced in [true, false] {
        d.cx.update(|cx| cx.set_reduce_motion(reduced));
        let before = d.picture().image;
        assert!(d.with(|v, _, cx| v.copy(cx)));
        let mut after = |ms| {
            d.cx.advance_clock(Duration::from_millis(ms));
            d.with(|_, _, cx| cx.notify()); // (a headless window has no next frame of its own)
            d.picture().image
        };
        assert_eq!(after(125) == before, reduced, "reduced: {reduced}");
        assert!(after(1000) == before);
    }
}

#[test]
fn the_grid_follows_the_pane() {
    let mut d = Desk::new(40, 10, b"");
    let sizes = |d: &mut Desk| -> Vec<(u16, u16)> { d.sent.borrow_mut().drain(..).filter_map(|o| if let Outgoing::Fits(grid) = o { Some((grid.cols, grid.rows)) } else { None }).collect() };
    let bigger = |d: &mut Desk, points: f32| {
        let font = TermFont { family: "Menlo".into(), fallbacks: vec![], size: px(points), ..TermFont::default() };
        d.with(|v, _, cx| v.set_font(font, cx));
        d.draw();
    };
    d.cx.advance_clock(Duration::from_secs(1));
    bigger(&mut d, 26.0);
    let first = sizes(&mut d);
    assert!(matches!(first[..], [(19..=21, 4..=6)]), "{first:?}");
    // again within the throttle: asked for once, when it is over
    bigger(&mut d, 20.0);
    bigger(&mut d, 14.0);
    assert_eq!(sizes(&mut d), []);
    d.cx.advance_clock(Duration::from_millis(120));
    d.draw();
    assert_eq!(sizes(&mut d), [(40, 10)]);
    // searching and scrolling never resize it
    d.with(|v, _, cx| v.set_search(Query { text: "x".into(), ..Default::default() }, cx));
    d.cx.advance_clock(Duration::from_secs(1));
    d.draw();
    assert_eq!(sizes(&mut d), []);
}

// ---- speed ----

/// Output that scrolls a full 120 by 40 grid of coloured text on coloured backgrounds, a frame at a time: parsing it, laying
/// it out and painting it, all on one thread. The budget is for the 99th percentile of its time there,
/// in the best of a few rounds: other work on the machine slows a round, a slower terminal all of them.
#[test]
fn scrolling_output_stays_within_a_frame() {
    // No two lines share their text, so nothing that keeps shaped lines or words by their text can
    // answer for the font: each word has the line's number or a hash of it in it. Every third one is on
    // a background of its own.
    let line = |i: usize| {
        let mut s = String::new();
        for word in 0..12 {
            let n = i * 31 + word * 17;
            let hash = (n as u32).wrapping_mul(0x9e37_79b1) >> 12;
            let text = match n % 7 {
                0 => format!("error[E{i}]"),
                1 => format!("warn:{hash:x}"),
                2 => format!("s{hash:x}.rs"),
                3 => format!("日本{i}"),
                4 => format!("│ ├─{hash:04x}"),
                5 => format!("0x{hash:05x}"),
                _ => format!("👍 {i}"),
            };
            if word % 3 == 0 {
                s += &format!("\x1b[48;2;{};{};{}m", n % 60, n * 7 % 60, n * 13 % 60);
            }
            s += &format!("\x1b[{};38;2;{};{};{}m{text:<9}\x1b[0m ", [0, 1, 3, 4][n % 4], n % 200 + 55, n * 7 % 200 + 55, n * 13 % 200 + 55);
        }
        s + "\r\n"
    };
    let start: String = (0..80).map(line).collect();
    let mut d = Desk::new(120, 40, start.as_bytes());
    let mut next = 1000; // never a line twice, in any round
    let mut round = |lines: usize, frames: usize| {
        let (mut times, mut clock) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
        for f in 0..frames + 20 {
            let bytes: String = (next..next + lines).map(line).collect();
            next += lines;
            let shaped = d.with(|v, _, _| v.stats().prepared);
            let view = d.view.clone();
            let took =
                d.cx.update_window(d.window.into(), |_, window, cx| {
                    let (start, cpu) = (Instant::now(), time_budget::ran());
                    view.update(cx, |v, cx| v.hears(InTerminal::Bytes(bytes.into_bytes()), cx));
                    window.draw(cx).clear(cx);
                    (time_budget::ran() - cpu, start.elapsed())
                })
                .unwrap();
            d.cx.run_until_parked();
            // what the terminal left for the next frame, as it does when this one took long (on a busy machine):
            // drawn before there is more, or lines go by that nobody sees
            let unread = |d: &mut Desk| d.with(|v, _, _| v.stream().unread());
            while unread(&mut d) > 0 {
                let before = unread(&mut d);
                d.with(|_, _, cx| cx.notify()); // (the next frame's)
                d.draw();
                assert!(unread(&mut d) < before, "a frame reads some of it");
            }
            d.sent.borrow_mut().clear();
            let shaped = d.with(|v, _, _| v.stats().prepared) - shaped;
            assert!(shaped >= lines as u64, "every new line is shaped: {shaped}");
            if f >= 20 {
                times.push(took.0); // the first frames fill the caches
                clock.push(took.1);
            }
        }
        let p99 = |v: &mut Vec<Duration>| {
            v.sort();
            v[v.len() * 99 / 100]
        };
        let (at, wall) = (p99(&mut times), p99(&mut clock));
        (times[times.len() / 2], at, wall)
    };
    let mut measure = |lines, frames, limit| {
        let mut best = round(lines, frames);
        for _ in 0..4 {
            // (once it passes, another round proves nothing)
            if best.1 < limit * time_budget::gated(time_budget::USER) {
                break;
            }
            let again = round(lines, frames);
            best = if again.1 < best.1 { again } else { best };
        }
        best
    };
    let limit = Duration::from_millis(4);
    let page_limit = if cfg!(debug_assertions) { limit * 2 } else { limit };
    let (line_p50, line_p99, line_wall) = measure(1, 600, limit);
    let (page_p50, page_p99, page_wall) = measure(40, 300, page_limit);
    let build = if cfg!(debug_assertions) { "unoptimized" } else { "optimized" };
    println!(
        "120x40, {build}: a line a frame p50 {line_p50:?} p99 {line_p99:?} (p99 by the clock {line_wall:?}); a whole screen a frame p50 {page_p50:?} p99 {page_p99:?} (p99 by the clock {page_wall:?})"
    );
    time_budget::expect("a line a frame, p99", line_p99, limit, time_budget::USER);
    time_budget::expect("a whole screen a frame, p99", page_p99, page_limit, time_budget::USER);
}
