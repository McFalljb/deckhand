//! What to draw: a render state is a copy of the viewport, updated from the terminal by difference.

use core::ptr::{self, NonNull};

use crate::kitty::{ImageLayer, ImagePlacement};
use crate::raw::*;
use crate::terminal::{Error, Rgb, Style, StyleColor, Terminal, Wide, check, create, packed_get, sized_style};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dirty {
    /// nothing to draw again
    Clean,
    /// the rows marked dirty
    Rows,
    /// everything (a resize, a screen switch, new colours)
    All,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Block,
    Bar,
    Underline,
    Hollow,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    /// column and viewport row (None: scrolled out of the viewport)
    pub at: Option<(u16, u16)>,
    /// on the second cell of a wide character
    pub wide_tail: bool,
    /// the program shows it (DEC mode 25)
    pub visible: bool,
    pub blinking: bool,
    pub password_input: bool,
    pub shape: CursorShape,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Colors {
    pub foreground: Rgb,
    pub background: Rgb,
    /// None: the program and the theme set none
    pub cursor: Option<Rgb>,
    pub palette: [Rgb; 256],
}

impl Colors {
    pub fn resolve(&self, c: StyleColor) -> Option<Rgb> {
        match c {
            StyleColor::None => None,
            StyleColor::Palette(i) => Some(self.palette[usize::from(i)]),
            StyleColor::Rgb(c) => Some(c),
        }
    }
}

/// One cell to draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    /// the first codepoint ('\0': an empty cell); a longer grapheme is in [`Row::clusters`]
    pub ch: char,
    pub wide: Wide,
    pub hyperlink: bool,
    /// a cell erased with a colour has it as its style's background
    pub style: Style,
}

/// The cells of one row. Reused from row to row: [`RowRef::read`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// columns whose grapheme has more than one codepoint, with all of it, by column
    pub clusters: Vec<(u16, String)>,
}

/// A row of the viewport, its cells not read yet: [`RenderState::rows`].
pub struct RowRef<'a> {
    state: &'a RenderState,
    /// viewport row
    pub y: i32,
    /// stays with the row while it scrolls; a row changed in place keeps it and is dirty
    pub id: [u64; 2],
    pub dirty: bool,
    /// selected columns, both included
    pub selection: Option<(u16, u16)>,
}

impl RowRef<'_> {
    /// Reads the row's cells, over what `out` had.
    pub fn read(&self, out: &mut Row) {
        // SAFETY: the iterator is on this row while the visitor of RenderState::rows has it.
        unsafe { self.state.read_row(out) }
    }
}

impl Row {
    /// Appends the text of cell `x` (nothing for an empty one).
    pub fn push_text(&self, x: usize, out: &mut String) {
        match self.clusters.binary_search_by_key(&x, |(c, _)| usize::from(*c)) {
            Ok(i) => out.push_str(&self.clusters[i].1),
            Err(_) => out.extend(self.cells.get(x).map(|c| c.ch).filter(|c| *c != '\0')),
        }
    }
}

pub struct RenderState {
    raw: NonNull<GhosttyRenderStateImpl>,
    rows: NonNull<GhosttyRenderStateRowIteratorImpl>,
    cells: NonNull<GhosttyRenderStateRowCellsImpl>,
    images: NonNull<GhosttyRenderStateImageIteratorImpl>,
}

// SAFETY: four handles that only refer to each other; no thread-local state.
unsafe impl Send for RenderState {}

impl Drop for RenderState {
    fn drop(&mut self) {
        // SAFETY: each made in new and freed once, the iterators before the state they read.
        unsafe {
            ghostty_render_state_image_iterator_free(self.images.as_ptr());
            ghostty_render_state_row_cells_free(self.cells.as_ptr());
            ghostty_render_state_row_iterator_free(self.rows.as_ptr());
            ghostty_render_state_free(self.raw.as_ptr());
        }
    }
}

impl RenderState {
    pub fn new() -> Result<Self, Error> {
        // SAFETY: null allocators are the default one; on a failure the handles made before it are freed.
        unsafe {
            let raw = create(|p| ghostty_render_state_new(ptr::null(), p))?;
            let rows = create(|p| ghostty_render_state_row_iterator_new(ptr::null(), p)).inspect_err(|_| ghostty_render_state_free(raw.as_ptr()))?;
            let cells = create(|p| ghostty_render_state_row_cells_new(ptr::null(), p)).inspect_err(|_| {
                ghostty_render_state_row_iterator_free(rows.as_ptr());
                ghostty_render_state_free(raw.as_ptr());
            })?;
            let images = create(|p| ghostty_render_state_image_iterator_new(ptr::null(), p)).inspect_err(|_| {
                ghostty_render_state_row_cells_free(cells.as_ptr());
                ghostty_render_state_row_iterator_free(rows.as_ptr());
                ghostty_render_state_free(raw.as_ptr());
            })?;
            Ok(Self { raw, rows, cells, images })
        }
    }

    /// Takes over what changed in the terminal, clearing the terminal's own dirty marks. This state's
    /// marks add up until [`RenderState::clean`].
    pub fn update(&mut self, terminal: &mut Terminal) -> Result<(), Error> {
        // SAFETY: both live and exclusively borrowed.
        check(unsafe { ghostty_render_state_update(self.raw.as_ptr(), terminal.as_raw()) })
    }

    /// The frame was drawn: nothing is dirty until the next change.
    pub fn clean(&mut self) {
        // SAFETY: a live handle.
        unsafe { ghostty_render_state_clean(self.raw.as_ptr()) };
    }

    fn get_into<T>(&self, key: GhosttyRenderStateData, out: &mut T) -> Result<(), Error> {
        // SAFETY: every caller below pairs the key with its documented type.
        check(unsafe { ghostty_render_state_get(self.raw.as_ptr(), key, (&raw mut *out).cast()) })
    }

    pub fn dirty(&self) -> Dirty {
        let mut d = GHOSTTY_RENDER_STATE_DIRTY_FULL;
        let _ = self.get_into(GHOSTTY_RENDER_STATE_DATA_DIRTY, &mut d);
        match d {
            GHOSTTY_RENDER_STATE_DIRTY_FALSE => Dirty::Clean,
            GHOSTTY_RENDER_STATE_DIRTY_PARTIAL => Dirty::Rows,
            _ => Dirty::All,
        }
    }

    pub fn size(&self) -> (u16, u16) {
        let (mut cols, mut rows) = (0u16, 0u16);
        let _ = self.get_into(GHOSTTY_RENDER_STATE_DATA_COLS, &mut cols);
        let _ = self.get_into(GHOSTTY_RENDER_STATE_DATA_ROWS, &mut rows);
        (cols, rows)
    }

    pub fn colors(&self) -> Colors {
        let mut c = GhosttyRenderStateColors { size: size_of::<GhosttyRenderStateColors>(), ..Default::default() };
        let _ = self.get_into(GHOSTTY_RENDER_STATE_DATA_COLORS, &mut c);
        Colors { foreground: c.foreground.into(), background: c.background.into(), cursor: c.cursor_has_value.then(|| c.cursor.into()), palette: c.palette.map(Rgb::from) }
    }

    pub fn cursor(&self) -> Cursor {
        let mut c = GhosttyRenderStateCursor { size: size_of::<GhosttyRenderStateCursor>(), ..Default::default() };
        let _ = self.get_into(GHOSTTY_RENDER_STATE_DATA_CURSOR, &mut c);
        Cursor {
            at: c.viewport_has_value.then_some((c.viewport_x, c.viewport_y)),
            wide_tail: c.wide_tail,
            visible: c.visible,
            blinking: c.blinking,
            password_input: c.password_input,
            shape: match c.visual_style {
                GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_BAR => CursorShape::Bar,
                GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_UNDERLINE => CursorShape::Underline,
                GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_BLOCK_HOLLOW => CursorShape::Hollow,
                _ => CursorShape::Block,
            },
        }
    }

    /// Visits the viewport's rows from the top. A row's cells cost the most: read them only for a row
    /// that is dirty or not known by its id. (Marks stay until [`RenderState::clean`].)
    pub fn rows(&mut self, mut f: impl FnMut(&RowRef<'_>)) {
        let mut it = self.rows.as_ptr();
        // SAFETY: the iterator reads this state, which is not updated while it runs; each key with its
        // documented type.
        unsafe {
            if ghostty_render_state_get(self.raw.as_ptr(), GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, (&raw mut it).cast()) != GHOSTTY_SUCCESS {
                return;
            }
            while ghostty_render_state_row_iterator_next(it) {
                let mut row = RowRef { state: self, y: 0, id: [0; 2], dirty: true, selection: None };
                let mut id = GhosttyRenderStateRowId::default();
                let mut sel = GhosttyRenderStateRowSelection { size: size_of::<GhosttyRenderStateRowSelection>(), ..Default::default() };
                ghostty_render_state_row_get(it, GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY, (&raw mut row.dirty).cast());
                ghostty_render_state_row_get(it, GHOSTTY_RENDER_STATE_ROW_DATA_VIEWPORT_Y, (&raw mut row.y).cast());
                ghostty_render_state_row_get(it, GHOSTTY_RENDER_STATE_ROW_DATA_ID, (&raw mut id).cast());
                if ghostty_render_state_row_get(it, GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION, (&raw mut sel).cast()) == GHOSTTY_SUCCESS {
                    row.selection = Some((sel.start_x, sel.end_x));
                }
                row.id = id.bits;
                f(&row);
            }
        }
    }

    /// # Safety
    /// The row iterator must be on a row.
    unsafe fn read_row(&self, row: &mut Row) {
        let it = self.rows.as_ptr();
        row.cells.clear();
        row.clusters.clear();
        let mut raw = GhosttyCellsView { ptr: ptr::null(), len: 0 };
        let mut cells = self.cells.as_ptr();
        // SAFETY: each key with its documented type; the views are used before the state changes.
        let raw = unsafe {
            ghostty_render_state_row_get(it, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, (&raw mut cells).cast());
            ghostty_render_state_row_get(it, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW, (&raw mut raw).cast());
            if raw.ptr.is_null() { &[][..] } else { std::slice::from_raw_parts(raw.ptr, raw.len) }
        };
        // Cells of one style come in runs: ask for each style once.
        let mut last: Option<(u16, Style)> = None;
        for (x, &cell) in raw.iter().enumerate() {
            let mut out = Cell::default();
            if cell != 0 {
                let x = x as u16;
                out.wide = Wide::of(packed_get!(ghostty_cell_get, cell, GHOSTTY_CELL_DATA_WIDE, GhosttyCellWide));
                out.hyperlink = packed_get!(ghostty_cell_get, cell, GHOSTTY_CELL_DATA_HAS_HYPERLINK, bool);
                if packed_get!(ghostty_cell_get, cell, GHOSTTY_CELL_DATA_HAS_STYLING, bool) {
                    let id = packed_get!(ghostty_cell_get, cell, GHOSTTY_CELL_DATA_STYLE_ID, u16);
                    out.style = match last {
                        Some((l, style)) if l == id => style,
                        _ => {
                            let mut s = sized_style();
                            // SAFETY: the column is in the row; the style is a sized struct, which the library fills.
                            unsafe {
                                ghostty_render_state_row_cells_select(cells, x);
                                ghostty_render_state_row_cells_get(cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, (&raw mut s).cast());
                                Style::from_raw(s)
                            }
                        }
                    };
                    last = Some((id, out.style));
                }
                match packed_get!(ghostty_cell_get, cell, GHOSTTY_CELL_DATA_CONTENT_TAG, GhosttyCellContentTag) {
                    GHOSTTY_CELL_CONTENT_BG_COLOR_PALETTE => out.style.bg = StyleColor::Palette(packed_get!(ghostty_cell_get, cell, GHOSTTY_CELL_DATA_COLOR_PALETTE, u8)),
                    GHOSTTY_CELL_CONTENT_BG_COLOR_RGB => out.style.bg = StyleColor::Rgb(packed_get!(ghostty_cell_get, cell, GHOSTTY_CELL_DATA_COLOR_RGB, GhosttyColorRgb).into()),
                    tag => {
                        out.ch = char::from_u32(packed_get!(ghostty_cell_get, cell, GHOSTTY_CELL_DATA_CODEPOINT, u32)).unwrap_or('\u{fffd}');
                        if tag == GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME {
                            row.clusters.push((x, self.grapheme(x)));
                        }
                    }
                }
            }
            row.cells.push(out);
        }
    }

    fn grapheme(&self, x: u16) -> String {
        let cells = self.cells.as_ptr();
        let mut n = 0u32;
        // SAFETY: called from read_row, whose cells these are; the buffer has the length asked for.
        unsafe {
            ghostty_render_state_row_cells_select(cells, x);
            ghostty_render_state_row_cells_get(cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_LEN, (&raw mut n).cast());
            let mut buf = vec![0u32; n as usize];
            ghostty_render_state_row_cells_get(cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF, buf.as_mut_ptr().cast());
            buf.into_iter().map(|c| char::from_u32(c).unwrap_or('\u{fffd}')).collect()
        }
    }

    // ---- images ----

    /// Changes whenever [`RenderState::images`] would answer differently (only compare for equality).
    pub fn images_generation(&self) -> u64 {
        let mut n = 0u64;
        let _ = self.get_into(GHOSTTY_RENDER_STATE_DATA_IMAGE_PLACEMENTS_GENERATION, &mut n);
        n
    }

    /// The images in the viewport, in drawing order (layer, then z).
    pub fn images(&mut self) -> Vec<ImagePlacement> {
        let mut it = self.images.as_ptr();
        let mut out = Vec::new();
        // SAFETY: as in rows; each key below with its documented type.
        unsafe {
            if ghostty_render_state_get(self.raw.as_ptr(), GHOSTTY_RENDER_STATE_DATA_IMAGE_ITERATOR, (&raw mut it).cast()) != GHOSTTY_SUCCESS {
                return out;
            }
            while ghostty_render_state_image_iterator_next(it) {
                let get_u32 = |key| {
                    let mut v = 0u32;
                    ghostty_render_state_image_get(it, key, (&raw mut v).cast());
                    v
                };
                let get_i32 = |key| {
                    let mut v = 0i32;
                    ghostty_render_state_image_get(it, key, (&raw mut v).cast());
                    v
                };
                if get_i32(GHOSTTY_RENDER_STATE_IMAGE_DATA_PROTOCOL) != GHOSTTY_IMAGE_PROTOCOL_KITTY {
                    continue;
                }
                let mut generation = 0u64;
                ghostty_render_state_image_get(it, GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_GENERATION, (&raw mut generation).cast());
                out.push(ImagePlacement {
                    image_id: get_u32(GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_ID),
                    generation,
                    layer: match get_i32(GHOSTTY_RENDER_STATE_IMAGE_DATA_LAYER) {
                        GHOSTTY_RENDER_STATE_IMAGE_LAYER_BELOW_BACKGROUND => ImageLayer::BelowBackground,
                        GHOSTTY_RENDER_STATE_IMAGE_LAYER_BELOW_TEXT => ImageLayer::BelowText,
                        _ => ImageLayer::AboveText,
                    },
                    z: get_i32(GHOSTTY_RENDER_STATE_IMAGE_DATA_Z),
                    col: get_i32(GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_COL),
                    row: get_i32(GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_ROW),
                    offset: (get_u32(GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_X), get_u32(GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_Y)),
                    size: (get_u32(GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_WIDTH), get_u32(GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_HEIGHT)),
                    source: [
                        get_u32(GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_X),
                        get_u32(GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_Y),
                        get_u32(GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_WIDTH),
                        get_u32(GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_HEIGHT),
                    ],
                });
            }
        }
        out.sort_by_key(|p| (p.layer, p.z));
        out
    }
}
