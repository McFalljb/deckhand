//! Which tabs a session has, in which order, and in which pane each is. **One function changes it: `change`.** It does what
//! was asked, works out what follows from that, also for what each viewer has in front of them (`sight`), checks it, stores it,
//! and tells the others. Beside it only `repair` writes these rows, when a core starts.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

use deckhand_protocol::{
    caller::Caller,
    command::desk::Direction,
    error::{ErrorCode, Refusal},
    id::{PaneId, SessionId, SplitId, TabId},
    message::PaneRoom,
};
use serde::{Deserialize, Serialize};

use super::{
    Closes, Kind, News, Session, Sessions, Tab, mark, shown, sidebar,
    sight::{self, Covers, Shown, Sight, Viewer},
    start,
    tree::Tree,
};
use crate::{docs, engine::Cx, harness, model::Model, tables::IN_TABS, terminal, workspace};

/// Where a session's tabs are, for everybody who looks at it. What a pane's strip has is worked out from this and written down
/// nowhere, and what a tab is stands in its own row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// In their order. Those that stay come first.
    pub(super) tabs: Vec<Member>,
    pub(super) main: Tree,
    /// Once it has any.
    #[serde(default)]
    pub(super) files: Option<Tree>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub tab: TabId,
    pub pane: PaneId,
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
const SIDES: [Side; 2] = [Side::Main, Side::Files];
/// Where a tab goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum To {
    /// Where one more belongs on this side: with an agent's own tab, and else where whoever does it had their keyboard last. In
    /// Atlas's session everything is on one side.
    Side(Side),
    /// Among the tabs of this pane, at this place or as the last.
    Pane { pane: PaneId, index: Option<u32> },
    /// Into a new pane at this edge of that one.
    Edge { pane: PaneId, at: Direction },
}
/// How far to the front a tab comes, for whoever does it. What others have in front of them stays, and of an agent nobody's place
/// changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Front {
    /// Its pane shows what it showed, if it showed something. So opens whatever an agent opens.
    Behind,
    /// Its pane shows it. The keyboard is where it was: with this tab, if it had it.
    Shown,
    /// Its pane shows it, and the keyboard stays in the pane where it was, also if this tab had it: somebody has said so.
    Beside,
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

/// Where new ids come from, and which were given already.
pub trait Numbers {
    fn pane(&mut self) -> PaneId;
    fn split(&mut self) -> SplitId;
    fn has_given(&self, pane: PaneId) -> bool;
    fn has_given_split(&self, split: SplitId) -> bool;
}
impl Numbers for Cx<'_> {
    fn pane(&mut self) -> PaneId {
        self.new_id()
    }
    fn split(&mut self) -> SplitId {
        self.new_id()
    }
    fn has_given(&self, pane: PaneId) -> bool {
        self.model.engine.has_given(pane)
    }
    fn has_given_split(&self, split: SplitId) -> bool {
        self.model.engine.has_given(split)
    }
}

/// What the layout has to know of a session's tabs. One that isn't here stays where it is and is shown to nobody: this core can't
/// read it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Tabs {
    pub known: BTreeMap<TabId, What>,
    pub atlas: bool,
    pub files_only: bool,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct What {
    pub kind: Kind,
    pub stays: bool,
}
impl Tabs {
    pub fn knows(&self, tab: TabId) -> bool {
        self.known.contains_key(&tab)
    }
    pub fn stays(&self, tab: TabId) -> bool {
        self.known.get(&tab).is_some_and(|it| it.stays)
    }
    fn is_file(&self, tab: TabId) -> bool {
        self.known.get(&tab).is_some_and(|it| matches!(it.kind, Kind::Doc | Kind::Changes))
    }
    /// Changes are only among the files, a document is on either side, and everything else is beside the agent. Atlas has one side.
    pub fn can_be_on(&self, tab: TabId, side: Side) -> bool {
        match (side, self.known.get(&tab)) {
            _ if self.atlas => side == Side::Main,
            (Side::Main, _) if self.files_only => false,
            (Side::Files, Some(_)) => self.is_file(tab),
            (Side::Main, Some(it)) => it.kind != Kind::Changes,
            (_, None) => true,
        }
    }
    /// The side for one whose place nobody knows.
    pub fn home(&self, tab: TabId) -> Side {
        if self.files_only || self.is_file(tab) && !self.atlas { Side::Files } else { Side::Main }
    }
    /// Whether it may go there from where it is, if it is anywhere.
    fn may_go(&self, tab: TabId, from: Option<Side>, to: Side, by_user: bool) -> Result<(), Refusal> {
        if !self.can_be_on(tab, to) {
            let why = if self.files_only {
                "A Files session only has panes for files."
            } else if to == Side::Files {
                "Only files and changes are shown there, in the panes for files."
            } else {
                "Changes are shown in the panes for files, and not beside the session's agent."
            };
            return Err(Refusal::new(ErrorCode::WrongKind, why));
        }
        if from.is_some_and(|from| from != to) && !by_user {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user moves a file to the panes for files, or away from them."));
        }
        Ok(())
    }
}

/// A new session without any tabs.
pub fn begin(cx: &mut Cx<'_>, atlas: bool) -> SessionId {
    let (id, created) = (cx.new_id(), Some(cx.now().wall));
    let session = Session { created, ..Session::empty(atlas, cx.pane()) };
    cx.model[Sessions].sessions.insert(id, session);
    id
}

/// Does it, or refuses it and has changed nothing. An agent is refused whatever would take somebody's place: `for_an_agent`.
/// **What a caller in here gets wrong is no refusal,** but a mistake of Deckhand's own: a tab that is there already, or a row or
/// something to close of another session. It ends the unit before anything is changed.
pub fn change(cx: &mut Cx<'_>, session: SessionId, mut change: Change) -> Result<(), Refusal> {
    let sessions = &cx.model[Sessions];
    sessions.is_of(session, &change);
    // (one that is there only for a start goes with the last of its tabs, whoever closes that — unless an open into it is still in flight)
    if let Change::Close(closes) = &mut change
        && sessions.session(session)?.unkept
        && !super::open::has_pending(cx.model, session)
        && sessions.session(session)?.layout.tabs.iter().all(|it| closes.tabs.contains(&it.tab))
    {
        closes.session = Some(session);
    }
    let by = By::of(cx);
    let was = Whole { layout: sessions.session(session)?.layout.clone(), sights: sessions.sights(session, by.viewer()) };
    let mut tabs = sessions.tabs_of(session);
    if let Change::New { tab, row, .. } = &change {
        tabs.known.insert(*tab, row.what());
    }
    let room = terminal::room_for(&cx.see());
    let now = was.after(&tabs, &change, by, room.as_ref(), cx)?;
    if let Err(why) = now.check(&tabs) {
        panic!("{change:?} leaves {session} wrong: {why}\n{was:?}\n{now:?}");
    }

    match &change {
        Change::New { tab, row, .. } => _ = cx.model[Sessions].tabs.insert(*tab, row.clone()),
        Change::Close(closes) => let_go(cx, closes),
        _ => {}
    }
    let had_files = cx.model[Sessions].layout(session).is_ok_and(|layout| layout.files.is_some());
    let is_over = matches!(&change, Change::Close(closes) if closes.session.is_some());
    cx.model[Sessions].writes(session, (!is_over).then_some(now));
    if is_over {
        shown::closed(cx, session);
    } else {
        shown::follows(cx, session, had_files);
    }
    if cx.caller.is_user() {
        start::seen(cx, by.viewer());
    }
    // (every change of what somebody sees ends here, in its own unit)
    shown::settle(cx);
    Ok(())
}

/// Who changes something.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum By {
    User(Viewer),
    /// A script, a plugin or the core itself, for what the window here has in front of it.
    Other,
    /// With the tab that it runs in.
    Agent(Option<TabId>),
}
impl By {
    fn of(cx: &Cx<'_>) -> Self {
        match cx.caller {
            by if by.is_user() => Self::User(Viewer::of(&cx.see())),
            Caller::Agent { .. } | Caller::Sandboxed { .. } => Self::Agent(cx.at().0),
            _ => Self::Other,
        }
    }
    fn viewer(self) -> Viewer {
        if let Self::User(viewer) = self { viewer } else { Viewer::Window }
    }
}

/// Where a session's tabs are, and what each of those who look at it has in front of them.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Whole {
    pub layout: Layout,
    pub sights: Vec<(Viewer, Sight)>,
}
impl Whole {
    /// It works on where the tabs are and on what its doer has in front of them. What the others have follows, each by itself.
    pub fn after(&self, tabs: &Tabs, change: &Change, by: By, room: Option<&PaneRoom>, new: &mut impl Numbers) -> Result<Self, Refusal> {
        let was = self.layout.as_far_as(tabs);
        let mut change = change.clone();
        if let Change::New { to, .. } | Change::Move { to, .. } = &mut change {
            let own = self.sights.iter().find(|(viewer, _)| *viewer == by.viewer()).expect("its doer is among them");
            *to = as_it_stands(&was, &own.1, tabs.atlas, *to, by);
        }
        let layout = self.layout.after(tabs, &change, matches!(by, By::User(_)), room, new)?;
        let (now, by_agent) = (layout.as_far_as(tabs), matches!(by, By::Agent(_)));
        let sights: Vec<_> = self.sights.iter().map(|(viewer, sight)| (*viewer, sight.after(&was, &now, &change, *viewer == by.viewer(), by_agent))).collect();
        let mut each = self.sights.iter().zip(&sights).map(|((_, was), (_, now))| (was, now));
        match &change {
            Change::Close(closes) => assert!(each.all(|(was, sight)| was.loses_only(&closes.tabs, sight, &now)), "{closes:?} takes somebody's place\n{self:?}\n{sights:?}"),
            _ if by_agent => for_an_agent(each)?,
            _ => {}
        }
        Ok(Self { layout, sights })
    }
    pub fn check(&self, tabs: &Tabs) -> Result<(), &'static str> {
        let seen = self.layout.as_far_as(tabs);
        self.layout.check(tabs).and_then(|()| self.sights.iter().try_for_each(|(_, sight)| sight.check(&seen)))
    }
}

/// Those that have something in these tabs hear of it, and then the tabs are gone.
fn let_go(cx: &mut Cx<'_>, closes: &Closes) {
    IN_TABS.iter().for_each(|it| it.let_go(cx, closes));
    closes.session.iter().for_each(|session| {
        super::open::clear_pending(cx, *session);
        sidebar::closes(cx, *session);
    });
    for tab in &closes.tabs {
        docs::let_go(cx, *tab);
        mark::let_go(cx, *tab);
        start::let_go(cx, *tab);
        super::shell::let_go(cx, *tab);
        harness::installer_closed(cx, *tab);
        cx.model[Sessions].tabs.remove(tab);
        cx.model[Sessions].dormant.remove(tab);
        cx.model[Sessions].exits.remove(tab);
        cx.tell(News::TabClosed(*tab));
    }
    closes.session.iter().for_each(|session| workspace::works_in(cx, *session, None));
}

/// `To::Side`, as the panes are now. An agent's tab is with its own, wherever that was moved to.
fn as_it_stands(layout: &Layout, sight: &Sight, atlas: bool, to: To, by: By) -> To {
    let To::Side(side) = to else { return to };
    let side = if atlas { Side::Main } else { side };
    let own = if let By::Agent(Some(tab)) = by { layout.pane_of(tab).filter(|pane| layout.side_of(*pane) == Some(side)) } else { None };
    own.or_else(|| sight.last_used(layout, side)).map_or(To::Side(side), |pane| To::Pane { pane, index: None })
}

/// **An agent that arranges tabs never takes anybody's place, focus or keys,** whatever else it may do, and whoever looks. (Closing is
/// a matter of permission, as in v1, and nobody's place goes with what somebody else had: `Sight::loses_only`.)
fn for_an_agent<'a>(each: impl Iterator<Item = (&'a Sight, &'a Sight)>) -> Result<(), Refusal> {
    for (was, now) in each {
        if was.in_front().is_some() && was.in_front() != now.in_front() {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user changes which tab has their keyboard."));
        }
        if was.covers != now.covers {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user has a pane cover the others, or no longer."));
        }
    }
    Ok(())
}

pub(super) fn no_such(what: impl std::fmt::Display) -> Refusal {
    Refusal::new(ErrorCode::NotFound, format!("There is no {what} in this session."))
}
pub(super) fn not_now(why: &str) -> Refusal {
    Refusal::new(ErrorCode::NotNow, why)
}

impl Layout {
    pub(super) fn empty(pane: PaneId) -> Self {
        Self { tabs: vec![], main: Tree::one(pane), files: None }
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
    pub fn panes_of(&self, side: Side) -> impl Iterator<Item = PaneId> {
        self.tree(side).into_iter().flat_map(Tree::panes)
    }
    pub fn panes(&self) -> impl Iterator<Item = PaneId> {
        SIDES.into_iter().flat_map(|side| self.panes_of(side))
    }
    pub fn side_of(&self, pane: PaneId) -> Option<Side> {
        SIDES.into_iter().find(|side| self.panes_of(*side).any(|it| it == pane))
    }
    pub(super) fn side_with(&self, split: SplitId) -> Option<Side> {
        SIDES.into_iter().find(|side| self.tree(*side).is_some_and(|tree| tree.split_ids().any(|id| id == split)))
    }
    /// The pane that gets the tabs of this one when it is taken apart.
    pub(super) fn beside(&self, pane: PaneId) -> Option<PaneId> {
        self.tree(self.side_of(pane)?)?.beside(pane)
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
    /// What there is to show: without the tabs that this core can't read, and without the panes that have only such ones.
    pub(super) fn as_far_as(&self, tabs: &Tabs) -> Cow<'_, Self> {
        if self.tabs.iter().all(|member| tabs.knows(member.tab)) {
            return Cow::Borrowed(self);
        }
        let known = self.tabs.iter().filter(|member| tabs.knows(member.tab)).cloned().collect();
        Cow::Owned(Self { tabs: known, ..self.clone() }.without_empty_panes())
    }

    // ---- what changes it
    /// What becomes of it. It changes nothing: `change` writes that down.
    pub(super) fn after(&self, tabs: &Tabs, change: &Change, by_user: bool, room: Option<&PaneRoom>, new: &mut impl Numbers) -> Result<Self, Refusal> {
        let (mut now, mut seen) = (self.clone(), self.as_far_as(tabs).into_owned());
        match change {
            Change::New { tab, to, preview, .. } => {
                let (pane, index) = now.make_place(&seen, tabs, (*tab, to), by_user, room, new)?;
                now.put(tabs, Member { tab: *tab, pane, preview: *preview }, index);
            }
            Change::Move { tab, to, .. } => {
                let member = seen.member(*tab).ok_or_else(|| no_such(tab))?;
                let (pane, index) = now.make_place(&seen, tabs, (*tab, to), by_user, room, new)?;
                now.put(tabs, Member { pane, ..member.clone() }, index);
            }
            Change::Close(closes) => {
                if let Some(tab) = closes.tabs.iter().find(|tab| seen.member(**tab).is_none()) {
                    return Err(no_such(tab));
                }
                now.tabs.retain(|member| !closes.tabs.contains(&member.tab));
                match now.tabs.first() {
                    Some(other) if closes.session.is_some() && tabs.knows(other.tab) => return Err(Refusal::new(ErrorCode::Stale, "Another tab has come to this session.")),
                    Some(_) if closes.session.is_some() => return Err(Refusal::new(ErrorCode::CoreOutdated, "This session has a tab that only a newer Deckhand can read.")),
                    _ => {}
                }
            }
            Change::Join(pane) => {
                seen.side_of(*pane).ok_or_else(|| no_such(pane))?;
                let beside = seen.beside(*pane).ok_or_else(|| not_now("It is the last pane there, so it stays."))?;
                for member in seen.tabs.iter().filter(|member| member.pane == *pane) {
                    now.put(tabs, Member { pane: beside, ..member.clone() }, None);
                }
            }
            Change::Show { tab, .. } => _ = seen.member(*tab).ok_or_else(|| no_such(tab))?,
            Change::Focus(pane) => _ = seen.side_of(*pane).ok_or_else(|| no_such(pane))?,
            Change::Share { split, per_mille } => {
                let side = seen.side_with(*split).ok_or_else(|| no_such(split))?;
                seen.tree_mut(side).into_iter().for_each(|tree| tree.share(*split, *per_mille, room));
            }
            Change::EvenOut(side) => seen.tree_mut(*side).into_iter().for_each(Tree::even_out),
            Change::Zoom { pane, on } => {
                let side = seen.side_of(*pane).ok_or_else(|| no_such(pane))?;
                if *on && seen.panes_of(side).nth(1).is_none() {
                    return Err(not_now("There is no other pane that it could cover."));
                }
            }
            Change::Keep(tab) => {
                seen.member(*tab).ok_or_else(|| no_such(tab))?;
                if !tabs.is_file(*tab) {
                    return Err(Refusal::new(ErrorCode::WrongKind, "Only a file or changes can be a preview, and be kept."));
                }
                now.tabs.iter_mut().filter(|member| member.tab == *tab).for_each(|member| member.preview = false);
            }
        }
        // (the panes that are shown share their room as if there were no others)
        for side in SIDES {
            now.tree_mut(side).zip(seen.tree(side)).into_iter().for_each(|(tree, seen)| tree.shares_as_in(seen));
        }
        Ok(now.without_empty_panes())
    }
    /// The pane, and the place among its tabs. `seen`: what of it there is to show.
    fn make_place(&mut self, seen: &Self, tabs: &Tabs, (tab, to): (TabId, &To), by_user: bool, room: Option<&PaneRoom>, new: &mut impl Numbers) -> Result<(PaneId, Option<usize>), Refusal> {
        let from = seen.pane_of(tab);
        let side = match *to {
            To::Side(side) => side,
            To::Pane { pane, .. } | To::Edge { pane, .. } => seen.side_of(pane).ok_or_else(|| no_such(pane))?,
        };
        tabs.may_go(tab, from.and_then(|pane| seen.side_of(pane)), side, by_user)?;
        match *to {
            // (there was none to show on this side: `as_it_stands`)
            To::Side(side) => Ok((self.any_pane(side, new), None)),
            To::Pane { pane, index } => Ok((pane, index.map(|index| index as usize))),
            To::Edge { pane, at } => {
                let left_empty = from.filter(|from| seen.strip(*from).nth(1).is_none());
                if left_empty == Some(pane) {
                    return Err(not_now("It is the only tab of that pane, so there is nothing to split."));
                }
                // (the room of a pane that goes with this counts)
                let mut others = seen.tree(side).expect("the pane is there").clone();
                left_empty.into_iter().for_each(|left| others.remove(left));
                if room.is_some_and(|room| !others.has_room(pane, at, room)) {
                    return Err(not_now("There isn't enough room for one more pane there."));
                }
                let made = new.pane();
                self.tree_mut(side).expect("the pane is there").split(pane, at, made, new.split());
                Ok((made, None))
            }
        }
    }
    /// The first one of this side, which has one from now on.
    pub(super) fn any_pane(&mut self, side: Side, new: &mut impl Numbers) -> PaneId {
        if side == Side::Files && self.files.is_none() {
            self.files = Some(Tree::one(new.pane()));
        }
        self.panes_of(side).next().expect("a tree has a pane")
    }
    /// `index`: among the tabs of its pane. One that stays has its place among all tabs, whichever pane it is in, and
    /// nothing comes before those.
    fn put(&mut self, tabs: &Tabs, member: Member, index: Option<usize>) {
        let (own, stays) = (self.tabs.iter().position(|it| it.tab == member.tab), tabs.stays(member.tab));
        if let (Some(own), true) = (own, stays) {
            self.tabs[own].pane = member.pane;
            return;
        }
        let strip: Vec<_> = self.strip(member.pane).filter(|tab| tabs.knows(*tab)).collect();
        // (before those is the same place as right behind them)
        let index = index.map(|index| index.max(strip.iter().filter(|tab| tabs.stays(**tab)).count()));
        if let Some(at) = strip.iter().position(|tab| *tab == member.tab) {
            let last = strip.len() - 1;
            if index.unwrap_or(last).min(last) == at {
                return;
            }
        }
        own.into_iter().for_each(|own| _ = self.tabs.remove(own));
        let first = self.tabs.iter().rposition(|it| tabs.stays(it.tab)).map_or(0, |last| last + 1);
        let there: Vec<_> = self.tabs.iter().enumerate().filter(|(_, it)| it.pane == member.pane && tabs.knows(it.tab)).map(|(at, _)| at).collect();
        let behind_all = there.last().map_or(self.tabs.len(), |last| last + 1);
        let at = index.and_then(|index| there.get(index).copied()).unwrap_or(behind_all).max(first);
        self.tabs.insert(if stays { first } else { at }, member);
    }
    /// No pane is there without a tab, but for the last one of the main side.
    pub(super) fn without_empty_panes(mut self) -> Self {
        for side in SIDES {
            let empty: Vec<_> = self.panes_of(side).filter(|pane| self.strip(*pane).next().is_none()).collect();
            if side == Side::Files && empty.len() == self.panes_of(side).count() {
                self.files = None;
            }
            self.tree_mut(side).into_iter().for_each(|tree| empty.iter().for_each(|pane| tree.remove(*pane)));
        }
        self
    }

    /// Its invariants. `change` holds them, and `repair` brings them about.
    pub(super) fn check(&self, tabs: &Tabs) -> Result<(), &'static str> {
        self.main.check()?;
        self.files.as_ref().map_or(Ok(()), Tree::check)?;
        let splits = SIDES.into_iter().filter_map(|side| self.tree(side)).flat_map(Tree::split_ids);
        if !(is_once(self.panes()) && is_once(splits) && is_once(self.tabs.iter().map(|member| member.tab))) {
            return Err("a pane, a split or a tab is there twice");
        }
        if !self.tabs.iter().all(|member| self.side_of(member.pane).is_some_and(|side| tabs.can_be_on(member.tab, side))) {
            return Err("a tab is in no pane, or on a side where its kind can't be");
        }
        if !self.tabs.iter().filter(|member| tabs.knows(member.tab)).is_sorted_by_key(|member| !tabs.stays(member.tab)) {
            return Err("a tab that can go is before one that stays");
        }
        if *self == self.clone().without_empty_panes() { Ok(()) } else { Err("a pane is empty") }
    }
}

fn is_once<T: Ord>(mut all: impl Iterator<Item = T>) -> bool {
    let mut seen = BTreeSet::new();
    all.all(|it| seen.insert(it))
}

impl Sessions {
    /// What a caller in here has to get right.
    fn is_of(&self, session: SessionId, change: &Change) {
        match change {
            Change::New { tab, row, .. } => {
                assert_eq!(row.session, session, "{tab} is put into a session that isn't its own");
                assert!(self.tabs.find(tab).is_none(), "{tab} is there already");
            }
            Change::Close(closes) => {
                assert!(closes.session.is_none_or(|it| it == session), "{:?} closes, and not {session}", closes.session);
                assert!(closes.tabs.iter().all(|tab| self.tabs.get(tab).is_none_or(|row| row.session == session)), "{:?} aren't all in {session}", closes.tabs);
            }
            _ => {}
        }
    }
    pub(super) fn tabs_of(&self, session: SessionId) -> Tabs {
        let Some(row) = self.sessions.get(&session) else { return Tabs::default() };
        let own = |member: &Member| self.tabs.get(&member.tab).filter(|tab| tab.session == session).map(|tab| (member.tab, tab.what()));
        Tabs { known: row.layout.tabs.iter().filter_map(own).collect(), atlas: row.atlas, files_only: row.files_only }
    }
    /// Everybody's who has their own, and the asker's.
    fn sights(&self, session: SessionId, asker: Viewer) -> Vec<(Viewer, Sight)> {
        let others = self.sights.iter().filter(|((of, _), _)| *of == session).map(|((_, client), _)| Viewer::Client(*client));
        let viewers: BTreeSet<_> = others.chain([Viewer::Window, asker]).collect();
        viewers.into_iter().map(|viewer| (viewer, self.sight(session, viewer).expect("the session was looked up"))).collect()
    }
    /// `now`: nothing, if the session is over.
    pub(super) fn writes(&mut self, session: SessionId, now: Option<Whole>) {
        let Some(Whole { layout, sights }) = now else {
            self.sessions.remove(&session);
            self.covers.remove(&session);
            self.sights.remove_each(|(of, _), _| *of == session);
            return;
        };
        for (viewer, sight) in sights {
            let is_new = self.sight(session, viewer).as_ref() != Ok(&sight);
            match viewer {
                Viewer::Client(client) => _ = self.sights.insert((session, client), sight),
                Viewer::Window => {
                    let row = self.sessions.get(&session).expect("it was just there");
                    if !is_new && row.layout == layout {
                        continue;
                    }
                    // (a pane with tabs that this core can't read is there for one that can, and shows one of those that it has)
                    let hidden = row.shown.iter().filter(|it| layout.side_of(it.pane).is_some() && !sight.panes.iter().any(|other| other.pane == it.pane));
                    let shown: Vec<_> = hidden.chain(&sight.panes).map(|it| Shown { tab: sight::shown(&row.layout, &layout, it), ..*it }).collect();
                    let row = self.sessions.change(&session).expect("it was just there");
                    (row.layout, row.shown) = (layout.clone(), shown);
                    if sight.covers == Covers::default() {
                        self.covers.remove(&session);
                    } else {
                        self.covers.insert(session, sight.covers);
                    }
                }
            }
        }
    }

    pub(super) fn check_layouts(model: &Model) {
        let (this, mut panes, mut splits) = (&model[Sessions], BTreeSet::new(), BTreeSet::new());
        for (id, session) in this.sessions.iter() {
            assert!(!session.files_only || !session.atlas && session.unkept && session.works_in.is_some(), "{id} is not a Files session");
            assert_eq!(session.layout.check(&this.tabs_of(*id)), Ok(()), "{id}");
            assert_eq!(Sight { panes: session.shown.clone(), covers: Covers::default() }.check(&session.layout), Ok(()), "{id} as it is stored");
            let is_its = |member: &Member| this.tabs.find(&member.tab).is_some_and(|tab| tab.is_ok_and(|tab| tab.session == *id) || tab.is_err());
            assert!(session.layout.tabs.iter().all(is_its), "{id} has a tab that isn't there, or that is another session's");
            for tree in SIDES.into_iter().filter_map(|side| session.layout.tree(side)) {
                assert!(tree.panes().all(|pane| panes.insert(pane) && model.engine.has_given(pane)), "{id} has a pane of another session, or one that comes later");
                assert!(tree.split_ids().all(|split| splits.insert(split) && model.engine.has_given(split)), "{id} has a split of another session, or one that comes later");
            }
            assert_eq!(this.sight(*id, Viewer::Window).unwrap().check(&this.layout(*id).unwrap()), Ok(()), "{id} in the window");
        }
        // (a session that this core can't read keeps its tabs)
        for (id, tab) in this.tabs.iter() {
            let has = this.sessions.get(&tab.session).map(|session| session.layout.member(*id).is_some());
            assert!(has.unwrap_or_else(|| this.sessions.find(&tab.session).is_some()), "{id} is in no pane of {}", tab.session);
        }
        for ((id, client), sight) in this.sights.iter() {
            assert_eq!(sight.check(&this.layout(*id).unwrap()), Ok(()), "{id} for {client:?}");
        }
        assert!(this.covers.iter().all(|(id, _)| this.sessions.get(id).is_some()), "a pane covers others in a session that is gone");
    }
}
