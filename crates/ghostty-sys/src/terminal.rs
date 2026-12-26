//! A terminal: screens, scrollback, parser, selection, snapshots.

use core::ffi::c_void;
use core::ptr::{self, NonNull};
use std::fmt;

use crate::raw::{self, *};

/// What a libghostty-vt call refused with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    OutOfMemory,
    InvalidValue,
    OutOfSpace,
    NoValue,
    Io,
    /// a code this layer does not name
    Other(i32),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "libghostty-vt: {self:?}")
    }
}

impl std::error::Error for Error {}

pub(crate) fn check(r: GhosttyResult) -> Result<(), Error> {
    match r {
        GHOSTTY_SUCCESS => Ok(()),
        GHOSTTY_OUT_OF_MEMORY => Err(Error::OutOfMemory),
        GHOSTTY_INVALID_VALUE => Err(Error::InvalidValue),
        GHOSTTY_OUT_OF_SPACE => Err(Error::OutOfSpace),
        GHOSTTY_NO_VALUE => Err(Error::NoValue),
        GHOSTTY_IO_ERROR => Err(Error::Io),
        r => Err(Error::Other(r)),
    }
}

/// Creates a handle with a `ghostty_*_new` function.
pub(crate) fn create<T>(new: impl FnOnce(*mut *mut T) -> GhosttyResult) -> Result<NonNull<T>, Error> {
    let mut p = ptr::null_mut();
    check(new(&mut p))?;
    NonNull::new(p).ok_or(Error::OutOfMemory)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

impl From<GhosttyColorRgb> for Rgb {
    fn from(c: GhosttyColorRgb) -> Self {
        Self { r: c.r, g: c.g, b: c.b }
    }
}

impl From<Rgb> for GhosttyColorRgb {
    fn from(c: Rgb) -> Self {
        Self { r: c.r, g: c.g, b: c.b }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Primary,
    Alternate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointSpace {
    /// the rows a program can write to
    Active,
    /// the rows shown
    Viewport,
    /// scrollback and active rows, 0 the oldest
    Screen,
}

impl PointSpace {
    fn tag(self) -> GhosttyPointTag {
        match self {
            PointSpace::Active => GHOSTTY_POINT_TAG_ACTIVE,
            PointSpace::Viewport => GHOSTTY_POINT_TAG_VIEWPORT,
            PointSpace::Screen => GHOSTTY_POINT_TAG_SCREEN,
        }
    }
}

/// A cell: column and row, in reading order when compared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Point {
    pub x: u16,
    pub y: u32,
}

impl Point {
    pub const fn new(x: u16, y: u32) -> Self {
        Self { x, y }
    }
}

impl Ord for Point {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        (self.y, self.x).cmp(&(o.y, o.x))
    }
}

impl PartialOrd for Point {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

/// Where the viewport is in the scrollback, in rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scrollbar {
    pub total: u64,
    pub offset: u64,
    pub len: u64,
}

impl Scrollbar {
    pub fn at_bottom(&self) -> bool {
        self.offset + self.len >= self.total
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StyleColor {
    #[default]
    None,
    Palette(u8),
    Rgb(Rgb),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style {
    pub fg: StyleColor,
    pub bg: StyleColor,
    pub underline_color: StyleColor,
    pub bold: bool,
    pub italic: bool,
    pub faint: bool,
    pub blink: bool,
    pub inverse: bool,
    pub invisible: bool,
    pub strikethrough: bool,
    pub overline: bool,
    pub underline: Underline,
}

/// # Safety
/// The member the tag names must be initialized, as the library leaves it.
unsafe fn style_color(c: GhosttyStyleColor) -> StyleColor {
    // SAFETY: the caller's promise.
    unsafe {
        match c.tag {
            GHOSTTY_STYLE_COLOR_PALETTE => StyleColor::Palette(c.value.palette),
            GHOSTTY_STYLE_COLOR_RGB => StyleColor::Rgb(c.value.rgb.into()),
            _ => StyleColor::None,
        }
    }
}

pub(crate) fn sized_style() -> GhosttyStyle {
    GhosttyStyle { size: size_of::<GhosttyStyle>(), ..Default::default() }
}

impl Style {
    /// Not a `From`: anyone can make a `GhosttyStyle` whose tags lie about its unions.
    ///
    /// # Safety
    /// `s` must be [`sized_style`]'s, filled by the library or left as it was.
    pub(crate) unsafe fn from_raw(s: GhosttyStyle) -> Self {
        // SAFETY: the caller's promise; `sized_style` is all zero, whose tags say no colour.
        let color = |c| unsafe { style_color(c) };
        Self {
            fg: color(s.fg_color),
            bg: color(s.bg_color),
            underline_color: color(s.underline_color),
            bold: s.bold,
            italic: s.italic,
            faint: s.faint,
            blink: s.blink,
            inverse: s.inverse,
            invisible: s.invisible,
            strikethrough: s.strikethrough,
            overline: s.overline,
            underline: match s.underline {
                GHOSTTY_SGR_UNDERLINE_NONE => Underline::None,
                GHOSTTY_SGR_UNDERLINE_DOUBLE => Underline::Double,
                GHOSTTY_SGR_UNDERLINE_CURLY => Underline::Curly,
                GHOSTTY_SGR_UNDERLINE_DOTTED => Underline::Dotted,
                GHOSTTY_SGR_UNDERLINE_DASHED => Underline::Dashed,
                _ => Underline::Single,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Wide {
    #[default]
    Narrow,
    /// the first cell of a two-cell character
    Wide,
    /// its second cell
    SpacerTail,
    /// the empty last cell of a row whose wide character wrapped
    SpacerHead,
}

impl Wide {
    pub(crate) fn of(w: GhosttyCellWide) -> Self {
        match w {
            GHOSTTY_CELL_WIDE_WIDE => Wide::Wide,
            GHOSTTY_CELL_WIDE_SPACER_TAIL => Wide::SpacerTail,
            GHOSTTY_CELL_WIDE_SPACER_HEAD => Wide::SpacerHead,
            _ => Wide::Narrow,
        }
    }

    pub fn is_spacer(self) -> bool {
        matches!(self, Wide::SpacerTail | Wide::SpacerHead)
    }
}

/// Reads one field of a packed cell or row.
macro_rules! packed_get {
    ($f:ident, $v:expr, $key:expr, $t:ty) => {{
        let mut out = <$t>::default();
        // SAFETY: `out` has the type the header documents for this key; on failure it is untouched.
        unsafe { $f($v, $key, (&raw mut out).cast()) };
        out
    }};
}
pub(crate) use packed_get;

/// A cell anywhere in the terminal, borrowed until the terminal changes ([`Terminal::cell`]). For
/// tools (search, links, dumps): drawing reads the [`crate::RenderState`].
pub struct GridCell<'t> {
    grid: GhosttyGridRef,
    cell: GhosttyCell,
    _terminal: core::marker::PhantomData<&'t Terminal>,
}

impl GridCell<'_> {
    pub fn wide(&self) -> Wide {
        Wide::of(packed_get!(ghostty_cell_get, self.cell, GHOSTTY_CELL_DATA_WIDE, GhosttyCellWide))
    }

    /// The first codepoint (None: an empty cell).
    pub fn codepoint(&self) -> Option<char> {
        char::from_u32(packed_get!(ghostty_cell_get, self.cell, GHOSTTY_CELL_DATA_CODEPOINT, u32)).filter(|c| *c != '\0')
    }

    pub fn has_hyperlink(&self) -> bool {
        packed_get!(ghostty_cell_get, self.cell, GHOSTTY_CELL_DATA_HAS_HYPERLINK, bool)
    }

    pub fn protected(&self) -> bool {
        packed_get!(ghostty_cell_get, self.cell, GHOSTTY_CELL_DATA_PROTECTED, bool)
    }

    /// OSC 133: 0 output, 1 input, 2 prompt.
    pub fn semantic(&self) -> i32 {
        packed_get!(ghostty_cell_get, self.cell, GHOSTTY_CELL_DATA_SEMANTIC_CONTENT, i32)
    }

    pub fn style(&self) -> Style {
        let mut s = sized_style();
        // SAFETY: the grid ref is valid while the terminal is borrowed; the library filled the style.
        unsafe {
            ghostty_grid_ref_style(&self.grid, &mut s);
            Style::from_raw(s)
        }
    }

    /// Appends the cell's whole grapheme to `out`. One that is not text reads as U+FFFD.
    pub fn push_grapheme(&self, out: &mut String) {
        let mut buf = [0u32; 32];
        let mut n = 0;
        // SAFETY: as in style; the buffer's length goes along.
        match unsafe { ghostty_grid_ref_graphemes(&self.grid, buf.as_mut_ptr(), buf.len(), &mut n) } {
            GHOSTTY_SUCCESS => out.extend(buf[..n].iter().map(|c| char::from_u32(*c).unwrap_or('\u{fffd}'))),
            GHOSTTY_OUT_OF_SPACE => out.push('\u{fffd}'),
            _ => {}
        }
    }

    /// The OSC 8 target ("" none).
    pub fn hyperlink(&self) -> String {
        const MAX: usize = 64 * 1024;
        if !self.has_hyperlink() {
            return String::new();
        }
        let mut buf = vec![0u8; 512];
        loop {
            let mut n = 0;
            // SAFETY: as in push_grapheme.
            match unsafe { ghostty_grid_ref_hyperlink_uri(&self.grid, buf.as_mut_ptr(), buf.len(), &mut n) } {
                GHOSTTY_SUCCESS => {
                    buf.truncate(n);
                    return String::from_utf8(buf).unwrap_or_default();
                }
                GHOSTTY_OUT_OF_SPACE if n > buf.len() && n <= MAX => buf.resize(n, 0),
                _ => return String::new(),
            }
        }
    }

    fn row(&self) -> GhosttyRow {
        let mut row = 0;
        // SAFETY: as in style.
        unsafe { ghostty_grid_ref_row(&self.grid, &mut row) };
        row
    }

    /// Whether this cell's row soft-wraps into the next.
    pub fn row_wraps(&self) -> bool {
        packed_get!(ghostty_row_get, self.row(), GHOSTTY_ROW_DATA_WRAP, bool)
    }

    /// Whether this cell's row is the previous row's soft-wrapped rest.
    pub fn row_continues(&self) -> bool {
        packed_get!(ghostty_row_get, self.row(), GHOSTTY_ROW_DATA_WRAP_CONTINUATION, bool)
    }

    /// OSC 133 on the row: 0 none, 1 a prompt, 2 its continuation.
    pub fn row_prompt(&self) -> i32 {
        packed_get!(ghostty_row_get, self.row(), GHOSTTY_ROW_DATA_SEMANTIC_PROMPT, i32)
    }
}

/// The colours that a program has set itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnColors {
    pub foreground: Option<Rgb>,
    pub background: Option<Rgb>,
    pub cursor: Option<Rgb>,
    /// By number, in its order.
    pub palette: Vec<(u8, Rgb)>,
}

/// A cell the terminal keeps on its text through scrolling and trims ([`Terminal::track`]).
#[derive(Debug, PartialEq, Eq)]
pub struct TrackedCell(u64);

/// A match of the library's own search ([`Terminal::native_search`]): first and last cell, inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeMatch {
    pub start: Point,
    pub end: Point,
}

/// A snapshot's history, still being decoded into the terminal it made.
struct History {
    decoder: NonNull<GhosttySnapshotDecoderImpl>,
    /// what the decoder reads: must not move or go before the decoder does
    _bytes: Box<[u8]>,
}

impl History {
    /// Whether every byte was read. Only for a decoder that reached the snapshot's end: one that failed
    /// may only be freed (snapshot.h, ghostty_snapshot_decoder_next).
    fn whole(&self) -> bool {
        #[cfg(test)]
        tests::OFFSETS_READ.set(tests::OFFSETS_READ.get() + 1);
        let mut used = 0usize;
        // SAFETY: a decoder that did not fail; the documented type.
        let read = unsafe { ghostty_snapshot_decoder_get(self.decoder.as_ptr(), GHOSTTY_SNAPSHOT_DECODER_DATA_SOURCE_OFFSET, (&raw mut used).cast()) };
        read == GHOSTTY_SUCCESS && used == self._bytes.len()
    }
}

impl Drop for History {
    fn drop(&mut self) {
        // SAFETY: created by ghostty_snapshot_decoder_new_buf, freed once; `_bytes` goes after.
        unsafe { ghostty_snapshot_decoder_free(self.decoder.as_ptr()) };
    }
}

pub struct Terminal {
    raw: NonNull<GhosttyTerminalImpl>,
    history: Option<History>,
    tracked: Vec<(u64, NonNull<GhosttyTrackedGridRefImpl>)>,
    next_tracked: u64,
}

// SAFETY: the library keeps no thread-local state and every handle that refers to this terminal's
// memory (its snapshot decoder, its tracked cells) is owned here and moves along. Not Sync: getters
// update caches.
unsafe impl Send for Terminal {}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.history = None; // borrows the terminal
        // SAFETY: each handle is freed once, before the terminal it belongs to.
        unsafe {
            for (_, t) in self.tracked.drain(..) {
                ghostty_tracked_grid_ref_free(t.as_ptr());
            }
            ghostty_terminal_free(self.raw.as_ptr());
        }
    }
}

impl fmt::Debug for Terminal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Terminal({}x{})", self.cols(), self.rows())
    }
}

/// Set in a GhosttyMode for the ANSI modes; the DEC private ones have it clear (modes.h).
const MODE_ANSI: u16 = 0x8000;

impl Terminal {
    pub fn new(cols: u16, rows: u16) -> Result<Self, Error> {
        crate::kitty::seal_png_decoder();
        // SAFETY: a null allocator is the default one.
        create(|p| unsafe { ghostty_terminal_new(ptr::null(), p, cols, rows) }).map(Self::from_raw)
    }

    fn from_raw(raw: NonNull<GhosttyTerminalImpl>) -> Self {
        Self { raw, history: None, tracked: Vec::new(), next_tracked: 1 }
    }

    /// The C handle, for what this layer does not wrap (callbacks, for one: the window's copy of a
    /// terminal has none, so it never answers a query).
    pub fn as_raw(&self) -> raw::GhosttyTerminal {
        self.raw.as_ptr()
    }

    // ---- reading ----

    /// Reads `key` into `out`, whose type must be the one the header documents.
    fn get_into<T>(&self, key: GhosttyTerminalData, out: &mut T) -> Result<(), Error> {
        // SAFETY: every caller below pairs the key with its documented type.
        check(unsafe { ghostty_terminal_get(self.raw.as_ptr(), key, (&raw mut *out).cast()) })
    }

    fn get<T: Default>(&self, key: GhosttyTerminalData) -> T {
        let mut out = T::default();
        let _ = self.get_into(key, &mut out);
        out
    }

    pub fn cols(&self) -> u16 {
        self.get(GHOSTTY_TERMINAL_DATA_COLS)
    }

    pub fn rows(&self) -> u16 {
        self.get(GHOSTTY_TERMINAL_DATA_ROWS)
    }

    /// Scrollback and active rows.
    pub fn total_rows(&self) -> usize {
        self.get(GHOSTTY_TERMINAL_DATA_TOTAL_ROWS)
    }

    pub fn scrollback_rows(&self) -> usize {
        self.get(GHOSTTY_TERMINAL_DATA_SCROLLBACK_ROWS)
    }

    /// The grid in pixels (0 until [`Terminal::resize`] gave a cell size).
    pub fn pixel_size(&self) -> (u32, u32) {
        (self.get(GHOSTTY_TERMINAL_DATA_WIDTH_PX), self.get(GHOSTTY_TERMINAL_DATA_HEIGHT_PX))
    }

    pub fn scrollbar(&self) -> Scrollbar {
        let s: GhosttyTerminalScrollbar = self.get(GHOSTTY_TERMINAL_DATA_SCROLLBAR);
        Scrollbar { total: s.total, offset: s.offset, len: s.len }
    }

    pub fn active_screen(&self) -> Screen {
        match self.get::<GhosttyTerminalScreen>(GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN) {
            GHOSTTY_TERMINAL_SCREEN_ALTERNATE => Screen::Alternate,
            _ => Screen::Primary,
        }
    }

    /// The cursor's cell in the active area.
    pub fn cursor(&self) -> Point {
        Point { x: self.get(GHOSTTY_TERMINAL_DATA_CURSOR_X), y: u32::from(self.get::<u16>(GHOSTTY_TERMINAL_DATA_CURSOR_Y)) }
    }

    pub fn cursor_pending_wrap(&self) -> bool {
        self.get(GHOSTTY_TERMINAL_DATA_CURSOR_PENDING_WRAP)
    }

    pub fn cursor_visible(&self) -> bool {
        self.get(GHOSTTY_TERMINAL_DATA_CURSOR_VISIBLE)
    }

    /// The style the next character is printed with.
    pub fn pen(&self) -> Style {
        let mut s = sized_style();
        let _ = self.get_into(GHOSTTY_TERMINAL_DATA_CURSOR_STYLE, &mut s);
        // SAFETY: the library filled it.
        unsafe { Style::from_raw(s) }
    }

    /// Whether the program asked for the mouse (any of modes 9, 1000, 1002, 1003).
    pub fn mouse_tracking(&self) -> bool {
        self.get(GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING)
    }

    pub fn kitty_keyboard_flags(&self) -> u8 {
        self.get(GHOSTTY_TERMINAL_DATA_KITTY_KEYBOARD_FLAGS)
    }

    /// A DEC private mode (`CSI ? n h`); None: unknown.
    pub fn dec_mode(&self, n: u16) -> Option<bool> {
        self.mode(n)
    }

    /// An ANSI mode (`CSI n h`); None: unknown.
    pub fn ansi_mode(&self, n: u16) -> Option<bool> {
        self.mode(n | MODE_ANSI)
    }

    fn mode(&self, mode: u16) -> Option<bool> {
        let mut c = GhosttyTerminalModeConfig { mode, value: false };
        self.get_into(GHOSTTY_TERMINAL_DATA_MODE, &mut c).ok().map(|()| c.value)
    }

    fn string(&self, key: GhosttyTerminalData) -> String {
        let mut s = GhosttyString { ptr: ptr::null(), len: 0 };
        if self.get_into(key, &mut s).is_err() || s.ptr.is_null() || s.len == 0 {
            return String::new();
        }
        // SAFETY: borrowed until the terminal changes; copied before returning.
        String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(s.ptr, s.len) }).into_owned()
    }

    pub fn title(&self) -> String {
        self.string(GHOSTTY_TERMINAL_DATA_TITLE)
    }

    /// The working directory the program reported (OSC 7), as it reported it.
    pub fn pwd(&self) -> String {
        self.string(GHOSTTY_TERMINAL_DATA_PWD)
    }

    fn color(&self, key: GhosttyTerminalData) -> Option<Rgb> {
        let mut c = GhosttyColorRgb::default();
        self.get_into(key, &mut c).ok().map(|()| c.into())
    }

    pub fn foreground(&self) -> Option<Rgb> {
        self.color(GHOSTTY_TERMINAL_DATA_COLOR_FOREGROUND)
    }

    pub fn background(&self) -> Option<Rgb> {
        self.color(GHOSTTY_TERMINAL_DATA_COLOR_BACKGROUND)
    }

    pub fn cursor_color(&self) -> Option<Rgb> {
        self.color(GHOSTTY_TERMINAL_DATA_COLOR_CURSOR)
    }

    pub fn palette(&self) -> [Rgb; 256] {
        let mut p = [GhosttyColorRgb::default(); 256];
        let _ = self.get_into(GHOSTTY_TERMINAL_DATA_COLOR_PALETTE, &mut p);
        p.map(Rgb::from)
    }

    /// The colours that differ from the default ones: the program has set them itself (OSC 4, 10, 11 and 12), and no new
    /// default changes them. (One that it set to just the default isn't among them.)
    pub fn own_colors(&self) -> OwnColors {
        let differs = |key, default| self.color(key).filter(|color| self.color(default) != Some(*color));
        let mut default = [GhosttyColorRgb::default(); 256];
        let _ = self.get_into(GHOSTTY_TERMINAL_DATA_COLOR_PALETTE_DEFAULT, &mut default);
        let both = self.palette().into_iter().zip(default.map(Rgb::from));
        OwnColors {
            foreground: differs(GHOSTTY_TERMINAL_DATA_COLOR_FOREGROUND, GHOSTTY_TERMINAL_DATA_COLOR_FOREGROUND_DEFAULT),
            background: differs(GHOSTTY_TERMINAL_DATA_COLOR_BACKGROUND, GHOSTTY_TERMINAL_DATA_COLOR_BACKGROUND_DEFAULT),
            cursor: differs(GHOSTTY_TERMINAL_DATA_COLOR_CURSOR, GHOSTTY_TERMINAL_DATA_COLOR_CURSOR_DEFAULT),
            palette: both.enumerate().filter(|(_, (own, default))| own != default).map(|(n, (own, _))| (n as u8, own)).collect(),
        }
    }

    /// Whether the parser is between sequences (and between UTF-8 characters).
    pub fn at_ground(&self) -> bool {
        self.get(GHOSTTY_TERMINAL_DATA_VT_GROUND)
    }

    pub fn continuation_max(&self) -> usize {
        self.get(GHOSTTY_TERMINAL_DATA_CONTINUATION_MAX_BYTES)
    }

    /// The scrollback limit in bytes (None: no limit).
    pub fn scrollback_max(&self) -> Option<usize> {
        let mut n = 0;
        self.get_into(GHOSTTY_TERMINAL_DATA_SCROLLBACK_MAX_BYTES, &mut n).ok().map(|()| n)
    }

    // ---- changing ----

    pub fn write(&mut self, bytes: &[u8]) {
        // SAFETY: the slice is valid for the call.
        unsafe { ghostty_terminal_vt_write(self.raw.as_ptr(), bytes.as_ptr(), bytes.len()) };
    }

    /// Resizes the grid (reflowing) and sets the cell's pixel size.
    pub fn resize(&mut self, cols: u16, rows: u16, cell_w: u32, cell_h: u32) -> Result<(), Error> {
        // SAFETY: a live handle.
        check(unsafe { ghostty_terminal_resize(self.raw.as_ptr(), cols, rows, cell_w, cell_h) })
    }

    pub fn reset(&mut self) {
        // SAFETY: a live handle.
        unsafe { ghostty_terminal_reset(self.raw.as_ptr()) };
    }

    /// Sets `key`; `value` must be what the header documents (None: the key's NULL meaning).
    fn set<T>(&mut self, key: GhosttyTerminalOption, value: Option<&T>) {
        // SAFETY: every caller below pairs the key with its documented type; the library copies it.
        unsafe { ghostty_terminal_set(self.raw.as_ptr(), key, value.map_or(ptr::null(), |v| (&raw const *v).cast::<c_void>())) };
    }

    pub fn set_scrollback_max(&mut self, bytes: usize) {
        self.set(GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES, Some(&bytes));
    }

    /// How much of an unfinished sequence is kept, so that a snapshot can be taken inside one. Setting
    /// it drops the sequence being kept now.
    pub fn set_continuation_max(&mut self, bytes: usize) {
        self.set(GHOSTTY_TERMINAL_OPT_CONTINUATION_MAX_BYTES, Some(&bytes));
    }

    pub fn set_dec_mode(&mut self, n: u16, value: bool) {
        self.set(GHOSTTY_TERMINAL_OPT_MODE, Some(&GhosttyTerminalModeConfig { mode: n, value }));
    }

    /// The default colours: what the program sees unless it set its own (OSC 4/10/11/12).
    pub fn set_default_colors(&mut self, fg: Rgb, bg: Rgb, cursor: Rgb, palette: &[Rgb; 256]) {
        self.set(GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND, Some(&GhosttyColorRgb::from(fg)));
        self.set(GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND, Some(&GhosttyColorRgb::from(bg)));
        self.set(GHOSTTY_TERMINAL_OPT_COLOR_CURSOR, Some(&GhosttyColorRgb::from(cursor)));
        self.set(GHOSTTY_TERMINAL_OPT_COLOR_PALETTE, Some(&palette.map(GhosttyColorRgb::from)));
    }

    pub fn kitty_image_limit(&self) -> u64 {
        self.get(GHOSTTY_TERMINAL_DATA_KITTY_IMAGE_STORAGE_LIMIT)
    }

    /// Kitty image storage in bytes (0 turns the protocol off and drops every image).
    pub fn set_kitty_image_limit(&mut self, bytes: u64) {
        self.set(GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_STORAGE_LIMIT, Some(&bytes));
    }

    fn scroll(&mut self, tag: GhosttyTerminalScrollViewportTag, value: GhosttyTerminalScrollViewportValue) {
        // SAFETY: the callers below fill the member the tag names.
        unsafe { ghostty_terminal_scroll_viewport(self.raw.as_ptr(), GhosttyTerminalScrollViewport { tag, value }) };
    }

    /// Scrolls the viewport by rows (negative: up, into the scrollback).
    pub fn scroll_by(&mut self, rows: isize) {
        self.scroll(GHOSTTY_SCROLL_VIEWPORT_DELTA, GhosttyTerminalScrollViewportValue { delta: rows });
    }

    pub fn scroll_to_row(&mut self, row: usize) {
        self.scroll(GHOSTTY_SCROLL_VIEWPORT_ROW, GhosttyTerminalScrollViewportValue { row });
    }

    pub fn scroll_to_bottom(&mut self) {
        self.scroll(GHOSTTY_SCROLL_VIEWPORT_BOTTOM, GhosttyTerminalScrollViewportValue { delta: 0 });
    }

    pub fn scroll_to_top(&mut self) {
        self.scroll(GHOSTTY_SCROLL_VIEWPORT_TOP, GhosttyTerminalScrollViewportValue { delta: 0 });
    }

    /// Scrolls by OSC 133 prompts (negative: to earlier ones).
    pub fn scroll_by_prompts(&mut self, prompts: isize) {
        self.scroll(GHOSTTY_SCROLL_VIEWPORT_DELTA_PROMPT, GhosttyTerminalScrollViewportValue { delta_prompt: prompts });
    }

    // ---- cells ----

    fn grid_ref(&self, space: PointSpace, p: Point) -> Option<GhosttyGridRef> {
        let point = GhosttyPoint { tag: space.tag(), value: GhosttyPointValue { coordinate: GhosttyPointCoordinate { x: p.x, y: p.y } } };
        let mut out = GhosttyGridRef { size: size_of::<GhosttyGridRef>(), ..Default::default() };
        // SAFETY: `out` is a sized struct, filled on success.
        check(unsafe { ghostty_terminal_grid_ref(self.raw.as_ptr(), point, &mut out) }).ok().map(|()| out)
    }

    fn point_of(&self, grid: &GhosttyGridRef, space: PointSpace) -> Option<Point> {
        let mut out = GhosttyPointCoordinate::default();
        // SAFETY: the grid ref was read since the terminal last changed.
        check(unsafe { ghostty_terminal_point_from_grid_ref(self.raw.as_ptr(), grid, space.tag(), &mut out) }).ok().map(|()| Point { x: out.x, y: out.y })
    }

    pub fn cell(&self, space: PointSpace, p: Point) -> Option<GridCell<'_>> {
        let grid = self.grid_ref(space, p)?;
        let mut cell = 0;
        // SAFETY: a fresh grid ref.
        check(unsafe { ghostty_grid_ref_cell(&grid, &mut cell) }).ok()?;
        Some(GridCell { grid, cell, _terminal: core::marker::PhantomData })
    }

    pub fn convert(&self, from: PointSpace, p: Point, to: PointSpace) -> Option<Point> {
        self.point_of(&self.grid_ref(from, p)?, to)
    }

    /// Keeps a cell on its text; give it back with [`Terminal::untrack`].
    pub fn track(&mut self, space: PointSpace, p: Point) -> Option<TrackedCell> {
        let point = GhosttyPoint { tag: space.tag(), value: GhosttyPointValue { coordinate: GhosttyPointCoordinate { x: p.x, y: p.y } } };
        // SAFETY: a live handle.
        let t = create(|out| unsafe { ghostty_terminal_grid_ref_track(self.raw.as_ptr(), point, out) }).ok()?;
        let id = self.next_tracked;
        self.next_tracked += 1;
        self.tracked.push((id, t));
        Some(TrackedCell(id))
    }

    /// Where a tracked cell is now (None: its row is gone).
    pub fn tracked(&self, t: &TrackedCell, space: PointSpace) -> Option<Point> {
        let (_, raw) = self.tracked.iter().find(|(id, _)| *id == t.0)?;
        let mut out = GhosttyPointCoordinate::default();
        // SAFETY: the handle lives in `tracked`.
        check(unsafe { ghostty_tracked_grid_ref_point(raw.as_ptr(), space.tag(), &mut out) }).ok().map(|()| Point { x: out.x, y: out.y })
    }

    pub fn untrack(&mut self, t: TrackedCell) {
        if let Some(i) = self.tracked.iter().position(|(id, _)| *id == t.0) {
            let (_, raw) = self.tracked.swap_remove(i);
            // SAFETY: removed from the list, so freed once.
            unsafe { ghostty_tracked_grid_ref_free(raw.as_ptr()) };
        }
    }

    // ---- selection ----

    fn raw_selection(&self) -> Option<GhosttySelection> {
        let mut s = GhosttySelection { size: size_of::<GhosttySelection>(), ..Default::default() };
        self.get_into(GHOSTTY_TERMINAL_DATA_SELECTION, &mut s).ok().map(|()| s)
    }

    /// The selection's two ends in screen rows, as they were set (the first may be the later one).
    pub fn selection(&self) -> Option<(Point, Point)> {
        let s = self.raw_selection()?;
        Some((self.point_of(&s.start, PointSpace::Screen)?, self.point_of(&s.end, PointSpace::Screen)?))
    }

    /// Selects from `a` to `b` (screen rows, both included). False: a cell that is not there.
    pub fn select(&mut self, a: Point, b: Point) -> bool {
        let (Some(start), Some(end)) = (self.grid_ref(PointSpace::Screen, a), self.grid_ref(PointSpace::Screen, b)) else { return false };
        self.set(GHOSTTY_TERMINAL_OPT_SELECTION, Some(&GhosttySelection { size: size_of::<GhosttySelection>(), start, end, rectangle: false }));
        true
    }

    pub fn clear_selection(&mut self) {
        self.set::<GhosttySelection>(GHOSTTY_TERMINAL_OPT_SELECTION, None);
    }

    /// The selected text: soft-wrapped rows joined, trailing blanks trimmed ("" none).
    pub fn selection_text(&self) -> String {
        let Some(sel) = self.raw_selection() else { return String::new() };
        let options =
            GhosttyTerminalSelectionFormatOptions { size: size_of::<GhosttyTerminalSelectionFormatOptions>(), emit: GHOSTTY_FORMATTER_FORMAT_PLAIN, unwrap: true, trim: true, selection: &sel };
        // SAFETY: `sel` outlives the call; the buffer is the default allocator's.
        let bytes = unsafe { take_buffer(|p, n| ghostty_terminal_selection_format_alloc(self.raw.as_ptr(), ptr::null(), options, p, n)) };
        bytes.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
    }

    // ---- text out ----

    /// Every row's text (scrollback first), one line a row, nothing trimmed.
    pub fn plain_text(&self) -> Result<Vec<u8>, Error> {
        self.format(GhosttyFormatterTerminalOptions { emit: GHOSTTY_FORMATTER_FORMAT_PLAIN, ..formatter_options() })
    }

    /// The same with soft-wrapped rows joined: what the program wrote, however wide the terminal is.
    pub fn unwrapped_text(&self) -> Result<Vec<u8>, Error> {
        self.format(GhosttyFormatterTerminalOptions { emit: GHOSTTY_FORMATTER_FORMAT_PLAIN, unwrap: true, ..formatter_options() })
    }

    /// The terminal as escape sequences: the grid, the pen, modes, margins, tab stops, colours.
    /// Not exact (a snapshot is): docs/plans/background-core.md §5.5.
    pub fn vt_replay(&self) -> Result<Vec<u8>, Error> {
        self.format(replay_options())
    }

    /// Whether the library's text joins rows that aren't one line, or that don't look the same once they are drawn as one. From
    /// `rows_back` rows above the active area on, and in the line that goes on there.
    ///
    /// They aren't one where a row wrapped, and its rest was erased or moved away since, or where a row is the rest of one that
    /// is gone. A row that wrapped can end before the last column, or be empty, once its terminal got narrower. And whoever draws
    /// a line at the bottom of the screen gets each new row in the background of its letters, but not one who drew it further up.
    /// What is below or in such a line stands in another place in a terminal that is drawn from the text, or does with another
    /// number of columns.
    pub fn has_torn_lines(&self, rows_back: usize) -> bool {
        /// A line of more rows than this isn't looked at.
        const LINE_MAX: u32 = 1000;
        let last = self.cols() - 1;
        let cell = |x, y| self.cell(PointSpace::Screen, Point { x, y });
        let has_text = |cell: &GridCell| cell.codepoint().is_some();
        let is_whole = |y: u32, above: &GridCell, rest: &GridCell| {
            let is_full = cell(last, y - 1).is_some_and(|end| match end.wide() {
                Wide::SpacerHead => rest.wide() == Wide::Wide && (0..last).any(|x| cell(x, y - 1).is_some_and(|cell| has_text(&cell))),
                Wide::SpacerTail => true,
                Wide::Narrow | Wide::Wide => has_text(&end),
            });
            let is_filled = |end: GridCell| has_text(&end) || end.wide() != Wide::Narrow || end.style().bg != StyleColor::None;
            above.row_wraps() && is_full && has_text(rest) && (rest.style().bg == StyleColor::None || cell(last, y).is_some_and(is_filled))
        };
        let is_torn = |y: u32| {
            let (Some(above), Some(rest)) = (cell(0, y - 1), cell(0, y)) else { return false };
            (above.row_wraps() || rest.row_continues()) && !(rest.row_continues() && is_whole(y, &above, &rest))
        };
        let from = self.scrollback_rows().saturating_sub(rows_back).max(1) as u32;
        let begins = (1..=from).rev().take(LINE_MAX as usize).find(|y| !cell(0, y - 1).is_some_and(|above| above.row_wraps()));
        begins.or((from < LINE_MAX).then_some(1)).is_none_or(|first| (first..self.total_rows() as u32).any(is_torn))
    }
    /// The same from `rows_back` rows above the active area on, added to `out`, and without the colours ([`Self::own_colors`]).
    /// False: it takes more than `most` bytes, and nothing was added.
    ///
    /// If there are torn lines in the active area ([`Self::has_torn_lines`]), no row is joined with the next, and that they were
    /// one line is lost. (One that is further up only looks a little otherwise there.)
    pub fn vt_replay_into(&self, rows_back: usize, out: &mut Vec<u8>, most: usize) -> Result<bool, Error> {
        let first = Point { x: 0, y: self.scrollback_rows().saturating_sub(rows_back) as u32 };
        let last = Point { x: self.cols() - 1, y: self.total_rows() as u32 - 1 };
        let [start, end] = [first, last].map(|point| self.grid_ref(PointSpace::Screen, point));
        let selection = GhosttySelection { size: size_of::<GhosttySelection>(), start: start.ok_or(Error::InvalidValue)?, end: end.ok_or(Error::InvalidValue)?, rectangle: false };
        let mut options = replay_options();
        options.extra.palette = false;
        options.unwrap = !self.has_torn_lines(0);
        options.selection = &raw const selection;
        // SAFETY: the formatter is made, used and freed while the terminal is borrowed, and `selection` outlives it.
        unsafe {
            let f = create(|p| ghostty_formatter_terminal_new(ptr::null(), p, self.raw.as_ptr(), options))?;
            let done = write_into(out, most, |writer| ghostty_formatter_format(f.as_ptr(), writer));
            ghostty_formatter_free(f.as_ptr());
            done
        }
    }

    fn format(&self, options: GhosttyFormatterTerminalOptions) -> Result<Vec<u8>, Error> {
        // SAFETY: the formatter is made, used and freed while the terminal is borrowed.
        unsafe {
            let f = create(|p| ghostty_formatter_terminal_new(ptr::null(), p, self.raw.as_ptr(), options))?;
            let out = take_buffer(|p, n| ghostty_formatter_format_alloc(f.as_ptr(), ptr::null(), p, n));
            ghostty_formatter_free(f.as_ptr());
            out
        }
    }

    /// The unfinished sequence the parser is in (empty at ground).
    pub fn continuation(&self) -> Result<Vec<u8>, Error> {
        // SAFETY: a live handle; the default allocator's buffer.
        unsafe { take_buffer(|p, n| ghostty_terminal_continuation_alloc(self.raw.as_ptr(), ptr::null(), p, n)) }
    }

    // ---- snapshots (GHOSTSNP) ----

    /// The whole terminal as GHOSTSNP bytes. [`Error::InvalidValue`]: inside a sequence longer than
    /// [`Terminal::continuation_max`].
    pub fn snapshot(&self) -> Result<Vec<u8>, Error> {
        // SAFETY: as in continuation.
        unsafe { take_buffer(|p, n| ghostty_snapshot_encode_alloc(self.raw.as_ptr(), ptr::null(), p, n)) }
    }

    /// The same, added to `out`. False: it takes more than `most` bytes, and nothing was added.
    pub fn snapshot_into(&self, out: &mut Vec<u8>, most: usize) -> Result<bool, Error> {
        // SAFETY: a live terminal, borrowed for the call.
        write_into(out, most, |writer| unsafe { ghostty_snapshot_encode(self.raw.as_ptr(), writer) })
    }

    /// Where the program has put the cursor away on the screen that is shown (`ESC 7`), if it has. The library says so in a
    /// snapshot and nowhere else. It stands in the SCREEN record, right before the pages of that screen, so no more is made.
    pub fn saved_cursor(&self) -> Option<Point> {
        const VERSION: [u8; 2] = [1, 0];
        const SCREEN: [u8; 2] = [2, 0];
        /// Of a SCREEN's payload: whether there is one, and where it stands.
        const HAS_SAVED: usize = 52;
        struct Reader {
            bytes: Vec<u8>,
            /// Where the next record begins.
            at: usize,
            screen: u16,
            found: Option<Point>,
        }
        impl Reader {
            /// False: it is found, or never will be.
            fn goes_on(&mut self) -> bool {
                let number = |at: usize| u16::from_le_bytes([self.bytes[at], self.bytes[at + 1]]);
                loop {
                    if self.bytes.len() < self.at + 10 {
                        return true;
                    }
                    let payload = self.at + 10;
                    let end = payload + (usize::from(number(self.at + 2)) | usize::from(number(self.at + 4)) << 16);
                    if self.bytes.len() < end {
                        return true;
                    }
                    if self.bytes[self.at..][..2] == SCREEN && number(payload) == self.screen {
                        let saved = payload + HAS_SAVED + 1;
                        self.found = (self.bytes[8..10] == VERSION && self.bytes[saved - 1] != 0).then(|| Point { x: number(saved), y: number(saved + 2).into() });
                        return false;
                    }
                    self.at = end;
                }
            }
        }
        unsafe extern "C" fn take(reader: *mut c_void, data: *const u8, len: usize) -> bool {
            // SAFETY: what is given with this function below, for as long as the library writes.
            let reader = unsafe { &mut *reader.cast::<Reader>() };
            if len > 0 {
                // SAFETY: the library lends these bytes for the call.
                reader.bytes.extend_from_slice(unsafe { std::slice::from_raw_parts(data, len) });
            }
            reader.goes_on()
        }
        let mut reader = Reader { bytes: Vec::new(), at: 10, screen: u16::from(self.active_screen() == Screen::Alternate), found: None };
        // SAFETY: a live terminal, borrowed for the call. (That it was stopped is an error, and was meant.)
        let _ = unsafe { ghostty_snapshot_encode(self.raw.as_ptr(), GhosttyWriter { write: Some(take), userdata: (&raw mut reader).cast() }) };
        reader.found
    }

    /// Rebuilds a terminal from GHOSTSNP bytes up to its READY point: the screen, the modes and the
    /// unfinished sequence are there, so it can be drawn and written to. Its scrollback comes with
    /// [`Terminal::restore_history`]. The terminal keeps tracking sequences up to `continuation_max`.
    pub fn restore(bytes: Vec<u8>, continuation_max: usize) -> Result<Self, Error> {
        crate::kitty::seal_png_decoder();
        let bytes = bytes.into_boxed_slice();
        // SAFETY: the decoder reads `bytes`, which History keeps in place until the decoder is freed.
        unsafe {
            let decoder = create(|p| ghostty_snapshot_decoder_new_buf(ptr::null(), p, bytes.as_ptr(), bytes.len()))?;
            let history = History { decoder, _bytes: bytes };
            let yes = true;
            check(ghostty_snapshot_decoder_set(decoder.as_ptr(), GHOSTTY_SNAPSHOT_DECODER_OPT_MAX_CONTINUATION_BYTES, (&raw const continuation_max).cast()))?;
            check(ghostty_snapshot_decoder_set(decoder.as_ptr(), GHOSTTY_SNAPSHOT_DECODER_OPT_RETAIN_CONTINUATION, (&raw const yes).cast()))?;
            check(ghostty_snapshot_decoder_set(decoder.as_ptr(), GHOSTTY_SNAPSHOT_DECODER_OPT_COMPRESS_HISTORY, (&raw const yes).cast()))?;
            let raw = create(|p| ghostty_snapshot_decoder_ready(decoder.as_ptr(), p))?;
            let mut terminal = Self::from_raw(raw);
            terminal.history = Some(history);
            Ok(terminal)
        }
    }

    /// Whether scrollback (or images) of the snapshot are still to be restored.
    pub fn restoring(&self) -> bool {
        self.history.is_some()
    }

    /// Restores one page of scrollback or one image. Ok(false): the snapshot is complete and every
    /// byte of it was used. After an error the terminal stays usable, with what it has.
    pub fn restore_history(&mut self) -> Result<bool, Error> {
        let Some(h) = &self.history else { return Ok(false) };
        // SAFETY: the terminal the decoder writes to is this one, alive and not borrowed.
        let end = match check(unsafe { ghostty_snapshot_decoder_next(h.decoder.as_ptr()) }) {
            Ok(()) => return Ok(true),
            Err(Error::NoValue) if h.whole() => Ok(false),
            Err(Error::NoValue) => Err(Error::InvalidValue), // bytes after the snapshot
            Err(e) => Err(e),
        };
        self.history = None;
        end
    }

    // ---- the library's search ----

    /// Every match of `needle` on the active screen, newest first (screen rows): byte-exact, except
    /// that ASCII letters match in any case.
    pub fn native_search(&mut self, needle: &str) -> Result<Vec<NativeMatch>, Error> {
        struct Search(NonNull<GhosttySearchImpl>);
        impl Drop for Search {
            fn drop(&mut self) {
                // SAFETY: made below, freed once, its terminal still borrowed.
                unsafe { ghostty_search_free(self.0.as_ptr()) };
            }
        }
        // SAFETY: the search and what it returns are used and freed while the terminal is borrowed.
        unsafe {
            let search = Search(create(|p| ghostty_search_new(ptr::null(), p, self.raw.as_ptr()))?);
            let s = GhosttyString { ptr: needle.as_ptr(), len: needle.len() };
            check(ghostty_search_set(search.0.as_ptr(), GHOSTTY_SEARCH_OPT_NEEDLE, (&raw const s).cast()))?;
            check(ghostty_search_run(search.0.as_ptr()))?;
            let mut total = 0usize;
            check(ghostty_search_get(search.0.as_ptr(), GHOSTTY_SEARCH_DATA_TOTAL_MATCHES, (&raw mut total).cast()))?;
            let mut found = vec![GhosttySelection { size: size_of::<GhosttySelection>(), ..Default::default() }; total];
            let mut buf = GhosttySelectionBuffer { ptr: found.as_mut_ptr(), cap: found.len(), len: 0 };
            check(ghostty_search_get(search.0.as_ptr(), GHOSTTY_SEARCH_DATA_MATCHES, (&raw mut buf).cast()))?;
            found.truncate(buf.len);
            Ok(found.iter().filter_map(|m| Some(NativeMatch { start: self.point_of(&m.start, PointSpace::Screen)?, end: self.point_of(&m.end, PointSpace::Screen)? })).collect())
        }
    }
}

fn formatter_options() -> GhosttyFormatterTerminalOptions {
    GhosttyFormatterTerminalOptions {
        size: size_of::<GhosttyFormatterTerminalOptions>(),
        extra: GhosttyFormatterTerminalExtra {
            size: size_of::<GhosttyFormatterTerminalExtra>(),
            screen: GhosttyFormatterScreenExtra { size: size_of::<GhosttyFormatterScreenExtra>(), ..Default::default() },
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Everything of a terminal that text can say.
fn replay_options() -> GhosttyFormatterTerminalOptions {
    let mut o = GhosttyFormatterTerminalOptions { emit: GHOSTTY_FORMATTER_FORMAT_VT, unwrap: true, ..formatter_options() };
    let e = &mut o.extra;
    (e.palette, e.modes, e.scrolling_region, e.tabstops, e.pwd, e.keyboard) = (true, true, true, true, true, true);
    let s = &mut o.extra.screen;
    (s.cursor, s.style, s.hyperlink, s.protection, s.kitty_keyboard, s.charsets) = (true, true, true, true, true, true);
    o
}

/// Runs a function that writes, and adds at most `most` bytes to `out`. It is stopped at the first byte too many: then nothing
/// is added, and the answer is false.
fn write_into(out: &mut Vec<u8>, most: usize, write: impl FnOnce(GhosttyWriter) -> GhosttyResult) -> Result<bool, Error> {
    struct Room<'a> {
        out: &'a mut Vec<u8>,
        left: usize,
        is_full: bool,
    }
    unsafe extern "C" fn take(room: *mut c_void, data: *const u8, len: usize) -> bool {
        // SAFETY: what is given with this function below, for as long as `write` runs.
        let room = unsafe { &mut *room.cast::<Room<'_>>() };
        room.is_full |= len > room.left;
        if !room.is_full && len > 0 {
            // SAFETY: the library lends these bytes for the call.
            room.out.extend_from_slice(unsafe { std::slice::from_raw_parts(data, len) });
            room.left -= len;
        }
        !room.is_full
    }
    let begin = out.len();
    let mut room = Room { out, left: most, is_full: false };
    let result = write(GhosttyWriter { write: Some(take), userdata: (&raw mut room).cast() });
    let is_full = room.is_full;
    if is_full || result != GHOSTTY_SUCCESS {
        out.truncate(begin);
    }
    if is_full { Ok(false) } else { check(result).map(|()| true) }
}

/// Runs an `*_alloc` function with the default allocator, and takes its buffer as a Vec.
///
/// # Safety
/// `f` must fill the pointer and length from the library's default allocator on success.
unsafe fn take_buffer(f: impl FnOnce(*mut *mut u8, *mut usize) -> GhosttyResult) -> Result<Vec<u8>, Error> {
    let (mut p, mut n) = (ptr::null_mut(), 0);
    check(f(&mut p, &mut n))?;
    if p.is_null() {
        return Ok(Vec::new());
    }
    // SAFETY: n bytes at p, ours to free with the same (default) allocator.
    unsafe {
        let out = std::slice::from_raw_parts(p, n).to_vec();
        ghostty_free(ptr::null(), p, n);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// How often a decoder was asked where it is.
        pub(super) static OFFSETS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// A decoder that failed is freed and nothing else: it is not even asked how far it came.
    #[test]
    fn a_failed_decoder_is_only_freed() {
        let mut t = Terminal::new(20, 5).unwrap();
        t.set_scrollback_max(1 << 24); // more than one page
        for i in 0..20_000 {
            t.write(format!("row {i}\r\n").as_bytes());
        }
        let good = t.snapshot().unwrap();
        let finish = |bytes: &[u8]| {
            OFFSETS_READ.set(0);
            let mut t = Terminal::restore(bytes.to_vec(), 0).expect("ready");
            let end = loop {
                match t.restore_history() {
                    Ok(true) => {}
                    end => break end,
                }
            };
            assert!(!t.restoring());
            t.write(b"still usable");
            assert!(String::from_utf8(t.plain_text().unwrap()).unwrap().contains("still usable"));
            assert_eq!(t.restore_history(), Ok(false), "nothing left to ask");
            (end, OFFSETS_READ.get())
        };
        assert_eq!(finish(&good), (Ok(false), 1));
        // cut after READY, in its history
        for cut in [40, good.len() / 4] {
            let (end, offsets) = finish(&good[..good.len() - cut]);
            assert!(end.is_err(), "{end:?}");
            assert_eq!(offsets, 0);
        }
    }
}
