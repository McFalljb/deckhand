//! How large the panes on the screen are, for the core: a program starts at the size of its pane, and so the core has to have
//! heard that before.
//!
//! [`PaneSizes::laid_out`] after each draw that moved a pane, and at another font or scale; [`PaneSizes::link_began`] with each
//! new link. What these make new, [`PaneSizes::to_tell`] gives, for `Session::panes`.

use deckhand_protocol::command::desk::StartSize;
use deckhand_protocol::frame::Grid;
use deckhand_protocol::id::PaneId;
use deckhand_protocol::limits::{COLUMNS_MAX, ROWS_MAX};
use deckhand_protocol::message::{PaneRoom, PaneSize, Panes};
use deckhand_protocol::view::{PaneNode, SessionPanes};
use deckhand_terminal::grid::Metrics;
use gpui_kit::{Pixels, Size};

pub struct PaneSizes {
    now: Panes,
    /// What the core of this link knows. Of a new link: nothing.
    told: Panes,
}

const NONE: Panes = Panes { panes: vec![], room: None };

impl Default for PaneSizes {
    fn default() -> Self {
        Self { now: NONE, told: NONE }
    }
}

impl PaneSizes {
    /// Measures all of them anew. `place`: the room that this very pane was last drawn in, and `None` if it isn't on the screen:
    /// it was never drawn, or another one is zoomed. **Never that of a tab in it:** after a split a tab can still have the place
    /// of before. `padding`: around a terminal's cells. `room`: as in [`Panes`].
    pub fn laid_out<'a>(&mut self, shown: impl IntoIterator<Item = &'a SessionPanes>, place: impl Fn(PaneId) -> Option<Size<Pixels>>, metrics: &Metrics, padding: Pixels, room: Option<PaneRoom>) {
        let nodes = shown.into_iter().flat_map(|it| [Some(&it.main), it.files.as_ref()]).flatten().flat_map(|layout| &layout.nodes);
        let leaves = nodes.filter_map(|node| if let PaneNode::Pane(leaf) = node { Some(leaf.pane) } else { None });
        let panes = leaves.filter_map(|pane| Some(PaneSize { pane, grid: grid(place(pane)?, metrics, padding)? })).collect();
        self.now = Panes { panes, room };
    }

    pub fn link_began(&mut self) {
        self.told = NONE;
    }

    /// All of them, if the core doesn't know them so. Whoever takes this tells it.
    #[must_use = "it counts as told"]
    pub fn to_tell(&mut self) -> Option<Panes> {
        if self.now == self.told {
            return None;
        }
        self.told = self.now.clone();
        Some(self.now.clone())
    }

    /// For a command that starts a program in this pane, or in one that comes with it (`None`): the size to put into it, and what
    /// has to be told **before** it.
    #[must_use = "the first counts as told"]
    pub fn starts_in(&mut self, pane: Option<PaneId>) -> (Option<Panes>, StartSize) {
        let its = self.now.panes.iter().find(|it| Some(it.pane) == pane);
        let size = its.map_or(StartSize::NotLaidOut, |it| StartSize::Pane(it.grid));
        (self.to_tell(), size)
    }
}

/// `None`: no terminal fits in there.
fn grid(room: Size<Pixels>, metrics: &Metrics, padding: Pixels) -> Option<Grid> {
    let (cols, rows) = metrics.fits(room, padding)?;
    let (cols, rows) = (cols.min(COLUMNS_MAX), rows.min(ROWS_MAX));
    let pixels = |cells: u16, cell: Pixels| (f32::from(cells) * f32::from(cell) * metrics.scale).round() as u16;
    Some(Grid { cols, rows, width: pixels(cols, metrics.cell_w), height: pixels(rows, metrics.cell_h) })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use deckhand_terminal::TermFont;
    use gpui_kit::{HeadlessAppContext, NoopTextSystem, px, size};
    use serde_json::{Value, json};

    use super::*;

    const PADDING: Pixels = px(12.);

    /// The sizes, and where the panes were drawn last.
    struct Screen {
        cx: HeadlessAppContext,
        sizes: PaneSizes,
        places: BTreeMap<u64, Size<Pixels>>,
        font: f32,
        scale: f32,
    }
    impl Screen {
        fn new() -> Self {
            Self { cx: HeadlessAppContext::new(Arc::new(NoopTextSystem::new())), sizes: PaneSizes::default(), places: BTreeMap::new(), font: 13., scale: 2. }
        }
        fn metrics(&mut self) -> Metrics {
            let font = TermFont { size: px(self.font), ..TermFont::default() };
            let scale = self.scale;
            self.cx.update(|cx| Metrics::at(&font, cx.text_system(), scale))
        }
        fn lays_out(&mut self, shown: &SessionPanes) {
            let metrics = self.metrics();
            let places = &self.places;
            self.sizes.laid_out([shown], |pane| places.iter().find(|(n, _)| id(**n) == pane).map(|(_, at)| *at), &metrics, PADDING, None);
        }
        /// What fits there, counted cell by cell.
        fn fits(&mut self, n: u64) -> Grid {
            let (metrics, at, scale) = (self.metrics(), self.places[&n], self.scale);
            let count = |room: Pixels, cell: Pixels| (1..).take_while(|n| cell * (*n as f32) + PADDING * 2. <= room).last().unwrap() as u16;
            let (cols, rows) = (count(at.width, metrics.cell_w), count(at.height, metrics.cell_h));
            let pixels = |cells: u16, cell: Pixels| (f32::from(cell) * scale * f32::from(cells)).round() as u16;
            Grid { cols, rows, width: pixels(cols, metrics.cell_w), height: pixels(rows, metrics.cell_h) }
        }
        fn all(&mut self, panes: &[u64]) -> Option<Panes> {
            Some(Panes { panes: panes.iter().map(|n| PaneSize { pane: id(*n), grid: self.fits(*n) }).collect(), room: None })
        }
    }
    fn id(n: u64) -> PaneId {
        PaneId::here(n)
    }
    fn shown(main: Value, files: Value) -> SessionPanes {
        serde_json::from_value(json!({ "main": main, "files": files })).unwrap()
    }
    fn one(pane: &str) -> Value {
        json!({ "focused": pane, "nodes": [{ "kind": "pane", "pane": pane, "tabs": [] }] })
    }
    fn two() -> SessionPanes {
        let leaf = |pane| json!({ "kind": "pane", "pane": pane, "tabs": [], "within": "split_1" });
        let nodes = json!([{ "kind": "split", "split": "split_1", "side_by_side": true, "per_mille": 500 }, leaf("pane_1"), leaf("pane_2")]);
        shown(json!({ "focused": "pane_1", "nodes": nodes }), Value::Null)
    }

    #[test]
    fn a_new_pane_has_no_size_before_it_is_drawn_and_then_its_own() {
        let mut screen = Screen::new();
        assert_eq!(screen.sizes.starts_in(None), (None, StartSize::NotLaidOut));
        // the only pane there is, the first in its list
        screen.places.insert(1, size(px(800.), px(600.)));
        screen.lays_out(&shown(one("pane_1"), Value::Null));
        let (whole, all) = (screen.fits(1), screen.all(&[1]));
        assert_eq!(screen.sizes.starts_in(Some(id(1))), (all, StartSize::Pane(whole)));

        // split, and not drawn since: also if something else has all measured anew
        assert_eq!(screen.sizes.starts_in(Some(id(2))), (None, StartSize::NotLaidOut));
        screen.lays_out(&two());
        assert_eq!(screen.sizes.starts_in(Some(id(2))), (None, StartSize::NotLaidOut));

        screen.places.extend([(1, size(px(500.), px(600.))), (2, size(px(299.), px(600.)))]);
        screen.lays_out(&two());
        let (half, all) = (screen.fits(2), screen.all(&[1, 2]));
        assert!(half.cols < whole.cols && screen.fits(1) != half);
        assert_eq!(screen.sizes.starts_in(Some(id(2))), (all, StartSize::Pane(half)), "the sizes go first");
        assert_eq!(screen.sizes.to_tell(), None);

        // the first is zoomed: the other is nowhere
        screen.places = [(1, size(px(800.), px(600.)))].into();
        screen.lays_out(&two());
        let all = screen.all(&[1]);
        assert_eq!(screen.sizes.starts_in(Some(id(2))), (all, StartSize::NotLaidOut));
    }

    #[test]
    fn only_what_changed_is_told_and_all_of_it_on_a_new_link() {
        let mut screen = Screen::new();
        let both = shown(one("pane_1"), one("pane_2"));
        screen.places = [(1, size(px(700.), px(500.))), (2, size(px(350.), px(500.)))].into();
        let mut before = None;
        for (font, scale) in [(13., 2.), (17., 2.), (17., 1.)] {
            (screen.font, screen.scale) = (font, scale);
            screen.lays_out(&both);
            let all = screen.all(&[1, 2]);
            assert_ne!(all, before, "{font} at {scale}");
            assert_eq!(screen.sizes.to_tell(), all, "{font} at {scale}");
            screen.lays_out(&both);
            assert_eq!(screen.sizes.to_tell(), None, "nothing is another");
            before = all;
        }
        screen.sizes.link_began();
        assert_eq!(screen.sizes.to_tell(), before);
        assert_eq!(screen.sizes.to_tell(), None);
    }

    #[test]
    fn no_size_is_told_that_the_core_would_refuse() {
        let mut screen = Screen::new();
        screen.places = [(1, size(px(1e6), px(1e6))), (2, size(px(20.), px(20.)))].into();
        screen.lays_out(&two());
        let told = screen.sizes.to_tell().unwrap().panes;
        assert_eq!(told.iter().map(|it| (it.pane, it.grid.cols, it.grid.rows)).collect::<Vec<_>>(), [(id(1), 2000, 1000)]);
        assert_eq!(screen.sizes.starts_in(Some(id(2))).1, StartSize::NotLaidOut);
    }
}
