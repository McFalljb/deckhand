//! ⌃Tab: the tabs in the order the user looked at them last, and the way through them while ⌃ is held.
//! What is on screen, what the keys are and what a choice does is the window's (`app.rs`).

use deckhand_protocol::id::{SessionId, TabId};
use gpui_kit::{Keystroke, Modifiers, OperatingSystem};

/// The order, the last first; and the walk while there is one.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub struct RecentTabs {
    /// Tabs of every session that were on screen with the keyboard, before the user. The others are not in it.
    seen: Vec<TabId>,
    walk: Option<Walk>,
}

/// The tabs the user goes through: they stay in this order while ⌃ is held.
#[cfg_attr(test, derive(Clone))]
struct Walk {
    session: SessionId,
    tabs: Vec<TabId>,
    at: usize,
}

impl RecentTabs {
    /// The user looks at `tab`.
    pub fn saw(&mut self, tab: TabId) {
        if self.seen.first() != Some(&tab) {
            self.seen.retain(|own| *own != tab);
            self.seen.insert(0, tab);
        }
    }

    /// The tabs that are still there. One that closes during a walk is gone from it.
    pub fn keep(&mut self, is_there: impl Fn(TabId) -> bool) {
        self.seen.retain(|tab| is_there(*tab));
        if let Some(walk) = &mut self.walk {
            let before = walk.tabs[..walk.at].iter().filter(|tab| !is_there(**tab)).count();
            walk.tabs.retain(|tab| is_there(*tab));
            walk.at = (walk.at - before).min(walk.tabs.len().saturating_sub(1));
            if walk.tabs.is_empty() {
                self.walk = None;
            }
        }
        self.check();
    }

    /// `tabs`, as they are beside each other, in the order of ⌃Tab: those never looked at come last.
    fn ordered(&self, tabs: &[TabId]) -> Vec<TabId> {
        let mut out: Vec<TabId> = self.seen.iter().copied().filter(|tab| tabs.contains(tab)).collect();
        out.extend(tabs.iter().filter(|tab| !self.seen.contains(tab)));
        out
    }

    /// Starts at the tab on screen, `now`, among those of its session, and takes the first step. Whether there is another to go to.
    pub fn begin(&mut self, session: SessionId, tabs: &[TabId], now: TabId, back: bool) -> bool {
        let mut tabs = self.ordered(tabs);
        // (one the user has not seen yet, as when it just came, is where they are all the same)
        if let Some(at) = tabs.iter().position(|tab| *tab == now) {
            tabs[..=at].rotate_right(1);
        }
        self.walk = (tabs.len() > 1).then_some(Walk { session, tabs, at: 0 });
        self.step(back);
        self.walk.is_some()
    }

    /// To the tab used before that one; `back`: to the one after. Around at either end.
    pub fn step(&mut self, back: bool) {
        if let Some(walk) = &mut self.walk {
            let by = if back { walk.tabs.len() - 1 } else { 1 };
            walk.at = (walk.at + by) % walk.tabs.len();
        }
        self.check();
    }

    /// Ends the walk: the tab it is at.
    pub fn choose(&mut self) -> Option<TabId> {
        self.walk.take().map(|walk| walk.tabs[walk.at])
    }

    pub fn leave(&mut self) {
        self.walk = None;
    }

    /// Of the walk: whose tabs, which, and where in them it is.
    pub fn walk(&self) -> Option<(SessionId, &[TabId], usize)> {
        self.walk.as_ref().map(|walk| (walk.session, &walk.tabs[..], walk.at))
    }

    fn check(&self) {
        debug_assert!(self.walk.as_ref().is_none_or(|walk| walk.at < walk.tabs.len()));
        debug_assert!(self.seen.iter().enumerate().all(|(i, tab)| !self.seen[..i].contains(tab)), "a tab is in the order once");
    }
}

/// What a key press is to a shortcut that is held: `ctrl-tab`, or what the user gave it instead.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Press {
    /// The shortcut, or with ⇧ (true)
    Step(bool),
    Escape,
    Other,
}

/// The shortcut as its key and what is held with it. None: it has nothing to let go of.
pub fn held(shortcut: &str, os: OperatingSystem) -> Option<Keystroke> {
    let stroke = Keystroke::parse_with_os(shortcut, os).ok()?;
    let held = Modifiers { shift: false, ..stroke.modifiers };
    (held != Modifiers::default()).then_some(stroke)
}

pub fn press(shortcut: &Keystroke, typed: &Keystroke) -> Press {
    let back = Modifiers { shift: !shortcut.modifiers.shift, ..shortcut.modifiers };
    match typed.key == shortcut.key {
        true if typed.modifiers == shortcut.modifiers => Press::Step(false),
        true if typed.modifiers == back => Press::Step(true),
        _ if typed.key == "escape" => Press::Escape,
        _ => Press::Other,
    }
}

/// Whether what the shortcut is held with still is. ⇧ comes and goes on the way.
pub fn is_held(shortcut: &Keystroke, now: Modifiers) -> bool {
    let Modifiers { control, alt, platform, function, .. } = shortcut.modifiers;
    (now.control || !control) && (now.alt || !alt) && (now.platform || !platform) && (now.function || !function)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    const SESSIONS: [&[u64]; 2] = [&[1, 2, 3], &[4]];

    fn ids(tabs: &[u64]) -> Vec<TabId> {
        tabs.iter().map(|tab| TabId::here(*tab)).collect()
    }
    fn seven() -> SessionId {
        SessionId::here(7u64)
    }

    #[derive(Clone, Copy, Debug)]
    enum Does {
        /// A tab opens behind the one on screen, or in a session that is not.
        Opens(u64),
        /// The user goes to a tab, however.
        Goes(u64),
        Closes(u64),
        /// ⌃Tab, so many times, and ⌃ let go; with ⇧ too
        Tabs(usize, bool),
    }

    /// The window as the user knows it, written another way: when each tab was looked at last.
    #[derive(Clone, Default)]
    struct Model {
        open: Vec<u64>,
        /// by tab: at which step
        looked: BTreeMap<u64, usize>,
        now: u64,
        step: usize,
    }

    impl Model {
        fn session(tab: u64) -> usize {
            SESSIONS.iter().position(|tabs| tabs.contains(&tab)).unwrap()
        }
        fn beside(&self) -> Vec<u64> {
            SESSIONS[Self::session(self.now)].iter().copied().filter(|tab| self.open.contains(tab)).collect()
        }
        fn look(&mut self, tab: u64) {
            self.step += 1;
            self.now = tab;
            self.looked.insert(tab, self.step);
        }
        /// The one looked at last is first; those never looked at are last, as they stand.
        fn order(&self) -> Vec<u64> {
            let mut tabs = self.beside();
            tabs.sort_by_key(|tab| (std::cmp::Reverse(self.looked.get(tab).copied()), *tab));
            tabs
        }
    }

    /// Every sequence of a few steps on four tabs in two sessions.
    #[test]
    fn the_order_is_when_the_user_looked_last_whatever_opens_and_closes() {
        let all: Vec<Does> =
            (1..=4).flat_map(|tab| [Does::Opens(tab), Does::Goes(tab), Does::Closes(tab)]).chain([(1, false), (2, false), (1, true), (4, false)].map(|(n, back)| Does::Tabs(n, back))).collect();
        /// Goes on from `model` and `tabs`, which `path` led to, each way there is.
        fn on(all: &[Does], path: &mut Vec<Does>, model: &Model, tabs: &RecentTabs, reached: &mut (u32, u32, u32)) {
            for does in all {
                let (mut model, mut tabs) = (model.clone(), tabs.clone());
                path.push(*does);
                if step(*does, path, &mut model, &mut tabs, reached) && path.len() < 5 {
                    on(all, path, &model, &tabs, reached);
                }
                path.pop();
            }
        }
        /// Whether something happened, and there is a tab to go to.
        fn step(does: Does, path: &[Does], model: &mut Model, tabs: &mut RecentTabs, reached: &mut (u32, u32, u32)) -> bool {
            match does {
                Does::Opens(tab) if !model.open.contains(&tab) => model.open.push(tab),
                Does::Goes(tab) if model.open.contains(&tab) => {
                    model.look(tab);
                    tabs.saw(TabId::here(tab));
                }
                // (the one on screen closes: the window shows another, which is looked at)
                Does::Closes(tab) if model.open.len() > 1 && model.open.contains(&tab) => {
                    model.open.retain(|own| *own != tab);
                    model.looked.remove(&tab);
                    tabs.keep(|tab| ids(&model.open).contains(&tab));
                    if model.now == tab {
                        let next = model.open[0];
                        model.look(next);
                        tabs.saw(TabId::here(next));
                    }
                }
                Does::Tabs(n, back) => {
                    let order = model.order();
                    assert_eq!(order[0], model.now, "{path:?}");
                    let began = tabs.begin(seven(), &ids(&model.beside()), TabId::here(model.now), back);
                    assert_eq!(began, order.len() > 1, "{path:?}");
                    if !began {
                        assert_eq!(tabs.choose(), None);
                        reached.0 += 1;
                        return false;
                    }
                    (1..n).for_each(|_| tabs.step(back));
                    assert_eq!(tabs.walk().unwrap().1, ids(&order), "{path:?}");
                    let want = order[if back { order.len() - n % order.len() } else { n } % order.len()];
                    assert_eq!(tabs.choose(), Some(TabId::here(want)), "{path:?}");
                    reached.1 += u32::from(!model.looked.contains_key(&want));
                    reached.2 += u32::from(want == model.now);
                    model.look(want);
                    tabs.saw(TabId::here(want));
                }
                _ => return false, // (nothing happens: a shorter path has it)
            }
            true
        }
        // (the first two are open, and the user looks at 1)
        let (mut model, mut tabs) = (Model { open: vec![1, 2], ..Default::default() }, RecentTabs::default());
        model.look(1);
        tabs.saw(TabId::here(1u64));
        let mut reached = (0, 0, 0);
        on(&all, &mut Vec::new(), &model, &tabs, &mut reached);
        assert!(reached.0 > 0 && reached.1 > 0 && reached.2 > 0, "alone, to one never seen, all the way around: {reached:?}");
    }

    #[test]
    fn a_tab_that_closes_during_the_walk_is_passed_over() {
        let walk = |steps: usize, closes: u64| {
            let mut tabs = RecentTabs::default();
            ids(&[4, 3, 2, 1]).into_iter().for_each(|tab| tabs.saw(tab));
            tabs.begin(seven(), &ids(&[1, 2, 3, 4]), TabId::here(1u64), false);
            (1..steps).for_each(|_| tabs.step(false));
            tabs.keep(|tab| tab != TabId::here(closes));
            tabs.choose().map(|tab| tab.local.get())
        };
        assert_eq!([walk(2, 2), walk(2, 3), walk(2, 4), walk(3, 4)], [Some(3), Some(4), Some(3), Some(3)]);
        // a tab that just came and was not looked at yet is where the walk starts all the same
        let mut tabs = RecentTabs::default();
        ids(&[1, 2]).into_iter().for_each(|tab| tabs.saw(tab));
        tabs.begin(seven(), &ids(&[1, 2, 3]), TabId::here(3u64), false);
        assert_eq!(tabs.walk(), Some((seven(), &ids(&[3, 2, 1])[..], 1)));
        tabs.keep(|_| false);
        assert!(tabs.walk().is_none());
    }

    #[test]
    fn the_keys_are_the_shortcuts_own() {
        let stroke = |keys: &'static str| Keystroke::parse(keys).unwrap();
        let tab = held("ctrl-tab", OperatingSystem::Mac).unwrap();
        let of = |typed: &'static str| press(&tab, &stroke(typed));
        assert_eq!(
            ["ctrl-tab", "ctrl-shift-tab", "ctrl-escape", "ctrl-shift-escape", "tab", "ctrl-alt-tab", "ctrl-c"].map(of),
            [Press::Step(false), Press::Step(true), Press::Escape, Press::Escape, Press::Other, Press::Other, Press::Other]
        );
        let with = |keys: &'static str| stroke(keys).modifiers;
        assert_eq!(["ctrl-a", "ctrl-shift-a", "shift-a", "a"].map(|keys| is_held(&tab, with(keys))), [true, true, false, false]);
        let own = held("alt-cmd-e", OperatingSystem::Mac).unwrap();
        assert!(is_held(&own, with("alt-cmd-a")) && !is_held(&own, with("alt-a")));
        assert!(held("f6", OperatingSystem::Mac).is_none() && held("shift-f6", OperatingSystem::Mac).is_none(), "nothing to let go of: each press is a switch");
    }
}
