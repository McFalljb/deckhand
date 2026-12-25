//! Which tabs a session has, in which order, and in which pane each is. **One function changes it: `change`.** It does what
//! was asked, works out what follows from that (what each pane shows, which panes are left, which one has the keyboard),
//! checks it, stores it, and tells the others. Beside it only `repair` writes these rows, when a core starts.

use std::collections::BTreeSet;

use deckhand_protocol::{
    caller::Caller,
    command::desk::Direction,
    error::{ErrorCode, Refusal},
    id::{PaneId, SessionId, SplitId, TabId},
    message::PaneRoom,
};
use serde::{Deserialize, Serialize};

use super::{
    Closes, News, Session, Sessions, Tab,
    tree::{Leaf, Tree},
};
use crate::{docs, engine::Cx, tables::IN_TABS};

/// A session's tabs and panes, as they are stored. What a pane's strip has, which tab is in front and which panes are seen
/// is worked out from this and written down nowhere.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// In their order. Those that stay come first.
    pub(super) tabs: Vec<Member>,
    pub(super) main: Tree,
    /// Once it has any.
    #[serde(default)]
    pub(super) files: Option<Tree>,
    /// The panes of both sides. The later one had the keyboard, the later it comes.
    pub(super) used: Vec<PaneId>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub tab: TabId,
    pub pane: PaneId,
    /// It goes only with its session: the main tab, and Atlas's own pages.
    #[serde(default)]
    pub stays: bool,
    /// It is only looked at: the next one takes its place.
    #[serde(default)]
    pub preview: bool,
}

/// A session shows files and changes in panes of their own, beside those of everything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    Main,
    Files,
}
/// The pane that covers the others of its side, for each side. It isn't stored.
pub type Covers = [Option<PaneId>; 2];
/// Where a tab goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum To {
    /// Where one more belongs on this side: with an agent's own tab, and else where the keyboard was last. In Atlas's session
    /// everything is on one side.
    Side(Side),
    /// Among the tabs of this pane, at this place or as the last.
    Pane { pane: PaneId, index: Option<u32> },
    /// Into a new pane at this edge of that one.
    Edge { pane: PaneId, at: Direction },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Front {
    /// Its pane shows what it showed, if it showed something. So opens whatever an agent opens.
    Behind,
    /// Its pane shows it, and the keyboard is where it was.
    Shown,
    Keys,
}
/// What can become of a session's tabs and panes.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    New {
        tab: TabId,
        row: Tab,
        to: To,
        front: Front,
        stays: bool,
        preview: bool,
    },
    /// These go, and with `session` all of it. Whoever has something in them is told, and lets go of it.
    Close(Closes),
    Move {
        tab: TabId,
        to: To,
        front: Front,
    },
    /// The tabs of this pane join those of the one beside it.
    Join(PaneId),
    Show {
        tab: TabId,
        keys: bool,
    },
    Focus(PaneId),
    /// The first one's share of a split, in thousandths.
    Share {
        split: SplitId,
        per_mille: u16,
    },
    EvenOut(Side),
    /// The pane covers the others of its side, or no longer does.
    Zoom {
        pane: PaneId,
        on: bool,
    },
    /// A preview becomes a tab that is there for good.
    Keep(TabId),
}

/// Where new ids come from.
pub trait Numbers {
    fn pane(&mut self) -> PaneId;
    fn split(&mut self) -> SplitId;
}
impl Numbers for Cx<'_> {
    fn pane(&mut self) -> PaneId {
        self.new_id()
    }
    fn split(&mut self) -> SplitId {
        self.new_id()
    }
}

/// A new session without any tabs.
pub fn begin(cx: &mut Cx<'_>, atlas: bool) -> SessionId {
    let (id, layout) = (cx.new_id(), Layout::empty(cx.pane()));
    cx.model.sessions.sessions.insert(id, Session { atlas, layout });
    id
}

/// Does it, or refuses it and has changed nothing. An agent is refused whatever would take the user's place: `for_an_agent`.
pub fn change(cx: &mut Cx<'_>, session: SessionId, mut change: Change) -> Result<(), Refusal> {
    let row = cx.model.sessions.session(session)?;
    let was = row.layout.clone();
    let by_agent = matches!(cx.caller, Caller::Agent { .. } | Caller::Sandboxed { .. });
    if let Change::New { to, .. } | Change::Move { to, .. } = &mut change {
        *to = as_it_stands(row, *to, cx.at().0.filter(|_| by_agent));
    }
    let (covered, room) = (cx.model.sessions.covers(session), cx.model.sessions.room());
    let (now, covers) = was.after(covered, &change, by_agent, room.as_ref(), cx)?;
    if let Err(why) = now.check() {
        panic!("{change:?} leaves {session} wrong: {why}\n{was:?}\n{now:?}");
    }

    match &change {
        Change::New { tab, row, .. } => {
            assert_eq!(row.session, session, "{tab} is put into a session that isn't its own");
            cx.model.sessions.tabs.insert(*tab, row.clone());
        }
        Change::Close(closes) => let_go(cx, closes),
        _ => {}
    }
    let sessions = &mut cx.model.sessions;
    if now != was {
        sessions.sessions.change(&session).expect("it was just there").layout = now;
    }
    if covers == Covers::default() {
        sessions.covers.remove(&session);
    } else if covers != covered {
        sessions.covers.insert(session, covers);
    }
    if matches!(&change, Change::Close(closes) if closes.session.is_some()) {
        sessions.sessions.remove(&session);
    }
    is_seen_now(cx, session);
    Ok(())
}

/// Every change of what somebody sees ends here, in its own unit. **A stand-in:** S4 tells `Activity` which tabs are visible,
/// and sends `tab.changed` for each whose `mark` has moved by that.
fn is_seen_now(_: &mut Cx<'_>, _: SessionId) {}

/// Those that have something in these tabs hear of it, and then the tabs are gone.
fn let_go(cx: &mut Cx<'_>, closes: &Closes) {
    IN_TABS.iter().for_each(|it| it.let_go(cx, closes));
    for tab in &closes.tabs {
        docs::let_go(cx, *tab);
        cx.model.sessions.tabs.remove(tab);
        cx.model.sessions.exits.remove(tab);
        cx.tell(News::TabClosed(*tab));
    }
}

/// `To::Side`, as the panes are now. `agent`: the tab of the agent that wants it, which is with its own wherever that was moved to.
pub(super) fn as_it_stands(session: &Session, to: To, agent: Option<TabId>) -> To {
    let To::Side(side) = to else { return to };
    let (side, layout) = (if session.atlas { Side::Main } else { side }, &session.layout);
    let own = agent.and_then(|tab| layout.pane_of(tab)).filter(|pane| layout.side_of(*pane) == Some(side));
    own.map_or(To::Side(side), |pane| To::Pane { pane, index: None })
}

/// **An agent never takes the user's place, focus or keys,** whatever else it may do. (Whether it may close a tab, the policy
/// says, and the user.)
fn for_an_agent(change: &Change, was: &Layout, now: &Layout) -> Result<(), Refusal> {
    let side = |layout: &Layout, tab| layout.pane_of(tab).and_then(|pane| layout.side_of(pane));
    let why = match change {
        Change::Close(_) => return Ok(()),
        Change::Zoom { .. } => "Only the user has a pane cover the others.",
        Change::Move { tab, .. } if side(was, *tab) != side(now, *tab) => "Only the user moves a tab to a session's files, or away from them.",
        _ if was.in_front().is_some_and(|tab| now.in_front() != Some(tab)) => "Only the user changes which tab has their keyboard.",
        _ => return Ok(()),
    };
    Err(Refusal::new(ErrorCode::UserOnly, why))
}

pub(super) fn no_such(what: impl std::fmt::Display) -> Refusal {
    Refusal::new(ErrorCode::NotFound, format!("There is no {what} in this session."))
}
pub(super) fn not_now(why: &str) -> Refusal {
    Refusal::new(ErrorCode::NotNow, why)
}

impl Layout {
    pub(super) fn empty(pane: PaneId) -> Self {
        Self { tabs: vec![], main: Tree::one(pane, None), files: None, used: vec![pane] }
    }

    #[cfg(test)]
    pub(super) fn adopt(&mut self, tab: TabId) {
        let was = self.clone();
        self.put(Member { tab, pane: self.keyboard(), stays: false, preview: false }, None);
        self.settle(&was);
    }

    // ---- what it says
    pub fn tree(&self, side: Side) -> Option<&Tree> {
        match side {
            Side::Main => Some(&self.main),
            Side::Files => self.files.as_ref(),
        }
    }
    fn tree_mut(&mut self, side: Side) -> Option<&mut Tree> {
        match side {
            Side::Main => Some(&mut self.main),
            Side::Files => self.files.as_mut(),
        }
    }
    pub fn panes_of(&self, side: Side) -> impl Iterator<Item = &Leaf> {
        self.tree(side).into_iter().flat_map(Tree::panes)
    }
    pub(super) fn panes(&self) -> impl Iterator<Item = &Leaf> {
        self.panes_of(Side::Main).chain(self.panes_of(Side::Files))
    }
    pub fn side_of(&self, pane: PaneId) -> Option<Side> {
        [Side::Main, Side::Files].into_iter().find(|side| self.panes_of(*side).any(|leaf| leaf.id == pane))
    }
    pub fn member(&self, tab: TabId) -> Option<&Member> {
        self.tabs.iter().find(|member| member.tab == tab)
    }
    pub fn pane_of(&self, tab: TabId) -> Option<PaneId> {
        self.member(tab).map(|member| member.pane)
    }
    /// The tabs of this pane, in their order.
    pub fn strip(&self, pane: PaneId) -> impl DoubleEndedIterator<Item = TabId> {
        self.tabs.iter().filter(move |member| member.pane == pane).map(|member| member.tab)
    }
    /// The pane that had the keyboard last: of all, or on this side.
    pub fn keyboard(&self) -> PaneId {
        *self.used.last().expect("there is always one: `check`")
    }
    pub fn last_used(&self, side: Side) -> Option<PaneId> {
        self.used.iter().rev().copied().find(|pane| self.side_of(*pane) == Some(side))
    }
    pub(super) fn shows(&self, pane: PaneId) -> Option<TabId> {
        self.panes().find(|leaf| leaf.id == pane)?.shows
    }
    /// The tab that has the keyboard whenever this session does.
    pub fn in_front(&self) -> Option<TabId> {
        self.shows(self.keyboard())
    }

    // ---- what changes it
    /// What becomes of it, and of the panes that cover others. It changes nothing: `change` writes that down.
    pub(super) fn after(&self, covers: Covers, change: &Change, by_agent: bool, room: Option<&PaneRoom>, new: &mut impl Numbers) -> Result<(Self, Covers), Refusal> {
        let mut now = self.clone();
        now.apply(change, room, new)?;
        now.settle(self);
        if by_agent {
            for_an_agent(change, self, &now)?;
        }
        let covers = [Side::Main, Side::Files].map(|side| now.still_covers(self, side, covers[side as usize], change, by_agent));
        Ok((now, covers))
    }
    /// One that covers the others has the keyboard of its side, and the user gets the others back with whatever they do to
    /// them. What an agent does beside it leaves it as it is.
    fn still_covers(&self, was: &Self, side: Side, before: Option<PaneId>, change: &Change, by_agent: bool) -> Option<PaneId> {
        let ids = |layout: &Self| layout.panes_of(side).map(|leaf| leaf.id).collect::<Vec<_>>();
        match change {
            Change::Zoom { pane, on } if self.side_of(*pane) == Some(side) => on.then_some(*pane),
            _ => before.filter(|pane| self.last_used(side) == Some(*pane) && ids(self).len() > 1 && (by_agent || ids(was) == ids(self))),
        }
    }
    fn apply(&mut self, change: &Change, room: Option<&PaneRoom>, new: &mut impl Numbers) -> Result<(), Refusal> {
        match change {
            Change::New { tab, to, front, stays, preview, .. } => {
                assert!(self.member(*tab).is_none(), "{tab} is there already");
                let (pane, index) = self.make_place(to, None, room, new)?;
                self.put(Member { tab: *tab, pane, stays: *stays, preview: *preview }, index);
                self.bring(*tab, *front);
            }
            Change::Move { tab, to, front } => {
                let member = self.member(*tab).ok_or_else(|| no_such(tab))?.clone();
                let had_keys = self.in_front() == Some(*tab);
                let (pane, index) = self.make_place(to, Some(member.pane), room, new)?;
                self.put(Member { pane, ..member }, index);
                // (the keyboard goes with the tab that has it)
                self.bring(*tab, if had_keys { Front::Keys } else { *front });
            }
            Change::Close(closes) => {
                if let Some(tab) = closes.tabs.iter().find(|tab| self.member(**tab).is_none()) {
                    return Err(no_such(tab));
                }
                self.tabs.retain(|member| !closes.tabs.contains(&member.tab));
                if closes.session.is_some() && !self.tabs.is_empty() {
                    return Err(Refusal::new(ErrorCode::Stale, "Another tab has come to this session."));
                }
            }
            Change::Join(pane) => self.join(*pane)?,
            Change::Show { tab, keys } => {
                self.member(*tab).ok_or_else(|| no_such(tab))?;
                self.bring(*tab, if *keys { Front::Keys } else { Front::Shown });
            }
            Change::Focus(pane) => self.focus(*pane)?,
            Change::Share { split, per_mille } => {
                let side = [Side::Main, Side::Files].into_iter().find(|side| self.tree(*side).is_some_and(|tree| tree.has_split(*split)));
                let tree = side.and_then(|side| self.tree_mut(side)).ok_or_else(|| no_such(split))?;
                tree.share(*split, *per_mille, room);
            }
            Change::EvenOut(side) => self.tree_mut(*side).into_iter().for_each(Tree::even_out),
            Change::Zoom { pane, on } => {
                let side = self.side_of(*pane).ok_or_else(|| no_such(pane))?;
                if *on && self.panes_of(side).count() == 1 {
                    return Err(not_now("There is no other pane that it could cover."));
                }
                if *on {
                    self.focus(*pane)?;
                }
            }
            Change::Keep(tab) => {
                self.tabs.iter_mut().find(|member| member.tab == *tab).ok_or_else(|| no_such(tab))?.preview = false;
            }
        }
        Ok(())
    }
    /// The pane, and the place among its tabs. `from`: where the tab is now, if it is one that moves.
    fn make_place(&mut self, to: &To, from: Option<PaneId>, room: Option<&PaneRoom>, new: &mut impl Numbers) -> Result<(PaneId, Option<usize>), Refusal> {
        match *to {
            To::Side(side) => {
                if self.tree(side).is_none() {
                    let pane = new.pane();
                    self.files = Some(Tree::one(pane, None));
                    self.used.insert(0, pane);
                }
                Ok((self.last_used(side).expect("it has a pane"), None))
            }
            To::Pane { pane, index } => {
                self.side_of(pane).ok_or_else(|| no_such(pane))?;
                Ok((pane, index.map(|index| index as usize)))
            }
            To::Edge { pane, at } => {
                let side = self.side_of(pane).ok_or_else(|| no_such(pane))?;
                let left_empty = from.filter(|from| self.strip(*from).count() == 1);
                if left_empty == Some(pane) {
                    return Err(not_now("It is the only tab of that pane, so there is nothing to split."));
                }
                let tree = self.tree_mut(side).expect("the pane is there");
                // (the room of a pane that goes with this counts)
                left_empty.into_iter().for_each(|left| tree.remove(left));
                if room.is_some_and(|room| !tree.has_room(pane, at, room)) {
                    return Err(not_now("There isn't enough room for one more pane there."));
                }
                let made = new.pane();
                tree.split(pane, at, made, new.split());
                Ok((made, None))
            }
        }
    }
    /// `index`: among the tabs of its pane. One that stays has its place among all tabs, whichever pane it is in, and
    /// nothing comes before those.
    fn put(&mut self, member: Member, index: Option<usize>) {
        let own = self.tabs.iter().position(|it| it.tab == member.tab);
        let first = self.tabs.iter().filter(|it| it.stays).count();
        match own {
            Some(own) if member.stays => return self.tabs[own].pane = member.pane,
            Some(own) => drop(self.tabs.remove(own)),
            None if member.stays => return self.tabs.insert(first, member),
            None => {}
        }
        let there: Vec<_> = self.tabs.iter().enumerate().filter(|(_, it)| it.pane == member.pane).map(|(at, _)| at).collect();
        let behind_all = there.last().map_or(self.tabs.len(), |last| last + 1);
        let at = index.and_then(|index| there.get(index).copied()).unwrap_or(behind_all);
        self.tabs.insert(at.max(first), member);
    }
    fn bring(&mut self, tab: TabId, front: Front) {
        let pane = self.pane_of(tab).expect("it was just looked up");
        if front != Front::Behind {
            [Some(&mut self.main), self.files.as_mut()].into_iter().flatten().flat_map(Tree::panes_mut).filter(|leaf| leaf.id == pane).for_each(|leaf| leaf.shows = Some(tab));
        }
        if front == Front::Keys {
            self.focus(pane).expect("a tab's pane is there");
        }
    }
    fn focus(&mut self, pane: PaneId) -> Result<(), Refusal> {
        self.side_of(pane).ok_or_else(|| no_such(pane))?;
        self.used.retain(|used| *used != pane);
        self.used.push(pane);
        Ok(())
    }
    /// The one beside it shows what it showed, and stands in for it where the keyboard was.
    fn join(&mut self, pane: PaneId) -> Result<(), Refusal> {
        let side = self.side_of(pane).ok_or_else(|| no_such(pane))?;
        let beside = self.tree(side).and_then(|tree| tree.beside(pane)).ok_or_else(|| not_now("It is the last pane there, so it stays."))?;
        let shown = self.shows(pane);
        for tab in self.strip(pane).collect::<Vec<_>>() {
            let member = Member { pane: beside, ..self.member(tab).expect("it is in the strip").clone() };
            self.put(member, None);
        }
        shown.into_iter().for_each(|tab| self.bring(tab, Front::Shown));
        let place = |of: PaneId| self.used.iter().position(|used| *used == of);
        if place(pane) > place(beside) {
            self.used.retain(|used| *used != beside);
            self.used.iter_mut().filter(|used| **used == pane).for_each(|used| *used = beside);
        }
        Ok(())
    }

    /// Works out what follows from where the tabs are now. `was`: before the change.
    pub(super) fn settle(&mut self, was: &Self) {
        for tree in [Some(&mut self.main), self.files.as_mut()].into_iter().flatten() {
            tree.panes_mut().for_each(|leaf| leaf.shows = shown(&self.tabs, was, leaf));
            let empty: Vec<_> = tree.panes().filter(|leaf| leaf.shows.is_none()).map(|leaf| leaf.id).collect();
            empty.into_iter().for_each(|pane| tree.remove(pane));
        }
        if self.panes_of(Side::Files).all(|leaf| leaf.shows.is_none()) {
            self.files = None;
        }
        // The keyboard is never where nothing is, if there is something: it goes to the pane that had it before, on its own
        // side as long as that has one.
        let is_lost = self.used.last().is_none_or(|pane| self.shows(*pane).is_none());
        let there: Vec<_> = self.panes().map(|leaf| leaf.id).collect();
        self.used.retain(|pane| there.contains(pane));
        // (of several that nobody used, the first one comes to the front first)
        let unused: Vec<_> = there.into_iter().rev().filter(|pane| !self.used.contains(pane)).collect();
        self.used.splice(0..0, unused);
        if is_lost {
            let own = was.used.last().and_then(|pane| was.side_of(*pane));
            let with_tab = |is_own: bool| self.used.iter().rev().copied().find(|pane| self.shows(*pane).is_some() && (self.side_of(*pane) == own) == is_own);
            if let Some(pane) = with_tab(true).or_else(|| with_tab(false)) {
                self.focus(pane).expect("it is there");
            }
        }
    }

    /// Its invariants. `change` holds them, and `repair` brings them about.
    pub fn check(&self) -> Result<(), &'static str> {
        self.main.check()?;
        self.files.as_ref().map_or(Ok(()), Tree::check)?;
        let panes: BTreeSet<_> = self.panes().map(|leaf| leaf.id).collect();
        if self.files.as_ref().is_some_and(|files| files.overlaps(&self.main)) {
            return Err("a pane or a split is on both sides");
        }
        let tabs: BTreeSet<_> = self.tabs.iter().map(|member| member.tab).collect();
        if tabs.len() < self.tabs.len() || !self.tabs.iter().all(|member| panes.contains(&member.pane)) {
            return Err("a tab is there twice, or in no pane");
        }
        if !self.tabs.is_sorted_by_key(|member| !member.stays) {
            return Err("a tab that can go is before one that stays");
        }
        // (a side for files is there only with some)
        let may_be_empty = |leaf: &Leaf| self.main.panes().count() == 1 && self.main.pane(leaf.id).is_some() && self.strip(leaf.id).next().is_none();
        if !self.panes().all(|leaf| leaf.shows.map_or_else(|| may_be_empty(leaf), |tab| self.pane_of(tab) == Some(leaf.id))) {
            return Err("a pane is empty, or shows a tab that isn't in it");
        }
        if self.used.len() != panes.len() || !self.used.iter().all(|pane| panes.contains(pane)) || self.used.iter().collect::<BTreeSet<_>>().len() < panes.len() {
            return Err("it isn't known of every pane when it had the keyboard");
        }
        if self.in_front().is_none() && !self.tabs.is_empty() { Err("the keyboard is where nothing is") } else { Ok(()) }
    }
}

/// What a pane shows: the tab that it showed, if that is still in it, else the next one that was after it, else the one before it.
fn shown(tabs: &[Member], was: &Layout, leaf: &Leaf) -> Option<TabId> {
    let is_here = |tab: &TabId| tabs.iter().any(|member| member.tab == *tab && member.pane == leaf.id);
    if leaf.shows.as_ref().is_some_and(is_here) {
        return leaf.shows;
    }
    let old: Vec<_> = was.strip(leaf.id).collect();
    let at = old.iter().position(|tab| Some(*tab) == leaf.shows);
    let next = at.and_then(|at| old[at + 1..].iter().chain(old[..at].iter().rev()).copied().find(|tab| is_here(tab)));
    next.or_else(|| tabs.iter().find(|member| member.pane == leaf.id).map(|member| member.tab))
}

impl Sessions {
    pub(super) fn check_layouts(&self) {
        for (id, session) in self.sessions.iter() {
            assert_eq!(session.layout.check(), Ok(()), "{id}");
            assert!(!session.atlas || session.layout.files.is_none(), "{id} is Atlas's, and has a side for files");
            let is_its = |member: &Member| self.tabs.get(&member.tab).is_some_and(|tab| tab.session == *id);
            assert!(session.layout.tabs.iter().all(is_its), "{id} has a tab that isn't there, or that is another session's");
        }
        // (a session that this core can't read keeps its tabs)
        for (id, tab) in self.tabs.iter() {
            let has = self.sessions.get(&tab.session).map(|session| session.layout.member(*id).is_some());
            assert!(has.unwrap_or_else(|| self.sessions.unread().any(|unread| unread == tab.session)), "{id} is in no pane of {}", tab.session);
        }
        for (id, covers) in self.covers.iter() {
            let layout = &self.sessions.get(id).unwrap_or_else(|| panic!("a pane of {id} covers others, and {id} is gone")).layout;
            for (side, pane) in [Side::Main, Side::Files].into_iter().filter_map(|side| Some((side, covers[side as usize]?))) {
                assert!(layout.last_used(side) == Some(pane) && layout.panes_of(side).count() > 1, "{pane} covers others without the keyboard, or covers none");
            }
        }
    }
}
