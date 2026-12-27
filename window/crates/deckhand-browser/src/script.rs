//! What a scene script sees of a page, and does to it (`window/src/script_host/web.rs`). Test builds only.

use std::collections::HashMap;

use deckhand_surfaces::SurfaceSlot;
use gpui_kit::{Pixels, Point, point, px};
use serde_json::Value;

use deckhand_protocol::id::TabId;

use crate::engine::BrowserId;
use crate::page::Page;
use crate::tabs::BrowserTabs;

#[derive(Clone, Copy, Debug, Default)]
pub struct PaintStats {
    pub gpu: u64,
    pub cpu: u64,
    pub first_ms: f64,
    pub pumps: u64,
    pub dropped: u64,
}

/// What a page did so far.
#[derive(Default)]
pub struct Counts {
    opens: u64,
    /// DevTools calls, by their method
    sent: HashMap<String, u64>,
    /// the overlay's messages, by their kind
    said: HashMap<String, u64>,
    /// frame rings alive at once
    surfaces: usize,
    /// ...since [`BrowserTabs::script_mark`], when this was the ring
    ring: u32,
}

impl Counts {
    pub fn opened(&mut self) {
        self.opens += 1;
    }

    pub fn sent(&mut self, method: &str) {
        *self.sent.entry(method.into()).or_default() += 1;
    }

    pub fn said(&mut self, kind: &Value) {
        *self.said.entry(kind.as_str().unwrap_or_default().into()).or_default() += 1;
    }

    pub fn painted(&mut self, slot: Option<&SurfaceSlot>) {
        self.surfaces = self.surfaces.max(slot.map_or(0, |slot| slot.ring().surface_count()));
    }
}

fn yes(is: bool) -> String {
    if is { "yes" } else { "no" }.into()
}

impl Page {
    fn fact(&self, what: &str) -> Option<String> {
        let ring = |of: fn(&deckhand_surfaces::FrameRing) -> usize| self.slot.as_ref().map_or(0, |slot| of(&slot.ring()));
        let count = |of: &HashMap<String, u64>, name: &str| of.get(name).copied().unwrap_or(0).to_string();
        Some(match what.split_once(':').unwrap_or((what, "")) {
            ("opens", _) => self.counts.opens.to_string(),
            ("sent", method) => count(&self.counts.sent, method),
            ("said", kind) => count(&self.counts.said, kind),
            ("title", _) => self.title.clone(),
            ("message", _) => self.message.clone(),
            ("painted", _) => ring(|r| r.presented() as usize).to_string(),
            ("focused", _) => yes(self.focused),
            ("hidden", _) => yes(self.hidden),
            ("view", _) => format!("{}x{}", self.view.0.0, self.view.0.1),
            // its view is as large as its place in the pane
            ("fills", _) => yes(self.layout.is_some_and(|l| {
                let near = |view: i32, place: u32| (view as f32 - place as f32 / l.scale).abs() <= 1.0;
                near(self.view.0.0, l.width) && near(self.view.0.1, l.height)
            })),
            ("cursor", _) => match self.bars.cursor {
                2 => "hand".into(),
                3 => "ibeam".into(),
                0 => "default".into(),
                other => other.to_string(),
            },
            ("mark", _) => yes(self.mark.is_some()),
            ("ops", _) => self.acts.len().to_string(),
            ("control", _) => if self.agent.user_control { "user" } else { "agent" }.into(),
            ("surfaces", _) => ring(|r| r.surface_count()).to_string(),
            ("rings", _) => (ring(|r| r.current() as usize) as u64).saturating_sub(self.counts.ring.into()).to_string(),
            ("surfaces_peak", _) => self.counts.surfaces.to_string(),
            _ => return None,
        })
    }
}

impl BrowserTabs {
    /// `want`, if it has a page; else one that is on screen.
    pub fn script_tab(&self, want: Option<TabId>) -> Option<TabId> {
        want.and_then(|want| self.page_of(want)).or_else(|| self.tab_ids().filter_map(|id| self.page_of(id)).find(|page| page.visible)).map(|page| page.key.tab)
    }

    fn script_browser(&self, tab: TabId) -> Option<BrowserId> {
        self.page_of(tab)?.browser
    }

    /// One thing of a tab's page, in words: `focused`, `sent:Runtime.enable`... None: no such tab or thing.
    pub fn script_fact(&self, tab: TabId, what: &str) -> Option<String> {
        self.page_of(tab)?.fact(what)
    }

    /// Where the page's point is in the window. None: it was never drawn.
    pub fn script_point(&self, tab: TabId, (x, y): (f32, f32)) -> Option<Point<Pixels>> {
        let layout = self.page_of(tab).filter(|page| page.visible)?.layout?;
        Some(point(px(layout.x as f32 / layout.scale + x), px(layout.y as f32 / layout.scale + y)))
    }

    /// The colour of the page's point in the frame on screen: red, green, blue.
    pub fn script_pixel(&self, tab: TabId, (x, y): (f32, f32)) -> Option<[u8; 3]> {
        let page = self.page_of(tab)?;
        let pixel = page.slot.as_ref()?.ring().read([(x * page.view.1) as u32, (y * page.view.1) as u32, 1, 1])?;
        let [b, g, r, _] = pixel[..] else { return None };
        Some([r, g, b])
    }

    /// Runs code in the page. False: there is none.
    pub fn script_js(&self, tab: TabId, code: &str) -> bool {
        self.script_browser(tab).inspect(|id| self.engine().test_js(*id, code)).is_some()
    }

    /// The page's process dies. False: there is none.
    pub fn script_crash(&self, tab: TabId) -> bool {
        self.script_browser(tab).inspect(|id| self.engine().navigate(*id, "chrome://crash")).is_some()
    }

    /// Of a tab, or of the engine alone.
    pub fn script_stats(&self, tab: Option<TabId>) -> PaintStats {
        self.engine().test_stats(tab.and_then(|tab| self.script_browser(tab)))
    }

    /// `rings` and `surfaces_peak` count from now on.
    pub fn script_mark(&mut self) {
        for page in self.script_pages() {
            let (ring, surfaces) = page.slot.as_ref().map_or((0, 0), |slot| (slot.ring().current(), slot.ring().surface_count()));
            (page.counts.ring, page.counts.surfaces) = (ring, surfaces);
        }
    }
}
