//! The terminal's rows prepared for drawing, and drawn.
//!
//! A row is prepared once: its backgrounds as runs of cells, all of its text as one shaped line whose
//! glyphs are put on their cells, its lines and box characters as rectangles. Prepared rows are kept
//! by the id the library gives them, which stays with a row while it scrolls. The library marks every
//! row dirty when the viewport moves, so a dirty row's cells are compared with those it was prepared
//! from: scrolling shapes only the rows that came into view.

use std::collections::HashMap;
use std::sync::Arc;

use deckhand_protocol::frame;
use deckhand_protocol::limits::{COLUMNS_MAX, ROWS_MAX};
use ghostty_sys::{Cell, Colors, Cursor, Dirty, RenderState, Rgb, Row, Style, StyleColor, Terminal, Underline, Wide};
use gpui_kit::{
    App, Bounds, ContentMask, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, Hsla, LineLayout, Pixels, Point, Rgba, ShapedGlyph, ShapedLine, ShapedRun, SharedString, Size, TextAlign,
    TextRun, TextSystem, UnderlineStyle, Window, fill, point, px, size,
};

use crate::sprites;

/// Faint text's opacity.
const FAINT: f32 = 140.0 / 255.0;

pub fn hsla(c: Rgb) -> Hsla {
    Rgba { r: f32::from(c.r) / 255.0, g: f32::from(c.g) / 255.0, b: f32::from(c.b) / 255.0, a: 1.0 }.into()
}

#[derive(Clone, Debug, PartialEq)]
pub struct TermFont {
    /// one that is not installed, or is proportional, is drawn in the first code font that is there
    pub family: SharedString,
    /// tried in order for what the family lacks, before the system's own
    pub fallbacks: Vec<String>,
    pub size: Pixels,
    /// a cell's height as a multiple of the font's own (1: the font's)
    pub line_height: f32,
    /// the font's ligatures and contextual shapes (each glyph stays on its cells either way)
    pub ligatures: bool,
}

impl Default for TermFont {
    fn default() -> Self {
        Self {
            family: "JetBrains Mono".into(), // (or what `Metrics::of` finds for it)
            fallbacks: if cfg!(target_os = "macos") { vec!["Menlo".into()] } else { vec!["DejaVu Sans Mono".into()] },
            size: px(14.0), // TYPE_CODE_PX (src/core/theme_core.odin)
            line_height: 1.0,
            ligatures: false,
        }
    }
}

/// A font at a scale: cells are whole device pixels, so rows and columns meet exactly.
#[derive(Clone, Debug, PartialEq)]
pub struct Metrics {
    pub cell_w: Pixels,
    pub cell_h: Pixels,
    /// device pixels per point
    pub scale: f32,
    baseline: Pixels,
    /// the thickness of an underline, and of a light box line
    pub line: Pixels,
    underline_y: Pixels,
    strike_y: Pixels,
    /// regular, bold, italic, bold italic
    fonts: [Font; 4],
    font_size: Pixels,
}

impl Metrics {
    pub fn of(font: &TermFont, window: &Window) -> Self {
        Self::at(font, window.text_system(), window.scale_factor())
    }

    pub fn at(font: &TermFont, text: &TextSystem, scale: f32) -> Self {
        let family = deckhand_kit::installed_mono(&font.family, text);
        let face = |weight, style| Font {
            family: family.clone(),
            features: if font.ligatures { FontFeatures::default() } else { FontFeatures::disable_ligatures() },
            fallbacks: (!font.fallbacks.is_empty()).then(|| FontFallbacks::from_fonts(font.fallbacks.clone())),
            weight,
            style,
        };
        let fonts =
            [(FontWeight::NORMAL, FontStyle::Normal), (FontWeight::BOLD, FontStyle::Normal), (FontWeight::NORMAL, FontStyle::Italic), (FontWeight::BOLD, FontStyle::Italic)].map(|(w, s)| face(w, s));
        let id = text.resolve_font(&fonts[0]);
        let round = |v: f32| (v * scale).round() / scale;
        let (ascent, descent) = (f32::from(text.ascent(id, font.size)), f32::from(text.descent(id, font.size)).abs());
        let one = 1.0 / scale;
        let cell_w = round(f32::from(text.layout_width(id, font.size, 'M'))).max(one);
        let natural = ((ascent + descent) * scale).ceil() / scale;
        let cell_h = round(natural * font.line_height.clamp(0.5, 3.0)).max(one);
        let baseline = round(ascent + (cell_h - ascent - descent) / 2.0);
        // GPUI has no access to the font's own underline: a twentieth of an em, a tenth below
        let line = round(f32::from(font.size) / 20.0).max(one);
        let underline_y = (baseline + round(f32::from(font.size) / 10.0).max(one)).min(cell_h - line);
        let strike_y = baseline - round(f32::from(text.x_height(id, font.size)) / 2.0);
        Self { cell_w: px(cell_w), cell_h: px(cell_h), scale, baseline: px(baseline), line: px(line), underline_y: px(underline_y), strike_y: px(strike_y), fonts, font_size: font.size }
    }

    /// The grid that a terminal's place has room for, with `padding` all around. None: for none.
    pub fn fits(&self, room: Size<Pixels>, padding: Pixels) -> Option<frame::Grid> {
        let fits = |room: Pixels, cell: Pixels| ((room - padding * 2.0) / cell).floor() as i32;
        let (cols, rows) = (fits(room.width, self.cell_w), fits(room.height, self.cell_h));
        if cols < 2 || rows < 2 {
            return None;
        }
        let (cols, rows) = (cols.min(COLUMNS_MAX.into()) as u16, rows.min(ROWS_MAX.into()) as u16);
        let pixels = |cells: u16, cell: Pixels| (f32::from(cells) * f32::from(cell) * self.scale).round() as u16;
        Some(frame::Grid { cols, rows, width: pixels(cols, self.cell_w), height: pixels(rows, self.cell_h) })
    }

    /// A light box line's thickness in device pixels.
    pub fn light(&self) -> i32 {
        (f32::from(self.line) * self.scale).round().max(self.scale.round()) as i32
    }

    pub fn font(&self) -> Font {
        self.fonts[0].clone()
    }

    pub fn font_size(&self) -> Pixels {
        self.font_size
    }

    /// The underline of cells `start..end` of viewport row `y`.
    pub fn underline(&self, origin: Point<Pixels>, y: i32, start: u16, end: u16) -> Bounds<Pixels> {
        let cells = self.cells(origin, y, start, end);
        Bounds { origin: cells.origin + point(px(0.0), self.underline_y), size: size(cells.size.width, self.line) }
    }

    /// The cells `start..end` of viewport row `y`.
    pub fn cells(&self, origin: Point<Pixels>, y: i32, start: u16, end: u16) -> Bounds<Pixels> {
        Bounds { origin: point(origin.x + self.cell_w * f32::from(start), origin.y + self.cell_h * y as f32), size: size(self.cell_w * f32::from(end.saturating_sub(start)), self.cell_h) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkKind {
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
    Strike,
    Over,
}

/// Cells `start..end` of a row with something of one colour.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span<T> {
    start: u16,
    end: u16,
    what: T,
    color: Hsla,
}

/// Adds cells to the run before them if it is the same thing.
fn extend<T: PartialEq>(spans: &mut Vec<Span<T>>, start: u16, end: u16, what: T, color: Hsla) {
    match spans.last_mut() {
        Some(s) if s.end == start && s.what == what && s.color == color => s.end = end,
        _ => spans.push(Span { start, end, what, color }),
    }
}

/// A row ready to draw.
#[derive(Default)]
struct Prepared {
    /// what it was prepared from
    row: Row,
    fills: Vec<Span<()>>,
    text: Option<ShapedLine>,
    marks: Vec<Span<MarkKind>>,
    sprites: Vec<Span<char>>,
    /// it has blinking text, and whether that is shown
    blinks: bool,
    blink_on: bool,
    /// the update that saw it last
    seen: u64,
}

/// One row of the viewport.
struct Slot {
    id: [u64; 2],
    y: i32,
    selection: Option<(u16, u16)>,
}

/// What preparing a row works in.
#[derive(Default)]
struct Scratch {
    text: String,
    runs: Vec<TextRun>,
    /// where each cell's text starts: byte, column, columns
    at: Vec<(usize, u16, u16)>,
}

/// Counts what drawing cost (tests and the perf gate read it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridStats {
    pub updates: u64,
    /// rows whose cells were read
    pub read: u64,
    /// rows prepared (shaped)
    pub prepared: u64,
}

pub struct Grid {
    pub state: RenderState,
    rows: HashMap<[u64; 2], Prepared>,
    slots: Vec<Slot>,
    /// buffers of rows that went
    spare: Vec<Prepared>,
    colors: Option<Colors>,
    cursor: Cursor,
    cursor_cell: Prepared,
    metrics: Option<Metrics>,
    incoming: Row,
    scratch: Scratch,
    stats: GridStats,
}

impl Grid {
    pub fn new() -> Result<Self, ghostty_sys::Error> {
        Ok(Self {
            state: RenderState::new()?,
            rows: HashMap::new(),
            slots: Vec::new(),
            spare: Vec::new(),
            colors: None,
            cursor: Cursor::default(),
            cursor_cell: Prepared::default(),
            metrics: None,
            incoming: Row::default(),
            scratch: Scratch::default(),
            stats: GridStats::default(),
        })
    }

    pub fn stats(&self) -> GridStats {
        self.stats
    }

    pub fn cursor(&self) -> Cursor {
        self.cursor
    }

    pub fn colors(&self) -> Option<&Colors> {
        self.colors.as_ref()
    }

    /// Some row on screen has blinking text.
    pub fn blinks(&self) -> bool {
        self.slots.iter().any(|s| self.rows.get(&s.id).is_some_and(|r| r.blinks))
    }

    /// The terminal or the font is another one: nothing kept is about its rows, or the cursor's cell.
    pub fn clear(&mut self) {
        self.rows.clear();
        self.slots.clear();
        self.cursor_cell.seen = 0;
        self.colors = None;
    }

    /// Takes over what changed in the terminal and prepares the rows that are new.
    pub fn update(&mut self, t: &mut Terminal, metrics: &Metrics, blink_on: bool, window: &Window) {
        if self.metrics.as_ref() != Some(metrics) {
            self.metrics = Some(metrics.clone());
            self.clear();
        }
        if self.state.update(t).is_err() {
            return; // out of memory: the last frame stays
        }
        self.cursor = self.state.cursor();
        let dirty = self.state.dirty();
        let blinks = self.blinks();
        if dirty == Dirty::Clean && self.colors.is_some() && !blinks {
            return;
        }
        if dirty != Dirty::Rows || self.colors.is_none() {
            let colors = self.state.colors();
            if self.colors.as_ref() != Some(&colors) {
                self.rows.clear();
                self.colors = Some(colors);
            }
        }
        let Some(colors) = &self.colors else { return };
        self.stats.updates += 1;
        let seen = self.stats.updates;
        self.slots.clear();
        let Self { state, rows, slots, spare, incoming, scratch, stats, .. } = self;
        state.rows(|r| {
            slots.push(Slot { id: r.id, y: r.y, selection: r.selection });
            if let Some(known) = rows.get_mut(&r.id) {
                known.seen = seen;
                let blink_same = !known.blinks || known.blink_on == blink_on;
                if !r.dirty && blink_same {
                    return;
                }
                r.read(incoming);
                stats.read += 1;
                if blink_same && *incoming == known.row {
                    return;
                }
                std::mem::swap(incoming, &mut known.row);
                stats.prepared += 1;
                prepare(known, metrics, colors, blink_on, scratch, window);
                return;
            }
            let mut row = spare.pop().unwrap_or_default();
            r.read(&mut row.row);
            stats.read += 1;
            stats.prepared += 1;
            row.seen = seen;
            prepare(&mut row, metrics, colors, blink_on, scratch, window);
            rows.insert(r.id, row);
        });
        // rows that left the screen may come back with the next scroll: a few screens of them stay
        let keep = slots.len() * 4;
        if rows.len() > keep {
            let spare_max = slots.len();
            for (_, row) in rows.extract_if(|_, r| r.seen != seen) {
                if spare.len() < spare_max {
                    spare.push(row);
                }
            }
        }
        self.state.clean();
    }

    /// The cursor's cell as the block cursor shows it: its text in the background's colour.
    pub fn prepare_cursor(&mut self, window: &Window) {
        let (Some((x, y)), Some(colors), Some(metrics)) = (self.cursor.at, &self.colors, &self.metrics) else { return };
        let x = usize::from(x) - usize::from(self.cursor.wide_tail && x > 0);
        let row = self.slots.iter().find(|s| s.y == i32::from(y)).and_then(|s| self.rows.get(&s.id));
        self.incoming.cells.clear();
        self.incoming.clusters.clear();
        if let Some(cell) = row.and_then(|r| r.row.cells.get(x)) {
            let style = Style { fg: StyleColor::Rgb(colors.background), bold: cell.style.bold, italic: cell.style.italic, invisible: cell.style.invisible, ..Style::default() };
            self.incoming.cells.push(Cell { style, ..*cell });
            if cell.wide == Wide::Wide {
                self.incoming.cells.push(Cell { wide: Wide::SpacerTail, ..Cell::default() });
            }
            if let Some((_, text)) = row.and_then(|r| r.row.clusters.iter().find(|(c, _)| usize::from(*c) == x)) {
                self.incoming.clusters.push((0, text.clone()));
            }
        }
        if self.cursor_cell.row != self.incoming || self.cursor_cell.seen == 0 {
            std::mem::swap(&mut self.cursor_cell.row, &mut self.incoming);
            prepare(&mut self.cursor_cell, metrics, colors, true, &mut self.scratch, window);
            self.cursor_cell.seen = 1;
        }
    }

    /// The cursor's cells: viewport row, first column, columns.
    pub fn cursor_cells(&self) -> Option<(i32, u16, u16)> {
        let (x, y) = self.cursor.at?;
        let x = x - u16::from(self.cursor.wide_tail && x > 0);
        let wide = self.slots.iter().find(|s| s.y == i32::from(y)).and_then(|s| self.rows.get(&s.id)?.row.cells.get(usize::from(x))).is_some_and(|c| c.wide == Wide::Wide);
        Some((i32::from(y), x, if wide { 2 } else { 1 }))
    }

    /// Selected cells: viewport row, first and end column.
    pub fn selected(&self) -> impl Iterator<Item = (i32, u16, u16)> {
        self.slots.iter().filter_map(|s| s.selection.map(|(a, b)| (s.y, a, b + 1)))
    }

    fn visible(&self) -> impl Iterator<Item = (i32, &Prepared)> {
        self.slots.iter().filter_map(|s| Some((s.y, self.rows.get(&s.id)?)))
    }

    pub fn paint_fills(&self, origin: Point<Pixels>, m: &Metrics, window: &mut Window) {
        for (y, row) in self.visible() {
            for f in &row.fills {
                window.paint_quad(fill(m.cells(origin, y, f.start, f.end), f.color));
            }
        }
    }

    pub fn paint_text(&self, origin: Point<Pixels>, bounds: Bounds<Pixels>, m: &Metrics, window: &mut Window, cx: &mut App) {
        if self.visible().any(|(_, r)| !r.sprites.is_empty()) {
            window.paint_layer(bounds, |window| {
                for (y, row) in self.visible() {
                    paint_sprites(row, m.cells(origin, y, 0, 0).origin, m, window);
                }
            });
        }
        for (y, row) in self.visible() {
            if let Some(line) = &row.text {
                let _ = line.paint(m.cells(origin, y, 0, 0).origin, m.cell_h, TextAlign::Left, None, window, cx);
            }
        }
        if self.visible().any(|(_, r)| !r.marks.is_empty()) {
            window.paint_layer(bounds, |window| {
                for (y, row) in self.visible() {
                    paint_marks(row, m.cells(origin, y, 0, 0).origin, m, window);
                }
            });
        }
    }

    /// The text under a block cursor, over it.
    pub fn paint_cursor_text(&self, at: Point<Pixels>, m: &Metrics, window: &mut Window, cx: &mut App) {
        paint_sprites(&self.cursor_cell, at, m, window);
        if let Some(line) = &self.cursor_cell.text {
            let _ = line.paint(at, m.cell_h, TextAlign::Left, None, window, cx);
        }
    }
}

fn paint_sprites(row: &Prepared, at: Point<Pixels>, m: &Metrics, window: &mut Window) {
    for s in &row.sprites {
        sprites::paint(s.what, m.cells(at, 0, s.start, s.end), s.color, m, window);
    }
}

fn paint_marks(row: &Prepared, at: Point<Pixels>, m: &Metrics, window: &mut Window) {
    for s in &row.marks {
        let cells = m.cells(at, 0, s.start, s.end);
        let (left, width) = (cells.origin.x, cells.size.width);
        let mut bar = |x: Pixels, y: Pixels, w: Pixels| window.paint_quad(fill(Bounds { origin: point(x, at.y + y), size: size(w, m.line) }, s.color));
        match s.what {
            MarkKind::Single => bar(left, m.underline_y, width),
            MarkKind::Strike => bar(left, m.strike_y, width),
            MarkKind::Over => bar(left, px(0.0), width),
            MarkKind::Double => {
                let low = (m.underline_y + m.line * 2.0).min(m.cell_h - m.line);
                bar(left, low - m.line * 2.0, width);
                bar(left, low, width);
            }
            MarkKind::Dotted | MarkKind::Dashed => {
                let (on, off) = if s.what == MarkKind::Dotted { (m.line, m.line * 2.0) } else { (m.cell_w / 2.0, m.cell_w) };
                let mut x = px(0.0);
                while x < width {
                    bar(left + x, m.underline_y, on.min(width - x));
                    x += off;
                }
            }
            MarkKind::Curly => {
                // GPUI's wave is three lines high
                let y = m.underline_y.min(m.cell_h - m.line * 3.0);
                window.paint_underline(point(left, at.y + y), width, &UnderlineStyle { thickness: m.line, color: Some(s.color), wavy: true });
            }
        }
    }
}

/// The last colour converted: cells of one colour come in runs.
struct Tone(Rgb, Hsla);

impl Tone {
    fn of(&mut self, c: Rgb) -> Hsla {
        if self.0 != c {
            *self = Tone(c, hsla(c));
        }
        self.1
    }
}

/// Prepares `p` from the cells in `p.row`.
fn prepare(p: &mut Prepared, m: &Metrics, colors: &Colors, blink_on: bool, s: &mut Scratch, window: &Window) {
    p.fills.clear();
    p.marks.clear();
    p.sprites.clear();
    p.text = None;
    p.blinks = false;
    p.blink_on = blink_on;
    s.text.clear();
    s.runs.clear();
    s.at.clear();
    let black = Tone(Rgb::default(), hsla(Rgb::default()));
    let (mut fg_tone, mut bg_tone) = (Tone(black.0, black.1), black);
    // blank cells since the last text: one space stands for them, and none ends the line
    let mut gap = false;
    for (x, cell) in p.row.cells.iter().enumerate() {
        if cell.wide.is_spacer() {
            continue; // drawn with the character before it
        }
        let (x, style) = (x as u16, &cell.style);
        let span = if cell.wide == Wide::Wide { 2 } else { 1 };
        let end = x + span;
        let mut fg = colors.resolve(style.fg).unwrap_or(colors.foreground);
        let mut bg = colors.resolve(style.bg);
        if style.inverse {
            (fg, bg) = (bg.unwrap_or(colors.background), Some(fg));
        }
        if let Some(bg) = bg {
            extend(&mut p.fills, x, end, (), bg_tone.of(bg));
        }
        p.blinks |= style.blink;
        let blank = matches!(cell.ch, '\0' | ' ');
        let marked = style.underline != Underline::None || style.strikethrough || style.overline;
        if (blank && !marked) || (style.blink && !blink_on) {
            gap = true;
            continue;
        }
        let mut color = fg_tone.of(fg);
        if style.faint {
            color.a = FAINT;
        }
        if marked {
            let kind = match style.underline {
                Underline::None => None,
                Underline::Single => Some(MarkKind::Single),
                Underline::Double => Some(MarkKind::Double),
                Underline::Curly => Some(MarkKind::Curly),
                Underline::Dotted => Some(MarkKind::Dotted),
                Underline::Dashed => Some(MarkKind::Dashed),
            };
            if let Some(kind) = kind {
                let tone = colors.resolve(style.underline_color).map_or(color, |c| Hsla { a: color.a, ..hsla(c) });
                extend(&mut p.marks, x, end, kind, tone);
            }
            if style.strikethrough {
                extend(&mut p.marks, x, end, MarkKind::Strike, color);
            }
            if style.overline {
                extend(&mut p.marks, x, end, MarkKind::Over, color);
            }
        }
        if blank || style.invisible {
            gap = true;
            continue;
        }
        let clustered = p.row.clusters.binary_search_by_key(&x, |(c, _)| *c).is_ok();
        if !clustered && sprites::drawn(cell.ch) {
            if sprites::tiles(cell.ch) {
                extend(&mut p.sprites, x, end, cell.ch, color)
            } else {
                p.sprites.push(Span { start: x, end, what: cell.ch, color })
            }
            gap = true;
            continue;
        }
        if gap && !s.text.is_empty() {
            s.text.push(' ');
            if let Some(run) = s.runs.last_mut() {
                run.len += 1;
            }
        }
        gap = false;
        let start = s.text.len();
        s.at.push((start, x, span));
        if clustered {
            p.row.push_text(usize::from(x), &mut s.text)
        } else {
            s.text.push(cell.ch)
        }
        let len = s.text.len() - start;
        let font = &m.fonts[usize::from(style.bold) + 2 * usize::from(style.italic)];
        match s.runs.last_mut() {
            Some(run) if run.color == color && run.font == *font => run.len += len,
            _ => s.runs.push(TextRun { len, font: font.clone(), color, background_color: None, underline: None, strikethrough: None }),
        }
    }
    if !s.text.is_empty() {
        let mut line = window.text_system().shape_line(SharedString::new(s.text.as_str()), m.font_size, &s.runs, None);
        let layout = on_cells(&line, &s.at, &s.text, m);
        *line = Arc::new(layout);
        p.text = Some(line);
    }
}

/// The shaped line with every glyph on its cell: what the fonts say its advance is does not matter.
/// A glyph that is not as wide as its cells (a fallback font's, an emoji) is centred on them. Its cells
/// are those up to the next one with a glyph: a ligature's one glyph has all of the characters it stands
/// for. (Glyphs come in the order they are seen in, right-to-left text's last character first.)
fn on_cells(line: &LineLayout, at: &[(usize, u16, u16)], text: &str, m: &Metrics) -> LineLayout {
    /// a cell's first glyph: the cell (an index of `at`), its shaped x, how far it is moved
    struct Base {
        cell: usize,
        shift: Pixels,
    }
    let mut base: Option<Base> = None;
    let glyphs: usize = line.runs.iter().map(|r| r.glyphs.len()).sum();
    let mut placed = Vec::with_capacity(glyphs);
    // the cells with a glyph of their own
    let mut has = vec![false; at.len()];
    // where the next cell's first glyph starts: this one's end
    let mut starts = Vec::with_capacity(at.len() + 1);
    for g in line.runs.iter().flat_map(|r| r.glyphs.iter()) {
        let cell = at.partition_point(|c| c.0 <= g.index).saturating_sub(1);
        let blank = text.as_bytes().get(g.index) == Some(&b' ');
        placed.push((cell, blank));
        if !blank {
            has[cell] = true;
        }
        let key = (cell, blank);
        if starts.last().is_none_or(|(k, _)| *k != key) {
            starts.push((key, g.position.x));
        }
    }
    let mut start = 0;
    let mut placed = placed.into_iter();
    let runs = line.runs.iter().map(|r| {
        let glyphs = r.glyphs.iter().filter_map(|g| {
            let (cell, blank) = placed.next()?;
            if starts.get(start).is_some_and(|(k, _)| *k != (cell, blank)) {
                start += 1;
            }
            if blank {
                return None; // nothing to draw
            }
            if base.as_ref().is_none_or(|b| b.cell != cell) {
                let from = starts[start].1;
                let to = starts.get(start + 1).map_or(line.width, |s| s.1);
                let mut last = cell;
                while last + 1 < at.len() && !has[last + 1] && at[last + 1].1 == at[last].1 + at[last].2 {
                    last += 1;
                }
                let col = at[cell].1;
                let room = m.cell_w * f32::from(at[last].1 + at[last].2 - col);
                let slack = room - (to - from);
                let centred = if slack.abs() > px(1.0) { slack / 2.0 } else { px(0.0) };
                base = Some(Base { cell, shift: m.cell_w * f32::from(col) + centred - from });
            }
            let shift = base.as_ref().map_or(px(0.0), |b| b.shift);
            Some(ShapedGlyph { position: point(g.position.x + shift, g.position.y), ..g.clone() })
        });
        ShapedRun { font_id: r.font_id, glyphs: glyphs.collect() }
    });
    let runs = runs.collect();
    let width = at.last().map_or(px(0.0), |(_, col, span)| m.cell_w * f32::from(col + span));
    // a fallback font's own height must not move the baseline
    LineLayout { font_size: line.font_size, width, ascent: m.baseline, descent: m.cell_h - m.baseline, runs, len: line.len }
}

/// Clips to the pane.
pub fn mask(bounds: Bounds<Pixels>) -> Option<ContentMask<Pixels>> {
    Some(ContentMask { bounds })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{FontId, GlyphId};

    fn metrics() -> Metrics {
        let font = || Font { family: "Menlo".into(), features: FontFeatures::default(), fallbacks: None, weight: FontWeight::NORMAL, style: FontStyle::Normal };
        Metrics {
            cell_w: px(10.0),
            cell_h: px(20.0),
            scale: 1.0,
            baseline: px(15.0),
            line: px(1.0),
            underline_y: px(17.0),
            strike_y: px(10.0),
            fonts: [font(), font(), font(), font()],
            font_size: px(13.0),
        }
    }

    /// Where glyphs, shaped at (byte, x) in a line `width` wide, are put. Every character is a cell.
    fn placed(text: &str, glyphs: &[(usize, f32)], width: f32) -> Vec<f32> {
        // as prepare does it: a space is no cell of its own
        let at: Vec<_> = text.char_indices().enumerate().filter(|(_, (_, c))| *c != ' ').map(|(col, (i, _))| (i, col as u16, 1)).collect();
        let glyphs = glyphs.iter().map(|(index, x)| ShapedGlyph { id: GlyphId(1), position: point(px(*x), px(0.0)), index: *index, is_emoji: false }).collect();
        let line = LineLayout { font_size: px(13.0), width: px(width), ascent: px(1.0), descent: px(1.0), runs: vec![ShapedRun { font_id: FontId(0), glyphs }], len: text.len() };
        on_cells(&line, &at, text, &metrics()).runs[0].glyphs.iter().map(|g| f32::from(g.position.x)).collect()
    }

    #[test]
    fn a_merged_ligature_stays_on_its_cells() {
        // `->` and `===` as one glyph each: before a space, before a glyph, at the end
        assert_eq!(placed("-> x", &[(0, 0.0), (2, 20.0), (3, 30.0)], 40.0), [0.0, 30.0]);
        assert_eq!(placed("a->x", &[(0, 0.0), (1, 10.0), (3, 30.0)], 40.0), [0.0, 10.0, 30.0]);
        assert_eq!(placed("a ===", &[(0, 0.0), (1, 10.0), (2, 20.0)], 50.0), [0.0, 20.0]);
        assert_eq!(placed("===->", &[(0, 0.0), (3, 30.0)], 50.0), [0.0, 30.0]);
        // narrower than its cells: in their middle, and what follows is not moved with it
        assert_eq!(placed("===x", &[(0, 0.0), (3, 24.0)], 34.0), [3.0, 30.0]);
        // one glyph a character, with a font 8 wide: each in the middle of its own cell
        assert_eq!(placed("->x", &[(0, 0.0), (1, 8.0), (2, 16.0)], 24.0), [1.0, 11.0, 21.0]);
    }

    /// Right-to-left text comes shaped in the order it is seen in: the last character's glyph first.
    #[cfg(target_os = "macos")]
    #[test]
    fn right_to_left_glyphs_stay_on_their_cells() {
        use gpui_kit::{TextSystem, WindowTextSystem};
        let shaper = WindowTextSystem::new(Arc::new(TextSystem::new(Arc::new(gpui_platform_apple::AppleTextSystem::new()))));
        let m = metrics();
        for text in ["שלום", "שלום abc", "abc שלום", "-> שלום"] {
            let run = TextRun { len: text.len(), font: m.font(), color: Hsla::default(), background_color: None, underline: None, strikethrough: None };
            let line = shaper.shape_line(text.into(), m.font_size, &[run], None);
            let shaped: Vec<_> = line.runs.iter().flat_map(|r| &r.glyphs).map(|g| g.index).collect();
            assert!(shaped.windows(2).any(|w| w[0] > w[1]), "{text}: really shaped right to left: {shaped:?}");
            let at: Vec<_> = text.char_indices().enumerate().filter(|(_, (_, c))| *c != ' ').map(|(col, (i, _))| (i, col as u16, 1)).collect();
            let mut on: Vec<_> = on_cells(&line, &at, text, &m).runs.iter().flat_map(|r| &r.glyphs).map(|g| (g.index, (g.position.x / m.cell_w).floor() as u16)).collect();
            on.sort();
            assert_eq!(on, at.iter().map(|(i, col, _)| (*i, *col)).collect::<Vec<_>>(), "{text}");
        }
    }
}
