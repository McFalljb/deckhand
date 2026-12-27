//! What somebody who looks at a session has in front of them: which tab each pane shows, which pane has the keyboard, and which one
//! covers the others. **Each viewer has their own.** Where the tabs are is everybody's: `membership`.

use deckhand_protocol::{
    caller::Caller,
    id::{ClientId, PaneId, TabId},
};
use serde::{Deserialize, Serialize};

use super::membership::{Change, Front, Layout, Side};
use crate::views::See;

/// Who looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Viewer {
    /// The user at this machine, and whoever means what they have in front of them: their scripts, and an agent.
    Window,
    /// The user in one page of a browser, or at another machine.
    Client(ClientId),
}
impl Viewer {
    pub fn of(see: &See<'_>) -> Self {
        let is_elsewhere = matches!(see.who, Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. });
        see.client.filter(|_| is_elsewhere).map_or(Self::Window, Self::Client)
    }
}

/// The pane that covers the others of its side, for each side. It isn't stored.
pub type Covers = [Option<PaneId>; 2];
/// `tab`: one of the pane's. Only the pane of a session without any tabs shows none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub pane: PaneId,
    #[serde(default)]
    pub tab: Option<TabId>,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sight {
    /// The panes of both sides. The later one had the keyboard, the later it comes.
    pub(super) panes: Vec<Shown>,
    pub(super) covers: Covers,
}

impl Sight {
    pub fn shows(&self, pane: PaneId) -> Option<TabId> {
        self.panes.iter().find(|it| it.pane == pane)?.tab
    }
    /// The pane that had the keyboard last: of all, or on this side.
    pub fn keyboard(&self) -> PaneId {
        self.panes.last().expect("there is always one: `check`").pane
    }
    pub fn last_used(&self, layout: &Layout, side: Side) -> Option<PaneId> {
        self.panes.iter().rev().map(|it| it.pane).find(|pane| layout.side_of(*pane) == Some(side))
    }
    /// The tab that has the keyboard whenever this session does.
    pub fn in_front(&self) -> Option<TabId> {
        self.panes.last()?.tab
    }
    /// The tabs of this side that can be seen: one for each pane, or only that of the one that covers the others.
    pub fn visible(&self, layout: &Layout, side: Side) -> Vec<TabId> {
        let covers = self.covers[side as usize];
        layout.panes_of(side).filter(|pane| covers.is_none_or(|it| it == *pane)).filter_map(|pane| self.shows(pane)).collect()
    }

    /// What becomes of it with this change. `is_own`: whoever looks has done it. Else they only follow what has become of the tabs.
    pub(super) fn after(&self, was: &Layout, now: &Layout, change: &Change, is_own: bool, by_agent: bool) -> Self {
        let mut new = self.clone();
        new.meets(now);
        match change {
            Change::New { tab, front, .. } if is_own => new.bring(now, *tab, *front),
            Change::Move { tab, front, .. } => match front {
                Front::Beside if is_own => new.bring(now, *tab, *front),
                // (the keyboard goes with the tab that has it, if nobody has said otherwise)
                _ if self.in_front() == Some(*tab) => new.bring(now, *tab, Front::Keys),
                _ if is_own => new.bring(now, *tab, *front),
                _ => {}
            },
            Change::Show { tab, keys } if is_own => new.bring(now, *tab, if *keys { Front::Keys } else { Front::Shown }),
            Change::Focus(pane) | Change::Zoom { pane, on: true } if is_own => new.focus(*pane),
            Change::Join(pane) => new.joins(was, *pane),
            _ => {}
        }
        new.settle(was, now);
        let covers = |side| new.still_covers(self, (was, now), side, change, is_own, by_agent);
        Self { covers: [covers(Side::Main), covers(Side::Files)], ..new }
    }
    /// Panes that nobody here has used yet. Of several, the first one comes to the front first.
    fn meets(&mut self, layout: &Layout) {
        let new: Vec<_> = layout.panes().filter(|pane| !self.panes.iter().any(|it| it.pane == *pane)).map(|pane| Shown { pane, tab: None }).collect();
        self.panes.splice(0..0, new.into_iter().rev());
    }
    fn bring(&mut self, now: &Layout, tab: TabId, front: Front) {
        let pane = now.pane_of(tab).expect("it was just put there");
        if front != Front::Behind {
            self.panes.iter_mut().filter(|it| it.pane == pane).for_each(|it| it.tab = Some(tab));
        }
        if front == Front::Keys {
            self.focus(pane);
        }
    }
    pub(super) fn focus(&mut self, pane: PaneId) {
        let at = self.panes.iter().position(|it| it.pane == pane).expect("whoever asks has looked");
        let it = self.panes.remove(at);
        self.panes.push(it);
    }
    /// The one beside it shows what this one showed. It stands in for it only where that had the keyboard of its side.
    fn joins(&mut self, was: &Layout, pane: PaneId) {
        let beside = was.beside(pane).expect("they were just joined");
        let had_keys = was.side_of(pane).and_then(|side| self.last_used(was, side)) == Some(pane);
        let tab = self.shows(pane);
        let (stays, goes) = if had_keys { (pane, beside) } else { (beside, pane) };
        self.panes.retain(|it| it.pane != goes);
        self.panes.iter_mut().filter(|it| it.pane == stays).for_each(|it| *it = Shown { pane: beside, tab });
    }
    /// Works out what follows from where the tabs are now.
    pub(super) fn settle(&mut self, was: &Layout, now: &Layout) {
        self.meets(now);
        let keys = self.keyboard();
        self.panes.retain(|it| now.side_of(it.pane).is_some());
        self.panes.iter_mut().for_each(|it| it.tab = shown(was, now, it));
        // The keyboard is never where nothing is, if there is something: it goes to the pane that had it before, on its own side as
        // long as that has one.
        if self.keyboard() != keys || self.in_front().is_none() {
            let side = now.side_of(keys).or(was.side_of(keys));
            let mut with_tab = self.panes.iter().rev().filter(|it| it.tab.is_some()).map(|it| it.pane);
            let next = with_tab.clone().find(|pane| now.side_of(*pane) == side).or_else(|| with_tab.next());
            next.into_iter().for_each(|pane| self.focus(pane));
        }
    }
    /// One that covers the others has the keyboard of its side, and whoever looks gets the others back with whatever they do to them
    /// themselves. What somebody else does beside it, an agent, and whatever closes there, leaves it as it is.
    fn still_covers(&self, before: &Self, (was, now): (&Layout, &Layout), side: Side, change: &Change, is_own: bool, by_agent: bool) -> Option<PaneId> {
        let gets_them_back = is_own && !by_agent && !matches!(change, Change::Close(_));
        match change {
            Change::Zoom { pane, on } if is_own && now.side_of(*pane) == Some(side) => on.then_some(*pane),
            _ => before.covers[side as usize].filter(|pane| {
                let is_alone = now.panes_of(side).nth(1).is_none();
                self.last_used(now, side) == Some(*pane) && !is_alone && (!gets_them_back || was.panes_of(side).eq(now.panes_of(side)))
            }),
        }
    }
    /// **A close changes only what those see who had one of its tabs in front of them, or whose pane goes with it,** whoever closes: each
    /// pane that is still there shows what it showed, the keyboard is where it was, and what covered the others does so as long as there
    /// is another.
    pub(super) fn loses_only(&self, closed: &[TabId], now: &Self, layout: &Layout) -> bool {
        let is_there = |pane: PaneId| layout.strip(pane).next().is_some();
        let shows_the_same = |it: &Shown| self.shows(it.pane) == it.tab || self.shows(it.pane).is_some_and(|tab| closed.contains(&tab));
        let covers = [Side::Main, Side::Files].map(|side| self.covers[side as usize].filter(|pane| is_there(*pane) && layout.panes_of(side).nth(1).is_some()));
        now.panes.iter().all(shows_the_same) && (now.keyboard() == self.keyboard() || !is_there(self.keyboard())) && now.covers == covers
    }

    /// Its invariants, beside the layout that it is of.
    pub fn check(&self, layout: &Layout) -> Result<(), &'static str> {
        if self.panes.len() != layout.panes().count() || !layout.panes().all(|pane| self.panes.iter().any(|it| it.pane == pane)) {
            return Err("it isn't known of every pane when it had the keyboard");
        }
        if !self.panes.iter().all(|it| it.tab.map_or_else(|| layout.strip(it.pane).next().is_none(), |tab| layout.pane_of(tab) == Some(it.pane))) {
            return Err("a pane shows a tab that isn't in it, or none");
        }
        if self.in_front().is_none() && !layout.tabs.is_empty() {
            return Err("the keyboard is where nothing is");
        }
        let covers = |side| self.covers[side as usize].is_none_or(|pane| self.last_used(layout, side) == Some(pane) && layout.panes_of(side).nth(1).is_some());
        if covers(Side::Main) && covers(Side::Files) { Ok(()) } else { Err("a pane covers others without the keyboard, or covers none") }
    }
}

/// What a pane shows: the tab that it showed, if that is still in it, else the next one that was after it, else the one before it.
pub(super) fn shown(was: &Layout, now: &Layout, it: &Shown) -> Option<TabId> {
    let is_here = |tab: &TabId| now.pane_of(*tab) == Some(it.pane);
    if it.tab.as_ref().is_some_and(is_here) {
        return it.tab;
    }
    let old: Vec<_> = was.strip(it.pane).collect();
    let at = old.iter().position(|tab| Some(*tab) == it.tab);
    let next = at.and_then(|at| old[at + 1..].iter().chain(old[..at].iter().rev()).copied().find(is_here));
    next.or_else(|| now.strip(it.pane).next())
}
