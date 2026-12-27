//! Which tabs have a page, and how large its frames' surfaces are (src/browser_nav.odin's
//! browser_page_plan, src/browser.odin's browser_ring_due). All pure.

use std::time::{Duration, Instant};

/// A ring's surfaces are rounded up to this many px, so a drag mostly fits.
pub const RING_GRID: u32 = 256;
/// The least time between two rings of a tab.
pub const RING_SETTLE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug)]
pub struct PageInfo {
    /// by its number
    pub session: u64,
    /// it has a browser, or one on its way
    pub live: bool,
    /// it needs a page and has none
    pub wants: bool,
    /// on screen: the user's doing
    pub visible: bool,
    /// never unloaded: a popup whose browser is on its way
    pub pinned: bool,
    /// when it was last on screen, or opened
    pub shown: Instant,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PagePlan {
    pub load: Vec<usize>,
    /// its page closes; its address stays and loads when it is shown again
    pub unload: Vec<usize>,
    /// no slot: tried again when one frees
    pub wait: Vec<usize>,
}

/// CEF has few pages. The tabs on screen get one first, the least recently shown hidden page going
/// for each if none is free (its own session's first). Every other tab only ever takes a free one,
/// the first to ask first: nothing but the user unloads a page.
pub fn pages(pages: &[PageInfo], mut free: usize) -> PagePlan {
    let mut plan = PagePlan::default();
    for (i, page) in pages.iter().enumerate().filter(|(_, p)| p.visible && p.wants) {
        if free > 0 {
            free -= 1;
            plan.load.push(i);
            continue;
        }
        let hidden = pages.iter().enumerate().filter(|(k, p)| p.live && !p.visible && !p.pinned && !plan.unload.contains(k));
        match hidden.min_by_key(|(_, p)| (p.session != page.session, p.shown)) {
            Some((victim, _)) => {
                plan.unload.push(victim);
                plan.load.push(i);
            }
            None => plan.wait.push(i),
        }
    }
    let mut rest: Vec<usize> = (0..pages.len()).filter(|i| pages[*i].wants && !pages[*i].visible).collect();
    rest.sort_by_key(|i| pages[*i].shown);
    let load = rest.len().min(free);
    plan.wait.extend(rest.split_off(load));
    plan.load.extend(rest);
    plan
}

pub fn ring_size(px: u32) -> u32 {
    px.div_ceil(RING_GRID) * RING_GRID
}

/// When the ring should be remade for paints of `paint` px (None: it fits): as soon as another may
/// be made if it is too small, once the size stayed put if it is a step too large.
pub fn ring_due(ring: (u32, u32), paint: (u32, u32), paint_since: Instant, last_ring: Instant) -> Option<Instant> {
    let (w, h) = paint;
    if w == 0 || h == 0 || (ring_size(w), ring_size(h)) == ring {
        return None;
    }
    let next = last_ring + RING_SETTLE;
    let fits = w <= ring.0 && h <= ring.1;
    Some(if fits { next.max(paint_since + RING_SETTLE) } else { next })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(t0: Instant, session: u64, live: bool, visible: bool, shown: u64) -> PageInfo {
        PageInfo { session, live, wants: !live, visible, pinned: false, shown: t0 + Duration::from_secs(shown) }
    }

    #[test]
    fn a_shown_tab_takes_the_oldest_hidden_page_of_its_session() {
        let t0 = Instant::now();
        let list = [info(t0, 1, false, true, 9), info(t0, 2, true, false, 1), info(t0, 1, true, false, 5), info(t0, 1, true, false, 3)];
        assert_eq!(pages(&list, 0), PagePlan { load: vec![0], unload: vec![3], wait: vec![] });
        assert_eq!(pages(&list, 1), PagePlan { load: vec![0], unload: vec![], wait: vec![] });
        assert_eq!(pages(&list[..2], 0).unload, [1], "else anyone's");
    }

    // Small worlds, all of them: slots are never overrun, a page on screen or on its way never goes,
    // and a hidden tab's wish never unloads anything.
    #[test]
    fn every_small_plan_keeps_the_rules() {
        let t0 = Instant::now();
        let kinds: Vec<PageInfo> = (0..12)
            .map(|k| PageInfo { session: k / 6, live: k % 3 == 0 || k % 3 == 1, wants: k % 3 == 2, visible: k % 6 < 3, pinned: k % 3 == 1, shown: t0 + Duration::from_secs(k * 7 % 5) })
            .collect();
        let (mut unloaded, mut waited) = (0, 0);
        for code in 0..12usize.pow(4) {
            let list: Vec<PageInfo> = (0..4).map(|d| kinds[code / 12usize.pow(d) % 12]).collect();
            for free in 0..3 {
                let plan = pages(&list, free);
                let asked = list.iter().filter(|p| p.wants).count();
                assert_eq!(plan.load.len() + plan.wait.len(), asked);
                assert!(plan.load.len() <= free + plan.unload.len());
                assert!(plan.unload.iter().all(|i| list[*i].live && !list[*i].visible && !list[*i].pinned));
                assert!((1..plan.unload.len()).all(|k| !plan.unload[..k].contains(&plan.unload[k])));
                assert!(plan.unload.len() <= list.iter().filter(|p| p.wants && p.visible).count());
                unloaded += plan.unload.len();
                waited += plan.wait.len();
            }
        }
        assert!(unloaded > 0 && waited > 0);
    }

    #[test]
    fn a_ring_follows_its_paints_without_churn() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        assert_eq!((ring_size(1), ring_size(256), ring_size(257)), (256, 256, 512));
        assert_eq!(ring_due((512, 512), (400, 300), t0, t0), None);
        assert_eq!(ring_due((512, 512), (513, 300), at(90), t0), Some(at(100)), "too small: as soon as may be");
        assert_eq!(ring_due((1024, 512), (400, 300), at(90), t0), Some(at(190)), "too large: once it settled");
        assert_eq!(ring_due((0, 0), (0, 0), t0, t0), None);
    }
}
